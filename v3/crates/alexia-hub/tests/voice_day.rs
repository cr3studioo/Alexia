// SPDX-License-Identifier: AGPL-3.0-only
//! (P6-21) A voice day, simulated: PHASE.md *Done when* 1, one test per bullet. The hub's half of
//! every voice feature, end to end.
//!
//! One process, loopback, throwaway identities, as `phone_day.rs` does it. The hub is not the
//! binary: it is the same wiring `alexia-hub run` does, in this process, over the hub's own
//! modules compiled in (`listen`, `speech`, `call`, `media`): a real `McpHost` running the real
//! `mcp-fixture` (one copy answers `voice.session` with the port of the fake engine this test
//! runs, a second answers `voice.transcribe`), the real `Agent` on a scripted model (a fake
//! OpenAI-compatible server), the real Telegram channel against a fake Bot API that records what
//! it is sent, the real `Gateway`, the real window `Api` (for `/api/captions`), and a real mesh
//! node that accepts voice links. The device is a second ephemeral mesh node that dials the
//! hub's voice link and says `hello`.
//!
//! Differences from the spec's prose, and why:
//! - No hub binary: its mesh identity and window token cannot be had from a test (the CEO's call
//!   for `phone_day`). The captions client takes the token from the in-process `Api`, which is
//!   the token the window file's page would carry.
//! - The device is paired the way `listen.rs`'s own tests pair one: each node's store holds the
//!   other's row and `sync_allowlist` lets them in. Trust is the same; the pairing handshake is
//!   `mesh_day.rs`'s subject.
//! - The included modules bring their own `#[cfg(test)]` unit tests into this binary; they run
//!   here too.
//!
//! Real time everywhere; every wait is generous for a loaded Windows machine.
#![allow(dead_code)]

mod common;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

use alexia_api::{Api, ApiParts};
use alexia_core::agent::{Agent, AgentParts};
use alexia_core::catalog::Catalog;
use alexia_core::chat::Caps;
use alexia_core::checker::Checker;
use alexia_core::free::{Auth, FreeRow};
use alexia_core::local::{LocalJobs, Runtime};
use alexia_core::openai::OpenAiCompat;
use alexia_core::prompt::Skills;
use alexia_core::router::Router;
use alexia_core::tools::McpTooling;
use alexia_core::{Brain, Bus, Event, Limits, Origin, Provider, Urgency};
use alexia_gateway::{chat_channel, owner_session, Asker, ChannelSet, Gateway, GatewayConfig};
use alexia_mcp::{EventSink, HostConfig, McpHost, NoUpcalls, PluginId, Timings};
use alexia_mesh::link::Link;
use alexia_mesh::node::{Node, NodeConfig};
use alexia_mesh::voice::{self, VoiceDown, VoiceUp};
use alexia_mesh::{DeviceId, MeshEvent, Reach, Role, KEYCHAIN_HUB, KEYCHAIN_LIMB};
use alexia_scheduler::quiet::{local_hm, Proactive, Quiet};
use alexia_scheduler::Scheduler;
use alexia_store::{now_ms, DeviceRow, Layout, NewNotice, Store};
use alexia_voice::engine::{encode_line, parse_up, EngineDown, EngineUp, Speaker};
use alexia_voice::pcm;
use alexia_voice::policy::VoiceSettings;
use common::{answer, last_user_text, listen as listen_on, read_req, scratch, OWNER, TOKEN};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc, Notify};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

// The binary's own modules, compiled into this test (a bin crate has no library to import).
#[path = "../src/call.rs"]
mod call;
#[path = "../src/listen.rs"]
mod listen;
#[path = "../src/media.rs"]
mod media;
#[path = "../src/speech.rs"]
mod speech;

