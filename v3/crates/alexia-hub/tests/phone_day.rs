// SPDX-License-Identifier: AGPL-3.0-only
//! (P5-21) A phone day, simulated: PHASE.md *Done when* 1, one test per bullet. The hub's half of
//! every phone feature, end to end.
//!
//! One process, loopback, throwaway identities, as `mesh_day.rs` does it. The hub is not the
//! binary: it is the same wiring `alexia-hub run` does, in this process, over the hub's own
//! modules compiled in (`devices`, `face`, `phone`, `phone_feed`): a real `McpHost` running the
//! real `mcp-fixture`, the real `Agent` on a scripted model (a fake OpenAI-compatible server),
//! the real Telegram channel against a fake Bot API that records what it is sent, the real
//! `Gateway`, and a real mesh node that accepts phones. The phone is the real
//! `alexia_phone::Phone` (ephemeral), paired from the text of the hub's pairing URI.
//!
//! Differences from the spec's prose, and why:
//! - No hub binary (the CEO's call: its pairing URI cannot be had from a test).
//! - The notices (bullets 5 and 6) are rows the test writes to the store and `Say` events it puts
//!   on the bus, not a scheduled job's: the gateway delivers both the same way, and the
//!   scheduler's own notice path is `week.rs`'s subject.
//! - `place-log` is the fixture plugin providing `location.record` (the workspace job has no
//!   Node plugins).
//!
//! Real time everywhere; every wait is generous for a loaded Windows machine.
#![allow(dead_code)]

mod common;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

use alexia_core::agent::{Agent, AgentParts};
use alexia_core::catalog::Catalog;
use alexia_core::checker::Checker;
use alexia_core::free::{Auth, FreeRow};
use alexia_core::openai::OpenAiCompat;
use alexia_core::router::Router;
use alexia_core::tools::McpTooling;
use alexia_core::{
    Builtin, Bus, Event, Limits, Produced, Provider, ToolCtx, ToolOutcome, ToolSpec, Urgency,
};
use alexia_gateway::channels::telegram::api::Api;
use alexia_gateway::channels::telegram::Telegram;
use alexia_gateway::{owner_session, Asker, ChannelSet, Gateway, GatewayConfig, Media};
use alexia_mcp::{EventSink, HostConfig, McpHost, NoUpcalls, PluginId, Timings};
use alexia_mesh::node::{Node, NodeConfig};
use alexia_mesh::pair::{pair_uri, parse_pair_uri};
use alexia_mesh::phone::{PhoneDown, PhoneUp, RunState};
use alexia_mesh::presence::Here;
use alexia_mesh::{DeviceId, Hello, Role, KEYCHAIN_HUB};
use alexia_phone::{Phone, PhoneConfig, PhoneEvent};
use alexia_store::{now_ms, DeviceRow, Layout, NewNotice, Store};
use common::{answer, last_user_text, listen, read_req, scratch, until, OWNER, TOKEN};
use serde_json::{json, Map, Value};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

// The binary's own modules, compiled into this test (a bin crate has no library to import).
#[path = "../src/devices.rs"]
mod devices;
#[path = "../src/face.rs"]
mod face;
#[path = "../src/phone.rs"]
mod phone;
#[path = "../src/phone_feed.rs"]
mod phone_feed;

