// SPDX-License-Identifier: AGPL-3.0-only
//! (P4-38) The clipboard follows the owner and files move between devices, against two fake
//! devices that answer the capabilities (`clipboard.*`, `file.*`) the way P4-16 and P4-17 do.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alexia_core::{Builtin, Bus, Event, Origin, RunId, ToolCtx, ToolOutcome, ToolProgress};
use alexia_store::{now_ms, Store};
use base64::Engine;
use serde_json::{json, Map, Value};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

// The binary's own module, compiled into this test (a bin crate has no library to import).
#[allow(dead_code)]
#[path = "../src/carry.rs"]
mod carry;

use carry::{Carry, DeviceCalls, SendFile, SEND_FILE};

/// Generous: a loaded Windows machine.
const WAIT: Duration = Duration::from_secs(30);
const MIB: usize = 1024 * 1024;
const PATH: &str = "D:/Downloads/report.pdf";

type Obj = Map<String, Value>;

/// Two devices, "mac" and "pc", in one object.
struct Fake {
    /// device → what `clipboard.get` answers.
    clip: Mutex<HashMap<String, Obj>>,
    /// (device, text) of every `clipboard.set`.
    sets: Mutex<Vec<(String, String)>>,
    file: Vec<u8>,
    /// What the source's `file.stat` says the hash is, and what the receiver accepts.
    stat_sha: String,
    accept_sha: String,
    /// The arguments of every `file.write_chunk`, and what it assembled.
    writes: Mutex<Vec<Obj>>,
    got: Mutex<Vec<u8>>,
}

impl Fake {
    fn new(file: Vec<u8>, stat_sha: &str, accept_sha: &str) -> Arc<Fake> {
        Arc::new(Fake {
            clip: Mutex::default(),
            sets: Mutex::default(),
            file,
            stat_sha: stat_sha.into(),
            accept_sha: accept_sha.into(),
            writes: Mutex::default(),
            got: Mutex::default(),
        })
    }

    fn clipboards() -> Arc<Fake> {
        Fake::new(vec![], "x", "x")
    }

    fn copy(&self, device: &str, text: &str, kind: &str, at: i64, sensitive: bool) {
        let mut a = Obj::new();
        if !sensitive && kind == "text" {
            a.insert("text".into(), json!(text));
        }
        a.insert("kind".into(), json!(kind));
        a.insert("at".into(), json!(at));
        a.insert("sensitive".into(), json!(sensitive));
        self.clip.lock().unwrap().insert(device.into(), a);
    }

