// SPDX-License-Identifier: AGPL-3.0-only
//! P5-04: rich Telegram replies against a fake Bot API speaking raw HTTP/1.1.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use alexia_core::OutFile;
use alexia_gateway::channels::telegram::api::Api;
use alexia_gateway::channels::telegram::Telegram;
use alexia_gateway::{Channel, ChatRef, Outbound};
use alexia_store::Store;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// The token, built at runtime so no credential-shaped literal sits in the source.
fn token() -> String {
    format!("{}:{}", "123456", "fake-test-secret-value")
}

#[derive(Clone, Debug)]
struct Seen {
    path: String,
    body: Vec<u8>,
}

impl Seen {
    fn method(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or("")
    }
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

/// A fake Bot API: every send answers success, except that the next `refuse_html` HTML
/// `sendMessage` calls answer 400 "can't parse entities".
#[derive(Clone)]
struct Fake {
    base: String,
    log: Arc<Mutex<Vec<Seen>>>,
    refuse_html: Arc<AtomicUsize>,
}

impl Fake {
    async fn start() -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fake = Fake {
            base: format!("http://{}", listener.local_addr().unwrap()),
            log: Arc::default(),
            refuse_html: Arc::default(),
        };
        let f = fake.clone();
        tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = listener.accept().await else {
                    return;
                };
                tokio::spawn(f.clone().serve(sock));
            }
        });
        fake
    }

    async fn serve(self, mut sock: tokio::net::TcpStream) {
        let mut buf = Vec::new();
        let mut byte = [0u8; 8192];
        let header_end = loop {
            let n = sock.read(&mut byte).await.unwrap_or(0);
            if n == 0 {
                return;
            }
            buf.extend_from_slice(&byte[..n]);
            if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break at + 4;
            }
        };
        let headers = String::from_utf8_lossy(&buf[..header_end]).to_lowercase();
        let length: usize = headers
            .lines()
            .find_map(|l| l.strip_prefix("content-length:"))
            .map_or(0, |v| v.trim().parse().unwrap());
        while buf.len() < header_end + length {
            let n = sock.read(&mut byte).await.unwrap_or(0);
            if n == 0 {
                return;
            }
            buf.extend_from_slice(&byte[..n]);
        }
        let seen = Seen {
            path: headers.split(' ').nth(1).unwrap_or("").to_owned(),
            body: buf[header_end..].to_vec(),
        };
        let html = seen.method() == "sendmessage" && seen.json()["parse_mode"] == "HTML";
        let refused = html
            && self
                .refuse_html
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok();
        let (status, value) = if refused {
            (
                400,
                json!({"ok": false, "error_code": 400,
                    "description": "Bad Request: can't parse entities: Unsupported start tag"}),
            )
        } else {
            let sent = json!({"message_id": 77, "date": 1, "chat": {"id": 5, "type": "private"}});
            (200, json!({"ok": true, "result": sent}))
        };
        self.log.lock().unwrap().push(seen);
        let body = value.to_string();
        let head = format!(
            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        );
        let _ = sock.write_all(head.as_bytes()).await;
        let _ = sock.write_all(body.as_bytes()).await;
        let _ = sock.flush().await;
    }

    fn seen(&self, method: &str) -> Vec<Seen> {
        let log = self.log.lock().unwrap();
        log.iter()
            .filter(|s| s.method() == method.to_lowercase())
            .cloned()
            .collect()
    }

    fn channel(&self, test: &str) -> Telegram {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("alexia-p5-04-{test}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Telegram::new(
            Api::new(&self.base, token()),
            Arc::new(Store::open_in_memory().unwrap()),
            dir,
        )
    }
}

fn chat() -> ChatRef {
    ChatRef { chat: "5".into() }
}

fn text(t: &str) -> Outbound {
    Outbound {
        text: t.into(),
        files: Vec::new(),
        voice: false,
    }
}

/// A file in a folder of its own, so no two tests share one.
fn file(test: &str, name: &str, mime: &str) -> OutFile {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir: PathBuf = std::env::temp_dir().join(format!("alexia-p5-04-{test}-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, b"not really an image").unwrap();
    OutFile {
        name: name.into(),
        mime: mime.into(),
        path,
    }
}

async fn within<T>(f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), f)
        .await
        .expect("timed out")
}

#[tokio::test]
async fn reply_goes_as_html() {
    let fake = Fake::start().await;
    let ch = fake.channel("html");
    within(ch.send(&chat(), &text("**hi**"))).await.unwrap();
    let sent = fake.seen("sendMessage");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].json()["parse_mode"], "HTML");
    assert_eq!(sent[0].json()["text"], "<b>hi</b>");
}

#[tokio::test]
async fn refused_html_is_retried_plain() {
    let fake = Fake::start().await;
    fake.refuse_html.store(1, Ordering::SeqCst);
    let ch = fake.channel("retry");
    within(ch.send(&chat(), &text("**hi**"))).await.unwrap();
    let sent = fake.seen("sendMessage");
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].json()["text"], "**hi**");
    assert!(sent[1].json().get("parse_mode").is_none());
}

#[tokio::test]
async fn image_is_a_photo() {
    let fake = Fake::start().await;
    let ch = fake.channel("photo");
    let out = Outbound {
        text: String::new(),
        files: vec![
            file("photo", "a.png", "image/png"),
            file("photo", "b.pdf", "application/pdf"),
        ],
        voice: false,
    };
    within(ch.send(&chat(), &out)).await.unwrap();
    assert_eq!(fake.seen("sendPhoto").len(), 1);
    assert_eq!(fake.seen("sendDocument").len(), 1);
    assert!(fake.seen("sendMessage").is_empty());
}

#[tokio::test]
async fn drafts_and_notices_stay_plain() {
    let fake = Fake::start().await;
    let ch = fake.channel("plain");
    within(ch.draft(&chat(), Some("**thinking**")))
        .await
        .unwrap();
    within(ch.notify(&chat(), "**due** today", &[]))
        .await
        .unwrap();
    let drafts = fake.seen("sendMessageDraft");
    assert_eq!(drafts.len(), 1);
    assert!(drafts[0].json().get("parse_mode").is_none());
    let notes = fake.seen("sendMessage");
    assert_eq!(notes.len(), 1);
    assert!(notes[0].json().get("parse_mode").is_none());
    assert_eq!(notes[0].json()["text"], "**due** today");
}