/// Generous: plugin processes and QUIC on a loaded Windows machine.
const WAIT: Duration = Duration::from_secs(90);
const PLACE_LOG: &str = "place-log";
const LOCATION: &str = "location.record";

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Polls `check` every 200 ms until it is true; panics after `WAIT`.
async fn eventually<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let end = Instant::now() + WAIT;
    while !check().await {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

// ---- the fixture plugin ----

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

// ---- the fake Telegram ----

#[derive(Default)]
struct TgState {
    /// Updates not yet acknowledged by an offset: (update id, update).
    queue: Vec<(i64, Value)>,
    next_id: i64,
    /// Every call but `getUpdates` and the quiet ones: (method, JSON body or Null).
    calls: Vec<(String, Value)>,
}

/// A Bot API on 127.0.0.1 that holds the owner's messages and records what it is sent, with
/// the `parse_mode` of each message and each photo (which `common::Bot` does not keep).
struct Tg {
    base: String,
    st: Mutex<TgState>,
    wake: Notify,
}

impl Tg {
    async fn start() -> Arc<Tg> {
        let (listener, base) = listen().await;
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

    /// The owner writes.
    fn say(&self, text: &str) {
        let date = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut st = lock(&self.st);
        st.next_id += 1;
        let id = st.next_id;
        st.queue.push((
            id,
            json!({"update_id": id, "message": {
                "message_id": id, "date": date,
                "chat": {"id": OWNER, "type": "private"},
                "from": {"id": OWNER, "is_bot": false, "username": "owner"},
                "text": text,
            }}),
        ));
        drop(st);
        self.wake.notify_one();
    }

    /// The JSON bodies of every `method` call so far.
    fn bodies(&self, method: &str) -> Vec<Value> {
        lock(&self.st)
            .calls
            .iter()
            .filter(|(m, _)| m == method)
            .map(|(_, b)| b.clone())
            .collect()
    }

    /// The text of every message sent, as Telegram got it.
    fn texts(&self) -> Vec<String> {
        self.bodies("sendMessage")
            .iter()
            .filter_map(|b| b["text"].as_str().map(str::to_owned))
            .collect()
    }

    fn heard(&self, needle: &str) -> bool {
        self.texts().iter().any(|t| t.contains(needle))
    }

    async fn conn(self: Arc<Self>, mut sock: TcpStream) {
        let mut buf = Vec::new();
        while let Some(req) = read_req(&mut sock, &mut buf).await {
            let method = req.path.rsplit('/').next().unwrap_or("").to_owned();
            let ok = match method.as_str() {
                "getUpdates" => self.get_updates(&mut sock, &req.json()).await,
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
                _ => answer(&mut sock, r#"{"ok":true,"result":true}"#).await,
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

/// What the model does on one request that offers tools.
enum Reply {
    Say(String),
    Call(&'static str),
}

/// A tool result came in after the last thing the owner said.
fn answered(body: &Value) -> bool {
    body["messages"].as_array().is_some_and(|m| {
        m.iter()
            .rev()
            .take_while(|m| m["role"] != "user")
            .any(|m| m["role"] == "tool")
    })
}

/// "show me ..." takes a picture and answers `**bold**`; "run a task ..." makes one tool call;
/// anything else is answered `re:<what was said>`.
fn script(body: &Value) -> Reply {
    let told = last_user_text(body);
    if answered(body) {
        return Reply::Say(if told.contains("show me") {
            "**bold**".into()
        } else {
            "The task is done.".into()
        });
    }
    if told.contains("show me") {
        Reply::Call(SNAP)
    } else if told.contains("run a task") {
        Reply::Call(PROBE)
    } else {
        Reply::Say(format!("re:{told}"))
    }
}

/// The name this request offers for the tool `name`.
fn wire_name(body: &Value, name: &str) -> String {
    body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["function"]["name"].as_str())
        .find(|n| *n == name)
        .unwrap_or_else(|| panic!("the request offers no tool {name}: {body}"))
        .to_owned()
}

/// A keyless OpenAI-compatible provider whose one model can use tools; its base URL. A request
/// that offers tools is answered by `script`, every other (a helper) by "Noted.".
async fn provider() -> String {
    let (listener, base) = listen().await;
    let calls = Arc::new(std::sync::atomic::AtomicI64::new(1));
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let _ = sock.set_nodelay(true);
            tokio::spawn(provider_conn(sock, calls.clone()));
        }
    });
    format!("{base}/v1")
}

async fn provider_conn(mut sock: TcpStream, calls: Arc<std::sync::atomic::AtomicI64>) {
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
        let reply = if tools {
            script(&body)
        } else {
            Reply::Say("Noted.".into())
        };
        let frame = |delta: Value, finish: Value| {
            let f = json!({"model": "fake-tools-70b", "choices": [{"delta": delta, "finish_reason": finish}]});
            format!("data: {f}\n\n")
        };
        let frames = match reply {
            Reply::Say(text) => format!(
                "{}{}",
                frame(json!({"content": text}), Value::Null),
                frame(json!({}), json!("stop"))
            ),
            Reply::Call(name) => {
                let id = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let call = json!([{
                    "index": 0,
                    "id": format!("call-{id}"),
                    "type": "function",
                    "function": {"name": wire_name(&body, name), "arguments": "{}"},
                }]);
                format!(
                    "{}{}",
                    frame(json!({"tool_calls": call}), Value::Null),
                    frame(json!({}), json!("tool_calls"))
                )
            }
        };
        let all = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n{frames}data: [DONE]\n\n"
        );
        let _ = sock.write_all(all.as_bytes()).await;
        let _ = sock.flush().await;
        return;
    }
}

// ---- the tools the model can call ----

const SNAP: &str = "pd_snap";
const PROBE: &str = "pd_probe";
/// The eight bytes every PNG starts with: enough for a file the fake Telegram only counts.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// `pd_snap` makes a picture, `pd_probe` does nothing but be one tool call.
struct Pd {
    dir: PathBuf,
}

fn spec(name: &str, words: &str) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: format!("The {name} tool."),
        params: json!({"type": "object", "properties": {}}),
        annotations: serde_json::from_value(json!({
            "readOnlyHint": true,
            "destructiveHint": false,
            "openWorldHint": false,
        }))
        .ok(),
        reviewed: true,
        plugin: None,
        words: words.into(),
    }
}