    fn sets(&self) -> Vec<(String, String)> {
        self.sets.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl DeviceCalls for Fake {
    async fn call(&self, cap: &str, device: &str, args: Obj) -> Result<Obj, String> {
        if device != "mac" && device != "pc" {
            return Err("nothing on that device".into());
        }
        let obj = |v: Value| v.as_object().cloned().unwrap();
        match cap {
            "clipboard.get" => self
                .clip
                .lock()
                .unwrap()
                .get(device)
                .cloned()
                .ok_or_else(|| "no clipboard".to_owned()),
            "clipboard.set" => {
                let text = args["text"].as_str().unwrap().to_owned();
                self.sets.lock().unwrap().push((device.into(), text));
                Ok(Obj::new())
            }
            "file.stat" => Ok(obj(json!({
                "size": self.file.len(), "sha256": self.stat_sha, "name": "report.pdf"
            }))),
            "file.read_chunk" => {
                let offset = args["offset"].as_u64().unwrap() as usize;
                let length = args["length"].as_u64().unwrap() as usize;
                assert!(length <= MIB, "a piece over 1 MiB was asked for");
                let end = (offset + length).min(self.file.len());
                let data =
                    base64::engine::general_purpose::STANDARD.encode(&self.file[offset..end]);
                Ok(obj(json!({ "data": data, "eof": end >= self.file.len() })))
            }
            "file.write_chunk" => {
                self.writes.lock().unwrap().push(args.clone());
                let offset = args["offset"].as_u64().unwrap() as usize;
                if offset == 0 {
                    assert!(
                        args.get("transfer").is_none(),
                        "the first piece named a transfer"
                    );
                } else if args.get("transfer").and_then(Value::as_str) != Some("t1") {
                    return Err("Send the transfer id that came back with the first piece.".into());
                }
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(args["data"].as_str().unwrap())
                    .unwrap();
                let mut got = self.got.lock().unwrap();
                assert_eq!(got.len(), offset, "a piece out of order");
                got.extend_from_slice(&bytes);
                if args["last"].as_bool().unwrap() {
                    if args["sha256"].as_str() != Some(self.accept_sha.as_str()) {
                        return Err("The file arrived damaged; nothing was kept.".into());
                    }
                    Ok(obj(json!({ "path": PATH })))
                } else {
                    Ok(obj(json!({ "path": "part", "transfer": "t1" })))
                }
            }
            other => Err(format!("unknown capability {other}")),
        }
    }
}

fn store(follows: Option<bool>) -> Arc<Store> {
    let s = Arc::new(Store::open_in_memory().unwrap());
    if let Some(on) = follows {
        s.kv_set("_core", "clipboard_follows", &json!(on)).unwrap();
    }
    s
}

fn carry(fake: &Arc<Fake>, follows: Option<bool>) -> Arc<Carry> {
    Carry::new(fake.clone(), store(follows), |v| v == "mac" || v == "pc")
}

/// The owner is at the Mac, then at the PC.
async fn mac_then_pc(c: &Carry) {
    c.on_active("mac").await;
    c.on_active("pc").await;
}

#[tokio::test]
async fn clipboard_moves_on_switch() {
    let fake = Fake::clipboards();
    fake.copy("mac", "buy milk", "text", now_ms(), false);
    fake.copy("pc", "something older", "text", now_ms(), false);
    let bus = Bus::new(64);
    let (tracker, cancel) = (TaskTracker::new(), CancellationToken::new());
    carry(&fake, Some(true)).start(&bus, &tracker, &cancel);
    bus.publish(Event::Active {
        at: now_ms(),
        via: "mac".into(),
    });
    bus.publish(Event::Active {
        at: now_ms(),
        via: "pc".into(),
    });
    let start = std::time::Instant::now();
    while fake.sets().is_empty() {
        assert!(
            start.elapsed() < WAIT,
            "the clipboard was never carried over"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(fake.sets(), vec![("pc".to_owned(), "buy milk".to_owned())]);
    // The same device again, and the same text already there: nothing more.
    bus.publish(Event::Active {
        at: now_ms(),
        via: "pc".into(),
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(fake.sets().len(), 1);
    cancel.cancel();
    tracker.close();
    tracker.wait().await;
}

#[tokio::test]
async fn same_text_on_both_is_left_alone() {
    let fake = Fake::clipboards();
    fake.copy("mac", "same", "text", now_ms(), false);
    fake.copy("pc", "same", "text", now_ms(), false);
    mac_then_pc(&carry(&fake, Some(true))).await;
    assert!(fake.sets().is_empty());
}

#[tokio::test]
async fn off_by_default() {
    let fake = Fake::clipboards();
    fake.copy("mac", "buy milk", "text", now_ms(), false);
    fake.copy("pc", "other", "text", now_ms(), false);
    mac_then_pc(&carry(&fake, None)).await;
    assert!(fake.sets().is_empty(), "carried with the setting never set");
    mac_then_pc(&carry(&fake, Some(false))).await;
    assert!(fake.sets().is_empty(), "carried with the setting off");
}

#[tokio::test]
async fn sensitive_not_moved() {
    let fake = Fake::clipboards();
    fake.copy("mac", "hunter2", "text", now_ms(), true);
    fake.copy("pc", "other", "text", now_ms(), false);
    mac_then_pc(&carry(&fake, Some(true))).await;
    assert!(fake.sets().is_empty());
}

#[tokio::test]
async fn old_copy_not_moved() {
    let fake = Fake::clipboards();
    fake.copy("mac", "buy milk", "text", now_ms() - 300_000, false);
    fake.copy("pc", "other", "text", now_ms(), false);
    mac_then_pc(&carry(&fake, Some(true))).await;
    assert!(fake.sets().is_empty());
    // An image is not text either.
    fake.copy("mac", "", "image", now_ms(), false);
    let c = carry(&fake, Some(true));
    mac_then_pc(&c).await;
    assert!(fake.sets().is_empty());
}

#[tokio::test]
async fn a_channel_is_not_a_device() {
    let fake = Fake::clipboards();
    fake.copy("mac", "buy milk", "text", now_ms(), false);
    fake.copy("pc", "other", "text", now_ms(), false);
    let c = carry(&fake, Some(true));
    c.on_active("mac").await;
    c.on_active("telegram").await;
    assert!(fake.sets().is_empty());
}

fn ctx(progress: Option<tokio::sync::mpsc::Sender<ToolProgress>>) -> ToolCtx {
    ToolCtx {
        session: alexia_store::SessionId(1),
        run: RunId("r1".into()),
        origin: Origin::Desktop,
        background: false,
        cancel: CancellationToken::new(),
        progress,
    }
}

fn args() -> Obj {
    json!({ "from": "mac", "path": "/Users/o/report.pdf", "to": "pc" })
        .as_object()
        .cloned()
        .unwrap()
}

fn bytes() -> Vec<u8> {
    (0..2 * MIB + 100).map(|i| (i % 251) as u8).collect()
}

async fn run(fake: &Arc<Fake>, ctx: &ToolCtx) -> ToolOutcome {
    SendFile(fake.clone())
        .call(SEND_FILE, &args(), ctx)
        .await
        .expect("devices.send_file is the builtin's own")
}

#[tokio::test]
async fn file_round_trip_3_chunks() {
    let file = bytes();
    let fake = Fake::new(file.clone(), "abc", "abc");
    let out = run(&fake, &ctx(None)).await;
    assert!(out.ok, "{}", out.text);
    assert_eq!(out.text, format!("Sent report.pdf (2.0 MiB) to pc: {PATH}"));
    assert_eq!(*fake.got.lock().unwrap(), file);
    let writes = fake.writes.lock().unwrap();
    let last: Vec<bool> = writes
        .iter()
        .map(|w| w["last"].as_bool().unwrap())
        .collect();
    assert_eq!(last, [false, false, true]);
    assert!(writes.iter().all(|w| w["sha256"] == "abc"));
    assert!(writes[1..].iter().all(|w| w["transfer"] == "t1"));
    assert!(writes.iter().all(|w| w["name"] == "report.pdf"));
}

#[tokio::test]
async fn folder_goes_to_the_receiver() {
    let fake = Fake::new(vec![1, 2, 3], "abc", "abc");
    let mut a = args();
    a.insert("folder".into(), json!("D:/Work"));
    let out = SendFile(fake.clone())
        .call(SEND_FILE, &a, &ctx(None))
        .await
        .unwrap();
    assert!(out.ok, "{}", out.text);
    assert_eq!(fake.writes.lock().unwrap()[0]["folder"], "D:/Work");
    assert!(out.text.starts_with("Sent report.pdf (3 bytes) to pc"));
}

#[tokio::test]
async fn bad_hash_reports_error() {
    let fake = Fake::new(bytes(), "abc", "something else");
    let out = run(&fake, &ctx(None)).await;
    assert!(!out.ok);
    assert!(out.text.contains("arrived damaged"), "{}", out.text);
    assert!(!out.text.starts_with("Sent"));
}

#[tokio::test]
async fn progress_reported() {
    let fake = Fake::new(bytes(), "abc", "abc");
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    let out = run(&fake, &ctx(Some(tx))).await;
    assert!(out.ok, "{}", out.text);
    let mut seen = vec![];
    while let Ok(p) = rx.try_recv() {
        seen.push(p);
    }
    assert_eq!(seen.len(), 3, "one report per piece");
    assert!(seen.windows(2).all(|w| w[0].progress < w[1].progress));
    let size = (2 * MIB + 100) as f64;
    assert_eq!(seen[2].progress, size);
    assert!(seen.iter().all(|p| p.total == Some(size)));
}

#[tokio::test]
async fn spec_is_a_plain_non_destructive_tool() {
    let specs = SendFile(Fake::clipboards()).specs();
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].name, "devices.send_file");
    let a = specs[0].annotations.clone().unwrap();
    assert_eq!(a.read_only_hint, Some(false));
    assert_eq!(a.destructive_hint, Some(false));
    assert_eq!(a.open_world_hint, Some(false));
    let other = SendFile(Fake::clipboards())
        .call("schedule.add", &Obj::new(), &ctx(None))
        .await;
    assert!(other.is_none());
}
