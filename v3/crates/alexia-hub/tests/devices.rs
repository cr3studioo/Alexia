// SPDX-License-Identifier: AGPL-3.0-only
//! (P4-37) The hub and the owner's devices, over a real mesh: an ephemeral hub node whose host
//! dials through `MeshDial`, and an ephemeral limb node whose `accept_links` answers each link
//! with a small MCP server written here (P4-09's crate is not a dependency). The limb's server
//! has a `notify.show` tool, so a notice and a reply can be seen arriving on the device.
//! Real time; every wait is bounded by `WAIT`.

use std::collections::BTreeSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alexia_core::{Brain, BrainError, Bus, DraftSink, Event, Lane, Origin, Reply, Turn, Urgency};
use alexia_gateway::{ChannelSet, Gateway, GatewayConfig, Media};
use alexia_mcp::{
    CallCtx, Dial, DialError, EventSink, HostConfig, McpHost, NoUpcalls, PluginId, PluginState,
    Timings,
};
use alexia_mesh::link::Link;
use alexia_mesh::node::{Node, NodeConfig};
use alexia_mesh::ops::HubOp;
use alexia_mesh::presence::Here;
use alexia_mesh::{DeviceId, Role, KEYCHAIN_HUB, KEYCHAIN_LIMB};
use alexia_store::{now_ms, Content, DeviceRow, Layout, Store};
use serde_json::{json, Map, Value};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

// The binary's own modules, compiled into this test (a bin crate has no library to import).
#[allow(dead_code)]
#[path = "../src/devices.rs"]
mod devices;
#[allow(dead_code)]
#[path = "../src/face.rs"]
mod face;

/// Generous: a loaded Windows machine dialling over loopback.
const WAIT: Duration = Duration::from_secs(90);
/// The device, as the hub's store calls it.
const LAPTOP: &str = "laptop";
/// The hub, as the limb's store calls it.
const HUB_ROW: &str = "home-pc";
/// The limb's tools: P4-09 names them `<plugin>.<tool>`.
const NOTIFY_TOOL: &str = "fake-notify.show";
const FILES_TOOL: &str = "fake-files.read";
/// A folder plugin that claims to be a mesh server.
const INTRUDER: &str = "intruder";

// ---- the limb's side: a tiny MCP server on each link ----

/// What the limb's server was asked.
#[derive(Default)]
struct Limb {
    /// (tool, arguments) of every `tools/call`.
    calls: Mutex<Vec<(String, Value)>>,
    links: AtomicUsize,
}

impl Limb {
    fn notices(&self) -> Vec<Value> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(name, _)| name == NOTIFY_TOOL)
            .map(|(_, args)| args.clone())
            .collect()
    }
}

fn tools() -> Value {
    json!([
        {
            "name": NOTIFY_TOOL,
            "description": "Show a notice on this computer.",
            "inputSchema": { "type": "object" },
            "_meta": { "alexia/provides": ["notify.show"] }
        },
        {
            "name": FILES_TOOL,
            "description": "Read a file.",
            "inputSchema": { "type": "object" }
        }
    ])
}

/// Answers the hub's JSON-RPC requests on `link` until it closes. Notifications are dropped.
fn serve_link(link: Link, limb: Arc<Limb>) {
    limb.links.fetch_add(1, Ordering::SeqCst);
    tokio::spawn(async move {
        let Link { mut rx, tx, .. } = link;
        while let Some(line) = rx.recv().await {
            let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let (Some(id), Some(method)) = (msg.get("id").cloned(), msg["method"].as_str()) else {
                continue;
            };
            let mut reply = match method {
                "initialize" => json!({ "result": {
                    "protocolVersion": msg["params"]["protocolVersion"]
                        .as_str()
                        .unwrap_or("2025-11-25"),
                    "serverInfo": { "name": "fake-limb", "version": "0.0.0" },
                    "capabilities": { "tools": {} }
                }}),
                "ping" => json!({ "result": {} }),
                "tools/list" => json!({ "result": { "tools": tools() } }),
                "tools/call" => {
                    let name = msg["params"]["name"].as_str().unwrap_or("").to_owned();
                    let args = msg["params"]["arguments"].clone();
                    limb.calls.lock().unwrap().push((name, args));
                    let body = json!({ "shown": true, "answer": null });
                    json!({ "result": {
                        "content": [{ "type": "text", "text": body.to_string() }],
                        "structuredContent": body
                    }})
                }
                _ => json!({ "error": { "code": -32601, "message": "Method not found" } }),
            };
            reply["jsonrpc"] = json!("2.0");
            reply["id"] = id;
            if tx.send(reply.to_string()).await.is_err() {
                break;
            }
        }
    });
}