#[async_trait::async_trait]
impl Builtin for Pd {
    fn specs(&self) -> Vec<ToolSpec> {
        vec![spec(SNAP, "take a picture"), spec(PROBE, "look around")]
    }

    async fn call(&self, name: &str, _: &Map<String, Value>, _: &ToolCtx) -> Option<ToolOutcome> {
        let files = match name {
            SNAP => {
                std::fs::create_dir_all(&self.dir).unwrap();
                let path = self.dir.join("snap.png");
                std::fs::write(&path, PNG).unwrap();
                vec![Produced {
                    name: "snap.png".into(),
                    path,
                    bytes: PNG.len() as u64,
                    mime: "image/png".into(),
                }]
            }
            PROBE => Vec::new(),
            _ => return None,
        };
        Some(ToolOutcome {
            text: format!("{name} done"),
            ok: true,
            files,
            final_text: None,
            undo: None,
            card: None,
        })
    }
}

struct NoMedia;

#[async_trait::async_trait]
impl Media for NoMedia {
    async fn transcribe(
        &self,
        _: &alexia_gateway::InFile,
        _: CancellationToken,
    ) -> alexia_gateway::Result<Option<String>> {
        Ok(None)
    }
    async fn speak(
        &self,
        _: &str,
        _: CancellationToken,
    ) -> alexia_gateway::Result<Option<alexia_core::OutFile>> {
        Ok(None)
    }
}

// ---- loopback pairing (as mesh_day.rs) ----

/// The UDP port `node` answers on, on 127.0.0.1.
async fn udp_port(node: &Node) -> u16 {
    let status = node.status().await.expect("status");
    status["boundAddresses"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a.as_str()?.strip_prefix("0.0.0.0:")?.parse().ok())
        .next()
        .unwrap_or_else(|| panic!("an IPv4 socket: {status}"))
}

async fn loopback_hints(node: &Node) -> Value {
    json!({ "directAddresses": [format!("127.0.0.1:{}", udp_port(node).await)] })
}

/// The offer's URI with the hub's loopback address in front: two nodes on one machine.
async fn with_loopback(hub: &Node, uri: &str) -> String {
    let mut p = parse_pair_uri(uri).expect("the offer's URI parses");
    let port = udp_port(hub).await;
    p.addresses
        .insert(0, SocketAddr::from(([127, 0, 0, 1], port)));
    p.addresses.truncate(16);
    pair_uri(&p)
}