/// One scenario, whole.
const LIMIT: Duration = Duration::from_secs(60);
/// One wait inside a scenario: generous, but under `LIMIT` so it names what it waited for.
const WAIT: Duration = Duration::from_secs(45);
/// What the engine session's token is: 32 hex.
const ENGINE_TOKEN: &str = "0123456789abcdef0123456789abcdef";
/// The two fixture plugins' folders.
const ENGINE_PLUGIN: &str = "engine-fixture";
const SCRIBE_PLUGIN: &str = "scribe-fixture";
/// The device: a Mac. Its id is its source's name for the engine (`[a-z0-9:-]`).
const DEV: &str = "macbook";
/// What the hub is called in the device's store.
const HUB: &str = "h";
const FIRST: &str = "It is noon.";
const SECOND: &str = "Anything else?";
const REPLY: &str = "It is noon. Anything else?";

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Polls `f` every 50 ms until it gives something; panics after `WAIT`.
async fn eventually<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + WAIT;
    loop {
        if let Some(t) = f() {
            return t;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

// ---- the fixture plugins ----

/// The `mcp-fixture` binary next to the test binary's `deps` folder; built if it is not there.
fn fixture_exe() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let path = exe
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join(format!("mcp-fixture{}", std::env::consts::EXE_SUFFIX));
    if !path.is_file() {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let ok = std::process::Command::new(cargo)
            .args(["build", "-p", "alexia-mcp", "--bin", "mcp-fixture"])
            .status()
            .unwrap()
            .success();
        assert!(ok && path.is_file(), "could not build mcp-fixture");
    }
    path
}

/// `<plugins>/<id>/plugin.json`: a copy of the fixture that provides `cap` and answers `answer`.
fn fixture_plugin(plugins: &Path, id: &str, cap: &str, answer: &str) {
    let dir = plugins.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let src = fixture_exe();
    let exe = src.file_name().unwrap().to_str().unwrap().to_owned();
    std::fs::copy(&src, dir.join(&exe)).unwrap();
    let manifest = json!({
        "manifest_version": 1, "id": id, "name": format!("Plugin {id}"),
        "summary": "A plugin that exists for tests.", "version": "0.1.0",
        "license": "AGPL-3.0-only",
        "entry": { "run": exe, "args": ["provide", "--cap", cap, "--answer", answer] },
        "alexia_protocol": 2, "mcp_protocol": "2025-11-25",
        "provides": [cap]
    });
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
}

// ---- the fake speech engine (D-P6-3) ----

/// A speech engine on 127.0.0.1: takes the hub's session, records every line the hub sends and
/// sends the lines the test gives it.
struct Engine {
    port: u16,
    /// Every `EngineUp` of every connection, in order; the first is the `hello`.
    ups: Arc<Mutex<Vec<EngineUp>>>,
    /// Connections that said a good `hello`.
    conns: Arc<AtomicUsize>,
    /// The newest connection's writer.
    out: Arc<Mutex<Option<mpsc::UnboundedSender<String>>>>,
}

impl Engine {
    async fn start() -> Engine {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let engine = Engine {
            port,
            ups: Arc::default(),
            conns: Arc::default(),
            out: Arc::default(),
        };
        let (ups, conns, out) = (engine.ups.clone(), engine.conns.clone(), engine.out.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (ups, conns, out) = (ups.clone(), conns.clone(), out.clone());
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut lines = BufReader::new(read).lines();
                    let Ok(Some(first)) = lines.next_line().await else {
                        return;
                    };
                    let hello = parse_up(&first);
                    if !matches!(&hello, Some(EngineUp::Hello { token, .. }) if token == ENGINE_TOKEN)
                    {
                        return;
                    }
                    lock(&ups).extend(hello);
                    let ready = EngineDown::Ready {
                        wake: "alexia".into(),
                        langs: vec!["en".into(), "cs".into()],
                        enrolled: false,
                    };
                    let line = format!("{}\n", encode_line(&ready));
                    if write.write_all(line.as_bytes()).await.is_err() {
                        return;
                    }
                    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
                    *lock(&out) = Some(tx);
                    conns.fetch_add(1, Ordering::SeqCst);
                    tokio::spawn(async move {
                        while let Some(line) = rx.recv().await {
                            if write
                                .write_all(format!("{line}\n").as_bytes())
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                    });
                    while let Ok(Some(line)) = lines.next_line().await {
                        if let Some(up) = parse_up(&line) {
                            lock(&ups).push(up);
                        }
                    }
                });
            }
        });
        engine
    }

    fn ups(&self) -> Vec<EngineUp> {
        lock(&self.ups).clone()
    }

    /// The `say` lines so far: (id, text, lang).
    fn says(&self) -> Vec<(String, String, Option<String>)> {
        self.ups()
            .into_iter()
            .filter_map(|u| match u {
                EngineUp::Say { id, text, lang, .. } => Some((id, text, lang)),
                _ => None,
            })
            .collect()
    }

    /// The id of the first `say` of exactly `text`, once the hub has sent it.
    async fn said(&self, text: &str) -> String {
        eventually(&format!("the engine to be told to say {text:?}"), || {
            self.says().into_iter().find(|s| s.1 == text).map(|s| s.0)
        })
        .await
    }

    /// One line to the hub, once a session is open.
    async fn send(&self, down: EngineDown) {
        let line = encode_line(&down);
        let tx = eventually("an open engine session", || lock(&self.out).clone()).await;
        tx.send(line).expect("the engine's writer runs");
    }
}

// ---- the fake Telegram ----

#[derive(Default)]
struct TgState {
    queue: Vec<(i64, Value)>,
    next_id: i64,
    /// Every call but `getUpdates`: (method, JSON body).
    calls: Vec<(String, Value)>,
}

/// A Bot API on 127.0.0.1 that holds the owner's messages and records what it is sent.
struct Tg {
    base: String,
    st: Mutex<TgState>,
    wake: Notify,
}

