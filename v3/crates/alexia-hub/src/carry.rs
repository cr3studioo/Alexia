// SPDX-License-Identifier: AGPL-3.0-only
//! (P4-38) What the owner carries between their devices (HB-07, HB-08): the clipboard follows
//! them when they move to another device, and `devices.send_file` moves a file in pieces.
//!
//! Both only ever ask a device's capabilities (`clipboard.get`, `file.read_chunk`, ...) through
//! [`DeviceCalls`]; the hub never names a device. Clipboard text is never logged.

use std::sync::{Arc, Mutex};

use alexia_core::{Builtin, Bus, Event, ToolCtx, ToolOutcome, ToolProgress, ToolSpec};
use alexia_mcp::types::ToolAnnotations;
use alexia_mcp::{CallCtx, McpHost};
use alexia_store::{now_ms, Store};
use base64::Engine;
use serde_json::{json, Map, Value};
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

/// kv `_core` key: the clipboard follows the owner (bool, default false).
const FOLLOWS: &str = "clipboard_follows";
/// A copy older than this is not carried.
const FRESH_MS: i64 = 120_000;
/// The piece size of a file moved between devices.
const CHUNK: u64 = 1024 * 1024;
const HUB: &str = "hub";
pub const SEND_FILE: &str = "devices.send_file";

/// Calls a capability on one device (`hub` is this PC). The error is a sentence.
#[async_trait::async_trait]
pub trait DeviceCalls: Send + Sync {
    async fn call(
        &self,
        cap: &str,
        device: &str,
        args: Map<String, Value>,
    ) -> Result<Map<String, Value>, String>;
}