// ---- the phone's side of a test ----

/// The first line from the hub within `within` that `pick` takes; the others are passed over.
async fn try_wait<T>(
    phone: &Phone,
    within: Duration,
    mut pick: impl FnMut(&PhoneDown) -> Option<T>,
) -> Option<T> {
    let end = Instant::now() + within;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        if let Some(PhoneEvent::Down(d)) = phone.next(left).await {
            if let Some(t) = pick(&d) {
                return Some(t);
            }
        }
    }
}

async fn wait<T>(phone: &Phone, what: &str, pick: impl FnMut(&PhoneDown) -> Option<T>) -> T {
    match try_wait(phone, WAIT, pick).await {
        Some(t) => t,
        None => panic!("timed out waiting for {what}"),
    }
}

/// Reads and drops everything the hub has said until it is quiet for a while.
async fn quiet(phone: &Phone) {
    while phone.next(Duration::from_secs(2)).await.is_some() {}
}

fn say_line(id: &str, text: &str) -> PhoneUp {
    PhoneUp::Say {
        id: id.into(),
        text: text.into(),
        files: Vec::new(),
        reply_to: None,
    }
}

// ---- the day ----

static ENV: Once = Once::new();

/// The hub, wired as `run` wires it, with the phone paired and connected.
struct World {
    root: PathBuf,
    store: Arc<Store>,
    bus: Bus,
    node: Arc<Node>,
    host: McpHost,
    mesh: devices::Mesh,
    chan: Arc<phone::PhoneChannel>,
    tg: Arc<Tg>,
    phone: Arc<Phone>,
    /// The hub's row of the phone, and the phone's row of the hub.
    phone_row: DeviceRow,
    hub_row: DeviceRow,
    tracker: TaskTracker,
    cancel: CancellationToken,
}

