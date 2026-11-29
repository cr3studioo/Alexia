// SPDX-License-Identifier: AGPL-3.0-only
//! (P4-36) The Mac's fallback: the wake-then-fallback policy, and the brain answering on a fake
//! Telegram Bot API with a scripted model.
//!
//! No paused clock: `tokio`'s `test-util` is not enabled for this crate. The policy is a pure
//! function of a clock value, so its exact 30 s / 120 s timings are tested by handing it
//! instants; the watcher loop and the brain run in real time with millisecond timers and
//! generous waits.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alexia_core::free::{Auth, FreeRow};
use alexia_core::{
    Ask, ChatChunk, ChatDone, ChatRequest, ModelInfo, Origin, Provider, ProviderError, Question,
    RunId,
};
use alexia_mcp::{HostConfig, McpHost, NoUpcalls, Timings};
use alexia_store::{Layout, MessageBody, Role, Store};
use serde_json::{json, Map, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

// The binary's modules, compiled into this test (a bin crate has no library to import).
#[path = "../src/fallback.rs"]
mod fallback;
#[path = "../src/watch.rs"]
mod watch;

use fallback::{CtxMsg, Parts, Refuse, Tg, BANNER, LATER, NO_KEYS, NO_TOKEN};
use watch::{Action, Control, Live, Machine, Timers, Wake};

/// Generous: a loaded Windows machine.
const WAIT: Duration = Duration::from_secs(30);
const REPLY: &str = "Hello from the Mac";

/// The token, built at runtime so no credential-shaped literal sits in the source.
fn token() -> String {
    format!("{}:{}", "123456", "fake-test-secret-value")
}

async fn until(what: &str, f: impl Fn() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < WAIT, "timed out waiting for: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn ok(result: Value) -> Value {
    json!({"ok": true, "result": result})
}

// ---- a fake Bot API ----

#[derive(Clone, Debug)]
struct Seen {
    method: String,
    body: Value,
}

#[derive(Clone)]
struct Fake {
    base: String,
    log: Arc<Mutex<Vec<Seen>>>,
    updates: Arc<Mutex<VecDeque<Value>>>,
    /// While set, `getUpdates` answers 409 (the hub polls this bot).
    conflict: Arc<AtomicBool>,
}

impl Fake {
    async fn start() -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fake = Fake {
            base: format!("http://{}", listener.local_addr().unwrap()),
            log: Arc::default(),
            updates: Arc::default(),
            conflict: Arc::default(),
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
        let path = headers.split(' ').nth(1).unwrap_or("").to_owned();
        let seen = Seen {
            method: path.rsplit('/').next().unwrap_or("").to_owned(),
            body: serde_json::from_slice(&buf[header_end..]).unwrap_or(Value::Null),
        };
        let (status, value) = match seen.method.as_str() {
            "getupdates" if self.conflict.load(Ordering::Relaxed) => (
                409,
                json!({"ok": false, "error_code": 409, "description": "Conflict: terminated by other getUpdates request"}),
            ),
            "getupdates" => {
                let next = self.updates.lock().unwrap().pop_front();
                match next {
                    Some(u) => (200, ok(json!([u]))),
                    None => {
                        self.log.lock().unwrap().push(seen);
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        return reply(sock, 200, ok(json!([])).to_string().into_bytes()).await;
                    }
                }
            }
            "sendmessage" => (
                200,
                ok(json!({"message_id": 77, "date": 1, "chat": {"id": 5, "type": "private"}})),
            ),
            _ => (200, ok(json!(true))),
        };
        self.log.lock().unwrap().push(seen);
        reply(sock, status, value.to_string().into_bytes()).await;
    }

    /// A private-chat text message from `chat`, as the next update.
    fn say(&self, update: i64, chat: i64, text: &str) {
        self.updates.lock().unwrap().push_back(json!({
            "update_id": update,
            "message": {
                "message_id": update * 10,
                "date": 1_700_000_000,
                "chat": {"id": chat, "type": "private"},
                "from": {"id": chat, "is_bot": false, "first_name": "U"},
                "text": text,
            }
        }));
    }

    fn calls(&self, method: &str) -> Vec<Value> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.method == method)
            .map(|s| s.body.clone())
            .collect()
    }

    /// The text of every message sent to the owner.
    fn sent(&self) -> Vec<String> {
        self.calls("sendmessage")
            .iter()
            .filter_map(|b| b["text"].as_str().map(str::to_owned))
            .collect()
    }
}