#[async_trait::async_trait]
impl DeviceCalls for McpHost {
    async fn call(
        &self,
        cap: &str,
        device: &str,
        args: Map<String, Value>,
    ) -> Result<Map<String, Value>, String> {
        match self
            .call_capability_on(cap, device, args, CallCtx::default())
            .await
        {
            Ok(r) if r.is_error == Some(true) => Err(r
                .content
                .iter()
                .find_map(|c| c["text"].as_str())
                .unwrap_or("The device could not do that.")
                .to_owned()),
            Ok(r) => Ok(r.structured_content.unwrap_or_default()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Turns the clipboard follow on or off: `on` or `off`. The sentence to print.
pub fn set_follows(store: &Store, word: &str) -> Result<String, String> {
    let on = match word {
        "on" => true,
        "off" => false,
        _ => return Err("Say `on` or `off`.".into()),
    };
    store
        .kv_set("_core", FOLLOWS, &Value::Bool(on))
        .map_err(|e| e.to_string())?;
    Ok(if on {
        "The clipboard now follows you between your devices.".into()
    } else {
        "The clipboard stays on each device.".into()
    })
}

/// Starts the clipboard follow on the bus and returns the `devices.send_file` builtin.
pub fn wire(
    host: &McpHost,
    store: &Arc<Store>,
    bus: &Bus,
    tracker: &TaskTracker,
    cancel: &CancellationToken,
) -> Arc<dyn Builtin> {
    let calls: Arc<dyn DeviceCalls> = Arc::new(host.clone());
    let s = store.clone();
    let known = move |v: &str| {
        v == HUB
            || s.device(v)
                .ok()
                .flatten()
                .is_some_and(|d| d.revoked_at.is_none())
    };
    Carry::new(calls.clone(), store.clone(), known).start(bus, tracker, cancel);
    Arc::new(SendFile(calls))
}

/// The clipboard follow: remembers which device the owner was last at.
pub struct Carry {
    calls: Arc<dyn DeviceCalls>,
    store: Arc<Store>,
    /// Is this a device (or the hub) rather than a channel like "telegram"?
    known: Box<dyn Fn(&str) -> bool + Send + Sync>,
    at: Mutex<Option<String>>,
}

impl Carry {
    pub fn new(
        calls: Arc<dyn DeviceCalls>,
        store: Arc<Store>,
        known: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> Arc<Carry> {
        Arc::new(Carry {
            calls,
            store,
            known: Box::new(known),
            at: Mutex::new(None),
        })
    }

    /// Follows `Event::Active` until `cancel`.
    pub fn start(self: &Arc<Self>, bus: &Bus, tracker: &TaskTracker, cancel: &CancellationToken) {
        let (me, mut rx, cancel) = (self.clone(), bus.subscribe(), cancel.child_token());
        tracker.spawn(async move {
            loop {
                tokio::select! {
                    () = cancel.cancelled() => return,
                    e = rx.recv() => match e {
                        Ok(e) => {
                            if let Event::Active { via, .. } = &*e {
                                me.on_active(via).await;
                            }
                        }
                        Err(RecvError::Lagged(_)) => {}
                        Err(RecvError::Closed) => return,
                    },
                }
            }
        });
    }

    fn on(&self) -> bool {
        matches!(
            self.store.kv_get("_core", FOLLOWS),
            Ok(Some(Value::Bool(true)))
        )
    }

    /// A sign of the owner on `via`. When it is another device than the last one, carry the
    /// clipboard from that one to this one.
    pub async fn on_active(&self, via: &str) {
        if !(self.known)(via) {
            return;
        }
        let from = {
            let mut at = self.at.lock().unwrap_or_else(|e| e.into_inner());
            if at.as_deref() == Some(via) {
                return;
            }
            at.replace(via.to_owned())
        };
        if let (Some(from), true) = (from, self.on()) {
            self.carry(&from, via).await;
        }
    }

    async fn carry(&self, from: &str, to: &str) {
        let Ok(a) = self.calls.call("clipboard.get", from, Map::new()).await else {
            return;
        };
        let text = match (a.get("text").and_then(Value::as_str), a.get("kind")) {
            (Some(t), Some(Value::String(k))) if k == "text" && !t.is_empty() => t,
            _ => return,
        };
        let at = a.get("at").and_then(Value::as_i64).unwrap_or(0);
        if a.get("sensitive") == Some(&Value::Bool(true)) || now_ms().saturating_sub(at) > FRESH_MS
        {
            return;
        }
        if let Ok(b) = self.calls.call("clipboard.get", to, Map::new()).await {
            if b.get("sensitive") == Some(&Value::Bool(true))
                || b.get("text").and_then(Value::as_str) == Some(text)
            {
                return;
            }
        }
        let mut args = Map::new();
        args.insert("text".into(), json!(text));
        if let Err(e) = self.calls.call("clipboard.set", to, args).await {
            tracing::info!(device = to, "the clipboard was not carried over: {e}");
        }
    }
}

/// The `devices.send_file` tool.
pub struct SendFile(pub Arc<dyn DeviceCalls>);

#[async_trait::async_trait]
impl Builtin for SendFile {
    fn specs(&self) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: SEND_FILE.into(),
            description: "Send a file from one of the owner's devices to another, e.g. \"send the \
                report on my Mac to the PC\". `from` and `to` are device ids, or `hub` for the \
                home PC. `path` is the full path on `from`. It lands in Downloads on `to`, or in \
                `folder` when given, and never overwrites a file. The file is checked when it \
                arrives."
                .into(),
            params: json!({
                "type": "object",
                "properties": {
                    "from": {"type": "string", "description": "The device the file is on."},
                    "path": {"type": "string", "description": "The full path of the file on that device."},
                    "to": {"type": "string", "description": "The device to send it to."},
                    "folder": {"type": "string", "description": "A folder opened on the receiving device. Downloads when left out."}
                },
                "required": ["from", "path", "to"]
            }),
            annotations: Some(ToolAnnotations {
                title: Some("Send a file to another device".into()),
                read_only_hint: Some(false),
                destructive_hint: Some(false),
                idempotent_hint: None,
                open_world_hint: Some(false),
            }),
            reviewed: true,
            plugin: None,
            words: "send a file to another device".into(),
        }]
    }

    async fn call(
        &self,
        name: &str,
        args: &Map<String, Value>,
        ctx: &ToolCtx,
    ) -> Option<ToolOutcome> {
        if name != SEND_FILE {
            return None;
        }
        let (text, ok) = match send(self.0.as_ref(), args, ctx).await {
            Ok(t) => (t, true),
            Err(e) => (e, false),
        };
        Some(ToolOutcome {
            text,
            ok,
            files: vec![],
            final_text: None,
            undo: None,
            card: None,
        })
    }
}

fn text_arg<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    match args.get(key).and_then(Value::as_str) {
        Some(s) if !s.trim().is_empty() => Ok(s),
        _ => Err(format!("Give `{key}`.")),
    }
}

fn one(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

/// `1.5 MiB`, `20 KiB`, `7 bytes`.
fn human(n: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let f = n as f64;
    if n >= CHUNK {
        format!("{:.1} MiB", f / CHUNK as f64)
    } else if n >= 1024 {
        format!("{:.1} KiB", f / 1024.0)
    } else {
        format!("{n} bytes")
    }
}

async fn send(
    calls: &dyn DeviceCalls,
    args: &Map<String, Value>,
    ctx: &ToolCtx,
) -> Result<String, String> {
    let (from, path, to) = (
        text_arg(args, "from")?,
        text_arg(args, "path")?,
        text_arg(args, "to")?,
    );
    let folder = args.get("folder").and_then(Value::as_str);
    if from == to {
        return Err("The file is already on that device.".into());
    }
    let stat = calls
        .call("file.stat", from, one(&[("path", json!(path))]))
        .await?;
    let size = stat.get("size").and_then(Value::as_u64);
    let sha = stat.get("sha256").and_then(Value::as_str);
    let name = stat.get("name").and_then(Value::as_str);
    let (Some(size), Some(sha), Some(name)) = (size, sha, name) else {
        return Err("The device did not say what that file is.".into());
    };
    // One id for every piece of this transfer (the courier hands it out with the first piece).
    let mut transfer: Option<String> = None;
    let mut offset = 0u64;
    loop {
        if ctx.cancel.is_cancelled() {
            return Err("Stopped before the file was sent.".into());
        }
        let want = (size - offset.min(size)).clamp(1, CHUNK);
        let piece = calls
            .call(
                "file.read_chunk",
                from,
                one(&[
                    ("path", json!(path)),
                    ("offset", json!(offset)),
                    ("length", json!(want)),
                ]),
            )
            .await?;
        let data = piece.get("data").and_then(Value::as_str).unwrap_or("");
        let n = base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|_| "The device sent a damaged piece.".to_owned())?
            .len() as u64;
        let eof = piece.get("eof").and_then(Value::as_bool).unwrap_or(false);
        if n == 0 && offset < size && !eof {
            return Err("The file ended before it should have.".into());
        }
        let last = offset + n >= size || eof;
        let mut w = one(&[
            ("name", json!(name)),
            ("offset", json!(offset)),
            ("data", json!(data)),
            ("last", json!(last)),
            ("sha256", json!(sha)),
        ]);
        if let Some(f) = folder {
            w.insert("folder".into(), json!(f));
        }
        if let Some(t) = &transfer {
            w.insert("transfer".into(), json!(t));
        }
        let done = calls.call("file.write_chunk", to, w).await?;
        if transfer.is_none() {
            transfer = done
                .get("transfer")
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
        offset += n;
        if let Some(tx) = &ctx.progress {
            #[allow(clippy::cast_precision_loss)]
            let _ = tx.try_send(ToolProgress {
                progress: offset as f64,
                total: Some(size as f64),
                message: Some(format!(
                    "Sending {name}: {} of {}",
                    human(offset),
                    human(size)
                )),
                ..ToolProgress::default()
            });
        }
        if last {
            let path = done.get("path").and_then(Value::as_str).unwrap_or("");
            return Ok(format!("Sent {name} ({}) to {to}: {path}", human(size)));
        }
    }
}