impl Tg {
    async fn start() -> Arc<Tg> {
        let (listener, base) = listen_on().await;
        let tg = Arc::new(Tg {
            base,
            st: Mutex::default(),
            wake: Notify::new(),
        });
        let t = tg.clone();
        tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                let _ = sock.set_nodelay(true);
                tokio::spawn(t.clone().conn(sock));
            }
        });
        tg
    }

    fn push(&self, make: impl FnOnce(i64, u64) -> Value) {
        let date = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut st = lock(&self.st);
        st.next_id += 1;
        let id = st.next_id;
        st.queue.push((id, make(id, date)));
        drop(st);
        self.wake.notify_one();
    }

    /// The owner writes.
    fn say(&self, text: &str) {
        self.push(|id, date| {
            json!({"update_id": id, "message": {
                "message_id": id, "date": date,
                "chat": {"id": OWNER, "type": "private"},
                "from": {"id": OWNER, "is_bot": false, "username": "owner"},
                "text": text,
            }})
        });
    }

    /// The owner sends a voice note.
    fn voice_note(&self) {
        self.push(|id, date| {
            json!({"update_id": id, "message": {
                "message_id": id, "date": date,
                "chat": {"id": OWNER, "type": "private"},
                "from": {"id": OWNER, "is_bot": false, "username": "owner"},
                "voice": {"file_id": "note-1", "mime_type": "audio/ogg", "file_size": 4, "duration": 1},
            }})
        });
    }

    /// The text of every message sent, as Telegram got it.
    fn texts(&self) -> Vec<String> {
        lock(&self.st)
            .calls
            .iter()
            .filter(|(m, _)| m == "sendMessage")
            .filter_map(|(_, b)| b["text"].as_str().map(str::to_owned))
            .collect()
    }

    /// How many messages, photos, files and voice notes the hub sent.
    fn sent(&self) -> usize {
        const SENDS: [&str; 4] = ["sendMessage", "sendPhoto", "sendDocument", "sendVoice"];
        lock(&self.st)
            .calls
            .iter()
            .filter(|(m, _)| SENDS.contains(&m.as_str()))
            .count()
    }

    async fn conn(self: Arc<Self>, mut sock: TcpStream) {
        let mut buf = Vec::new();
        while let Some(req) = read_req(&mut sock, &mut buf).await {
            let method = req.path.rsplit('/').next().unwrap_or("").to_owned();
            let ok = match method.as_str() {
                "getUpdates" => self.get_updates(&mut sock, &req.json()).await,
                "getFile" => {
                    let file = json!({"ok": true, "result": {
                        "file_id": "note-1", "file_path": "voice/note-1.ogg", "file_size": 4,
                    }});
                    answer(&mut sock, &file.to_string()).await
                }
                "sendMessage" | "sendPhoto" | "sendDocument" | "sendVoice" => {
                    let id = {
                        let mut st = lock(&self.st);
                        st.calls.push((method.clone(), req.json()));
                        100_000 + st.calls.len() as i64
                    };
                    answer(
                        &mut sock,
                        &json!({"ok": true, "result": {"message_id": id}}).to_string(),
                    )
                    .await
                }
                // The voice note's download (`/file/bot<token>/voice/note-1.ogg`) lands here: any
                // bytes will do, the transcript is the fixture's.
                _ => {
                    lock(&self.st).calls.push((method.clone(), req.json()));
                    answer(&mut sock, r#"{"ok":true,"result":true}"#).await
                }
            };
            if !ok {
                return;
            }
        }
    }

    /// Long poll: answers at once when something is waiting, else when something arrives.
    async fn get_updates(&self, sock: &mut TcpStream, body: &Value) -> bool {
        let offset = body["offset"].as_i64().unwrap_or(0);
        let wait = Duration::from_secs(body["timeout"].as_u64().unwrap_or(0).min(50));
        let until = tokio::time::Instant::now() + wait;
        let updates = loop {
            let ready: Vec<(i64, Value)> = {
                let mut st = lock(&self.st);
                st.queue.retain(|(id, _)| *id >= offset);
                st.queue.clone()
            };
            if !ready.is_empty() {
                break ready;
            }
            if tokio::time::timeout_at(until, self.wake.notified())
                .await
                .is_err()
            {
                break Vec::new();
            }
        };
        let result: Vec<&Value> = updates.iter().map(|(_, u)| u).collect();
        answer(sock, &json!({"ok": true, "result": result}).to_string()).await
    }
}

// ---- the scripted model ----

/// What the model was asked, and when it may finish.
#[derive(Default)]
struct Model {
    /// The last user text of each request that offered tools (the agent's turns).
    told: Mutex<Vec<String>>,
    /// While set, the second delta waits for `release` (at most 45 s).
    hold: AtomicBool,
    release: AtomicBool,
    /// The second delta has been sent.
    second: AtomicBool,
}

impl Model {
    /// How many turns the model was asked to answer whose last user text holds `needle`.
    fn asked(&self, needle: &str) -> usize {
        lock(&self.told)
            .iter()
            .filter(|t| t.contains(needle))
            .count()
    }
}

/// A keyless OpenAI-compatible provider whose one model can use tools; its base URL. A request
/// that offers tools is answered `FIRST SECOND` in two deltas with a gap between them; every
/// other (a helper) by "Noted.".
async fn provider(model: Arc<Model>) -> String {
    let (listener, base) = listen_on().await;
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let _ = sock.set_nodelay(true);
            tokio::spawn(provider_conn(sock, model.clone()));
        }
    });
    format!("{base}/v1")
}

fn frame(delta: Value, finish: Value) -> String {
    let f =
        json!({"model": "fake-tools-70b", "choices": [{"delta": delta, "finish_reason": finish}]});
    format!("data: {f}\n\n")
}