async fn reply(mut sock: tokio::net::TcpStream, status: u16, body: Vec<u8>) {
    let head = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    let _ = sock.write_all(head.as_bytes()).await;
    let _ = sock.write_all(&body).await;
    let _ = sock.flush().await;
}

// ---- a scripted model ----

struct Model {
    asked: Arc<Mutex<Vec<ChatRequest>>>,
}

#[async_trait::async_trait]
impl Provider for Model {
    fn id(&self) -> &str {
        "p"
    }
    async fn models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        Ok(vec![ModelInfo {
            id: "big-70b".into(),
            context: 32_768,
            free: true,
            tools: true,
            vision: false,
        }])
    }
    async fn chat(
        &self,
        req: &ChatRequest,
        model: &str,
        out: mpsc::Sender<ChatChunk>,
        _cancel: CancellationToken,
    ) -> Result<ChatDone, ProviderError> {
        self.asked.lock().unwrap().push(req.clone());
        let _ = out.send(ChatChunk::Text(REPLY.into())).await;
        Ok(ChatDone {
            model: model.into(),
            provider: "p".into(),
            tokens_in: 1,
            tokens_out: 1,
            cost: 0.0,
            first_byte_ms: None,
        })
    }
}

fn row() -> FreeRow {
    FreeRow {
        id: "p".into(),
        base_url: "http://p.invalid/v1".into(),
        models_path: Some("/models".into()),
        headers: Vec::new(),
        auth: Auth::Optional,
        all_free: true,
        rpm: None,
        rpd: None,
        router: false,
    }
}

// ---- the world ----

struct World {
    store: Arc<Store>,
    fake: Fake,
    asked: Arc<Mutex<Vec<ChatRequest>>>,
    root: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn world() -> World {
    static N: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "alexia-p4-36-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("ext")).unwrap();
    std::fs::create_dir_all(root.join("data")).unwrap();
    World {
        store: Arc::new(Store::open_in_memory().unwrap()),
        fake: Fake::start().await,
        asked: Arc::default(),
        root,
    }
}

/// What the fallback is built from here: no plugins, one scripted model, the fake Bot API.
fn build_parts(w: &World, token: Option<String>, with_model: bool) -> Parts {
    parts_in(&w.store, &w.root, &w.fake, &w.asked, token, with_model)
}

fn parts_in(
    store: &Arc<Store>,
    root: &std::path::Path,
    fake: &Fake,
    asked: &Arc<Mutex<Vec<ChatRequest>>>,
    token: Option<String>,
    with_model: bool,
) -> Parts {
    let host = McpHost::new(
        HostConfig {
            layout: Layout::new(root.join("data")),
            plugin_dirs: vec![root.join("ext")],
            node: PathBuf::from("node"),
            timings: Timings::default(),
            dial: None,
        },
        store.clone(),
        Arc::new(NoUpcalls),
        Arc::new(|_| {}),
    );
    let providers: Vec<Arc<dyn Provider>> = if with_model {
        vec![Arc::new(Model {
            asked: asked.clone(),
        })]
    } else {
        Vec::new()
    };
    Parts {
        store: store.clone(),
        layout: Layout::new(root.join("data")),
        host,
        enabled: Vec::new(),
        providers,
        rows: vec![row()],
        token,
        api_base: fake.base.clone(),
        poll_s: 1,
    }
}

impl World {
    fn parts(&self, token: Option<String>, with_model: bool) -> Parts {
        build_parts(self, token, with_model)
    }

    /// A `Live` factory: fresh parts, with a token, each time the fallback starts.
    fn make(&self, token: Option<String>) -> watch::Make {
        let (store, root, fake, asked) = (
            self.store.clone(),
            self.root.clone(),
            self.fake.clone(),
            self.asked.clone(),
        );
        Box::new(move || {
            let parts = parts_in(&store, &root, &fake, &asked, token.clone(), true);
            Box::pin(async move { parts })
        })
    }

