// SPDX-License-Identifier: AGPL-3.0-only
//! (P4-42) A day across devices, simulated: PHASE.md *Done when* 1, one test per bullet.
//!
//! One process, loopback, throwaway identities. The hub side is the real wiring: the hub's own
//! modules (`devices`, `face`, `kill`, `fallback`) compiled in as `tests/devices.rs` does, a real
//! `McpHost` running the real `mcp-fixture` binary, the real `McpTooling`, `Gateway`,
//! `Scheduler` and kill switch, over a real pair of mesh nodes that pair from the hub's URI. The
//! model is a script; Telegram is a fake that holds the owner's messages and records what is
//! sent.
//!
//! The limb side is a real `alexia-mesh` node serving each link with a small MCP server written
//! here. It proxies to a second real `McpHost` running the fixture (so the fixture really runs
//! "on the Mac"), and answers `notify.show` and the three fallback tools itself. The limb's own
//! source (`alexia-limb/src`) cannot be compiled into this test: it uses `serde` directly and
//! `alexia-hub`'s `Cargo.toml` does not list it. So the limb's fallback policy (wake packet,
//! then answer Telegram after a deadline, stop when the hub's link is back) is a stand-in
//! written here, with short timers; what it proves is the hub's side of it: the wake packet is
//! the real `wol` one, and the hub appends the Mac's turns once and takes Telegram back.
//! Real time everywhere (paused time would also freeze the QUIC timeouts); every wait is
//! generous for a loaded Windows machine.
#![allow(dead_code)]

use std::collections::VecDeque;
use std::future::Future;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use alexia_core::tools::McpTooling;
use alexia_core::{
    commands, Brain, BrainError, Budget, Bus, DraftSink, Event, Lane, Origin, Reply, RunId, Steer,
    ToolCtx, Tooling, Turn, Urgency,
};
use alexia_gateway::{
    owner_session, Channel, ChannelSet, ChatRef, Error as GwError, Gateway, GatewayConfig, InKind,
    Inbound, Media, MsgRef, Outbound,
};
use alexia_mcp::{
    CallCtx, CallError, EventSink, HostConfig, McpHost, NoUpcalls, PluginId, Timings,
};
use alexia_mesh::link::Link;
use alexia_mesh::node::{Node, NodeConfig};
use alexia_mesh::ops::HubOp;
use alexia_mesh::pair::{pair_uri, parse_pair_uri};
use alexia_mesh::presence::Here;
use alexia_mesh::{wol, DeviceId, Hello, Role, KEYCHAIN_HUB, KEYCHAIN_LIMB};
use alexia_scheduler::{Scheduler, Trigger};
use alexia_store::{now_ms, Content, DeviceRow, Layout, Role as Speaker, SessionId, Store};
use serde_json::{json, Map, Value};
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, Notify};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

// The binary's own modules, compiled into this test (a bin crate has no library to import).
#[path = "../src/devices.rs"]
mod devices;
#[path = "../src/face.rs"]
mod face;
#[path = "../src/fallback.rs"]
mod fallback;
#[path = "../src/kill.rs"]
mod kill;

/// Generous: plugin processes and QUIC on a loaded Windows machine.
const WAIT: Duration = Duration::from_secs(90);
/// What the two computers call each other (from their node names: `DeviceId::from_name`).
const HUB_ID: &str = "home-pc";
const MAC: &str = "mac";
/// The hub's wake address, as its Hello carries it.
const WAKE_MAC: &str = "02:00:00:00:00:01";
/// The owner's Telegram chat.
const CHAT: &str = "4242";
/// The limb's notice tool, as `tests/devices.rs` names it.
const NOTIFY_TOOL: &str = "fake-notify.show";

// The Mac's stand-in policy, short so the test is quick: the hub gone this long, wake the PC;
// the first wake this long ago, answer Telegram.
const WAKE_AFTER: Duration = Duration::from_secs(1);
const FALLBACK_AFTER: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_millis(100);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---- helpers ----