async fn setup(tag: &str) -> World {
    // The fake servers are on 127.0.0.1; a system proxy must not get in the way.
    ENV.call_once(|| {
        std::env::set_var("NO_PROXY", "127.0.0.1,localhost");
        std::env::set_var("no_proxy", "127.0.0.1,localhost");
    });
    let root = scratch(&format!("phoneday-{tag}"));
    let plugins = root.join("plugins");
    fixture_plugin(&plugins, PLACE_LOG, LOCATION, r#"{"added":3,"skipped":0}"#);

    let store = Arc::new(Store::open_in_memory().unwrap());
    // The owner's choice of permission mode: the scripted tools run without a question.
    store.kv_set("_core", "mode", &json!("full-trust")).unwrap();
    // Telegram is paired: its owner, and the chat an unprompted word goes to.
    let chat = OWNER.to_string();
    store
        .kv_set("_core", "telegram_owners", &json!([OWNER]))
        .unwrap();
    store.channel_session("telegram", &chat).unwrap();
    store.set_primary_chat("telegram", &chat).unwrap();

    // The model.
    let row = FreeRow {
        id: "fakep".into(),
        base_url: provider().await,
        models_path: Some("/models".into()),
        headers: Vec::new(),
        auth: Auth::None,
        all_free: true,
        rpm: None,
        rpd: None,
        router: false,
    };
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let model: Arc<dyn Provider> = Arc::new(OpenAiCompat::with_timeouts(
        row.clone(),
        None,
        client,
        Duration::from_secs(60),
        Duration::from_secs(60),
    ));
    let catalog = Arc::new(Catalog::new(
        vec![model.clone()],
        vec![row],
        root.join("catalog.json"),
    ));
    catalog.refresh().await;
    assert!(
        !catalog.candidates().is_empty(),
        "the scripted model is not in the catalog"
    );
    let router = Arc::new(Router::new(vec![model], catalog, store.clone()));

    // The mesh node and the host, as mesh_day.rs's `start_hub`.
    let node = Node::start(
        NodeConfig {
            keychain: KEYCHAIN_HUB.to_string(),
            name: "Home PC".into(),
            role: Role::Hub,
            ephemeral: true,
            extra_addresses: vec![],
        },
        store.clone(),
    )
    .await
    .expect("the hub's node starts");
    let dial = devices::MeshDial::new(store.clone(), devices::DIAL_WITHIN);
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
            dial: Some(dial.clone()),
        },
        store.clone(),
        Arc::new(NoUpcalls),
        sink,
    );
    let bus = Bus::new(1024);
    let mesh = devices::Mesh::with_node(node.clone(), &store, &host, &dial).await;
    host.start(&mesh.enabled(&[PluginId(PLACE_LOG.into())]))
        .await
        .unwrap();
    let (tracker, cancel) = (TaskTracker::new(), CancellationToken::new());
    let opts = devices::Options {
        every: Duration::from_secs(1),
        hub_idle: false,
    };
    mesh.attach(&host, &bus, &tracker, &cancel, opts).await;
    host.set_prefer(mesh.prefer());

    // The channels: the mesh's face, Telegram over the fake, the phone.
    let tg = Tg::start().await;
    let channels = ChannelSet::new();
    channels.add(mesh.face.clone());
    channels.add(Arc::new(Telegram::new(
        Api::new(&tg.base, TOKEN.to_string()),
        store.clone(),
        root.join("cache"),
    )));
    let chan = phone::PhoneChannel::new(
        store.clone(),
        bus.clone(),
        root.join("cache"),
        mesh.presence.clone(),
    );
    channels.add(chan.clone());
    mesh.set_phones(chan.clone());
    let feed = phone_feed::PhoneFeed::new(chan.clone(), store.clone(), host.clone());
    chan.set_feed(feed.clone());
    feed.spawn(&bus, cancel.clone());
    {
        let chan = chan.clone();
        node.accept_phones(move |d, l| chan.attach(d, l))
            .await
            .expect("the hub accepts phones");
    }

    // The agent and the gateway.
    let tooling = Arc::new(McpTooling::new(host.clone(), vec![]));
    tooling.set_prefer(mesh.prefer());
    tooling.add_builtin(Arc::new(Pd {
        dir: root.join("pictures"),
    }));
    let agent = Agent::new(AgentParts {
        router,
        tools: tooling,
        store: store.clone(),
        bus: bus.clone(),
        ask: Asker::new(channels.clone(), store.clone(), bus.clone()),
        checker: Arc::new(Checker::new(None)),
        caps: Arc::new(host.clone()),
        layout: Layout::new(root.join("data")),
        limits: Limits::default(),
        host: host.clone(),
    });
    let gateway = Gateway::with_channels(
        GatewayConfig {
            merge_ms: 20,
            ..GatewayConfig::default()
        },
        store.clone(),
        bus.clone(),
        agent,
        Arc::new(NoMedia),
        channels,
    );
    gateway.set_follow(mesh.follow());
    {
        let cancel = cancel.child_token();
        tracker.spawn(async move {
            let _ = gateway.run(cancel).await;
        });
    }

    // The phone pairs from the text of the hub's pairing URI.
    let phone = Phone::start(PhoneConfig {
        dir: root.clone(),
        name: "Test Phone".into(),
        app_version: "1".into(),
        ephemeral: true,
    })
    .await
    .expect("the phone starts");
    let offer = node
        .pair_offer(&Hello {
            role: Role::Hub,
            platform: "test".into(),
            app_version: "0.0.0".into(),
            wake: vec![],
        })
        .await
        .expect("the hub makes an offer");
    assert!(offer.uri.contains(&offer.code));
    let uri = with_loopback(&node, &offer.uri).await;
    let waiting = {
        let node = node.clone();
        tokio::spawn(async move { node.pair_wait(&offer).await })
    };
    let hub_row = tokio::time::timeout(WAIT, phone.pair(&uri))
        .await
        .expect("the pairing settles")
        .expect("the phone pairs");
    let phone_row = tokio::time::timeout(WAIT, waiting)
        .await
        .expect("the wait settles")
        .unwrap()
        .expect("the hub pairs");
    assert_eq!(hub_row.role, "hub");
    assert_eq!(phone_row.role, "limb");
    // The address each side would learn on a home network: here, loopback.
    let hub_row = DeviceRow {
        hints: loopback_hints(&node).await,
        ..hub_row
    };
    phone.store().device_put(&hub_row).unwrap();
    node.sync_allowlist().await.unwrap();

    // Connected: its first lines (History, Notices) are read.
    phone.connect(0, 0).await.expect("the phone connects");
    let world = World {
        root,
        store,
        bus,
        node,
        host,
        mesh,
        chan,
        tg,
        phone,
        phone_row,
        hub_row,
        tracker,
        cancel,
    };
    wait(&world.phone, "the first Notices", |d| {
        matches!(d, PhoneDown::Notices { .. }).then_some(())
    })
    .await;
    world.warm_up().await;
    world
}

