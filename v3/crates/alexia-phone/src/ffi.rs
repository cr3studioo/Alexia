// SPDX-License-Identifier: AGPL-3.0-only
//! The C ABI Swift drives the phone through (P5-11): five functions, JSON strings both ways.
//! `include/alexia_phone.h` declares exactly these.
//!
//! Every call runs on this handle's own two-thread runtime (`block_on`) inside `catch_unwind`, so
//! a panic is an error answer, never an abort across the boundary. A null pointer is an error
//! answer, never a dereference.

// D-P5-3: the iPhone runs this crate as a static library, and C is the only door Swift has into
// it. Raw pointers cross here and nowhere else in the crate.
#![allow(unsafe_code)]

use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::ptr;
use std::sync::Arc;
use std::time::Duration;

use alexia_mesh::phone::{encode, parse_up};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{Error, Phone, PhoneConfig, PhoneEvent};

const PANICKED: &str = "Something went wrong inside Alexia.";
const NO_PHONE: &str = "Alexia isn't running on this iPhone.";

/// What `alexia_phone_start` hands out: a runtime and the phone that lives on it.
pub struct AlexiaPhone {
    rt: tokio::runtime::Runtime,
    phone: Arc<Phone>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    #[serde(default)]
    dir: PathBuf,
    name: String,
    app_version: String,
    /// Tests only: honoured under `debug_assertions`, ignored by a release build.
    #[serde(default)]
    ephemeral: bool,
}

/// `s` handed to C. serde_json escapes NUL, so a JSON string always converts.
fn give(s: String) -> *mut c_char {
    CString::new(s).map_or(ptr::null_mut(), CString::into_raw)
}

fn error(sentence: &str) -> String {
    json!({ "error": sentence }).to_string()
}

/// The UTF-8 text behind `p`, or None for null or invalid UTF-8.
///
/// # Safety
/// `p` is null or a NUL-terminated string that stays valid for `'a`.
unsafe fn text<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(p) }.to_str().ok()
}

/// Start the phone. `config_json`: `{"dir","name","appVersion"}`. Null on failure, with
/// `*error_out` (when `error_out` is not null) a sentence the caller frees with
/// [`alexia_phone_free_string`].
///
/// # Safety
/// `config_json` is null or a NUL-terminated string; `error_out` is null or writable.
#[no_mangle]
pub unsafe extern "C" fn alexia_phone_start(
    config_json: *const c_char,
    error_out: *mut *mut c_char,
) -> *mut AlexiaPhone {
    let started = catch_unwind(AssertUnwindSafe(|| -> Result<AlexiaPhone, String> {
        let raw = unsafe { text(config_json) }.ok_or("Alexia was started without its settings.")?;
        let cfg: Config = serde_json::from_str(raw)
            .map_err(|_| "Alexia was started with settings it can't read.".to_string())?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("Alexia could not start its worker threads ({e})."))?;
        let phone = rt
            .block_on(Phone::start(PhoneConfig {
                dir: cfg.dir,
                name: cfg.name,
                app_version: cfg.app_version,
                ephemeral: cfg!(debug_assertions) && cfg.ephemeral,
            }))
            .map_err(|e| e.to_string())?;
        Ok(AlexiaPhone { rt, phone })
    }))
    .unwrap_or_else(|_| Err(PANICKED.to_string()));
    match started {
        Ok(handle) => Box::into_raw(Box::new(handle)),
        Err(sentence) => {
            if !error_out.is_null() {
                unsafe { *error_out = give(sentence) };
            }
            ptr::null_mut()
        }
    }
}