/// A test's temp folder, removed when the test ends.
struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn root(tag: &str) -> Root {
    let root =
        std::env::temp_dir().join(format!("alexia-hub-meshday-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    Root(root)
}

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

/// `<plugins>/<id>/plugin.json` running a copy of the fixture with `fixture_args`.
fn install(plugins: &Path, id: &str, fixture_args: &[&str]) {
    let dir = plugins.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let src = fixture_exe();
    let exe = src.file_name().unwrap().to_str().unwrap().to_owned();
    std::fs::copy(&src, dir.join(&exe)).unwrap();
    let manifest = json!({
        "manifest_version": 1, "id": id, "name": format!("Plugin {id}"),
        "summary": "A plugin that exists for tests.", "version": "0.1.0",
        "license": "AGPL-3.0-only", "entry": { "run": exe, "args": fixture_args },
        "alexia_protocol": 2, "mcp_protocol": "2025-11-25"
    });
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
}

fn ids(list: &[&str]) -> Vec<PluginId> {
    list.iter().map(|s| PluginId((*s).to_owned())).collect()
}

fn args(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

/// Polls `check` every 200 ms until it is true; panics after `WAIT`.
async fn eventually<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    let end = tokio::time::Instant::now() + WAIT;
    while !check().await {
        assert!(
            tokio::time::Instant::now() < end,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The first event on `rx` that `want` matches; panics after `WAIT`.
async fn event(rx: &mut broadcast::Receiver<Arc<Event>>, want: impl Fn(&Event) -> bool) {
    tokio::time::timeout(WAIT, async {
        loop {
            match rx.recv().await {
                Ok(e) if want(&e) => return,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("the bus closed: {e}"),
            }
        }
    })
    .await
    .expect("the event in time");
}

fn telegram(chat: &str) -> Origin {
    Origin::Channel {
        channel: "telegram".into(),
        chat: chat.into(),
    }
}

fn turn(session: SessionId, origin: Origin, text: &str) -> Turn {
    Turn {
        session,
        origin,
        content: Content::Text(text.into()),
        files: Vec::new(),
        received_at: now_ms(),
        steer: Steer::none(),
    }
}

fn sink() -> DraftSink {
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    tx
}

fn reply(text: String) -> Reply {
    Reply {
        text,
        files: Vec::new(),
        lane: Lane::Chat,
        model: None,
        spans: Vec::new(),
    }
}

fn say(text: &str) -> Event {
    Event::Say {
        at: now_ms(),
        text: text.into(),
        urgency: Urgency::Normal,
        job: None,
        notice: None,
        to: None,
    }
}

fn row(id: &str, endpoint: &str, role: &str, hints: Value) -> DeviceRow {
    DeviceRow {
        id: id.into(),
        name: format!("Test {id}"),
        endpoint: endpoint.into(),
        role: role.into(),
        platform: "test".into(),
        hello: json!({}),
        hints,
        paired_at: now_ms(),
        last_seen: None,
        revoked_at: None,
    }
}

async fn start_node(role: Role, name: &str, store: Arc<Store>) -> Arc<Node> {
    let cfg = NodeConfig {
        keychain: match role {
            Role::Hub => KEYCHAIN_HUB,
            Role::Limb => KEYCHAIN_LIMB,
        }
        .to_string(),
        name: name.into(),
        role,
        ephemeral: true,
        extra_addresses: vec![],
    };
    Node::start(cfg, store).await.expect("node starts")
}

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

fn hello(role: Role) -> Hello {
    Hello {
        role,
        platform: "test".into(),
        app_version: "0.0.0".into(),
        wake: match role {
            Role::Hub => vec![WAKE_MAC.into()],
            Role::Limb => vec![],
        },
    }
}

// ---- the fake Telegram ----

/// The owner's messages not yet read, and what was sent, by whom ("hub" or "mac"). Whoever
/// polls takes a message; nobody else sees it again.
#[derive(Default)]
struct Bot {
    inbox: Mutex<VecDeque<String>>,
    wake: Notify,
    sent: Mutex<Vec<(String, String)>>,
    ids: AtomicI64,
}

impl Bot {
    /// The owner writes.
    fn say(&self, text: &str) {
        lock(&self.inbox).push_back(text.to_owned());
        self.wake.notify_one();
    }

    /// The next message, or None after `wait`.
    async fn take(&self, wait: Duration) -> Option<String> {
        let end = tokio::time::Instant::now() + wait;
        loop {
            if let Some(t) = lock(&self.inbox).pop_front() {
                return Some(t);
            }
            if tokio::time::timeout_at(end, self.wake.notified())
                .await
                .is_err()
            {
                return lock(&self.inbox).pop_front();
            }
        }
    }

    fn record(&self, who: &str, text: &str) {
        lock(&self.sent).push((who.to_owned(), text.to_owned()));
    }

    fn sent_by(&self, who: &str) -> Vec<String> {
        lock(&self.sent)
            .iter()
            .filter(|(w, _)| w == who)
            .map(|(_, t)| t.clone())
            .collect()
    }

    fn all_sent(&self) -> Vec<String> {
        lock(&self.sent).iter().map(|(_, t)| t.clone()).collect()
    }
}

/// The hub's Telegram channel over the fake.
struct HubTelegram(Arc<Bot>);

#[async_trait::async_trait]
impl Channel for HubTelegram {
    fn name(&self) -> &'static str {
        "telegram"
    }
    fn budget(&self) -> Budget {
        Budget::CHAT
    }
    async fn next(&self, cancel: CancellationToken) -> Result<Vec<Inbound>, GwError> {
        let got = tokio::select! {
            () = cancel.cancelled() => return Ok(Vec::new()),
            got = self.0.take(Duration::from_secs(30)) => got,
        };
        Ok(got
            .map(|text| {
                let n = self.0.ids.fetch_add(1, Ordering::SeqCst) + 1;
                Inbound {
                    chat: ChatRef { chat: CHAT.into() },
                    msg: MsgRef { id: n.to_string() },
                    kind: InKind::Message,
                    from_owner: true,
                    content: Content::Text(text),
                    files: Vec::new(),
                    at: now_ms(),
                    button: None,
                    reply_to: None,
                }
            })
            .into_iter()
            .collect())
    }
    async fn react(&self, _: &ChatRef, _: &MsgRef, _: &str) -> Result<(), GwError> {
        Ok(())
    }
    async fn typing(&self, _: &ChatRef) -> Result<(), GwError> {
        Ok(())
    }
    async fn send(&self, _: &ChatRef, out: &Outbound) -> Result<MsgRef, GwError> {
        self.0.record("hub", &out.text);
        Ok(MsgRef { id: "out".into() })
    }
    async fn draft(&self, _: &ChatRef, _: Option<&str>) -> Result<(), GwError> {
        Ok(())
    }
    async fn edit(&self, _: &ChatRef, _: &MsgRef, _: &str) -> Result<(), GwError> {
        Ok(())
    }
    async fn ask(
        &self,
        _: &ChatRef,
        _: &str,
        _: CancellationToken,
    ) -> Result<Option<bool>, GwError> {
        Ok(None)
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

// ---- the scripted model ----

/// "long ..." calls the fixture's slow tool on the hub (ten minutes, until cancelled); anything
/// else is answered at once as "re:<text>". Remembers what it was asked.
struct Script {
    tooling: Arc<McpTooling>,
    turns: Mutex<Vec<(Origin, String)>>,
}

impl Script {
    fn heard(&self, text: &str) -> usize {
        lock(&self.turns).iter().filter(|(_, t)| t == text).count()
    }
}

#[async_trait::async_trait]
impl Brain for Script {
    async fn reply(
        &self,
        turn: Turn,
        _draft: DraftSink,
        cancel: CancellationToken,
    ) -> Result<Reply, BrainError> {
        let text = turn.content.text();
        lock(&self.turns).push((turn.origin.clone(), text.clone()));
        if !text.starts_with("long") {
            return Ok(reply(format!("re:{text}")));
        }
        let ctx = ToolCtx {
            session: turn.session,
            run: RunId("mesh-day".into()),
            origin: turn.origin.clone(),
            background: false,
            cancel: cancel.clone(),
            progress: None,
        };
        let out = self
            .tooling
            .call("longfx__slow", args(json!({ "ms": 600_000 })), ctx)
            .await;
        if cancel.is_cancelled() {
            return Err(BrainError::Cancelled);
        }
        Ok(reply(format!("long: {}", out.text)))
    }
}

// ---- the Mac ----

/// Releases the open-link count when a link ends.
struct Open(Arc<Mac>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.links.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The limb device: its own host running the fixture, what it was asked, and the stand-in for
/// its fallback.
struct Mac {
    host: McpHost,
    bot: Arc<Bot>,
    /// The arguments of every `notify.show`.
    notices: Mutex<Vec<Value>>,
    /// How many links from the hub are open.
    links: AtomicUsize,
    /// The fallback's turns: {id, chat, role, text, at}.
    turns: Mutex<Vec<Value>>,
    acked: AtomicI64,
    next_id: AtomicI64,
    /// How many times the stand-in polled Telegram.
    polls: AtomicUsize,
    /// The stand-in's brain is answering Telegram.
    answering: AtomicBool,
}

impl Mac {
    fn notices(&self) -> Vec<Value> {
        lock(&self.notices).clone()
    }

    fn shown(&self, text: &str) -> bool {
        self.notices().iter().any(|n| n["text"] == json!(text))
    }

    fn add_turn(&self, role: &str, text: &str) {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        lock(&self.turns).push(json!({
            "id": id, "chat": CHAT, "role": role, "text": text, "at": now_ms()
        }));
    }

    async fn tools(&self) -> Vec<Value> {
        let mut tools: Vec<Value> = self
            .host
            .tools()
            .await
            .into_iter()
            .filter(|t| !t.hidden)
            .map(|t| {
                let mut v = serde_json::to_value(&t.tool).expect("a tool serializes");
                v["name"] = json!(format!("{}.{}", t.plugin.0, t.tool.name));
                v
            })
            .collect();
        let plain = |name: &str| json!({ "name": name, "description": "Hidden.", "inputSchema": { "type": "object" } });
        tools.push(json!({
            "name": NOTIFY_TOOL,
            "description": "Show a notice on this computer.",
            "inputSchema": { "type": "object" },
            "_meta": { "alexia/provides": ["notify.show"] }
        }));
        tools.push(plain("fallback.context"));
        tools.push(plain("fallback.turns"));
        tools.push(plain("fallback.ack"));
        tools
    }

    async fn call(&self, name: &str, arguments: &Value) -> Value {
        let text = |text: String, is_error: bool| json!({ "content": [{ "type": "text", "text": text }], "isError": is_error });
        let body = |body: Value| json!({ "content": [{ "type": "text", "text": body.to_string() }], "structuredContent": body });
        match name {
            NOTIFY_TOOL => {
                lock(&self.notices).push(arguments.clone());
                body(json!({ "shown": true, "answer": null }))
            }
            "fallback.turns" => {
                let floor = arguments["after_id"]
                    .as_i64()
                    .unwrap_or(0)
                    .max(self.acked.load(Ordering::SeqCst));
                let mut listed: Vec<Value> = lock(&self.turns)
                    .iter()
                    .filter(|t| t["id"].as_i64().unwrap_or(0) > floor)
                    .cloned()
                    .collect();
                listed.sort_by_key(|t| t["id"].as_i64().unwrap_or(0));
                body(json!({ "turns": listed }))
            }
            "fallback.ack" => {
                let up_to = arguments["up_to_id"].as_i64().unwrap_or(0);
                self.acked.fetch_max(up_to, Ordering::SeqCst);
                body(json!({}))
            }
            "fallback.context" => body(json!({ "kept": 0 })),
            other => match other.split_once('.') {
                Some((plugin, tool)) => {
                    let a = arguments.as_object().cloned().unwrap_or_default();
                    match self
                        .host
                        .call_tool(&PluginId(plugin.into()), tool, a, CallCtx::default())
                        .await
                    {
                        Ok(r) => serde_json::to_value(&r).expect("a result serializes"),
                        Err(e) => text(e.to_string(), true),
                    }
                }
                None => text(format!("no tool {other}"), true),
            },
        }
    }

    /// The stand-in for the limb's watcher (P4-36): the hub's link gone for `WAKE_AFTER`, send
    /// the wake packet to `wake_to`; `FALLBACK_AFTER` after that, answer Telegram; the link
    /// back, stop. Until `cancel`.
    fn spawn_watch(
        self: &Arc<Self>,
        wake_to: SocketAddr,
        macs: Vec<[u8; 6]>,
        cancel: CancellationToken,
    ) {
        let mac = self.clone();
        tokio::spawn(async move {
            let mut lost: Option<Instant> = None;
            let mut first_wake: Option<Instant> = None;
            let mut poller: Option<(CancellationToken, tokio::task::JoinHandle<()>)> = None;
            loop {
                tokio::select! {
                    () = cancel.cancelled() => break,
                    () = tokio::time::sleep(TICK) => {}
                }
                if mac.links.load(Ordering::SeqCst) > 0 {
                    lost = None;
                    first_wake = None;
                    if let Some((stop, task)) = poller.take() {
                        stop.cancel();
                        let _ = task.await;
                        mac.answering.store(false, Ordering::SeqCst);
                    }
                    continue;
                }
                let now = Instant::now();
                let since = *lost.get_or_insert(now);
                if first_wake.is_none() && now.duration_since(since) >= WAKE_AFTER {
                    let _ = wol::wake_to(wake_to, &macs).await;
                    first_wake = Some(now);
                }
                let due = first_wake.is_some_and(|w| now.duration_since(w) >= FALLBACK_AFTER);
                if poller.is_none() && due {
                    let stop = CancellationToken::new();
                    mac.answering.store(true, Ordering::SeqCst);
                    let (m, s) = (mac.clone(), stop.clone());
                    let task = tokio::spawn(async move {
                        while !s.is_cancelled() {
                            m.polls.fetch_add(1, Ordering::SeqCst);
                            if let Some(text) = m.bot.take(Duration::from_millis(200)).await {
                                m.add_turn("user", &text);
                                let answer = format!("mac answers: {text}");
                                m.bot.record("mac", &answer);
                                m.add_turn("assistant", &answer);
                            }
                        }
                    });
                    poller = Some((stop, task));
                }
            }
            if let Some((stop, task)) = poller.take() {
                stop.cancel();
                let _ = task.await;
                mac.answering.store(false, Ordering::SeqCst);
            }
        });
    }
}

/// Answers the hub's JSON-RPC requests on `link` until it closes.
fn serve_link(link: Link, mac: Arc<Mac>) {
    mac.links.fetch_add(1, Ordering::SeqCst);
    let open = Open(mac.clone());
    tokio::spawn(async move {
        let _open = open;
        let Link { mut rx, tx, closed } = link;
        loop {
            let line = tokio::select! {
                () = closed.cancelled() => break,
                got = rx.recv() => match got {
                    Some(line) => line,
                    None => break,
                },
            };
            let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let (Some(id), Some(method)) = (msg.get("id").cloned(), msg["method"].as_str()) else {
                continue;
            };
            let mut answer = match method {
                "initialize" => json!({ "result": {
                    "protocolVersion": msg["params"]["protocolVersion"]
                        .as_str()
                        .unwrap_or("2025-11-25"),
                    "serverInfo": { "name": "fake-mac", "version": "0.0.0" },
                    "capabilities": { "tools": {} }
                }}),
                "ping" => json!({ "result": {} }),
                "tools/list" => json!({ "result": { "tools": mac.tools().await } }),
                "tools/call" => {
                    let name = msg["params"]["name"].as_str().unwrap_or("").to_owned();
                    json!({ "result": mac.call(&name, &msg["params"]["arguments"]).await })
                }
                _ => json!({ "error": { "code": -32601, "message": "Method not found" } }),
            };
            answer["jsonrpc"] = json!("2.0");
            answer["id"] = id;
            if tx.send(answer.to_string()).await.is_err() {
                break;
            }
        }
    });
}

// ---- the day ----

/// Two nodes, two stores, the Mac, the fake Telegram: nothing paired, no hub running yet.
struct Day {
    root: Root,
    hub: Arc<Node>,
    limb: Arc<Node>,
    hub_store: Arc<Store>,
    limb_store: Arc<Store>,
    mac: Arc<Mac>,
    bot: Arc<Bot>,
    stop_watch: CancellationToken,
    /// The text of the hub's QR, once there is one.
    uri: Mutex<String>,
}

impl Day {
    async fn new(tag: &str) -> Day {
        let root = root(tag);
        let hub_store = Arc::new(Store::open_in_memory().unwrap());
        let limb_store = Arc::new(Store::open_in_memory().unwrap());
        // The owner's Telegram chat, where an unprompted word goes by default.
        hub_store.channel_session("telegram", CHAT).unwrap();
        let hub = start_node(Role::Hub, "Home PC", hub_store.clone()).await;
        let limb = start_node(Role::Limb, "Mac", limb_store.clone()).await;

        // The hub's own plugins: the fixture that answers "hub", and one that runs long.
        let plugins = root.0.join("hub-plugins");
        install(
            &plugins,
            "fx",
            &["provide", "--cap", "screen.capture", "--answer", "hub"],
        );
        install(&plugins, "longfx", &["ask"]);

        // The Mac's own host, running the same fixture as "mac".
        let limb_plugins = root.0.join("mac-plugins");
        install(
            &limb_plugins,
            "fx",
            &["provide", "--cap", "screen.capture", "--answer", "mac"],
        );
        let sink: EventSink = Arc::new(|_| {});
        let host = McpHost::new(
            HostConfig {
                layout: Layout::new(root.0.join("mac")),
                plugin_dirs: vec![limb_plugins],
                node: PathBuf::from("node"),
                timings: Timings {
                    start_ms: 60_000,
                    ..Timings::default()
                },
                dial: None,
            },
            limb_store.clone(),
            Arc::new(NoUpcalls),
            sink,
        );
        host.start(&ids(&["fx"])).await.unwrap();

        let bot = Arc::new(Bot::default());
        let mac = Arc::new(Mac {
            host,
            bot: bot.clone(),
            notices: Mutex::new(Vec::new()),
            links: AtomicUsize::new(0),
            turns: Mutex::new(Vec::new()),
            acked: AtomicI64::new(0),
            next_id: AtomicI64::new(100),
            polls: AtomicUsize::new(0),
            answering: AtomicBool::new(false),
        });
        {
            let mac = mac.clone();
            limb.accept_links(move |_hub, link| serve_link(link, mac.clone()))
                .await
                .expect("the limb serves links");
        }
        Day {
            root,
            hub,
            limb,
            hub_store,
            limb_store,
            mac,
            bot,
            stop_watch: CancellationToken::new(),
            uri: Mutex::new(String::new()),
        }
    }

    /// Bullet 1's first half: the hub shows its code, the limb joins from the text of it. Both
    /// sides end up with the other's row (on loopback, as two nodes on one machine reach each
    /// other).
    async fn pair(&self) -> (DeviceRow, DeviceRow) {
        let offer = self
            .hub
            .pair_offer(&hello(Role::Hub))
            .await
            .expect("the hub makes an offer");
        assert!(!offer.qr_text.is_empty() && offer.qr_svg.contains("<svg"));
        assert!(offer.uri.contains(&offer.code));
        let uri = with_loopback(&self.hub, &offer.uri).await;
        *lock(&self.uri) = uri.clone();
        let waiting = {
            let hub = self.hub.clone();
            tokio::spawn(async move { hub.pair_wait(&offer).await })
        };
        let hub_row = tokio::time::timeout(WAIT, self.limb.pair_join(&uri, &hello(Role::Limb)))
            .await
            .expect("the join settles")
            .expect("the limb pairs");
        let mac_row = tokio::time::timeout(WAIT, waiting)
            .await
            .expect("the wait settles")
            .unwrap()
            .expect("the hub pairs");
        assert_eq!(
            (hub_row.id.as_str(), hub_row.role.as_str()),
            (HUB_ID, "hub")
        );
        assert_eq!((mac_row.id.as_str(), mac_row.role.as_str()), (MAC, "limb"));
        assert_eq!(hub_row.endpoint, self.hub.endpoint().0);
        assert_eq!(mac_row.endpoint, self.limb.endpoint().0);
        // The addresses each side would learn on a home network: here, loopback.
        let (hub_hints, mac_hints) = (
            loopback_hints(&self.hub).await,
            loopback_hints(&self.limb).await,
        );
        let hub_row = DeviceRow {
            hints: hub_hints,
            ..hub_row
        };
        let mac_row = DeviceRow {
            hints: mac_hints,
            ..mac_row
        };
        self.limb_store.device_put(&hub_row).unwrap();
        self.hub_store.device_put(&mac_row).unwrap();
        self.limb.sync_allowlist().await.unwrap();
        self.hub.sync_allowlist().await.unwrap();
        (hub_row, mac_row)
    }

    /// The Mac reports its owner's last input to the hub, retried until the hub takes it.
    async fn presence(&self, idle_ms: u64) {
        let op = HubOp::Presence {
            from: DeviceId("ignored: connect names the sender".into()),
            idle_ms,
            locked: false,
        };
        let (limb, op) = (&self.limb, &op);
        eventually("the hub to take the presence report", || async move {
            limb.send_op(&DeviceId(HUB_ID.into()), op).await.is_ok()
        })
        .await;
    }

    async fn done(self, hub: Option<Hub>) {
        self.stop_watch.cancel();
        if let Some(hub) = hub {
            hub.stop().await;
        }
        self.mac.host.shutdown().await;
        self.hub.clone().close().await;
        self.limb.clone().close().await;
    }
}

/// The hub's side, wired as `run` wires it, over the day's node and store. `stop` and
/// `start_hub` again is a restart of the hub process (the node, which stands for the network
/// identity, stays).
struct Hub {
    host: McpHost,
    mesh: devices::Mesh,
    bus: Bus,
    tracker: TaskTracker,
    cancel: CancellationToken,
    parts: Arc<kill::Parts>,
    killable: Arc<kill::Killable>,
    script: Arc<Script>,
    tooling: Arc<McpTooling>,
    store: Arc<Store>,
}

async fn start_hub(day: &Day) -> Hub {
    let store = day.hub_store.clone();
    let dial = devices::MeshDial::new(store.clone(), devices::DIAL_WITHIN);
    let sink: EventSink = Arc::new(|_| {});
    let host = McpHost::new(
        HostConfig {
            layout: Layout::new(day.root.0.join("hub")),
            plugin_dirs: vec![day.root.0.join("hub-plugins")],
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
    let mesh = devices::Mesh::with_node(day.hub.clone(), &store, &host, &dial).await;
    host.start(&mesh.enabled(&ids(&["fx", "longfx"])))
        .await
        .unwrap();
    let (tracker, cancel) = (TaskTracker::new(), CancellationToken::new());

    // The fallback listens before the mesh can say a device is online.
    let fallback = fallback::Fallback::new(host.clone(), store.clone(), bus.clone());
    fallback.attach(&tracker, &cancel, fallback::EVERY);
    let opts = devices::Options {
        every: Duration::from_secs(1),
        hub_idle: false,
    };
    mesh.attach(&host, &bus, &tracker, &cancel, opts).await;
    host.set_prefer(mesh.prefer());
    let tooling = Arc::new(McpTooling::new(host.clone(), vec![]));
    tooling.set_prefer(mesh.prefer());

    let parts = kill::Parts::new(store.clone(), bus.clone(), host.clone(), &cancel);
    parts.spawn(&tracker, cancel.child_token());
    let script = Arc::new(Script {
        tooling: tooling.clone(),
        turns: Mutex::new(Vec::new()),
    });
    let killable = kill::Killable::new(&parts, script.clone());

    let channels = ChannelSet::new();
    channels.add(mesh.face.clone());
    channels.add(Arc::new(HubTelegram(day.bot.clone())));
    let gateway = Gateway::with_channels(
        GatewayConfig {
            merge_ms: 20,
            ..GatewayConfig::default()
        },
        store.clone(),
        bus.clone(),
        killable.clone(),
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
    Hub {
        host,
        mesh,
        bus,
        tracker,
        cancel,
        parts,
        killable,
        script,
        tooling,
        store,
    }
}

impl Hub {
    /// Until the Mac's tools are listed: it is paired, online, and its server is running.
    async fn online(&self) {
        let host = &self.host;
        eventually("the Mac's tools", || async move {
            let tools = host.tools().await;
            let has = |name: &str| {
                tools
                    .iter()
                    .any(|t| t.plugin.0 == MAC && t.tool.name == name)
            };
            has("fx.provide") && has("fallback.turns") && has(NOTIFY_TOOL)
        })
        .await;
    }

    async fn stop(self) {
        self.cancel.cancel();
        self.tracker.close();
        let _ = tokio::time::timeout(Duration::from_secs(20), self.tracker.wait()).await;
        self.host.shutdown().await;
    }

    /// The owner conversation's (role, text) pairs, oldest first.
    fn conversation(&self) -> Vec<(Speaker, String)> {
        let Ok(session) = owner_session(&self.store) else {
            return Vec::new();
        };
        self.store
            .history(session, None)
            .unwrap()
            .into_iter()
            .map(|m| (m.role, m.body.content.text()))
            .collect()
    }

    /// The text of the one tool call with `args`, by the name the model knows.
    async fn call(&self, name: &str, arguments: Value) -> (bool, String) {
        let ctx = ToolCtx {
            session: SessionId(1),
            run: RunId("mesh-day".into()),
            origin: telegram(CHAT),
            background: false,
            cancel: CancellationToken::new(),
            progress: None,
        };
        let out = self.tooling.call(name, args(arguments), ctx).await;
        (out.ok, out.text)
    }
}

// ---- bullet 1 ----

/// Pair from the hub's URI; a stranger is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairs_from_the_hubs_uri_and_refuses_a_stranger() {
    let day = Day::new("pair").await;
    let hub = start_hub(&day).await;
    let (hub_row, mac_row) = day.pair().await;

    // The text of the QR is what was used, and it names the hub.
    let uri = lock(&day.uri).clone();
    let parsed = parse_pair_uri(&uri).expect("a pairing URI");
    assert_eq!(parsed.endpoint.0, day.hub.endpoint().0);
    assert_eq!(
        day.hub_store.device(MAC).unwrap().unwrap().endpoint,
        mac_row.endpoint
    );
    assert_eq!(
        day.limb_store.device(HUB_ID).unwrap().unwrap().endpoint,
        hub_row.endpoint
    );

    // The hub made a server of the new device, and its tools come in.
    let host = &hub.host;
    eventually("the Mac's server", || async move {
        host.servers().iter().any(|s| s.id == MAC)
    })
    .await;
    hub.online().await;

    // A stranger knows where the hub is and that it is a hub; connect's allowlist turns it away.
    let stranger_store = Arc::new(Store::open_in_memory().unwrap());
    let stranger = start_node(Role::Limb, "Stranger", stranger_store.clone()).await;
    stranger_store
        .device_put(&row(
            HUB_ID,
            &day.hub.endpoint().0,
            "hub",
            loopback_hints(&day.hub).await,
        ))
        .unwrap();
    stranger.sync_allowlist().await.unwrap();
    let kill_op = HubOp::Kill {
        from: DeviceId(MAC.into()),
    };
    let sent = tokio::time::timeout(WAIT, stranger.send_op(&DeviceId(HUB_ID.into()), &kill_op))
        .await
        .expect("the stranger's operation is answered in time");
    assert!(
        matches!(sent, Err(alexia_mesh::Error::Refused(_))),
        "{:?}",
        sent.err()
    );
    // The same code a second time does not pair it either.
    let again = tokio::time::timeout(WAIT, stranger.pair_join(&uri, &hello(Role::Limb)))
        .await
        .expect("the join settles");
    assert!(again.is_err(), "a spent code paired a stranger");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        !commands::is_killed(&day.hub_store),
        "the stranger killed the hub"
    );
    assert!(
        day.hub_store
            .device_by_endpoint(&stranger.endpoint().0)
            .unwrap()
            .is_none(),
        "the hub knows the stranger"
    );
    stranger.close().await;
    day.done(Some(hub)).await;
}

// ---- bullet 2 ----

/// The fixture tool is one model tool with `device`; a call without it runs on the active device.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_tool_with_device_runs_where_the_owner_is() {
    let day = Day::new("device").await;
    let hub = start_hub(&day).await;
    day.pair().await;
    hub.online().await;

    let specs = hub.tooling.list().await;
    let offered: Vec<_> = specs
        .iter()
        .filter(|s| s.name.ends_with("provide"))
        .collect();
    assert_eq!(
        offered.len(),
        1,
        "one tool, not one per device: {:?}",
        specs.iter().map(|s| &s.name).collect::<Vec<_>>()
    );
    let tool = offered[0];
    assert_eq!(tool.name, "fx__provide");
    let mut on: Vec<String> = tool.params["properties"]["device"]["enum"]
        .as_array()
        .expect("a device argument that lists the computers")
        .iter()
        .filter_map(|d| d.as_str().map(str::to_owned))
        .collect();
    on.sort();
    assert_eq!(on, vec!["hub".to_string(), MAC.to_string()]);

    // Nobody is anywhere: the hub's own copy. Named, either one.
    let (ok, text) = hub.call("fx__provide", json!({})).await;
    assert!(ok && text.contains("hub"), "{ok} {text}");
    let (ok, text) = hub.call("fx__provide", json!({ "device": MAC })).await;
    assert!(ok && text.contains("mac"), "{ok} {text}");

    // The owner is at the Mac: the same call, with no `device`, runs there.
    day.presence(1_000).await;
    let presence = &hub.mesh.presence;
    eventually("the owner to be at the Mac", || async move {
        presence.here(now_ms()) == Some(Here::Device(DeviceId(MAC.into())))
    })
    .await;
    let (ok, text) = hub.call("fx__provide", json!({})).await;
    assert!(ok && text.contains("mac"), "{ok} {text}");
    let (ok, text) = hub.call("fx__provide", json!({ "device": "hub" })).await;
    assert!(ok && text.contains("hub"), "{ok} {text}");
    // A device that does not exist is a failure the model reads, not a guess.
    let (ok, text) = hub
        .call("fx__provide", json!({ "device": "toaster" }))
        .await;
    assert!(!ok, "{text}");
    day.done(Some(hub)).await;
}

// ---- bullet 3 ----

/// While the owner is active on the Mac a `Say` reaches the Mac's `notify.show` and not
/// Telegram; once they write on Telegram again, the next one goes to Telegram.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn say_follows_the_owner_between_the_mac_and_telegram() {
    let day = Day::new("say").await;
    let hub = start_hub(&day).await;
    day.pair().await;
    hub.online().await;

    // At the Mac. The gateway subscribes as it starts, so say it until it lands.
    day.presence(1_000).await;
    let (bus, mac) = (&hub.bus, &day.mac);
    eventually("the notice on the Mac", || async move {
        bus.publish(say("S1: your parcel is here"));
        tokio::time::sleep(Duration::from_millis(500)).await;
        mac.shown("S1: your parcel is here")
    })
    .await;
    assert!(
        !day.bot.all_sent().iter().any(|t| t.contains("S1")),
        "Telegram got it too: {:?}",
        day.bot.all_sent()
    );

    // The owner puts the Mac down (its next report says so) and writes on Telegram.
    day.presence(400_000).await;
    day.bot.say("I am on my phone");
    let bot = &day.bot;
    eventually("the answer on Telegram", || async move {
        bot.sent_by("hub")
            .iter()
            .any(|t| t == "re:I am on my phone")
    })
    .await;
    eventually("the next Say on Telegram", || async move {
        bus.publish(say("S2: the oven is on"));
        tokio::time::sleep(Duration::from_millis(500)).await;
        bot.sent_by("hub").iter().any(|t| t == "S2: the oven is on")
    })
    .await;
    assert!(
        !day.mac.shown("S2: the oven is on"),
        "the Mac got it too: {:?}",
        day.mac.notices()
    );
    day.done(Some(hub)).await;
}

// ---- bullet 4 ----

/// A long fixture call is running; the limb's kill stops it within 2 s; a scheduled job does
/// not run until `/resume`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn limb_kill_stops_a_long_call_and_holds_jobs_until_resume() {
    let day = Day::new("kill").await;
    let hub = start_hub(&day).await;
    day.pair().await;
    hub.online().await;
    let mut events = hub.bus.subscribe();

    // The model starts a ten-minute fixture call.
    let session = hub.store.create_session(None).unwrap();
    let running = {
        let brain = hub.killable.clone();
        tokio::spawn(async move {
            let r = brain
                .reply(
                    turn(session, telegram(CHAT), "long job"),
                    sink(),
                    CancellationToken::new(),
                )
                .await;
            (r, Instant::now())
        })
    };
    let (host, longfx) = (&hub.host, PluginId("longfx".into()));
    let lf = &longfx;
    eventually("the long call to be running in the plugin", || async move {
        host.pid(lf).is_some()
    })
    .await;
    assert!(!running.is_finished(), "the call ended by itself");

    // `alexia-limb kill`, as the limb's code sends it to the hub.
    let op = HubOp::Kill {
        from: DeviceId(MAC.into()),
    };
    let (limb, opr) = (&day.limb, &op);
    let end = Instant::now() + WAIT;
    let began = loop {
        let at = Instant::now();
        if limb.send_op(&DeviceId(HUB_ID.into()), opr).await.is_ok() {
            break at;
        }
        assert!(Instant::now() < end, "the hub never took the kill");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let (ended, at) = tokio::time::timeout(WAIT, running)
        .await
        .expect("the run ends")
        .unwrap();
    assert!(matches!(ended, Err(BrainError::Cancelled)), "{ended:?}");
    let took = at.duration_since(began);
    assert!(
        took < Duration::from_secs(2),
        "the run took {took:?} to stop"
    );
    event(&mut events, |e| matches!(e, Event::Killed { .. })).await;
    let (store, parts) = (&hub.store, &hub.parts);
    eventually("the hub to be stopped", || async move {
        commands::is_killed(store) && parts.runs().is_cancelled()
    })
    .await;
    assert_eq!(
        hub.store.kv_get("_core", "killed").unwrap().unwrap()["from"],
        kill::DEVICE
    );
    // The plugin is held: nothing more is called on it.
    eventually("the plugin to be held", || async move {
        matches!(
            host.call_tool(lf, "slow", args(json!({ "ms": 10 })), CallCtx::default())
                .await,
            Err(CallError::Off { .. })
        )
    })
    .await;

    // A job comes due while stopped: the scheduler is paused (G-02, D-P4-10), so it does not
    // fire and no model is asked; it is kept for after `/resume`.
    let scheduler = Scheduler::new(hub.store.clone(), hub.bus.clone(), hub.killable.clone());
    {
        let (scheduler, cancel) = (scheduler.clone(), hub.cancel.child_token());
        hub.tracker.spawn(async move {
            let _ = scheduler.run(cancel).await;
        });
    }
    scheduler
        .add(
            Trigger::At {
                at: now_ms() + 1_500,
            },
            "tell me the news",
            Urgency::Normal,
            telegram(CHAT),
        )
        .unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    let mut fired = false;
    while let Ok(e) = events.try_recv() {
        fired |= matches!(&*e, Event::Fired { .. });
    }
    assert!(!fired, "a scheduled job fired while stopped");
    assert_eq!(
        hub.script.heard("tell me the news"),
        0,
        "a scheduled job ran while stopped"
    );

    // /resume, from the owner's chat: the job that came due fires once, and the next one runs.
    assert_eq!(kill::resume(&hub.parts, &telegram(CHAT)).await, Ok(true));
    assert!(!commands::is_killed(&hub.store));
    scheduler
        .add(
            Trigger::At {
                at: now_ms() + 1_500,
            },
            "tell me the news again",
            Urgency::Normal,
            telegram(CHAT),
        )
        .unwrap();
    let script = &hub.script;
    eventually("the job after /resume", || async move {
        script.heard("tell me the news again") == 1 && script.heard("tell me the news") == 1
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        hub.script.heard("tell me the news"),
        1,
        "the job held while stopped ran more than once"
    );
    day.done(Some(hub)).await;
}

// ---- bullet 5 ----

/// Hub stopped: a wake packet goes out, the Mac answers the fake Telegram after its deadline;
/// the hub comes back: those turns are in its conversation once, and the Mac stops polling.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hub_down_wake_fallback_answer_then_sync_once() {
    let day = Day::new("fallback").await;
    let hub = start_hub(&day).await;
    day.pair().await;
    hub.online().await;

    // The wake packet's destination: a UDP socket here instead of the LAN's broadcast address.
    let listener = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let wake_to = listener.local_addr().unwrap();
    let macs: Vec<[u8; 6]> = day.limb_store.device(HUB_ID).unwrap().unwrap().hello["wake"]
        .as_array()
        .expect("the hub's Hello kept its wake addresses")
        .iter()
        .filter_map(|m| wol::parse_mac(m.as_str()?))
        .collect();
    assert_eq!(macs, vec![wol::parse_mac(WAKE_MAC).unwrap()]);
    day.mac
        .spawn_watch(wake_to, macs.clone(), day.stop_watch.clone());
    assert_eq!(
        day.mac.links.load(Ordering::SeqCst),
        1,
        "the hub's link is open"
    );

    // The hub is stopped.
    hub.stop().await;
    let mac = &day.mac;
    eventually("the Mac to see the link close", || async move {
        mac.links.load(Ordering::SeqCst) == 0
    })
    .await;

    // The wake packet: the real magic packet for the hub's address.
    let mut packet = [0u8; 256];
    let (n, _) = tokio::time::timeout(WAIT, listener.recv_from(&mut packet))
        .await
        .expect("a wake packet in time")
        .unwrap();
    let woke = Instant::now();
    assert_eq!(&packet[..n], &wol::magic_packet(macs[0])[..]);
    assert_eq!(
        day.mac.polls.load(Ordering::SeqCst),
        0,
        "answering before its deadline"
    );

    // The owner writes while the PC is off: nothing answers until the deadline, then the Mac does.
    day.bot.say("are you there?");
    let bot = &day.bot;
    eventually("the Mac to answer Telegram", || async move {
        bot.sent_by("mac")
            .iter()
            .any(|t| t == "mac answers: are you there?")
    })
    .await;
    assert!(
        woke.elapsed() >= FALLBACK_AFTER - Duration::from_millis(500),
        "the Mac answered {:?} after the wake packet, before its deadline",
        woke.elapsed()
    );
    assert!(
        bot.sent_by("hub").is_empty(),
        "the stopped hub said something"
    );

    // The hub comes back.
    let hub = start_hub(&day).await;
    let seen = |h: &Hub| {
        let c = h.conversation();
        let count = |t: &str| c.iter().filter(|(_, x)| x == t).count();
        (
            count("are you there?"),
            count("mac answers: are you there?"),
        )
    };
    let hub_ref = &hub;
    eventually("the Mac's turns in the hub's conversation", || async move {
        seen(hub_ref) == (1, 1)
    })
    .await;
    let c = hub.conversation();
    assert!(
        c.iter()
            .any(|(r, t)| *r == Speaker::User && t == "are you there?"),
        "{c:?}"
    );
    assert!(
        c.iter()
            .any(|(r, t)| *r == Speaker::Assistant && t == "mac answers: are you there?"),
        "{c:?}"
    );
    // The Mac was told they are in (so it does not list them again).
    let mac = &day.mac;
    eventually("the Mac to be acknowledged", || async move {
        mac.acked.load(Ordering::SeqCst) >= 101
    })
    .await;

    // The Mac stops polling Telegram.
    eventually("the Mac to stop answering", || async move {
        !mac.answering.load(Ordering::SeqCst)
    })
    .await;
    let polls = day.mac.polls.load(Ordering::SeqCst);
    // Several syncs' worth of time: still once, and still not polling.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(
        day.mac.polls.load(Ordering::SeqCst),
        polls,
        "the Mac kept polling"
    );
    assert_eq!(
        seen(&hub),
        (1, 1),
        "a turn was appended twice: {:?}",
        hub.conversation()
    );

    // And Telegram is the hub's again.
    day.bot.say("welcome back");
    eventually("the hub to answer Telegram", || async move {
        bot.sent_by("hub").iter().any(|t| t == "re:welcome back")
    })
    .await;
    assert_eq!(day.mac.polls.load(Ordering::SeqCst), polls);
    assert!(!bot
        .sent_by("mac")
        .iter()
        .any(|t| t.contains("welcome back")));
    day.done(Some(hub)).await;
}