impl World {
    /// One whole turn through Telegram: the gateway is running and subscribed to the bus, so a
    /// `Say` published after this is never lost.
    async fn warm_up(&self) {
        self.tg.say("warm up");
        self.hears("re:warm up").await;
        quiet(&self.phone).await;
    }

    /// Until Telegram got a message with `needle`.
    async fn hears(&self, needle: &str) {
        let tg = self.tg.clone();
        let needle = needle.to_owned();
        let ok = until(90, || tg.heard(&needle)).await;
        assert!(
            ok,
            "Telegram never got {needle:?}; it got {:?}",
            self.tg.texts()
        );
    }

    async fn done(self) {
        self.cancel.cancel();
        self.tracker.close();
        let _ = tokio::time::timeout(Duration::from_secs(20), self.tracker.wait()).await;
        self.host.shutdown().await;
        self.phone.clone().stop().await;
        self.node.clone().close().await;
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn say_notice(text: &str, notice: i64) -> Event {
    Event::Say {
        at: now_ms(),
        text: text.into(),
        urgency: Urgency::Normal,
        job: None,
        notice: Some(notice),
        to: None,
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

// ---- bullet 1 ----

/// The phone pairs from the URI text; the hub lists it as a phone and makes no server of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn phone_pairs_and_is_not_a_server() {
    let w = setup("pairs").await;
    let id = w.phone_row.id.clone();

    // `alexia-hub devices`: the row, with the platform it prints.
    let row = w
        .store
        .device(&id)
        .unwrap()
        .expect("the hub's row of the phone");
    assert!(row.revoked_at.is_none());
    assert_eq!(row.role, "limb");
    assert!(devices::is_phone(&row));
    assert_eq!(devices::platform(&row), "phone");
    // And the phone's own row of its one PC.
    let hub = w.phone.hub().unwrap().expect("the phone's hub");
    assert_eq!(hub.id, w.hub_row.id);
    assert_eq!(hub.endpoint, w.node.endpoint().0);
    assert_eq!(w.chan.connected(), vec![id.clone()]);

    // `alexia-hub tools`: no server, no tool from the phone. The mesh's sync (every second) has
    // had its time; the plugin that is there shows the listing is not simply empty.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(
        w.host.servers().iter().all(|s| s.id != id),
        "the phone became an MCP server"
    );
    let tools = w.host.tools().await;
    assert!(
        tools.iter().all(|t| t.plugin.0 != id),
        "a tool from the phone"
    );
    assert!(
        tools.iter().any(|t| t.plugin.0 == PLACE_LOG),
        "the fixture's tools are not listed"
    );
    w.done().await;
}

// ---- bullet 2 ----

/// A Telegram turn and a phone turn are one conversation: after a reconnect with `after: 0` the
/// phone's History holds both, under the owner's session.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_conversation() {
    let w = setup("one").await;
    w.tg.say("hello from telegram");
    w.hears("re:hello from telegram").await;

    w.phone
        .send(&say_line("u-2", "hello from phone"))
        .await
        .expect("the phone sends");
    wait(&w.phone, "Took for the Say", |d| {
        matches!(d, PhoneDown::Took { id } if id == "u-2").then_some(())
    })
    .await;
    let reply = wait(&w.phone, "the reply to the phone's Say", |d| match d {
        PhoneDown::Reply { text, .. } if text.contains("re:hello from phone") => Some(text.clone()),
        _ => None,
    })
    .await;
    assert!(reply.contains("hello from phone"));

    // The phone forgets everything and asks for all of it.
    w.phone.connect(0, 0).await.expect("the phone reconnects");
    let (session, messages) = wait(&w.phone, "the History after a reconnect", |d| match d {
        PhoneDown::History { session, messages } => Some((*session, messages.clone())),
        _ => None,
    })
    .await;
    assert_eq!(session, owner_session(&w.store).unwrap().0);
    let find = |role: &str, needle: &str| {
        messages
            .iter()
            .find(|m| m.role == role && m.text.contains(needle))
            .unwrap_or_else(|| panic!("no {role} message with {needle:?} in {messages:?}"))
            .id
    };
    let (tg_user, tg_answer) = (
        find("user", "hello from telegram"),
        find("assistant", "re:hello from telegram"),
    );
    let (ph_user, ph_answer) = (
        find("user", "hello from phone"),
        find("assistant", "re:hello from phone"),
    );
    assert!(
        tg_user < tg_answer && tg_answer < ph_user && ph_user < ph_answer,
        "the turns are out of order: {messages:?}"
    );
    w.done().await;
}

// ---- bullet 3 ----

/// A reply with `**bold**` and a picture reaches Telegram as HTML and as a photo.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rich_reply_on_telegram() {
    let w = setup("rich").await;
    w.tg.say("show me something bold");
    w.hears("<b>bold</b>").await;
    let html = w.tg.bodies("sendMessage").into_iter().find(|b| {
        b["text"]
            .as_str()
            .is_some_and(|t| t.contains("<b>bold</b>"))
    });
    let html = html.expect("a message with <b>bold</b>");
    assert_eq!(html["parse_mode"], "HTML", "{html}");
    let tg = w.tg.clone();
    assert!(
        until(90, || !tg.bodies("sendPhoto").is_empty()).await,
        "no sendPhoto; the calls were {:?}",
        lock(&w.tg.st)
            .calls
            .iter()
            .map(|(m, _)| m.clone())
            .collect::<Vec<_>>()
    );
    w.done().await;
}