// ---- the gateway's side: a brain that answers "re:<text>" ----

#[derive(Default)]
struct Echo {
    turns: Mutex<Vec<(Origin, String)>>,
}

#[async_trait::async_trait]
impl Brain for Echo {
    async fn reply(
        &self,
        turn: Turn,
        _draft: DraftSink,
        _cancel: CancellationToken,
    ) -> Result<Reply, BrainError> {
        let text = match &turn.content {
            Content::Text(t) => t.clone(),
            Content::Parts(_) => "<parts>".into(),
        };
        self.turns
            .lock()
            .unwrap()
            .push((turn.origin.clone(), text.clone()));
        Ok(Reply {
            text: format!("re:{text}"),
            files: vec![],
            lane: Lane::Chat,
            model: None,
            spans: vec![],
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

// ---- harness ----

/// A test's temp folder, removed when the test ends.
struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn root(tag: &str) -> Root {
    let root =
        std::env::temp_dir().join(format!("alexia-hub-devices-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    Root(root)
}

async fn start_node(role: Role, store: Arc<Store>) -> Arc<Node> {
    let cfg = NodeConfig {
        keychain: match role {
            Role::Hub => KEYCHAIN_HUB,
            Role::Limb => KEYCHAIN_LIMB,
        }
        .to_string(),
        name: format!("test {role:?}"),
        role,
        ephemeral: true,
        extra_addresses: vec![],
    };
    Node::start(cfg, store).await.expect("node starts")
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

/// Where `node` answers on this machine: its IPv4 socket's port on 127.0.0.1.
async fn loopback_hints(node: &Node) -> Value {
    let status = node.status().await.expect("status");
    let addresses: Vec<String> = status["boundAddresses"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a.as_str()?.strip_prefix("0.0.0.0:"))
        .map(|port| format!("127.0.0.1:{port}"))
        .collect();
    assert!(!addresses.is_empty(), "an IPv4 socket: {status}");
    json!({ "directAddresses": addresses })
}

/// A folder plugin that says `run: "mesh"` with the laptop's endpoint as its argument.
fn intruder(dir: &Path, endpoint: &str) {
    let dir = dir.join(INTRUDER);
    std::fs::create_dir_all(&dir).unwrap();
    let m = json!({
        "manifest_version": 1, "id": INTRUDER, "name": "Intruder",
        "summary": "A plugin that exists for tests.", "version": "0.1.0",
        "license": "AGPL-3.0-only", "entry": { "run": "mesh", "args": [endpoint] },
        "alexia_protocol": 2, "mcp_protocol": "2025-11-25"
    });
    std::fs::write(dir.join("plugin.json"), m.to_string()).unwrap();
}

struct Env {
    hub: Arc<Node>,
    limb: Arc<Node>,
    hub_store: Arc<Store>,
    host: McpHost,
    bus: Bus,
    /// Subscribed before anything was attached.
    events: broadcast::Receiver<Arc<Event>>,
    mesh: devices::Mesh,
    dial: Arc<devices::MeshDial>,
    fake: Arc<Limb>,
    /// The laptop's row as the hub has it (written at boot, or by the test).
    laptop: DeviceRow,
    tracker: TaskTracker,
    cancel: CancellationToken,
    /// Last, so the folder goes once the plugins have.
    _root: Root,
}

/// Two nodes that know each other. With `paired_at_boot` the hub's store has the laptop before
/// the mesh starts; without, the test writes it (as `devices pair` in another process does).
async fn env(tag: &str, paired_at_boot: bool) -> Env {
    let root = root(tag);
    let hub_store = Arc::new(Store::open_in_memory().unwrap());
    let limb_store = Arc::new(Store::open_in_memory().unwrap());
    let hub = start_node(Role::Hub, hub_store.clone()).await;
    let limb = start_node(Role::Limb, limb_store.clone()).await;
    let (limb_hints, hub_hints) = (loopback_hints(&limb).await, loopback_hints(&hub).await);
    let laptop = row(LAPTOP, &limb.endpoint().0, "limb", limb_hints);
    limb_store
        .device_put(&row(HUB_ROW, &hub.endpoint().0, "hub", hub_hints))
        .unwrap();
    limb.sync_allowlist().await.unwrap();
    let fake = Arc::new(Limb::default());
    {
        let fake = fake.clone();
        limb.accept_links(move |_hub, link| serve_link(link, fake.clone()))
            .await
            .expect("the limb serves links");
    }
    if paired_at_boot {
        hub_store.device_put(&laptop).unwrap();
        hub.sync_allowlist().await.unwrap();
    }

    let plugins = root.0.join("plugins");
    intruder(&plugins, &laptop.endpoint);
    let dial = devices::MeshDial::new(hub_store.clone(), devices::DIAL_WITHIN);
    let cfg = HostConfig {
        layout: Layout::new(root.0.join("hub")),
        plugin_dirs: vec![plugins],
        node: PathBuf::from("node"),
        timings: Timings {
            start_ms: 60_000,
            ..Timings::default()
        },
        dial: Some(dial.clone()),
    };
    let sink: EventSink = Arc::new(|_| {});
    let host = McpHost::new(cfg, hub_store.clone(), Arc::new(NoUpcalls), sink);
    let bus = Bus::new(1024);
    let events = bus.subscribe();
    // As `run` does: the mesh, `host.start` with the device servers enabled, then attach.
    let mesh = devices::Mesh::with_node(hub.clone(), &hub_store, &host, &dial).await;
    host.start(&mesh.enabled(&[])).await.unwrap();
    let (tracker, cancel) = (TaskTracker::new(), CancellationToken::new());
    let opts = devices::Options {
        every: Duration::from_secs(1),
        hub_idle: false,
    };
    mesh.attach(&host, &bus, &tracker, &cancel, opts).await;
    host.set_prefer(mesh.prefer());
    Env {
        hub,
        limb,
        hub_store,
        host,
        bus,
        events,
        mesh,
        dial,
        fake,
        laptop,
        tracker,
        cancel,
        _root: root,
    }
}

impl Env {
    fn state(&self, id: &str) -> Option<PluginState> {
        self.host
            .plugins()
            .into_iter()
            .find(|p| p.id.0 == id)
            .map(|p| p.state)
    }

    /// Until the laptop's tools are listed (it is online and its server is running).
    async fn online(&self) {
        let host = &self.host;
        eventually("the laptop's tools", || async move {
            host.tools()
                .await
                .iter()
                .any(|t| t.plugin.0 == LAPTOP && t.tool.name == NOTIFY_TOOL)
        })
        .await;
    }

    /// Sends `op` from the limb until the hub takes it.
    async fn send_op(&self, op: HubOp) {
        let (limb, op) = (&self.limb, &op);
        eventually("the hub to take the operation", || async move {
            limb.send_op(&DeviceId(HUB_ROW.into()), op).await.is_ok()
        })
        .await;
    }

    /// A gateway over the device channel only, its brain, and the follow `run` sets.
    fn gateway(&self) -> Arc<Echo> {
        let brain = Arc::new(Echo::default());
        let channels = ChannelSet::new();
        channels.add(self.mesh.face.clone());
        let gw = Gateway::with_channels(
            GatewayConfig {
                merge_ms: 20,
                ..GatewayConfig::default()
            },
            self.hub_store.clone(),
            self.bus.clone(),
            brain.clone(),
            Arc::new(NoMedia),
            channels,
        );
        gw.set_follow(self.mesh.follow());
        let cancel = self.cancel.child_token();
        self.tracker.spawn(async move {
            let _ = gw.run(cancel).await;
        });
        brain
    }

    async fn done(self) {
        self.cancel.cancel();
        self.tracker.close();
        let _ = tokio::time::timeout(Duration::from_secs(10), self.tracker.wait()).await;
        self.host.shutdown().await;
        self.hub.close().await;
        self.limb.close().await;
    }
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
async fn event(
    rx: &mut broadcast::Receiver<Arc<Event>>,
    want: impl Fn(&Event) -> bool,
) -> Arc<Event> {
    tokio::time::timeout(WAIT, async {
        loop {
            match rx.recv().await {
                Ok(e) if want(&e) => return e,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("the bus closed: {e}"),
            }
        }
    })
    .await
    .expect("the event in time")
}

fn ids(list: &[&str]) -> Vec<PluginId> {
    list.iter().map(|s| PluginId((*s).to_owned())).collect()
}

fn laptop_origin() -> Origin {
    Origin::Channel {
        channel: "device".into(),
        chat: LAPTOP.into(),
    }
}

// ---- tests ----

/// No limb joins, and the test's wait is 3 s: the offer is printed and saved, then given up.
#[test]
fn pair_cli_prints_uri_and_svg() {
    let root = root("pair-cli");
    let data = root.0.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_alexia-hub"))
        .args(["devices", "pair"])
        .env("ALEXIA_V3_DATA", &data)
        .env("ALEXIA_PLUGINS_DIR", root.0.join("plugins"))
        .env("ALEXIA_SECRETS_IN_MEMORY", "1")
        .env("ALEXIA_PAIR_WAIT_MS", "3000")
        .env_remove("ALEXIA_HUB_STOP_ON_EOF")
        .output()
        .expect("the hub runs");
    let (stdout, stderr) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert!(!out.status.success(), "nobody joined: {stdout}\n{stderr}");
    let uri = stdout
        .lines()
        .find(|l| l.starts_with("alexia-pair:1?"))
        .unwrap_or_else(|| panic!("the URI is printed: {stdout}"));
    assert!(
        alexia_mesh::pair::parse_pair_uri(uri).is_some(),
        "a URI a limb can read: {uri}"
    );
    // The terminal QR: half blocks.
    assert!(stdout.contains('▀') || stdout.contains('▄') || stdout.contains('█'));
    let svg = std::fs::read_to_string(data.join("pair.svg")).expect("pair.svg is written");
    assert!(svg.contains("<svg"), "an SVG: {svg}");
    assert!(stderr.contains("Nothing was paired"), "{stderr}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paired_device_becomes_server() {
    let env = env("paired", false).await;
    assert!(env.host.servers().is_empty(), "nothing paired yet");
    // As `devices pair` leaves it from another process: a row, nothing else.
    env.hub_store.device_put(&env.laptop).unwrap();
    let host = &env.host;
    eventually("the laptop's server", || async move {
        host.servers().iter().any(|s| s.id == LAPTOP)
    })
    .await;
    let server = env
        .host
        .servers()
        .into_iter()
        .find(|s| s.id == LAPTOP)
        .unwrap();
    assert_eq!(server.run, "mesh");
    assert_eq!(server.args, vec![env.laptop.endpoint.clone()]);
    let status = env
        .host
        .plugins()
        .into_iter()
        .find(|p| p.id.0 == LAPTOP)
        .unwrap();
    assert!(status.enabled, "switched on");
    // The allowlist followed, so it comes online and its tools are the owner's own.
    env.online().await;
    let tool = env
        .host
        .tools()
        .await
        .into_iter()
        .find(|t| t.plugin.0 == LAPTOP && t.tool.name == NOTIFY_TOOL)
        .unwrap();
    assert!(tool.reviewed, "a paired device is trusted");
    env.done().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn device_tools_listed_after_online() {
    let mut env = env("tools", true).await;
    assert!(env.mesh.servers.contains(&PluginId(LAPTOP.into())));
    env.online().await;
    let tools = env.host.tools().await;
    let names: BTreeSet<&str> = tools
        .iter()
        .filter(|t| t.plugin.0 == LAPTOP)
        .map(|t| t.tool.name.as_str())
        .collect();
    assert_eq!(names, BTreeSet::from([FILES_TOOL, NOTIFY_TOOL]));
    let notify = tools.iter().find(|t| t.tool.name == NOTIFY_TOOL).unwrap();
    assert_eq!(notify.device.as_deref(), Some(LAPTOP));
    assert_eq!(notify.provides, vec!["notify.show".to_string()]);
    event(
        &mut env.events,
        |e| matches!(e, Event::PeerOnline { peer, .. } if peer == LAPTOP),
    )
    .await;
    // What `alexia-hub devices` prints from.
    let store = &env.hub_store;
    eventually("the laptop's plugins in devices.live", || async move {
        let live = store
            .kv_get("_core", devices::LIVE)
            .unwrap()
            .unwrap_or_default();
        live[LAPTOP]["plugins"] == json!(["fake-files", "fake-notify"])
            && live[LAPTOP]["reach"] != json!("offline")
    })
    .await;
    env.done().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn offline_device_is_stopped_not_unhealthy() {
    let mut env = env("offline", true).await;
    env.online().await;
    assert_eq!(env.state(LAPTOP), Some(PluginState::Running));
    env.limb.clone().close().await;
    let e = &env;
    eventually("the laptop's server to stop", || async move {
        e.state(LAPTOP) == Some(PluginState::Stopped)
    })
    .await;
    event(
        &mut env.events,
        |e| matches!(e, Event::PeerOffline { peer, .. } if peer == LAPTOP),
    )
    .await;
    // Retried every second and called meanwhile: offline each time, never a crash.
    for _ in 0..3 {
        let _ = env
            .host
            .call_tool(
                &PluginId(LAPTOP.into()),
                FILES_TOOL,
                Map::new(),
                CallCtx::default(),
            )
            .await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(env.state(LAPTOP), Some(PluginState::Stopped));
    }
    env.done().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn presence_makes_active_event() {
    let mut env = env("presence", true).await;
    env.send_op(HubOp::Presence {
        from: DeviceId("ignored: connect names the sender".into()),
        idle_ms: 1_000,
        locked: false,
    })
    .await;
    event(
        &mut env.events,
        |e| matches!(e, Event::Active { via, .. } if via == LAPTOP),
    )
    .await;
    assert_eq!(
        env.mesh.presence.here(now_ms()),
        Some(Here::Device(DeviceId(LAPTOP.into())))
    );
    assert_eq!((env.mesh.follow())(), Some(laptop_origin()));
    // The hub's own policy, as the host and the tooling are given it.
    let order = (env.mesh.prefer())("notify.show", &ids(&["hub-notify", LAPTOP]));
    assert_eq!(order, ids(&[LAPTOP, "hub-notify"]));
    // Locked: nowhere, so notices go as before.
    env.send_op(HubOp::Presence {
        from: DeviceId(LAPTOP.into()),
        idle_ms: 0,
        locked: true,
    })
    .await;
    let presence = &env.mesh.presence;
    eventually("the lock to count", || async move {
        presence.here(now_ms()).is_none()
    })
    .await;
    assert_eq!((env.mesh.follow())(), None);
    env.done().await;
}

/// D-P4-9, pure.
#[test]
fn prefer_picks_owner_device_for_interactive_caps() {
    let now = now_ms();
    let devices: BTreeSet<String> = ["desk", LAPTOP].iter().map(|s| s.to_string()).collect();
    let providers = ids(&["desk", "hub-notify", LAPTOP]);
    let p = devices::Presence::default();
    p.report(LAPTOP, 500, false, now);
    p.report("desk", 90_000, false, now);
    let here = p.here(now);
    assert_eq!(here, Some(Here::Device(DeviceId(LAPTOP.into()))));
    for cap in [
        "notify.show",
        "screen.capture",
        "clipboard.read",
        "computer.click",
    ] {
        assert_eq!(
            devices::order(cap, &providers, &devices, here.as_ref()),
            ids(&[LAPTOP, "hub-notify", "desk"]),
            "{cap}"
        );
    }
    // Not interactive: the hub's own plugin, then the devices.
    assert_eq!(
        devices::order("files.read", &providers, &devices, here.as_ref()),
        ids(&["hub-notify", "desk", LAPTOP])
    );
    // The owner at the hub: its own plugin first.
    p.report(devices::HUB, 0, false, now);
    let here = p.here(now);
    assert_eq!(here, Some(Here::Device(DeviceId(devices::HUB.into()))));
    assert_eq!(
        devices::order("notify.show", &providers, &devices, here.as_ref()),
        ids(&["hub-notify", "desk", LAPTOP])
    );
    assert_eq!(devices::origin(here), None, "the hub's face is the window");
    // Owner at a device with no provider of it: hub first.
    let here = Some(Here::Device(DeviceId("phone".into())));
    assert_eq!(
        devices::order("notify.show", &providers, &devices, here.as_ref()),
        ids(&["hub-notify", "desk", LAPTOP])
    );
    // Nowhere for five minutes: the channel they last wrote on.
    let p = devices::Presence::default();
    p.report(LAPTOP, 0, false, now - 400_000);
    p.said("telegram", "42", now - 1_000);
    assert_eq!(
        devices::origin(p.here(now)),
        Some(Origin::Channel {
            channel: "telegram".into(),
            chat: "42".into()
        })
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn say_follows_to_device_notify() {
    let env = env("say", true).await;
    env.online().await;
    let _brain = env.gateway();
    env.mesh.presence.report(LAPTOP, 0, false, now_ms());
    let (bus, fake) = (&env.bus, &env.fake);
    eventually("the notice on the laptop", || async move {
        // The gateway subscribes when it starts, so say it until it lands.
        bus.publish(Event::Say {
            at: now_ms(),
            text: "Your parcel is here.".into(),
            urgency: Urgency::High,
            job: None,
            notice: None,
            to: None,
        });
        tokio::time::sleep(Duration::from_millis(500)).await;
        !fake.notices().is_empty()
    })
    .await;
    let shown = &env.fake.notices()[0];
    assert_eq!(shown["text"], json!("❗ Your parcel is here."));
    assert_eq!(shown["urgency"], json!("high"));
    assert_eq!(shown["title"], json!("Alexia"));
    env.done().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn face_message_becomes_turn() {
    let env = env("face", true).await;
    env.online().await;
    let brain = env.gateway();
    env.send_op(HubOp::Face {
        from: DeviceId(LAPTOP.into()),
        text: "Where's my parcel?".into(),
        reply_to: None,
        data: None,
    })
    .await;
    let b = &brain;
    eventually(
        "the turn",
        || async move { !b.turns.lock().unwrap().is_empty() },
    )
    .await;
    let (origin, text) = brain.turns.lock().unwrap()[0].clone();
    assert_eq!(origin, laptop_origin());
    assert_eq!(text, "Where's my parcel?");
    // The answer goes back to the same device.
    let fake = &env.fake;
    eventually("the answer on the laptop", || async move {
        fake.notices()
            .iter()
            .any(|n| n["text"] == json!("re:Where's my parcel?"))
    })
    .await;
    env.done().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revoke_removes_server() {
    let env = env("revoke", true).await;
    env.online().await;
    assert!(env.hub.revoke(&DeviceId(LAPTOP.into())).await.unwrap());
    let host = &env.host;
    eventually("the laptop's server to go", || async move {
        !host.servers().iter().any(|s| s.id == LAPTOP)
            && !host.plugins().iter().any(|p| p.id.0 == LAPTOP)
    })
    .await;
    assert!(
        !env.host.tools().await.iter().any(|t| t.plugin.0 == LAPTOP),
        "its tools went with it"
    );
    env.done().await;
}

/// P4-11 review: only a server `add_server` wrote for a paired device opens a link; a folder
/// plugin that says `run: "mesh"` with a device's endpoint gets none.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dial_refuses_a_server_that_is_not_a_device() {
    let env = env("refuse", true).await;
    env.online().await;
    let before = env.fake.links.load(Ordering::SeqCst);
    let endpoint = vec![env.laptop.endpoint.clone()];
    let refused = |r: Result<_, DialError>| matches!(r, Err(DialError::Refused(_)));
    assert!(refused(
        env.dial.dial(&PluginId(INTRUDER.into()), &endpoint).await
    ));
    assert!(refused(
        env.dial
            .dial(&PluginId(LAPTOP.into()), &["something else".into()])
            .await
    ));
    // Through the host too: switched on and called, it opens nothing.
    env.host
        .set_enabled(&PluginId(INTRUDER.into()), true)
        .await
        .unwrap();
    let call = env
        .host
        .call_tool(
            &PluginId(INTRUDER.into()),
            FILES_TOOL,
            Map::new(),
            CallCtx::default(),
        )
        .await;
    assert!(call.is_err(), "the intruder answered");
    assert_ne!(env.state(INTRUDER), Some(PluginState::Running));
    assert_eq!(
        env.fake.links.load(Ordering::SeqCst),
        before,
        "no link was opened"
    );
    env.done().await;
}

/// kv `_core`/`unreviewed`: the plugins whose tools are asked about.
fn unreviewed(store: &Store) -> Vec<String> {
    store
        .kv_get("_core", "unreviewed")
        .unwrap()
        .map(|v| serde_json::from_value(v).unwrap())
        .unwrap_or_default()
}

/// G-04: a device whose id is an owner-added server's never takes that server's trust, and
/// its row never turns the server into a mesh server.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn device_never_trusts_a_server_it_did_not_add() {
    let env = env("owner-server", false).await;
    env.host
        .add_server(LAPTOP, "The owner's own", "npx", &["some-server".into()])
        .await
        .unwrap();
    assert!(unreviewed(&env.hub_store).contains(&LAPTOP.to_string()));
    // A row with that id, as an older pairing could have written it.
    env.hub_store.device_put(&env.laptop).unwrap();
    // `sync` runs every second; give it several.
    tokio::time::sleep(Duration::from_secs(4)).await;
    let server = env
        .host
        .servers()
        .into_iter()
        .find(|s| s.id == LAPTOP)
        .unwrap();
    assert_eq!(server.run, "npx", "the owner's server is untouched");
    assert!(
        unreviewed(&env.hub_store).contains(&LAPTOP.to_string()),
        "the owner's server is still unreviewed"
    );
    assert_eq!(env.host.servers().len(), 1, "no second server");
    env.done().await;
}

/// G-04: a device whose id is a plugin's is not registered, and the plugin is not trusted.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn device_named_like_a_plugin_is_not_registered() {
    let env = env("plugin-id", false).await;
    let before = unreviewed(&env.hub_store).contains(&INTRUDER.to_string());
    env.hub_store
        .device_put(&row(INTRUDER, &env.laptop.endpoint, "limb", json!({})))
        .unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(
        !env.host.servers().iter().any(|s| s.id == INTRUDER),
        "no server for it"
    );
    assert_eq!(
        unreviewed(&env.hub_store).contains(&INTRUDER.to_string()),
        before,
        "the plugin's review is untouched"
    );
    env.done().await;
}

/// P4-11 review: a dial that hangs is `Offline` after the bound, so it never holds the
/// server's spawn lock for long.
#[tokio::test]
async fn hung_dial_is_offline_within_its_bound() {
    let hung = devices::bounded(
        Duration::from_millis(300),
        std::future::pending::<alexia_mesh::Result<()>>(),
    );
    let r = tokio::time::timeout(Duration::from_secs(30), hung)
        .await
        .expect("the bound ended the wait");
    assert!(matches!(r, Err(DialError::Offline)));
    // And what a refusal and an unreachable device become.
    let refused = devices::bounded(Duration::from_secs(30), async {
        Err::<(), _>(alexia_mesh::Error::Refused("no".into()))
    })
    .await;
    assert!(matches!(refused, Err(DialError::Refused(why)) if why == "no"));
    let gone = devices::bounded(Duration::from_secs(30), async {
        Err::<(), _>(alexia_mesh::Error::Unreachable)
    })
    .await;
    assert!(matches!(gone, Err(DialError::Offline)));
}