/// One request (`{"op":…}`) → `{"ok":<value>}` or `{"error":"<sentence>"}`. Blocks; never call
/// it on the main thread. The answer is freed with [`alexia_phone_free_string`].
///
/// # Safety
/// `phone` is null or a live handle from [`alexia_phone_start`]; `request_json` is null or a
/// NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn alexia_phone_call(
    phone: *mut AlexiaPhone,
    request_json: *const c_char,
) -> *mut c_char {
    let Some(handle) = (unsafe { phone.as_ref() }) else {
        return give(error(NO_PHONE));
    };
    let request = unsafe { text(request_json) };
    let answer = catch_unwind(AssertUnwindSafe(|| {
        let Some(request) = request else {
            return error("The request was empty.");
        };
        let Ok(request) = serde_json::from_str::<Value>(request) else {
            return error("The request isn't JSON.");
        };
        match handle.rt.block_on(call(&handle.phone, &request)) {
            Ok(ok) => json!({ "ok": ok }).to_string(),
            Err(e) => error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| error(PANICKED));
    give(answer)
}

/// The requests, by `"op"`. Public so tests can drive the JSON without raw pointers.
pub async fn call(phone: &Phone, request: &Value) -> crate::Result<Value> {
    match request["op"].as_str() {
        Some("status") => {
            let hub = phone.hub()?;
            Ok(json!({
                "paired": hub.is_some(),
                "hub": hub.map(|h| json!({ "id": h.id, "name": h.name })),
                "connected": phone.connected(),
            }))
        }
        Some("pair") => {
            let uri = request["uri"]
                .as_str()
                .ok_or_else(|| Error::Bad("Pairing needs the text of your PC's QR code.".into()))?;
            let row = phone.pair(uri).await?;
            Ok(json!({ "id": row.id, "name": row.name }))
        }
        Some("connect") => {
            let after = request["after"].as_i64().unwrap_or(0);
            let since = request["noticesSince"].as_i64().unwrap_or(0);
            phone.connect(after, since).await?;
            Ok(json!({}))
        }
        Some("send") => {
            // parse_up holds the wire's limits, so a too-big message stops here, not at the hub.
            let up = parse_up(&request["up"].to_string())
                .ok_or_else(|| Error::Bad("That message can't be sent to your PC.".into()))?;
            phone.send(&up).await?;
            Ok(json!({}))
        }
        Some("disconnect") => {
            phone.disconnect().await;
            Ok(json!({}))
        }
        Some("unpair") => {
            phone.unpair().await?;
            Ok(json!({}))
        }
        Some("voice.open") => {
            phone.voice_open().await?;
            Ok(json!({}))
        }
        Some("voice.audio") => {
            let pcm = request["pcm"]
                .as_str()
                .ok_or_else(|| Error::Bad("That sound can't be sent to your PC.".into()))?;
            phone.voice_audio(pcm).await?;
            Ok(json!({}))
        }
        Some("voice.played") => {
            let id = request["id"]
                .as_str()
                .ok_or_else(|| Error::Bad("That speech id can't be sent to your PC.".into()))?;
            phone.voice_played(id).await?;
            Ok(json!({}))
        }
        Some("voice.close") => {
            phone.voice_close().await;
            Ok(json!({}))
        }
        _ => Err(Error::Bad("Alexia doesn't know that request.".into())),
    }
}

/// The next event as [`event_json`] encodes it (a `PhoneDown` line, `{"t":"closed"}`, a voice
/// event), or null when nothing came within `wait_ms`.
/// Blocks. The answer is freed with [`alexia_phone_free_string`].
///
/// # Safety
/// `phone` is null or a live handle from [`alexia_phone_start`].
#[no_mangle]
pub unsafe extern "C" fn alexia_phone_next(phone: *mut AlexiaPhone, wait_ms: u32) -> *mut c_char {
    let Some(handle) = (unsafe { phone.as_ref() }) else {
        return give(error(NO_PHONE));
    };
    let wait = Duration::from_millis(u64::from(wait_ms));
    let next = catch_unwind(AssertUnwindSafe(|| {
        handle.rt.block_on(handle.phone.next(wait)).map(event_json)
    }))
    .unwrap_or_else(|_| Some(error(PANICKED)));
    next.map_or(ptr::null_mut(), give)
}

/// One event as `next` hands it to Swift. A voice line is wrapped, so its tags never collide
/// with `PhoneDown`'s: `{"t":"speech","line":<the VoiceDown JSON>}`; the voice link's end is
/// `{"t":"speechClosed"}`.
pub fn event_json(event: PhoneEvent) -> String {
    match event {
        PhoneEvent::Down(down) => encode(&down),
        PhoneEvent::Closed => json!({ "t": "closed" }).to_string(),
        PhoneEvent::Voice(line) => json!({ "t": "speech", "line": line }).to_string(),
        PhoneEvent::VoiceClosed => json!({ "t": "speechClosed" }).to_string(),
    }
}

/// Free a string this library handed out. Null does nothing.
///
/// # Safety
/// `s` is null or a string from this library, not freed before.
#[no_mangle]
pub unsafe extern "C" fn alexia_phone_free_string(s: *mut c_char) {
    if !s.is_null() {
        drop(unsafe { CString::from_raw(s) });
    }
}

/// Disconnect, close the node and free the handle. Null does nothing.
///
/// # Safety
/// `phone` is null or a live handle from [`alexia_phone_start`], not used again afterwards.
#[no_mangle]
pub unsafe extern "C" fn alexia_phone_stop(phone: *mut AlexiaPhone) {
    if phone.is_null() {
        return;
    }
    let handle = unsafe { Box::from_raw(phone) };
    let _ = catch_unwind(AssertUnwindSafe(move || {
        let AlexiaPhone { rt, phone } = *handle;
        rt.block_on(phone.stop());
    }));
}