    /// The hub's context for `chat`.
    fn context(&self, chat: &str, lines: &[(&str, &str)]) {
        let messages: Vec<CtxMsg> = lines
            .iter()
            .map(|(role, text)| CtxMsg {
                role: (*role).into(),
                text: (*text).into(),
                at: 1,
            })
            .collect();
        fallback::context(&self.store, chat, &messages).unwrap();
    }

    fn texts_asked(&self) -> String {
        self.asked
            .lock()
            .unwrap()
            .iter()
            .flat_map(|r| r.messages.iter().map(|(_, b)| b.content.text()))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn body(text: &str) -> MessageBody {
    serde_json::from_value(json!({ "content": text })).unwrap()
}

// ---- the policy ----

fn sec(s: u64) -> Duration {
    Duration::from_secs(s)
}

#[test]
fn wake_sent_once_after_30s() {
    let t0 = Instant::now();
    let mut m = Machine::new(Timers::default());
    assert!(m.step(t0, false, false).is_empty());
    assert!(m.step(t0 + sec(29), false, false).is_empty());
    assert_eq!(m.step(t0 + sec(30), false, false), [Action::Wake]);
    // Once per outage: not on the next ticks, not for the next minutes.
    assert!(m.step(t0 + sec(35), false, false).is_empty());
    assert!(m.step(t0 + sec(100), false, false).is_empty());
    // Again after 10 minutes.
    let again = m.step(t0 + sec(30 + 600), false, false);
    assert!(again.contains(&Action::Wake), "{again:?}");
    // A new outage starts the count over.
    assert!(m.step(t0 + sec(700), true, false).is_empty());
    assert!(m.step(t0 + sec(710), false, false).is_empty());
    assert_eq!(m.step(t0 + sec(740), false, false), [Action::Wake]);
}

#[tokio::test]
async fn wake_sent_once_after_30s_in_the_loop() {
    struct Idle;
    #[async_trait::async_trait]
    impl Control for Idle {
        async fn start(&self) -> Result<(), String> {
            Err("not in this test".into())
        }
        async fn stop(&self) {}
        fn conflicted(&self) -> bool {
            false
        }
    }
    let woke = Arc::new(AtomicUsize::new(0));
    let wake: Wake = {
        let woke = woke.clone();
        Arc::new(move || {
            let woke = woke.clone();
            Box::pin(async move {
                woke.fetch_add(1, Ordering::SeqCst);
            })
        })
    };
    let cancel = CancellationToken::new();
    let t = Timers {
        wake_after: Duration::from_millis(150),
        rewake_after: sec(3600),
        fallback_after: sec(3600),
        tick: Duration::from_millis(20),
        retry_start: sec(3600),
        after_conflict: sec(3600),
    };
    tokio::spawn(watch::run(
        t,
        Arc::new(|| false),
        wake,
        Arc::new(Idle),
        cancel.clone(),
    ));
    until("the wake packet", || woke.load(Ordering::SeqCst) >= 1).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(woke.load(Ordering::SeqCst), 1, "one packet per outage");
    cancel.cancel();
}

#[test]
fn fallback_starts_after_wake_window() {
    let t0 = Instant::now();
    let mut m = Machine::new(Timers::default());
    assert!(m.step(t0, false, false).is_empty());
    assert_eq!(m.step(t0 + sec(30), false, false), [Action::Wake]);
    // 120 s after the wake, not before.
    assert!(m.step(t0 + sec(30 + 119), false, false).is_empty());
    assert_eq!(m.step(t0 + sec(30 + 120), false, false), [Action::Start]);
    m.started(t0 + sec(150), true);
    assert!(m.running());
    // Running: nothing more while the hub stays gone.
    assert!(m.step(t0 + sec(200), false, false).is_empty());
}

#[test]
fn a_start_that_failed_waits_before_trying_again() {
    let t0 = Instant::now();
    let mut m = Machine::new(Timers::default());
    m.step(t0, false, false);
    m.step(t0 + sec(30), false, false);
    assert_eq!(m.step(t0 + sec(150), false, false), [Action::Start]);
    m.started(t0 + sec(150), false);
    assert!(!m.running());
    assert!(m.step(t0 + sec(200), false, false).is_empty());
    assert_eq!(m.step(t0 + sec(211), false, false), [Action::Start]);
}

/// Counts what the watcher asked of it.
#[derive(Default)]
struct Counting {
    starts: AtomicUsize,
    stops: AtomicUsize,
    conflict: AtomicBool,
}

#[async_trait::async_trait]
impl Control for Counting {
    async fn start(&self) -> Result<(), String> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn stop(&self) {
        self.stops.fetch_add(1, Ordering::SeqCst);
    }
    fn conflicted(&self) -> bool {
        self.conflict.load(Ordering::SeqCst)
    }
}

fn quick() -> Timers {
    Timers {
        wake_after: Duration::from_millis(60),
        rewake_after: sec(3600),
        fallback_after: Duration::from_millis(200),
        tick: Duration::from_millis(20),
        retry_start: sec(3600),
        after_conflict: sec(3600),
    }
}

fn no_wake() -> Wake {
    Arc::new(|| Box::pin(async {}))
}

#[tokio::test]
async fn stops_when_hub_returns() {
    let control = Arc::new(Counting::default());
    let reachable = Arc::new(AtomicBool::new(false));
    let cancel = CancellationToken::new();
    let r = reachable.clone();
    tokio::spawn(watch::run(
        quick(),
        Arc::new(move || r.load(Ordering::SeqCst)),
        no_wake(),
        control.clone(),
        cancel.clone(),
    ));
    until("the fallback to start", || {
        control.starts.load(Ordering::SeqCst) == 1
    })
    .await;
    assert_eq!(control.stops.load(Ordering::SeqCst), 0);
    reachable.store(true, Ordering::SeqCst);
    until("the fallback to stop", || {
        control.stops.load(Ordering::SeqCst) >= 1
    })
    .await;
    assert_eq!(control.starts.load(Ordering::SeqCst), 1);
    cancel.cancel();
}

#[tokio::test]
async fn watcher_stops_the_fallback_on_conflict_and_leaves_it_off() {
    let control = Arc::new(Counting::default());
    let cancel = CancellationToken::new();
    tokio::spawn(watch::run(
        quick(),
        Arc::new(|| false),
        no_wake(),
        control.clone(),
        cancel.clone(),
    ));
    until("the fallback to start", || {
        control.starts.load(Ordering::SeqCst) == 1
    })
    .await;
    control.conflict.store(true, Ordering::SeqCst);
    until("the fallback to stop", || {
        control.stops.load(Ordering::SeqCst) >= 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        control.starts.load(Ordering::SeqCst),
        1,
        "not started again at once"
    );
    cancel.cancel();
}

// ---- the brain ----

#[tokio::test]
async fn answers_on_telegram_with_context() {
    let w = world().await;
    w.context(
        "5",
        &[
            ("user", "My cat is called Miso."),
            ("assistant", "Nice name for a cat."),
        ],
    );
    let running = fallback::start(w.parts(Some(token()), true)).await.unwrap();
    w.fake.say(1, 5, "What is my cat called?");
    until("an answer on Telegram", || {
        w.fake.sent().iter().any(|t| t.contains(REPLY))
    })
    .await;
    // The model saw what the hub pushed down, and the new question.
    let asked = w.texts_asked();
    assert!(asked.contains("My cat is called Miso."), "{asked}");
    assert!(asked.contains("What is my cat called?"), "{asked}");
    // The turn is in the limb's store, after the seeded context, for the hub to collect.
    let turns = fallback::turns(&w.store, 0).unwrap();
    assert!(
        turns
            .iter()
            .any(|t| t.role == "user" && t.text.contains("What is my cat called?")),
        "{turns:?}"
    );
    assert!(
        turns
            .iter()
            .any(|t| t.role == "assistant" && t.text.contains(REPLY)),
        "{turns:?}"
    );
    assert!(
        turns.iter().all(|t| !t.text.contains("Miso")),
        "the seeded context is not a turn: {turns:?}"
    );
    assert!(turns.iter().all(|t| t.chat == "5"));
    running.stop().await;
}

#[tokio::test]
async fn other_chats_get_no_answer() {
    let w = world().await;
    w.context("5", &[("user", "hi")]);
    let running = fallback::start(w.parts(Some(token()), true)).await.unwrap();
    w.fake.say(1, 99, "Who is this?");
    w.fake.say(2, 5, "Hello?");
    until("an answer", || {
        w.fake.sent().iter().any(|t| t.contains(REPLY))
    })
    .await;
    assert!(!w.texts_asked().contains("Who is this?"));
    assert!(fallback::turns(&w.store, 0)
        .unwrap()
        .iter()
        .all(|t| t.chat == "5"));
    running.stop().await;
}

#[tokio::test]
async fn first_reply_says_pc_is_off() {
    let w = world().await;
    w.context("5", &[("user", "hi")]);
    let running = fallback::start(w.parts(Some(token()), true)).await.unwrap();
    w.fake.say(1, 5, "First?");
    until("the first answer", || {
        w.fake.sent().iter().any(|t| t.contains(REPLY))
    })
    .await;
    w.fake.say(2, 5, "Second?");
    until("the second answer", || {
        w.fake.sent().iter().filter(|t| t.contains(REPLY)).count() >= 2
    })
    .await;
    let replies: Vec<String> = w
        .fake
        .sent()
        .into_iter()
        .filter(|t| t.contains(REPLY))
        .collect();
    assert!(replies[0].starts_with(BANNER), "{:?}", replies[0]);
    assert!(!replies[1].contains(BANNER), "{:?}", replies[1]);
    running.stop().await;
}

#[tokio::test]
async fn approval_needed_answers_later_sentence() {
    let w = world().await;
    let tg = Arc::new(Tg::new(
        &w.fake.base,
        &token(),
        w.store.clone(),
        w.root.join("cache"),
        1,
    ));
    let origin = Origin::Channel {
        channel: "telegram".into(),
        chat: "5".into(),
    };
    let question = Question {
        run: RunId("run-1".into()),
        text: "Delete the file?".into(),
        detail: None,
    };
    let yes = Refuse(tg)
        .confirm(&origin, &question, CancellationToken::new())
        .await;
    assert!(!yes, "nothing is approved from the Mac");
    let sent = w.fake.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains(LATER), "{:?}", sent[0]);
    // Nothing else was sent to the owner as if it had run, and no question reached Telegram.
    assert!(w.fake.calls("sendmessage")[0]["reply_markup"].is_null());
}

#[tokio::test]
async fn stops_on_409() {
    let w = world().await;
    w.context("5", &[("user", "hi")]);
    w.fake.conflict.store(true, Ordering::SeqCst);
    // The brain itself notices the 409 and stops polling.
    let running = fallback::start(w.parts(Some(token()), true)).await.unwrap();
    until("Telegram's 409", || running.conflicted()).await;
    let polls = w.fake.calls("getupdates").len();
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(
        w.fake.calls("getupdates").len(),
        polls,
        "no polling after a 409"
    );
    running.stop().await;

    // And the watcher turns it off and leaves it off.
    let live = Arc::new(Live::new(w.make(Some(token())), Some(w.store.clone())));
    let cancel = CancellationToken::new();
    tokio::spawn(watch::run(
        quick(),
        Arc::new(|| false),
        no_wake(),
        live.clone(),
        cancel.clone(),
    ));
    let before = w.fake.calls("getupdates").len();
    until("the second fallback to poll", || {
        w.fake.calls("getupdates").len() > before
    })
    .await;
    // The status is written `running: true` when it starts and `false` when it stops.
    until("the fallback to stop on the 409", || {
        !live.running()
            && w.store
                .kv_get("_limb", "fallback_status")
                .unwrap()
                .is_some_and(|s| s["running"] == json!(false))
    })
    .await;
    cancel.cancel();
}

#[tokio::test]
async fn turns_listed_and_acked() {
    let store = Arc::new(Store::open_in_memory().unwrap());
    fallback::set_tool_store(store.clone());
    let tool = |name: &str, args: Value| -> Value {
        let args: Map<String, Value> = args.as_object().cloned().unwrap();
        fallback::call_tool(name, &args)
            .expect("one of the three tools")
            .expect("the tool answered")
    };
    let pushed = tool(
        "fallback.context",
        json!({"chat": "7", "messages": [
            {"role": "user", "text": "earlier question", "at": 1},
            {"role": "assistant", "text": "earlier answer", "at": 2},
            {"role": "system", "text": "not a chat message", "at": 3},
        ]}),
    );
    assert_eq!(pushed["kept"], json!(2));
    // Context is not a turn.
    assert_eq!(tool("fallback.turns", json!({}))["turns"], json!([]));

    // The brain's turns land in the chat's session, as the gateway writes them.
    let session = store.channel_session("telegram", "7").unwrap();
    let first = store
        .append(session, Role::User, None, &body("hello?"))
        .unwrap();
    let second = store
        .append(session, Role::Assistant, None, &body("hello from the Mac"))
        .unwrap();
    let listed = tool("fallback.turns", json!({}));
    let ids: Vec<i64> = listed["turns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, [first.0, second.0]);
    assert_eq!(listed["turns"][0]["chat"], json!("7"));
    assert_eq!(listed["turns"][0]["role"], json!("user"));
    assert_eq!(listed["turns"][1]["text"], json!("hello from the Mac"));

    // `after_id` skips what the hub already has; `ack` makes that stick.
    let after = tool("fallback.turns", json!({"after_id": first.0}));
    assert_eq!(after["turns"].as_array().unwrap().len(), 1);
    tool("fallback.ack", json!({"up_to_id": first.0}));
    assert_eq!(
        tool("fallback.turns", json!({}))["turns"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // A push while a turn is still uncollected keeps it.
    let kept = tool(
        "fallback.context",
        json!({"chat": "7", "messages": [{"role": "user", "text": "x", "at": 1}]}),
    );
    assert_eq!(kept["kept"], json!(0));
    assert_eq!(
        tool("fallback.turns", json!({}))["turns"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    tool("fallback.ack", json!({"up_to_id": second.0}));
    assert_eq!(tool("fallback.turns", json!({}))["turns"], json!([]));
    // A lower ack never takes an ack back.
    tool("fallback.ack", json!({"up_to_id": 0}));
    assert_eq!(tool("fallback.turns", json!({}))["turns"], json!([]));
    // A push once everything was collected seeds a fresh session.
    let fresh = tool(
        "fallback.context",
        json!({"chat": "7", "messages": [{"role": "user", "text": "new topic", "at": 9}]}),
    );
    assert_eq!(fresh["kept"], json!(1));
    assert_eq!(tool("fallback.turns", json!({}))["turns"], json!([]));
    assert!(fallback::call_tool("device.presence", &Map::new()).is_none());
}

#[tokio::test]
async fn no_token_does_not_start() {
    let w = world().await;
    let started = fallback::start(w.parts(None, true)).await;
    assert_eq!(started.err().as_deref(), Some(NO_TOKEN));
    let started = fallback::start(w.parts(Some("  ".into()), true)).await;
    assert_eq!(started.err().as_deref(), Some(NO_TOKEN));
    let started = fallback::start(w.parts(Some(token()), false)).await;
    assert_eq!(started.err().as_deref(), Some(NO_KEYS));

    // The watcher's `status` says why.
    let live = Live::new(w.make(None), Some(w.store.clone()));
    assert_eq!(live.start().await, Err(NO_TOKEN.to_string()));
    assert!(!live.running());
    let status = w.store.kv_get("_limb", "fallback_status").unwrap().unwrap();
    assert_eq!(status["running"], json!(false));
    assert_eq!(status["why"], json!(NO_TOKEN));
    // It never reached Telegram.
    assert!(w.fake.calls("getupdates").is_empty());
    assert!(w.fake.calls("sendmessage").is_empty());
}

// ---- G-01: kill and local-only keep the fallback off; hub up = it answers ----

/// The hub's switch as a `fallback.context` push carries it.
fn switch(store: &Store, killed: bool, local_only: bool) {
    let args = json!({ "killed": killed, "local_only": local_only });
    fallback::set_switch(store, args.as_object().unwrap()).unwrap();
}

#[test]
fn barred_machine_never_starts_and_stops_a_running_one() {
    let t0 = Instant::now();
    let mut m = Machine::new(Timers::default());
    m.bar(true);
    m.step(t0, false, false);
    assert_eq!(m.step(t0 + sec(30), false, false), [Action::Wake]);
    assert!(m.step(t0 + sec(30 + 120), false, false).is_empty());
    assert!(m.step(t0 + sec(1000), false, false).is_empty());
    // Cleared: the outage's wait is already over, so it starts.
    m.bar(false);
    assert_eq!(m.step(t0 + sec(1005), false, false), [Action::Start]);
    m.started(t0 + sec(1005), true);
    // Set again while running: stopped, and not started again.
    m.bar(true);
    assert_eq!(m.step(t0 + sec(1010), false, false), [Action::Stop]);
    m.stopped();
    assert!(m.step(t0 + sec(1015), false, false).is_empty());
}

#[test]
fn the_switch_is_kept_from_a_push() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(fallback::barred(&store), None);
    switch(&store, true, false);
    assert_eq!(fallback::barred(&store), Some(fallback::KILLED));
    switch(&store, false, true);
    assert_eq!(fallback::barred(&store), Some(fallback::LOCAL_ONLY));
    // A push that leaves one out keeps it as it was.
    let only = json!({ "killed": false });
    fallback::set_switch(&store, only.as_object().unwrap()).unwrap();
    assert_eq!(fallback::barred(&store), Some(fallback::LOCAL_ONLY));
    switch(&store, false, false);
    assert_eq!(fallback::barred(&store), None);
}

/// The real watcher with the real `Live`, the hub gone, under `killed` / `local_only`.
async fn barred_world(killed: bool, local_only: bool) {
    let w = world().await;
    w.context("5", &[("user", "hi")]);
    switch(&w.store, killed, local_only);
    let live = Arc::new(Live::new(w.make(Some(token())), Some(w.store.clone())));
    let cancel = CancellationToken::new();
    tokio::spawn(watch::run(
        quick(),
        Arc::new(|| false),
        no_wake(),
        live.clone(),
        cancel.clone(),
    ));
    // Well past the 60 ms + 200 ms the hub-gone wait takes.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(!live.running(), "the fallback started while barred");
    assert!(w.fake.calls("getupdates").is_empty());
    let status = w.store.kv_get("_limb", "fallback_status").unwrap();
    assert!(status.is_none_or(|s| s["running"] == json!(false)));

    // Both cleared: the fallback starts as before.
    switch(&w.store, false, false);
    until("the fallback to start", || live.running()).await;
    until("a Telegram poll", || !w.fake.calls("getupdates").is_empty()).await;

    // Set again while it runs: the watcher stops it.
    switch(&w.store, killed, local_only);
    until("the fallback to stop", || !live.running()).await;
    let status = w.store.kv_get("_limb", "fallback_status").unwrap().unwrap();
    assert_eq!(status["running"], json!(false));
    let why = if killed {
        fallback::KILLED
    } else {
        fallback::LOCAL_ONLY
    };
    assert_eq!(status["why"], json!(why));
    cancel.cancel();
}

#[tokio::test]
async fn killed_hub_fallback_never_starts() {
    barred_world(true, false).await;
}

#[tokio::test]
async fn local_only_fallback_never_starts() {
    barred_world(false, true).await;
}

#[tokio::test]
async fn context_push_carries_the_switch() {
    let store = Arc::new(Store::open_in_memory().unwrap());
    let args = json!({ "killed": true, "local_only": false });
    // No chat yet on the hub: only the switch comes.
    let answered =
        fallback::run_tool(&store, "fallback.context", args.as_object().unwrap()).unwrap();
    assert_eq!(answered["kept"], json!(0));
    assert_eq!(fallback::barred(&store), Some(fallback::KILLED));
}

#[tokio::test]
async fn open_link_with_no_answers_counts_as_down() {
    let control = Arc::new(Counting::default());
    let cancel = CancellationToken::new();
    // A link is open, but the hub never answers an operation.
    let _link = watch::link();
    assert!(watch::link_open());
    assert!(!watch::hub_up());
    tokio::spawn(watch::run(
        quick(),
        Arc::new(watch::hub_up),
        no_wake(),
        control.clone(),
        cancel.clone(),
    ));
    until("the fallback to start", || {
        control.starts.load(Ordering::SeqCst) == 1
    })
    .await;
    // The hub answers (killed or not, it does): up, so the fallback stops.
    let answering = {
        let cancel = cancel.clone();
        tokio::spawn(async move {
            while !cancel.is_cancelled() {
                watch::heard();
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
    };
    until("the fallback to stop", || {
        control.stops.load(Ordering::SeqCst) >= 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        control.starts.load(Ordering::SeqCst),
        1,
        "not again while up"
    );
    cancel.cancel();
    let _ = answering.await;
}