// ---- bullet 4 ----

/// A phone's Say that becomes a run with one tool call: Started, a step, Done.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn run_lines_reach_the_phone() {
    let w = setup("run").await;
    w.phone
        .send(&say_line("u-4", "run a task please"))
        .await
        .expect("the phone sends");
    let run = wait(&w.phone, "Run started", |d| match d {
        PhoneDown::Run {
            run,
            state: RunState::Started,
            ..
        } => Some(run.clone()),
        _ => None,
    })
    .await;
    let step = wait(&w.phone, "a Run step", |d| match d {
        PhoneDown::Run {
            run: r,
            state: RunState::Step,
            step,
            ..
        } if *r == run && *step >= 1 => Some(*step),
        _ => None,
    })
    .await;
    assert!(step >= 1);
    wait(&w.phone, "Run done", |d| {
        matches!(d, PhoneDown::Run { run: r, state: RunState::Done, .. } if *r == run).then_some(())
    })
    .await;
    w.done().await;
}

// ---- bullet 5 ----

/// The owner is at the phone: a notice goes to it, and Telegram hears nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn notice_follows_the_phone() {
    let w = setup("follows").await;
    let id = new_notice(&w.store, "pd-5", "Your parcel is here");
    let presence = PhoneUp::Presence {
        idle_ms: 0,
        locked: false,
    };
    // The hub has to know the owner is at the phone before it says anything.
    w.phone.send(&presence).await.expect("the phone sends");
    let (mesh, phone_id) = (&w.mesh, w.phone_row.id.clone());
    eventually("the owner to be at the phone", || {
        let phone_id = phone_id.clone();
        async move { mesh.presence.here(now_ms()) == Some(Here::Device(DeviceId(phone_id))) }
    })
    .await;
    let end = Instant::now() + WAIT;
    let notice = loop {
        w.phone.send(&presence).await.expect("the phone sends");
        w.bus.publish(say_notice("Your parcel is here", id));
        let got = try_wait(&w.phone, Duration::from_secs(3), |d| match d {
            PhoneDown::Notice { notice } => Some(notice.clone()),
            _ => None,
        })
        .await;
        if let Some(n) = got {
            break n;
        }
        assert!(Instant::now() < end, "the phone never got the notice");
    };
    assert_eq!(notice.text, "Your parcel is here");
    assert!(
        notice
            .buttons
            .iter()
            .any(|b| b.data == format!("n:{id}:useful")),
        "{notice:?}"
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        !w.tg.heard("Your parcel is here"),
        "Telegram got it too: {:?}",
        w.tg.texts()
    );
    w.done().await;
}