async fn provider_conn(mut sock: TcpStream, model: Arc<Model>) {
    let mut buf = Vec::new();
    while let Some(req) = read_req(&mut sock, &mut buf).await {
        if req.path.ends_with("/models") {
            let list =
                json!({"data": [{"id": "fake-tools-70b", "supported_parameters": ["tools"]}]});
            if !answer(&mut sock, &list.to_string()).await {
                return;
            }
            continue;
        }
        let body = req.json();
        let tools = body["tools"].as_array().is_some_and(|t| !t.is_empty());
        let head =
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
        if !tools {
            let all = format!(
                "{head}{}{}data: [DONE]\n\n",
                frame(json!({"content": "Noted."}), Value::Null),
                frame(json!({}), json!("stop"))
            );
            let _ = sock.write_all(all.as_bytes()).await;
            let _ = sock.flush().await;
            return;
        }
        lock(&model.told).push(last_user_text(&body));
        // The first sentence, complete, on its own: then the gap.
        let first = format!(
            "{head}{}",
            frame(json!({"content": format!("{FIRST} ")}), Value::Null)
        );
        if sock.write_all(first.as_bytes()).await.is_err() || sock.flush().await.is_err() {
            return;
        }
        if model.hold.load(Ordering::SeqCst) {
            let end = Instant::now() + Duration::from_secs(45);
            while !model.release.load(Ordering::SeqCst) && Instant::now() < end {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        } else {
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        model.second.store(true, Ordering::SeqCst);
        let rest = format!(
            "{}{}data: [DONE]\n\n",
            frame(json!({"content": SECOND}), Value::Null),
            frame(json!({}), json!("stop"))
        );
        let _ = sock.write_all(rest.as_bytes()).await;
        let _ = sock.flush().await;
        return;
    }
}

// ---- the device: a second mesh node (as listen.rs's own tests) ----

async fn node(role: Role, keychain: &str, store: Arc<Store>) -> Arc<Node> {
    let cfg = NodeConfig {
        keychain: keychain.to_string(),
        name: format!("test {role:?}"),
        role,
        ephemeral: true,
        extra_addresses: vec![],
    };
    Node::start(cfg, store).await.expect("node starts")
}

fn row(id: &str, endpoint: &str, role: &str, platform: &str, hints: Value) -> DeviceRow {
    DeviceRow {
        id: id.into(),
        name: (if role == "limb" { "Test Mac" } else { id }).into(),
        endpoint: endpoint.into(),
        role: role.into(),
        platform: platform.into(),
        hello: json!({}),
        hints,
        paired_at: now_ms(),
        last_seen: None,
        revoked_at: None,
    }
}

/// Where `node` answers on this machine: its IPv4 sockets' ports on 127.0.0.1.
async fn loopback_hints(node: &Node) -> Value {
    let status = node.status().await.expect("status");
    let addresses: Vec<String> = status["boundAddresses"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a.as_str()?.parse::<SocketAddr>().ok())
        .filter(|a| a.is_ipv4() && a.ip().is_unspecified())
        .map(|a| format!("127.0.0.1:{}", a.port()))
        .collect();
    assert!(!addresses.is_empty(), "an IPv4 socket: {status}");
    json!({ "directAddresses": addresses })
}

async fn wait_online(rx: &mut broadcast::Receiver<MeshEvent>, device: &str) {
    tokio::time::timeout(WAIT, async {
        loop {
            match rx.recv().await {
                Ok(MeshEvent::Online { device: d, reach }) if d.0 == device => {
                    assert_ne!(reach, Reach::Offline);
                    return;
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("events ended: {e}"),
            }
        }
    })
    .await
    .expect("the device comes online in time");
}

// ---- the day ----

static ENV: Once = Once::new();

/// What a scenario needs of the hub.
#[derive(Clone, Copy)]
struct Opts {
    /// The plugin that answers `voice.session` is installed.
    engine: bool,
    /// A second plugin answers `voice.transcribe`.
    scribe: bool,
}

/// The hub, wired as `run` wires it, with the engine running and the device's voice link open.
struct World {
    root: PathBuf,
    store: Arc<Store>,
    bus: Bus,
    host: McpHost,
    listen: Arc<listen::Listen>,
    tg: Arc<Tg>,
    model: Arc<Model>,
    engine: Engine,
    api: Arc<Api>,
    api_port: u16,
    hub: Arc<Node>,
    device: Arc<Node>,
    /// Lines to the hub from the device.
    link: mpsc::Sender<String>,
    /// Every line the hub sent the device, as it came.
    downs: Arc<Mutex<Vec<String>>>,
    tracker: TaskTracker,
    cancel: CancellationToken,
}

impl World {
    async fn start(opts: Opts) -> World {
        // The fake servers are on 127.0.0.1; a system proxy must not get in the way.
        ENV.call_once(|| {
            std::env::set_var("NO_PROXY", "127.0.0.1,localhost");
            std::env::set_var("no_proxy", "127.0.0.1,localhost");
        });
        static N: AtomicUsize = AtomicUsize::new(0);
        let root = scratch(&format!(
            "voiceday-{}-{}",
            now_ms(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let plugins = root.join("plugins");
        std::fs::create_dir_all(&plugins).unwrap();
        let engine = Engine::start().await;
        let mut enabled = Vec::new();
        if opts.engine {
            let session = json!({"port": engine.port, "token": ENGINE_TOKEN}).to_string();
            fixture_plugin(&plugins, ENGINE_PLUGIN, "voice.session", &session);
            enabled.push(PluginId(ENGINE_PLUGIN.into()));
        }
        if opts.scribe {
            fixture_plugin(&plugins, SCRIBE_PLUGIN, "voice.transcribe", "buy milk");
            enabled.push(PluginId(SCRIBE_PLUGIN.into()));
        }

        let store = Arc::new(Store::open_in_memory().unwrap());
        // The owner's choice of permission mode, and Telegram paired: its owner, and its chat.
        store.kv_set("_core", "mode", &json!("full-trust")).unwrap();
        let chat = OWNER.to_string();
        store
            .kv_set("_core", "telegram_owners", &json!([OWNER]))
            .unwrap();
        store.channel_session("telegram", &chat).unwrap();
        store.set_primary_chat("telegram", &chat).unwrap();

        // The model.
        let model = Arc::new(Model::default());
        let row_free = FreeRow {
            id: "fakep".into(),
            base_url: provider(model.clone()).await,
            models_path: Some("/models".into()),
            headers: Vec::new(),
            auth: Auth::None,
            all_free: true,
            rpm: None,
            rpd: None,
            router: false,
        };
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let provider: Arc<dyn Provider> = Arc::new(OpenAiCompat::with_timeouts(
            row_free.clone(),
            None,
            client,
            Duration::from_secs(60),
            Duration::from_secs(60),
        ));
        let catalog = Arc::new(Catalog::new(
            vec![provider.clone()],
            vec![row_free],
            root.join("catalog.json"),
        ));
        catalog.refresh().await;
        assert!(
            !catalog.candidates().is_empty(),
            "the scripted model is not in the catalog"
        );
        let router = Arc::new(Router::new(vec![provider], catalog.clone(), store.clone()));

        // The hub's node and the device's, online to each other.
        let hub = node(Role::Hub, KEYCHAIN_HUB, store.clone()).await;
        let device_store = Arc::new(Store::open_in_memory().expect("store"));
        let device = node(Role::Limb, KEYCHAIN_LIMB, device_store.clone()).await;
        let (device_hints, hub_hints) = (loopback_hints(&device).await, loopback_hints(&hub).await);
        store
            .device_put(&row(
                DEV,
                &device.endpoint().0,
                "limb",
                "macos",
                device_hints,
            ))
            .unwrap();
        device_store
            .device_put(&row(HUB, &hub.endpoint().0, "hub", "test", hub_hints))
            .unwrap();
        hub.sync_allowlist().await.unwrap();
        device.sync_allowlist().await.unwrap();
        let (mut hub_rx, mut device_rx) = (hub.events(), device.events());
        device
            .connect(&DeviceId(HUB.into()))
            .await
            .expect("the device connects");
        wait_online(&mut hub_rx, DEV).await;
        wait_online(&mut device_rx, HUB).await;

        // The host, with the plugins.
        let sink: EventSink = Arc::new(|_| {});
        let host = McpHost::new(
            HostConfig {
                layout: Layout::new(root.join("data")),
                plugin_dirs: vec![plugins],
                node: PathBuf::from("node"),
                timings: Timings {
                    start_ms: 60_000,
                    ..Timings::default()
                },
                dial: None,
            },
            store.clone(),
            Arc::new(NoUpcalls),
            sink,
        );
        host.start(&enabled).await.unwrap();
        let caps: Arc<dyn Caps> = Arc::new(host.clone());
        let bus = Bus::new(1024);
        let (tracker, cancel) = (TaskTracker::new(), CancellationToken::new());

        // The ears, and the speech channel; the hub's node hands voice links to the ears.
        let listen = listen::Listen::new(store.clone(), caps.clone(), "3.0.0-test".into());
        {
            let listen = listen.clone();
            hub.accept_voice(move |d, l| listen.attach(d, l))
                .await
                .expect("the hub serves voice links");
        }
        let channels = ChannelSet::new();
        let tg = Tg::start().await;
        channels.add(chat_channel(
            &tg.base,
            TOKEN,
            store.clone(),
            root.join("cache"),
        ));
        let speech = speech::SpeechChannel::new(listen.clone(), store.clone(), channels.clone());
        channels.add(speech.clone());
        tracker.spawn(speech.clone().run(cancel.child_token()));

        // The agent, the gateway and the window.
        let tooling = Arc::new(McpTooling::new(host.clone(), vec![]));
        let asker = Asker::new(channels.clone(), store.clone(), bus.clone());
        let agent = Agent::new(AgentParts {
            router: router.clone(),
            tools: tooling.clone(),
            store: store.clone(),
            bus: bus.clone(),
            ask: asker.clone(),
            checker: Arc::new(Checker::new(None)),
            caps: caps.clone(),
            layout: Layout::new(root.join("data")),
            limits: Limits::default(),
            host: host.clone(),
        });
        let brain: Arc<dyn Brain> = agent.clone();
        let media = Arc::new(media::McpMedia {
            caps: caps.clone(),
            host: host.clone(),
            cache: root.join("cache"),
        });
        let gateway = Gateway::with_channels(
            GatewayConfig {
                merge_ms: 20,
                ..GatewayConfig::default()
            },
            store.clone(),
            bus.clone(),
            brain.clone(),
            media,
            channels.clone(),
        );
        {
            let cancel = cancel.child_token();
            tracker.spawn(async move {
                let _ = gateway.run(cancel).await;
            });
        }
        let scheduler = Scheduler::new(store.clone(), bus.clone(), brain.clone());
        let (skills, _) = Skills::load(&[]);
        let runtime = Runtime::new(Layout::new(root.join("data")), reqwest::Client::new());
        let jobs = LocalJobs::new(runtime.clone(), store.clone(), router.clone());
        let api = Api::new(ApiParts {
            layout: Layout::new(root.join("data")),
            store: store.clone(),
            bus: bus.clone(),
            host: host.clone(),
            tooling,
            agent,
            brain,
            router,
            catalog,
            scheduler,
            asker,
            channels,
            skills: Arc::new(skills),
            runtime,
            jobs,
            ui_dir: None,
            app_version: "3.0.0".into(),
        })
        .unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let api_port = listener.local_addr().unwrap().port();
        {
            let (api, cancel) = (api.clone(), cancel.child_token());
            tracker.spawn(async move {
                let _ = api.serve(listener, cancel).await;
            });
        }
        // Captions and the call's cable, as `run` starts them after the api.
        tracker.spawn(
            call::Calls::new(
                listen.clone(),
                speech.clone(),
                api.captions(),
                store.clone(),
            )
            .run(cancel.child_token()),
        );

        // Everything that listens to the ears has subscribed; now the session may open.
        tokio::time::sleep(Duration::from_millis(300)).await;
        tracker.spawn(listen.clone().run(cancel.child_token()));

        // The device dials the hub's voice operation and says hello: mic and speaker both.
        let Link {
            mut rx,
            tx,
            closed: _,
        } = tokio::time::timeout(WAIT, device.dial_voice(&DeviceId(HUB.into())))
            .await
            .expect("dial_voice answers in time")
            .expect("dial_voice succeeds");
        let hello = VoiceUp::Hello {
            mic: true,
            speaker: true,
            app_version: "1.2".into(),
        };
        tx.send(voice::encode(&hello)).await.unwrap();
        let downs: Arc<Mutex<Vec<String>>> = Arc::default();
        {
            let downs = downs.clone();
            tokio::spawn(async move {
                while let Some(line) = rx.recv().await {
                    lock(&downs).push(line);
                }
            });
        }

        let world = World {
            root,
            store,
            bus,
            host,
            listen,
            tg,
            model,
            engine,
            api,
            api_port,
            hub,
            device,
            link: tx,
            downs,
            tracker,
            cancel,
        };
        if opts.engine {
            // The session is open, and the engine knows the device as a source.
            let engine = &world.engine;
            eventually("the engine to open the device's source", || {
                engine
                    .ups()
                    .iter()
                    .any(|u| matches!(u, EngineUp::Open { src, .. } if src == DEV))
                    .then_some(())
            })
            .await;
        }
        world
    }

    /// The owner says `text` to the engine's microphone on the device: the wake word, then words.
    async fn hear(&self, text: &str, lang: &str, speaker: Speaker) {
        self.engine.send(EngineDown::Wake { src: DEV.into() }).await;
        self.engine
            .send(EngineDown::Heard {
                src: DEV.into(),
                text: text.into(),
                lang: lang.into(),
                speaker,
            })
            .await;
    }

    /// Rendered sound for sentence `id`, as the engine sends it.
    async fn render(&self, id: &str) {
        self.engine
            .send(EngineDown::Audio {
                id: id.into(),
                pcm: pcm::encode(&[1, 2, 3, 4]),
                rate: 24_000,
            })
            .await;
    }

    /// Every line the device got from the hub, as JSON values (without the id check a real
    /// device does: `plays_strictly` has that).
    fn downs(&self) -> Vec<VoiceDown> {
        lock(&self.downs)
            .iter()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    /// The first `play` with id `id`.
    async fn played(&self, id: &str) -> (f32, u32) {
        eventually(&format!("the device to be told to play {id}"), || {
            self.downs().into_iter().find_map(|d| match d {
                VoiceDown::Play {
                    id: i,
                    volume,
                    rate,
                    ..
                } if i == id => Some((volume, rate)),
                _ => None,
            })
        })
        .await
    }

    /// The owner's one conversation holds `needle`, and no other conversation does.
    fn only_in_the_owners_session(&self, needle: &str) {
        let owner = owner_session(&self.store).unwrap();
        let holds =
            |session| {
                self.store.history(session, None).unwrap().iter().any(|m| {
                    serde_json::to_string(&m.body.content).is_ok_and(|c| c.contains(needle))
                })
            };
        assert!(holds(owner), "{needle:?} is not in the owner's session");
        for s in self.store.sessions().unwrap() {
            assert!(
                s.id == owner || !holds(s.id),
                "{needle:?} is in session {:?} too",
                s.id
            );
        }
    }

    async fn done(self) {
        self.cancel.cancel();
        self.tracker.close();
        let _ = tokio::time::timeout(Duration::from_secs(20), self.tracker.wait()).await;
        self.host.shutdown().await;
        self.device.clone().close().await;
        self.hub.clone().close().await;
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn say_event(text: &str, notice: i64) -> Event {
    Event::Say {
        at: now_ms(),
        text: text.into(),
        urgency: Urgency::Normal,
        job: None,
        notice: Some(notice),
        to: Some(Origin::Channel {
            channel: speech::SPEECH.into(),
            chat: DEV.into(),
        }),
    }
}

fn new_notice(store: &Store, key: &str, text: &str) -> i64 {
    store
        .notice_upsert(
            &NewNotice {
                key,
                source: "watch",
                text,
                why: "a test",
                urgency: "normal",
                due_at: None,
                not_before: None,
            },
            now_ms(),
        )
        .unwrap()
        .0
}

/// Quiet hours now, for the next hour, letting only Urgent through.
fn quiet_now(store: &Store) {
    let (h, m) = local_hm(now_ms(), &chrono::Local);
    Proactive {
        quiet: Quiet {
            from: (h, m),
            to: ((h + 1) % 24, m),
            lets_through: Urgency::Urgent,
        },
        ..Proactive::default()
    }
    .save(store)
    .unwrap();
}

/// No quiet hours set.
fn quiet_off(store: &Store) {
    Proactive::default().save(store).unwrap();
}

const OWNER_ENGINE: Opts = Opts {
    engine: true,
    scribe: false,
};

// ---- VO-01: the engine ----

/// The engine's first line is `hello` with the token it was given; it then gets `open` for the
/// device, in conversation mode.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn engine_opened_with_the_token() {
    let w = World::start(OWNER_ENGINE).await;
    let r = tokio::time::timeout(LIMIT, async {
        let ups = w.engine.ups();
        assert!(
            matches!(ups.first(), Some(EngineUp::Hello { token, .. }) if token == ENGINE_TOKEN),
            "the engine's first line was not the hello: {ups:?}"
        );
        assert!(
            ups.contains(&EngineUp::Open {
                src: DEV.into(),
                mode: alexia_voice::engine::Mode::Converse,
            }),
            "no open for the device: {ups:?}"
        );
        assert_eq!(w.engine.conns.load(Ordering::SeqCst), 1);
    })
    .await;
    w.done().await;
    r.expect("the scenario finished in time");
}

// ---- VO-01, CH-17: voice is a face of the one conversation ----

/// `wake`, then `heard` from the device is one turn in the owner's one conversation, and
/// Telegram hears nothing of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn heard_after_wake_is_a_turn_in_the_one_conversation() {
    let w = World::start(OWNER_ENGINE).await;
    let r = tokio::time::timeout(LIMIT, async {
        w.hear("what time is it", "en", Speaker::Owner).await;
        eventually("the model to be asked", || {
            (w.model.asked("what time is it") > 0).then_some(())
        })
        .await;
        // Her whole answer is on its way to the engine: the turn is over.
        w.engine.said(SECOND).await;
        assert_eq!(
            w.model.asked("what time is it"),
            1,
            "the model was called more than once for one utterance"
        );
        // The turn is in the history of the owner's session, and of no other.
        eventually("the reply to be in the history", || {
            let owner = owner_session(&w.store).ok()?;
            w.store
                .history(owner, None)
                .ok()?
                .iter()
                .any(|m| serde_json::to_string(&m.body.content).is_ok_and(|c| c.contains(SECOND)))
                .then_some(())
        })
        .await;
        w.only_in_the_owners_session("what time is it");
        assert_eq!(
            owner_session(&w.store).unwrap(),
            w.store
                .channel_session("telegram", &OWNER.to_string())
                .unwrap(),
            "the voice turn is not in the conversation Telegram has"
        );
        // Nothing of it went to Telegram.
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(w.tg.sent(), 0, "Telegram got: {:?}", w.tg.texts());
    })
    .await;
    w.done().await;
    r.expect("the scenario finished in time");
}

// ---- VO-06: the first sentence ----

/// The first sentence is said while the model is still writing the second.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn first_sentence_spoken_before_the_reply_ends() {
    let w = World::start(OWNER_ENGINE).await;
    w.model.hold.store(true, Ordering::SeqCst);
    let r = tokio::time::timeout(LIMIT, async {
        w.hear("what time is it", "en", Speaker::Owner).await;
        // The model is held after its first delta: this can only come from the draft.
        w.engine.said(FIRST).await;
        assert!(
            !w.model.second.load(Ordering::SeqCst),
            "the model had already sent its second delta when the first sentence was said"
        );
        assert!(
            !w.engine.says().iter().any(|s| s.1 == SECOND),
            "the second sentence was said before the model wrote it"
        );
        w.model.release.store(true, Ordering::SeqCst);
        w.engine.said(SECOND).await;
    })
    .await;
    w.model.release.store(true, Ordering::SeqCst);
    w.done().await;
    r.expect("the scenario finished in time");
}

// ---- VO-05: speech reaches the device, and she stops when interrupted ----

/// The engine's `audio` for a sentence becomes `play` on the device; a `barge` stops it: `stop`
/// to the device and `hush` to the engine.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn speech_reaches_the_device_and_barge_stops_it() {
    let w = World::start(OWNER_ENGINE).await;
    let r = tokio::time::timeout(LIMIT, async {
        w.hear("what time is it", "en", Speaker::Owner).await;
        let id = w.engine.said(FIRST).await;
        w.render(&id).await;
        let (volume, rate) = w.played(&id).await;
        assert_eq!((volume, rate), (1.0, 24_000));
        // A real device parses the line with the mesh's own parser: it must take this one.
        let raw: Vec<String> = lock(&w.downs).clone();
        let line = raw
            .iter()
            .find(|l| l.contains(&format!("\"{id}\"")))
            .expect("the play line");
        assert!(
            voice::parse_down(line).is_some(),
            "a device's parser refuses the hub's play line (its id is {id:?}): {line}"
        );

        w.engine.send(EngineDown::Barge { src: DEV.into() }).await;
        eventually("the device to be told to stop", || {
            w.downs()
                .contains(&VoiceDown::Stop { id: None })
                .then_some(())
        })
        .await;
        let engine = &w.engine;
        eventually("the engine to be hushed", || {
            engine
                .ups()
                .contains(&EngineUp::Hush {
                    id: Some(id.clone()),
                })
                .then_some(())
        })
        .await;
    })
    .await;
    w.done().await;
    r.expect("the scenario finished in time");
}

// ---- VO-12: quiet hours ----

/// In quiet hours her voice is the quiet volume, there is no chime, and a notice below Urgent is
/// not spoken; the same notice out of quiet hours is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quiet_hours_play_quietly() {
    let w = World::start(OWNER_ENGINE).await;
    let r = tokio::time::timeout(LIMIT, async {
        VoiceSettings {
            speak_notices: true,
            ..VoiceSettings::default()
        }
        .save(&w.store)
        .unwrap();
        quiet_now(&w.store);
        w.hear("what time is it", "en", Speaker::Owner).await;
        let id = w.engine.said(FIRST).await;
        w.engine.said(SECOND).await;
        w.render(&id).await;
        let (volume, _) = w.played(&id).await;
        assert_eq!(volume, VoiceSettings::default().quiet_volume);
        assert!(
            !w.downs()
                .iter()
                .any(|d| matches!(d, VoiceDown::Play { id, .. } if id.starts_with("chime"))),
            "a chime in quiet hours"
        );

        // A notice below Urgent, in quiet hours: nothing is said.
        let quiet_id = new_notice(&w.store, "vd-quiet", "Parcel at the door");
        w.bus.publish(say_event("Parcel at the door", quiet_id));
        // The same kind of notice out of quiet hours: it is. (Said after the first, so the
        // first has had its chance.)
        tokio::time::sleep(Duration::from_secs(2)).await;
        quiet_off(&w.store);
        let loud_id = new_notice(&w.store, "vd-loud", "Mail has come");
        let end = Instant::now() + WAIT;
        while !w
            .engine
            .says()
            .iter()
            .any(|s| s.1.contains("Mail has come"))
        {
            w.bus.publish(say_event("Mail has come", loud_id));
            assert!(
                Instant::now() < end,
                "a notice out of quiet hours was not spoken: {:?}",
                w.engine.says()
            );
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        assert!(
            !w.engine
                .says()
                .iter()
                .any(|s| s.1.contains("Parcel at the door")),
            "a notice below Urgent was spoken in quiet hours: {:?}",
            w.engine.says()
        );
    })
    .await;
    w.done().await;
    r.expect("the scenario finished in time");
}

// ---- VO-08: the enrolled voice ----

/// Once the engine knows the owner's voice, another speaker's words are not a turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stranger_is_not_obeyed_after_enrolment() {
    let w = World::start(OWNER_ENGINE).await;
    let r = tokio::time::timeout(LIMIT, async {
        w.engine
            .send(EngineDown::Ready {
                wake: "alexia".into(),
                langs: vec!["en".into()],
                enrolled: true,
            })
            .await;
        w.hear("order a pizza", "en", Speaker::Other).await;
        // The owner next: proof the stranger's words went through the same door before.
        w.hear("good morning", "en", Speaker::Owner).await;
        eventually("the owner's turn", || {
            (w.model.asked("good morning") > 0).then_some(())
        })
        .await;
        assert_eq!(
            w.model.asked("order a pizza"),
            0,
            "the model was asked to obey a stranger"
        );
    })
    .await;
    w.done().await;
    r.expect("the scenario finished in time");
}

// ---- VO-09: language ----

/// Czech in, Czech out: what she says is marked `cs`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn czech_in_czech_out() {
    let w = World::start(OWNER_ENGINE).await;
    let r = tokio::time::timeout(LIMIT, async {
        w.hear("kolik je hodin", "cs", Speaker::Owner).await;
        w.engine.said(FIRST).await;
        w.engine.said(SECOND).await;
        let says = w.engine.says();
        assert!(says.len() >= 2, "{says:?}");
        for (id, text, lang) in says {
            assert_eq!(lang.as_deref(), Some("cs"), "{id}: {text:?}");
        }
    })
    .await;
    w.done().await;
    r.expect("the scenario finished in time");
}

// ---- VO-13: captions ----

/// A page watching `/api/captions` gets what the owner is saying (the partial) and each sentence
/// she says.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn captions_stream() {
    let w = World::start(OWNER_ENGINE).await;
    let r = tokio::time::timeout(LIMIT, async {
        let mut stream = TcpStream::connect(("127.0.0.1", w.api_port)).await.unwrap();
        let request = format!(
            "GET /api/captions HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nx-alexia-token: {}\r\nConnection: close\r\n\r\n",
            w.api_port,
            w.api.token()
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        // Counted as a watcher: a caption pushed now cannot slip past it.
        let feed = w.api.captions();
        eventually("the stream to be counted", || {
            (feed.watching() > 0).then_some(())
        })
        .await;

        w.engine
            .send(EngineDown::Partial {
                src: DEV.into(),
                text: "what time is".into(),
            })
            .await;
        let mut seen = Vec::new();
        let got = read_until(&mut stream, &mut seen, "what time is").await;
        assert!(got.starts_with("HTTP/1.1 200"), "{got}");
        assert!(got.contains("event: caption"), "{got}");
        assert!(got.contains(r#""done":false"#), "{got}");

        w.hear("what time is it", "en", Speaker::Owner).await;
        let got = read_until(&mut stream, &mut seen, FIRST).await;
        assert!(got.contains(r#""who":"alexia""#), "{got}");
        assert!(got.contains(r#""done":true"#), "{got}");
    })
    .await;
    w.done().await;
    r.expect("the scenario finished in time");
}

/// Reads from the stream until everything read so far holds `needle`; that text.
async fn read_until(s: &mut TcpStream, seen: &mut Vec<u8>, needle: &str) -> String {
    let began = Instant::now();
    loop {
        let text = String::from_utf8_lossy(seen).into_owned();
        if text.contains(needle) {
            return text;
        }
        assert!(began.elapsed() < WAIT, "never saw {needle:?} in {text:?}");
        let mut buf = [0u8; 4096];
        let n = tokio::time::timeout(WAIT, s.read(&mut buf))
            .await
            .expect("the stream stayed quiet")
            .unwrap();
        assert!(n > 0, "the stream closed before {needle:?}: {text:?}");
        seen.extend_from_slice(&buf[..n]);
    }
}

// ---- VO-16: voice notes ----

/// A voice note on Telegram, with something installed that transcribes: the owner is first
/// shown what she heard (a quote that starts with the note emoji), then gets the answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn voice_note_transcript_quoted() {
    let w = World::start(Opts {
        engine: true,
        scribe: true,
    })
    .await;
    let r = tokio::time::timeout(LIMIT, async {
        w.tg.voice_note();
        let tg = w.tg.clone();
        let (quote, answered) = eventually("the quote and the answer on Telegram", || {
            let texts = tg.texts();
            let quote = texts.iter().position(|t| t.starts_with('🗒'))?;
            let answered = texts.iter().position(|t| t.contains(FIRST))?;
            Some((quote, answered))
        })
        .await;
        assert!(
            quote < answered,
            "the answer came before the transcript: {:?}",
            w.tg.texts()
        );
        let quoted = &w.tg.texts()[quote];
        assert!(quoted.contains("buy milk"), "{quoted}");
        assert_eq!(w.model.asked("buy milk"), 1);
    })
    .await;
    w.done().await;
    r.expect("the scenario finished in time");
}

// ---- no engine ----

/// Nothing installed answers `voice.session`: nothing connects, the microphone stays closed, and
/// the hub carries on (Telegram is answered).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_engine_no_microphone() {
    let w = World::start(Opts {
        engine: false,
        scribe: false,
    })
    .await;
    let r = tokio::time::timeout(LIMIT, async {
        // More than two of the ears' 5 s looks.
        tokio::time::sleep(Duration::from_secs(12)).await;
        assert_eq!(
            w.engine.conns.load(Ordering::SeqCst),
            0,
            "something connected to the engine"
        );
        assert!(w.engine.ups().is_empty());
        let status = w.listen.status();
        assert_eq!(status["open"], json!(false), "{status}");
        assert_eq!(status["mic"], json!(false), "{status}");
        // The hub runs: a message on Telegram is answered. With no plugin the agent offers the
        // model no tool, so the scripted model answers it as it answers a helper: "Noted.".
        let before = w.tg.texts().len();
        w.tg.say("are you there");
        let tg = w.tg.clone();
        eventually("an answer on Telegram", || {
            tg.texts()[before..]
                .iter()
                .any(|t| t.contains("Noted."))
                .then_some(())
        })
        .await;
    })
    .await;
    w.done().await;
    r.expect("the scenario finished in time");
}
