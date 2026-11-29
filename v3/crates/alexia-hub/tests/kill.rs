// SPDX-License-Identifier: AGPL-3.0-only
//! (P4-39) The kill switch, local-only and guests, on the hub: `kill.rs` compiled in, real
//! `mcp-fixture` plugins, a real scheduler, and for the limb's operation a real pair of mesh
//! nodes. Real time; every wait is bounded generously for a loaded Windows machine.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alexia_core::{
    commands, Brain, BrainError, Budget, Bus, DraftSink, Event, Lane, Origin, Reply, Steer, Turn,
    Urgency,
};
use alexia_gateway::{Channel, ChatRef, Error as GwError, Inbound, MsgRef, Outbound};
use alexia_mcp::{
    CallCtx, CallError, EventSink, HostConfig, McpHost, NoUpcalls, PluginId, Timings,
};
use alexia_mesh::node::{Node, NodeConfig};
use alexia_mesh::ops::HubOp;
use alexia_mesh::{DeviceId, Role, KEYCHAIN_HUB, KEYCHAIN_LIMB};
use alexia_scheduler::{Scheduler, Trigger};
use alexia_store::{now_ms, Content, DeviceRow, Layout, SessionId, Store};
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
#[allow(dead_code)]
#[path = "../src/kill.rs"]
mod kill;

/// Generous: plugin processes and mesh nodes on a loaded Windows machine.
const WAIT: Duration = Duration::from_secs(90);
/// The hub, as the limb's store calls it.
const HUB_ROW: &str = "home-pc";
const LAPTOP: &str = "laptop";

// ---- harness ----

struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn root(tag: &str) -> Root {
    let root = std::env::temp_dir().join(format!("alexia-hub-kill-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    Root(root)
}

/// The `mcp-fixture` binary next to the test binary's `deps` folder.
fn fixture_exe() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let path = exe
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join(format!("mcp-fixture{}", std::env::consts::EXE_SUFFIX));
    assert!(path.is_file(), "run `cargo build --workspace --bins` first");
    path
}

/// `<plugins>/<id>/plugin.json` running a copy of the fixture in `greet` mode, requiring `caps`.
fn plugin(plugins: &Path, id: &str, caps: &[&str]) {
    let dir = plugins.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let src = fixture_exe();
    let exe = src.file_name().unwrap().to_str().unwrap();
    std::fs::copy(&src, dir.join(exe)).unwrap();
    let requires: Vec<Value> = caps
        .iter()
        .map(|c| json!({ "cap": c, "why": "For tests." }))
        .collect();
    let manifest = json!({
        "manifest_version": 1,
        "id": id,
        "name": format!("Plugin {id}"),
        "summary": "A plugin that exists for tests.",
        "version": "0.1.0",
        "license": "AGPL-3.0-only",
        "entry": { "run": exe, "args": ["greet"] },
        "alexia_protocol": 2,
        "mcp_protocol": "2025-11-25",
        "requires": requires
    });
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
}

fn id(s: &str) -> PluginId {
    PluginId(s.into())
}

/// A host over `<root>/plugins`, started with `on`.
async fn host(root: &Path, store: &Arc<Store>, on: &[&str]) -> McpHost {
    let cfg = HostConfig {
        layout: Layout::new(root.join("data")),
        plugin_dirs: vec![root.join("plugins")],
        node: PathBuf::from("node"),
        timings: Timings {
            start_ms: 60_000,
            ..Timings::default()
        },
        dial: None,
    };
    let sink: EventSink = Arc::new(|_| {});
    let host = McpHost::new(cfg, store.clone(), Arc::new(NoUpcalls), sink);
    let ids: Vec<PluginId> = on.iter().map(|s| id(s)).collect();
    host.start(&ids).await.unwrap();
    host
}

async fn greet(host: &McpHost, plugin: &str) -> Result<(), CallError> {
    let args: Map<String, Value> = json!({"who": "Sam"}).as_object().unwrap().clone();
    host.call_tool(&id(plugin), "greet", args, CallCtx::default())
        .await
        .map(|_| ())
}

fn held(r: Result<(), CallError>, what: &str) {
    assert!(matches!(r, Err(CallError::Off { .. })), "{what}: {r:?}");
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

fn telegram(chat: &str) -> Origin {
    Origin::Channel {
        channel: "telegram".into(),
        chat: chat.into(),
    }
}

fn sink() -> DraftSink {
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    tx
}

/// A brain whose turns run until cancelled, except "quick", which answers at once. Counts turns.
#[derive(Default)]
struct Slow {
    started: AtomicUsize,
}

#[async_trait::async_trait]
impl Brain for Slow {
    async fn reply(
        &self,
        turn: Turn,
        _: DraftSink,
        cancel: CancellationToken,
    ) -> Result<Reply, BrainError> {
        self.started.fetch_add(1, Ordering::SeqCst);
        if turn.content.text() != "quick" {
            cancel.cancelled().await;
            return Err(BrainError::Cancelled);
        }
        Ok(Reply {
            text: "done".into(),
            files: Vec::new(),
            lane: Lane::Chat,
            model: None,
            spans: Vec::new(),
        })
    }
}

/// Polls `check` every 100 ms until it is true; panics after `WAIT`.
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
        tokio::time::sleep(Duration::from_millis(100)).await;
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

/// A Telegram that reads nothing and records what it is asked to send.
#[derive(Default)]
struct FakeTelegram {
    sent: Mutex<Vec<(String, String)>>,
}

impl FakeTelegram {
    fn sent(&self) -> Vec<(String, String)> {
        self.sent.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl Channel for FakeTelegram {
    fn name(&self) -> &'static str {
        "telegram"
    }
    fn budget(&self) -> Budget {
        Budget::CHAT
    }
    async fn next(&self, cancel: CancellationToken) -> Result<Vec<Inbound>, GwError> {
        cancel.cancelled().await;
        Ok(Vec::new())
    }
    async fn react(&self, _: &ChatRef, _: &MsgRef, _: &str) -> Result<(), GwError> {
        Ok(())
    }
    async fn typing(&self, _: &ChatRef) -> Result<(), GwError> {
        Ok(())
    }
    async fn send(&self, chat: &ChatRef, out: &Outbound) -> Result<MsgRef, GwError> {
        self.sent
            .lock()
            .unwrap()
            .push((chat.chat.clone(), out.text.clone()));
        Ok(MsgRef { id: "1".into() })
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

fn say(text: &str) -> Outbound {
    Outbound {
        text: text.into(),
        files: Vec::new(),
        voice: false,
    }
}

// ---- tests ----

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn kill_stops_run_within_2s() {
    let r = root("run");
    let store = Arc::new(Store::open_in_memory().unwrap());
    let host = host(&r.0, &store, &[]).await;
    let bus = Bus::new(64);
    let cancel = CancellationToken::new();
    let parts = kill::Parts::new(store.clone(), bus.clone(), host.clone(), &cancel);
    let slow = Arc::new(Slow::default());
    let brain = kill::Killable::new(&parts, slow.clone());
    let session = store.create_session(None).unwrap();

    let running = {
        let brain = brain.clone();
        tokio::spawn(async move {
            brain
                .reply(
                    turn(session, telegram("1"), "a long task"),
                    sink(),
                    CancellationToken::new(),
                )
                .await
        })
    };
    let slow_ref = &slow;
    eventually("the run to start", || async move {
        slow_ref.started.load(Ordering::SeqCst) == 1
    })
    .await;

    let began = Instant::now();
    kill::kill(&parts, "telegram").await;
    let ended = tokio::time::timeout(WAIT, running)
        .await
        .expect("the run ends")
        .unwrap();
    let took = began.elapsed();
    assert!(matches!(ended, Err(BrainError::Cancelled)), "{ended:?}");
    assert!(
        took < Duration::from_secs(2),
        "the run took {took:?} to stop"
    );
    let flag = store.kv_get("_core", "killed").unwrap().expect("the flag");
    assert_eq!(flag["from"], "telegram");

    // Nothing new starts, and no model is asked.
    let refused = brain
        .reply(
            turn(session, telegram("1"), "quick"),
            sink(),
            CancellationToken::new(),
        )
        .await;
    assert!(
        matches!(&refused, Err(BrainError::Unavailable(s)) if s == commands::STOPPED),
        "{refused:?}"
    );
    assert_eq!(slow.started.load(Ordering::SeqCst), 1);

    assert!(kill::resume(&parts, &Origin::Window).await.unwrap());
    let ok = brain
        .reply(
            turn(session, telegram("1"), "quick"),
            sink(),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(ok.text, "done");
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn kill_holds_plugins_and_pauses_scheduler() {
    let r = root("hold");
    plugin(&r.0.join("plugins"), "a", &[]);
    plugin(&r.0.join("plugins"), "b", &[]);
    let store = Arc::new(Store::open_in_memory().unwrap());
    let host = host(&r.0, &store, &["a", "b"]).await;
    greet(&host, "a").await.unwrap();
    greet(&host, "b").await.unwrap();
    let bus = Bus::new(256);
    let mut events = bus.subscribe();
    let cancel = CancellationToken::new();
    let (tracker, parts) = (
        TaskTracker::new(),
        kill::Parts::new(store.clone(), bus.clone(), host.clone(), &cancel),
    );
    parts.spawn(&tracker, cancel.child_token());

    let began = Instant::now();
    kill::kill(&parts, "window").await;
    let took = began.elapsed();
    assert!(took < Duration::from_secs(5), "kill took {took:?}");
    event(&mut events, |e| matches!(e, Event::Killed { .. })).await;
    held(greet(&host, "a").await, "a");
    held(greet(&host, "b").await, "b");
    assert!(host.pid(&id("a")).is_none() && host.pid(&id("b")).is_none());

    // A scheduled job comes due while stopped: the scheduler is paused, so it neither fires
    // nor is lost, and no brain hears it.
    let slow = Arc::new(Slow::default());
    let scheduler = Scheduler::new(
        store.clone(),
        bus.clone(),
        kill::Killable::new(&parts, slow.clone()),
    );
    scheduler
        .add(
            Trigger::At {
                at: now_ms() + 1_500,
            },
            "say hello",
            Urgency::Normal,
            telegram("1"),
        )
        .unwrap();
    {
        let (scheduler, c) = (scheduler.clone(), cancel.child_token());
        tracker.spawn(async move {
            let _ = scheduler.run(c).await;
        });
    }
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(
        slow.started.load(Ordering::SeqCst),
        0,
        "a turn ran while stopped"
    );
    assert_eq!(scheduler.jobs().unwrap().len(), 1, "the one-shot was lost");

    // A game ending releases its holds; the kill's stay.
    host.release();
    parts.rehold().await;
    held(greet(&host, "a").await, "a after a game");

    // (G-02) A game's GPU hold outlasts a resume; the kill's holds go.
    host.hold(&[id("a")]).await;
    assert_eq!(kill::resume(&parts, &Origin::Desktop).await, Ok(true));
    held(greet(&host, "a").await, "a while the game runs");
    greet(&host, "b").await.unwrap();
    host.release();
    greet(&host, "a").await.unwrap();

    // And the one-shot that came due while stopped fires now, once.
    let s = &slow;
    eventually("the kept one-shot to fire", || async move {
        s.started.load(Ordering::SeqCst) == 1
    })
    .await;

    cancel.cancel();
    tracker.close();
    let _ = tokio::time::timeout(Duration::from_secs(30), tracker.wait()).await;
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn killed_survives_restart() {
    let r = root("restart");
    plugin(&r.0.join("plugins"), "a", &[]);
    let db = r.0.join("alexia.db");
    {
        let store = Arc::new(Store::open(&db).unwrap());
        let host = host(&r.0, &store, &["a"]).await;
        let parts = kill::Parts::new(store, Bus::new(64), host.clone(), &CancellationToken::new());
        kill::kill(&parts, "pc").await;
        host.shutdown().await;
    }
    // The next start: a new store handle, host and switch over the same data.
    let store = Arc::new(Store::open(&db).unwrap());
    assert!(commands::is_killed(&store));
    let host = host(&r.0, &store, &["a"]).await;
    let cancel = CancellationToken::new();
    let (tracker, parts) = (
        TaskTracker::new(),
        kill::Parts::new(store.clone(), Bus::new(64), host.clone(), &cancel),
    );
    assert!(parts.killed());
    parts.spawn(&tracker, cancel.child_token());
    let p = &parts;
    eventually("the runs to be stopped at start", || async move {
        p.runs().is_cancelled()
    })
    .await;
    let h = &host;
    eventually("the plugin to be held at start", || async move {
        matches!(greet(h, "a").await, Err(CallError::Off { .. }))
    })
    .await;
    let slow = Arc::new(Slow::default());
    let brain = kill::Killable::new(&parts, slow.clone());
    let session = store.create_session(None).unwrap();
    let refused = brain
        .reply(
            turn(session, Origin::Window, "quick"),
            sink(),
            CancellationToken::new(),
        )
        .await;
    assert!(
        matches!(refused, Err(BrainError::Unavailable(_))),
        "{refused:?}"
    );
    assert_eq!(slow.started.load(Ordering::SeqCst), 0);

    // Resume is explicit, and then the plugin answers again.
    assert!(kill::resume(&parts, &Origin::Desktop).await.unwrap());
    assert!(!parts.runs().is_cancelled());
    greet(&host, "a").await.unwrap();

    cancel.cancel();
    tracker.close();
    let _ = tokio::time::timeout(Duration::from_secs(30), tracker.wait()).await;
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn resume_only_from_owner() {
    let r = root("owner");
    let store = Arc::new(Store::open_in_memory().unwrap());
    let host = host(&r.0, &store, &[]).await;
    let bus = Bus::new(64);
    let mut events = bus.subscribe();
    let parts = kill::Parts::new(store.clone(), bus, host.clone(), &CancellationToken::new());
    // Chat "1" is Telegram's primary: the owner's.
    store.channel_session("telegram", "1").unwrap();
    kill::kill(&parts, "telegram").await;

    // A guest's chat on Telegram.
    let code = "guest-code-for-tests";
    let gid = store
        .guest_add(
            "Pat",
            "telegram",
            &commands::guest_code_hash(code),
            now_ms(),
        )
        .unwrap();
    let guest = store
        .guest_claim("telegram", &commands::guest_code_hash(code), "99")
        .unwrap()
        .expect("claimed");
    assert_eq!(guest.id, gid);

    let job = Origin::Scheduler {
        job: alexia_core::JobId(1),
    };
    // (G-02) Fail closed: a chat the store does not know as the owner's is not the owner.
    for who in [telegram("99"), telegram("77"), job] {
        let refused = kill::resume(&parts, &who).await;
        assert_eq!(refused, Err(kill::NOT_OWNER.to_string()), "{who:?}");
        assert!(commands::is_killed(&store), "{who:?} resumed");
    }
    // A guest's "/resume" is not a command: refused like any turn while stopped.
    let slow = Arc::new(Slow::default());
    let brain = kill::Killable::new(&parts, slow.clone());
    let session = store.create_session(None).unwrap();
    for chat in ["99", "77"] {
        let said = brain
            .reply(
                turn(session, telegram(chat), "/resume"),
                sink(),
                CancellationToken::new(),
            )
            .await;
        assert!(
            matches!(said, Err(BrainError::Unavailable(_))),
            "{chat}: {said:?}"
        );
    }
    assert_eq!(slow.started.load(Ordering::SeqCst), 0);
    assert!(kill::is_owner(&store, &telegram("1")));
    assert!(!kill::is_owner(&store, &telegram("77")));
    assert!(commands::is_killed(&store));

    assert_eq!(kill::resume(&parts, &telegram("1")).await, Ok(true));
    assert!(!commands::is_killed(&store));
    event(&mut events, |e| matches!(e, Event::Resumed { .. })).await;
    assert_eq!(kill::resume(&parts, &Origin::Window).await, Ok(false));
    host.shutdown().await;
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn limb_kill_op_kills_hub() {
    let r = root("limb");
    let hub_store = Arc::new(Store::open_in_memory().unwrap());
    let limb_store = Arc::new(Store::open_in_memory().unwrap());
    let hub = start_node(Role::Hub, hub_store.clone()).await;
    let limb = start_node(Role::Limb, limb_store.clone()).await;
    let (limb_hints, hub_hints) = (loopback_hints(&limb).await, loopback_hints(&hub).await);
    limb_store
        .device_put(&row(HUB_ROW, &hub.endpoint().0, "hub", hub_hints))
        .unwrap();
    limb.sync_allowlist().await.unwrap();
    hub_store
        .device_put(&row(LAPTOP, &limb.endpoint().0, "limb", limb_hints))
        .unwrap();
    hub.sync_allowlist().await.unwrap();

    let dial = devices::MeshDial::new(hub_store.clone(), devices::DIAL_WITHIN);
    let cfg = HostConfig {
        layout: Layout::new(r.0.join("hub")),
        plugin_dirs: vec![r.0.join("plugins")],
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
    let mut events = bus.subscribe();
    let mesh = devices::Mesh::with_node(hub.clone(), &hub_store, &host, &dial).await;
    host.start(&mesh.enabled(&[])).await.unwrap();
    let (tracker, cancel) = (TaskTracker::new(), CancellationToken::new());
    let opts = devices::Options {
        every: Duration::from_secs(1),
        hub_idle: false,
    };
    mesh.attach(&host, &bus, &tracker, &cancel, opts).await;
    let parts = kill::Parts::new(hub_store.clone(), bus.clone(), host.clone(), &cancel);
    parts.spawn(&tracker, cancel.child_token());

    let op = HubOp::Kill {
        from: DeviceId("ignored: connect names the sender".into()),
    };
    let (l, o) = (&limb, &op);
    eventually("the hub to take the kill", || async move {
        l.send_op(&DeviceId(HUB_ROW.into()), o).await.is_ok()
    })
    .await;
    event(&mut events, |e| matches!(e, Event::Killed { .. })).await;
    let (s, p) = (&hub_store, &parts);
    eventually("the hub to be stopped", || async move {
        commands::is_killed(s) && p.runs().is_cancelled()
    })
    .await;
    let flag = hub_store.kv_get("_core", "killed").unwrap().unwrap();
    assert_eq!(flag["from"], kill::DEVICE);
    // The device's own server is held too: nothing more is called on it.
    held(
        host.call_tool(&id(LAPTOP), "anything", Map::new(), CallCtx::default())
            .await
            .map(|_| ()),
        "the laptop's server",
    );

    cancel.cancel();
    tracker.close();
    let _ = tokio::time::timeout(Duration::from_secs(30), tracker.wait()).await;
    host.shutdown().await;
    hub.close().await;
    limb.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn localonly_holds_net_plugins_and_pauses_telegram() {
    let r = root("local");
    plugin(&r.0.join("plugins"), "net", &["net.request"]);
    plugin(&r.0.join("plugins"), "calm", &[]);
    let store = Arc::new(Store::open_in_memory().unwrap());
    // Telegram's primary chat, where the one message goes.
    store.channel_session("telegram", "4242").unwrap();
    let host = host(&r.0, &store, &["net", "calm"]).await;
    greet(&host, "net").await.unwrap();
    let parts = kill::Parts::new(
        store.clone(),
        Bus::new(64),
        host.clone(),
        &CancellationToken::new(),
    );
    let fake = Arc::new(FakeTelegram::default());
    let tg = parts.channel(fake.clone());
    let chat = ChatRef {
        chat: "4242".into(),
    };

    // On, as `alexia-hub localonly on` writes it.
    commands::set_local_only(&store, true).unwrap();
    parts.sync(true).await;
    held(greet(&host, "net").await, "net");
    greet(&host, "calm").await.unwrap();
    // Nothing is read; nothing but the one message is sent, and after it nothing at all.
    let read = tokio::time::timeout(
        Duration::from_millis(500),
        tg.next(CancellationToken::new()),
    )
    .await;
    assert!(read.is_err(), "a paused Telegram must not read");
    assert!(tg.send(&chat, &say("hello")).await.is_err());
    let f = &fake;
    eventually("the local-only message", || async move {
        f.sent()
            .iter()
            .any(|(c, t)| c == "4242" && t == commands::LOCAL_ONLY_ON)
    })
    .await;
    assert!(tg.send(&chat, &say(commands::LOCAL_ONLY_ON)).await.is_err());
    assert_eq!(fake.sent().len(), 1, "{:?}", fake.sent());

    // (G-02) Off releases local-only's holds only: a game's hold on "calm" stays.
    host.hold(&[id("calm")]).await;
    commands::set_local_only(&store, false).unwrap();
    parts.sync(true).await;
    greet(&host, "net").await.unwrap();
    held(greet(&host, "calm").await, "calm while the game runs");
    host.release();
    greet(&host, "calm").await.unwrap();
    tg.send(&chat, &say("hello")).await.unwrap();
    assert_eq!(fake.sent().last().unwrap().1, "hello");

    // Typed in Telegram: the reply is the one message, and the gate shuts behind it.
    commands::set_local_only(&store, true).unwrap();
    parts.sync(true).await;
    tg.send(&chat, &say(commands::LOCAL_ONLY_ON)).await.unwrap();
    assert!(tg.send(&chat, &say("hello")).await.is_err());
    tokio::time::sleep(kill::LAST_WORD + Duration::from_secs(2)).await;
    let ons = fake
        .sent()
        .iter()
        .filter(|(_, t)| t == commands::LOCAL_ONLY_ON)
        .count();
    assert_eq!(ons, 2, "one message per pause: {:?}", fake.sent());
    host.shutdown().await;
}

#[tokio::test]
async fn guest_add_code_shown_once_and_claimable() {
    let store = Store::open_in_memory().unwrap();
    // (G-03) Not before the hub has named the chat channel guests join on.
    assert_eq!(
        commands::guest_add(&store, "Sam", now_ms()),
        Err(commands::NO_CHAT_CHANNEL.to_string())
    );
    commands::set_chat_channel(&store, alexia_gateway::CHAT_CHANNEL).unwrap();
    let said = commands::guest_add(&store, "Sam", now_ms()).unwrap();
    let first = said.lines().next().unwrap();
    assert!(first.starts_with("Ask Sam to send this to"), "{said}");
    let code = first.rsplit(' ').next().unwrap().to_owned();
    assert_eq!(code.len(), 8, "{said}");
    // Shown once: never in the list, never kept.
    let list = commands::guest_list(&store).unwrap();
    assert!(list.contains("Sam") && !list.contains(&code), "{list}");
    // Two adds never share a code.
    let other = commands::guest_add(&store, "Pat", now_ms()).unwrap();
    assert!(!other.contains(&code));

    let hash = commands::guest_code_hash(&code);
    let g = store
        .guest_claim("telegram", &hash, "77")
        .unwrap()
        .expect("the code claims Sam");
    assert_eq!((g.name.as_str(), g.chat.as_deref()), ("Sam", Some("77")));
    assert!(
        store
            .guest_claim("telegram", &hash, "78")
            .unwrap()
            .is_none(),
        "spent"
    );
    assert!(commands::guest_list(&store).unwrap().contains("joined"));
    let removed = commands::guest_remove(&store, &g.id.to_string(), now_ms()).unwrap();
    assert_eq!(removed, format!("Guest #{} removed.", g.id));
    assert!(store.guest_of("telegram", "77").unwrap().is_none());
}