// ---- bullet 6 ----

/// The phone is away: two notices reach Telegram; reconnecting with `noticesSince` before them
/// brings both with the Hello.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn missed_notices_come_with_hello() {
    let w = setup("missed").await;
    w.phone.disconnect().await;
    let chan = w.chan.clone();
    assert!(
        until(30, || chan.connected().is_empty()).await,
        "the hub still holds the phone's link"
    );

    let since = now_ms();
    let one = new_notice(&w.store, "pd-6a", "First missed notice");
    let two = new_notice(&w.store, "pd-6b", "Second missed notice");
    for id in [one, two] {
        w.store.notice_said(id, "telegram", now_ms()).unwrap();
    }
    let (tg, bus) = (w.tg.clone(), w.bus.clone());
    let end = Instant::now() + WAIT;
    while !(tg.heard("First missed notice") && tg.heard("Second missed notice")) {
        bus.publish(say_notice("First missed notice", one));
        bus.publish(say_notice("Second missed notice", two));
        assert!(
            Instant::now() < end,
            "Telegram never got both notices: {:?}",
            tg.texts()
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    w.phone
        .connect(0, since)
        .await
        .expect("the phone reconnects");
    let items = wait(&w.phone, "Notices with the Hello", |d| match d {
        PhoneDown::Notices { items } => Some(items.clone()),
        _ => None,
    })
    .await;
    let mut texts: Vec<&str> = items.iter().map(|n| n.text.as_str()).collect();
    texts.sort_unstable();
    assert_eq!(texts, ["First missed notice", "Second missed notice"]);
    assert!(items.iter().all(|n| n.id.is_some()));
    w.done().await;
}

// ---- bullet 7 ----

/// A batch of points reaches the capability and is acknowledged; a capability the phone may not
/// feed is not.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sense_reaches_the_capability() {
    let w = setup("sense").await;
    let running = w.host.tools().await;
    assert!(
        running.iter().any(|t| t.plugin.0 == PLACE_LOG),
        "the provider of {LOCATION} is not running"
    );
    let points: Vec<Value> = (0..3)
        .map(|n| json!({ "lat": 50.0 + f64::from(n), "lon": 14.0, "at": now_ms() }))
        .collect();
    w.phone
        .send(&PhoneUp::Sense {
            id: "s-1".into(),
            cap: LOCATION.into(),
            items: points,
        })
        .await
        .expect("the phone sends");
    wait(&w.phone, "Took for the points", |d| {
        matches!(d, PhoneDown::Took { id } if id == "s-1").then_some(())
    })
    .await;

    w.phone
        .send(&PhoneUp::Sense {
            id: "s-2".into(),
            cap: "files.read".into(),
            items: vec![json!({ "path": "/etc/passwd" })],
        })
        .await
        .expect("the phone sends");
    let took = try_wait(&w.phone, Duration::from_secs(2), |d| {
        matches!(d, PhoneDown::Took { id } if id == "s-2").then_some(())
    })
    .await;
    assert!(
        took.is_none(),
        "a capability the phone may not feed was taken"
    );
    w.done().await;
}
