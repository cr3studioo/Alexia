// SPDX-License-Identifier: AGPL-3.0-only
//! (P4-40, HB-11) The Mac's fallback turns come home, over a real mesh: an ephemeral hub node
//! whose host dials through `MeshDial`, and an ephemeral limb node whose `accept_links` answers
//! each link with a small MCP server written here that has the three hidden fallback tools.
//! Real time; every wait is bounded by `WAIT`.

use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alexia_core::bus::RunOutcome;
use alexia_core::{Bus, Event, Origin, RunId};
use alexia_gateway::owner_session;
use alexia_mcp::{EventSink, HostConfig, McpHost, NoUpcalls, Timings};
use alexia_mesh::link::Link;
use alexia_mesh::node::{Node, NodeConfig};
use alexia_mesh::{Role, KEYCHAIN_HUB, KEYCHAIN_LIMB};
use alexia_store::{
    now_ms, Content, DeviceRow, Layout, MessageBody, Part, Role as Speaker, SessionId, Store,
};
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
#[path = "../src/fallback.rs"]
mod fallback;
#[allow(dead_code)]
#[path = "../src/kill.rs"]
mod kill;

/// Generous: a loaded Windows machine dialling over loopback.
const WAIT: Duration = Duration::from_secs(90);
/// The Mac, as the hub's store calls it.
const MAC: &str = "mac";
const HUB_ROW: &str = "home-pc";
const CHAT: &str = "4242";

// ---- the limb's side: the three hidden tools ----

/// What the Mac holds and was asked.
struct Limb {
    /// The hub's store, to see what was already appended when an ack arrived.
    hub: Arc<Store>,
    /// The Mac's fallback turns: {id, chat, role, text, at}.
    turns: Mutex<Vec<Value>>,
    acked: Mutex<i64>,
    /// How many hub messages existed at each `fallback.ack`, with its `up_to_id`.
    acks: Mutex<Vec<(i64, usize)>>,
    /// The arguments of each `fallback.context`.
    contexts: Mutex<Vec<Value>>,
    /// An ack that fails: the hub crashed between the append and the ack.
    fail_ack: AtomicBool,
    /// The hub's switch as the Mac keeps it (as `alexia_limb::fallback::set_switch` does): a
    /// push without a key leaves it as it was.
    switch: Mutex<Map<String, Value>>,
    /// What the Mac saw, in order: "killed" when a push said so, "closed" when a link ended.
    seen: Mutex<Vec<&'static str>>,
}

impl Limb {
    fn add(&self, id: i64, role: &str, text: &str) {
        self.turns.lock().unwrap().push(json!({
            "id": id, "chat": CHAT, "role": role, "text": text, "at": 1_000 + id
        }));
    }

    fn messages(&self) -> usize {
        self.hub
            .sessions()
            .unwrap()
            .iter()
            .map(|s| self.hub.history(s.id, None).unwrap().len())
            .sum()
    }

    fn call(&self, name: &str, args: &Value) -> Result<Value, String> {
        match name {
            "fallback.turns" => {
                let floor = args["after_id"]
                    .as_i64()
                    .unwrap_or(0)
                    .max(*self.acked.lock().unwrap());
                let mut listed: Vec<Value> = self
                    .turns
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|t| t["id"].as_i64().unwrap() > floor)
                    .cloned()
                    .collect();
                // The real limb lists oldest first, by its own id.
                listed.sort_by_key(|t| t["id"].as_i64().unwrap());
                Ok(json!({ "turns": listed }))
            }
            "fallback.ack" => {
                let up_to = args["up_to_id"].as_i64().ok_or("needs up_to_id")?;
                self.acks.lock().unwrap().push((up_to, self.messages()));
                if self.fail_ack.load(Ordering::SeqCst) {
                    return Err("the Mac did not take the ack".into());
                }
                let mut acked = self.acked.lock().unwrap();
                *acked = (*acked).max(up_to);
                Ok(json!({}))
            }
            "fallback.context" => {
                self.contexts.lock().unwrap().push(args.clone());
                for key in ["killed", "local_only"] {
                    if let Some(on) = args[key].as_bool() {
                        self.switch.lock().unwrap().insert(key.into(), json!(on));
                    }
                }
                if args["killed"] == json!(true) {
                    self.seen.lock().unwrap().push("killed");
                }
                Ok(json!({ "kept": 0 }))
            }
            other => Err(format!("no tool {other}")),
        }
    }
}

fn tools() -> Value {
    json!([
        { "name": "fallback.context", "description": "Context.", "inputSchema": { "type": "object" } },
        { "name": "fallback.turns", "description": "Turns.", "inputSchema": { "type": "object" } },
        { "name": "fallback.ack", "description": "Ack.", "inputSchema": { "type": "object" } }
    ])
}

/// Answers the hub's JSON-RPC requests on `link` until it closes. Notifications are dropped.
fn serve_link(link: Link, limb: Arc<Limb>) {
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
                    "serverInfo": { "name": "fake-mac", "version": "0.0.0" },
                    "capabilities": { "tools": {} }
                }}),
                "ping" => json!({ "result": {} }),
                "tools/list" => json!({ "result": { "tools": tools() } }),
                "tools/call" => {
                    let name = msg["params"]["name"].as_str().unwrap_or("");
                    match limb.call(name, &msg["params"]["arguments"]) {
                        Ok(body) => json!({ "result": {
                            "content": [{ "type": "text", "text": body.to_string() }],
                            "structuredContent": body
                        }}),
                        Err(why) => json!({ "result": {
                            "content": [{ "type": "text", "text": why }],
                            "isError": true
                        }}),
                    }
                }
                _ => json!({ "error": { "code": -32601, "message": "Method not found" } }),
            };
            reply["jsonrpc"] = json!("2.0");
            reply["id"] = id;
            if tx.send(reply.to_string()).await.is_err() {
                break;
            }
        }
        limb.seen.lock().unwrap().push("closed");
    });
}

// ---- harness ----

/// A test's temp folder, removed when the test ends.
struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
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

struct Env {
    hub: Arc<Node>,
    limb: Arc<Node>,
    store: Arc<Store>,
    host: McpHost,
    bus: Bus,
    fake: Arc<Limb>,
    fallback: Arc<fallback::Fallback>,
    tracker: TaskTracker,
    cancel: CancellationToken,
    /// Last, so the folder goes once the plugins have.
    _root: Root,
}

/// Two nodes that know each other, the Mac paired at boot, and its fallback tools reachable.
async fn env(tag: &str) -> Env {
    let root =
        std::env::temp_dir().join(format!("alexia-hub-fallback-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let root = Root(root);
    let store = Arc::new(Store::open_in_memory().unwrap());
    let limb_store = Arc::new(Store::open_in_memory().unwrap());
    let hub = start_node(Role::Hub, store.clone()).await;
    let limb = start_node(Role::Limb, limb_store.clone()).await;
    let (limb_hints, hub_hints) = (loopback_hints(&limb).await, loopback_hints(&hub).await);
    let mac = row(MAC, &limb.endpoint().0, "limb", limb_hints);
    limb_store
        .device_put(&row(HUB_ROW, &hub.endpoint().0, "hub", hub_hints))
        .unwrap();
    limb.sync_allowlist().await.unwrap();
    let fake = Arc::new(Limb {
        hub: store.clone(),
        turns: Mutex::new(vec![]),
        acked: Mutex::new(0),
        acks: Mutex::new(vec![]),
        contexts: Mutex::new(vec![]),
        fail_ack: AtomicBool::new(false),
        switch: Mutex::default(),
        seen: Mutex::default(),
    });
    {
        let fake = fake.clone();
        limb.accept_links(move |_hub, link| serve_link(link, fake.clone()))
            .await
            .expect("the limb serves links");
    }
    store.device_put(&mac).unwrap();
    hub.sync_allowlist().await.unwrap();

    let dial = devices::MeshDial::new(store.clone(), devices::DIAL_WITHIN);
    let cfg = HostConfig {
        layout: Layout::new(root.0.join("hub")),
        plugin_dirs: vec![root.0.join("plugins")],
        node: PathBuf::from("node"),
        timings: Timings {
            start_ms: 60_000,
            ..Timings::default()
        },
        dial: Some(dial.clone()),
    };
    let sink: EventSink = Arc::new(|_| {});
    let host = McpHost::new(cfg, store.clone(), Arc::new(NoUpcalls), sink);
    let bus = Bus::new(1024);
    let mesh = devices::Mesh::with_node(hub.clone(), &store, &host, &dial).await;
    host.start(&mesh.enabled(&[])).await.unwrap();
    let fallback = fallback::Fallback::new(host.clone(), store.clone(), bus.clone());
    let env = Env {
        hub,
        limb,
        store,
        host,
        bus,
        fake,
        fallback,
        tracker: TaskTracker::new(),
        cancel: CancellationToken::new(),
        _root: root,
    };
    env.online().await;
    env
}

impl Env {
    /// Until the Mac's fallback tools are listed (it is online and its server is running).
    async fn online(&self) {
        let host = &self.host;
        eventually("the Mac's tools", || async move {
            host.tools()
                .await
                .iter()
                .any(|t| t.plugin.0 == MAC && t.tool.name == "fallback.turns")
        })
        .await;
    }

    /// The owner conversation's (role, text) pairs, oldest first.
    fn conversation(&self) -> Vec<(Speaker, String)> {
        let Ok(session) = owner_session(&self.store) else {
            return vec![];
        };
        self.store
            .history(session, None)
            .unwrap()
            .into_iter()
            .map(|m| (m.role, m.body.content.text()))
            .collect()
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

/// Every `Event::Say` text waiting on `events`.
fn said(events: &mut broadcast::Receiver<Arc<Event>>) -> Vec<String> {
    let mut out = vec![];
    while let Ok(e) = events.try_recv() {
        if let Event::Say { text, .. } = &*e {
            out.push(text.clone());
        }
    }
    out
}

fn body(content: Content) -> MessageBody {
    MessageBody {
        content,
        calls: None,
        call_id: None,
        provider: None,
        notes: None,
        bad: None,
        stopped: None,
        typed: None,
        extra: Map::new(),
    }
}

// ---- the tests ----

#[tokio::test]
async fn turns_appended_in_order() {
    let env = env("order").await;
    // The Mac's ids mean nothing here: they are not 1, 2, 3 and not in the order listed.
    env.fake.add(70, "user", "second question");
    env.fake.add(31, "user", "first question");
    env.fake.add(32, "assistant", "first answer");
    env.fake.add(71, "assistant", "second answer");

    let answers = env.fallback.sync(MAC).await;

    assert_eq!(answers, 2);
    assert_eq!(
        env.conversation(),
        vec![
            (Speaker::User, "first question".to_string()),
            (Speaker::Assistant, "first answer".to_string()),
            (Speaker::User, "second question".to_string()),
            (Speaker::Assistant, "second answer".to_string()),
        ]
    );
    env.done().await;
}

#[tokio::test]
async fn second_sync_appends_nothing() {
    let env = env("second").await;
    env.fake.add(1, "user", "hello");
    env.fake.add(2, "assistant", "hi");

    assert_eq!(env.fallback.sync(MAC).await, 1);
    let after_first = env.conversation();
    assert_eq!(after_first.len(), 2);

    assert_eq!(env.fallback.sync(MAC).await, 0);
    assert_eq!(env.conversation(), after_first);
    env.done().await;
}

#[tokio::test]
async fn ack_after_append() {
    let env = env("ack").await;
    env.fake.add(5, "user", "q");
    env.fake.add(9, "assistant", "a");

    env.fallback.sync(MAC).await;

    let acks = env.fake.acks.lock().unwrap().clone();
    // One ack, up to the newest turn, and by then both turns were already in the conversation.
    assert_eq!(acks, vec![(9, 2)], "(up_to_id, hub messages at the ack)");
    assert_eq!(*env.fake.acked.lock().unwrap(), 9);
    env.done().await;
}

#[tokio::test]
async fn crash_between_append_and_ack_is_safe() {
    let env = env("crash").await;
    env.fake.add(1, "user", "q");
    env.fake.add(2, "assistant", "a");
    env.fake.fail_ack.store(true, Ordering::SeqCst);

    // The turns are in, the ack did not get through: the Mac still lists them.
    env.fallback.sync(MAC).await;
    assert_eq!(env.conversation().len(), 2);
    assert_eq!(*env.fake.acked.lock().unwrap(), 0);

    // The retry sees them again, appends nothing, and the ack lands.
    env.fake.fail_ack.store(false, Ordering::SeqCst);
    assert_eq!(env.fallback.sync(MAC).await, 0);
    assert_eq!(env.conversation().len(), 2, "no duplicate on retry");
    assert_eq!(*env.fake.acked.lock().unwrap(), 2);
    env.done().await;
}

#[tokio::test]
async fn context_pushed_after_run() {
    let env = env("context").await;
    // The owner's Telegram chat, with more than 50 messages and one with an attachment.
    let session: SessionId = env.store.channel_session("telegram", CHAT).unwrap();
    for i in 0..60 {
        env.store
            .append(
                session,
                Speaker::User,
                None,
                &body(Content::Text(format!("m{i}"))),
            )
            .unwrap();
    }
    env.store
        .append(
            session,
            Speaker::User,
            None,
            &body(Content::Parts(vec![
                Part::Text {
                    text: "look".into(),
                },
                Part::Image {
                    url: "data:image/png;base64,AAAA".into(),
                },
            ])),
        )
        .unwrap();
    // A long interval: only the run's end may push.
    env.fallback
        .attach(&env.tracker, &env.cancel, Duration::from_secs(3600));
    let origin = Origin::Channel {
        channel: "telegram".into(),
        chat: CHAT.into(),
    };
    let run = RunId("run-1".into());
    env.bus.publish(Event::RunStarted {
        at: now_ms(),
        run: run.clone(),
        session,
        origin,
    });
    assert!(env.fake.contexts.lock().unwrap().is_empty());
    env.bus.publish(Event::RunEnded {
        at: now_ms(),
        run,
        outcome: RunOutcome::Done,
    });

    let fake = env.fake.clone();
    eventually("the context", || {
        let fake = fake.clone();
        async move { !fake.contexts.lock().unwrap().is_empty() }
    })
    .await;
    let pushed = env.fake.contexts.lock().unwrap()[0].clone();
    assert_eq!(pushed["chat"], CHAT);
    let messages = pushed["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 50);
    assert_eq!(messages[49]["text"], "look\n[file]");
    assert_eq!(messages[48]["text"], "m59");
    assert_eq!(messages[0]["text"], "m11");
    assert!(messages.iter().all(|m| m["role"] == "user"));
    // G-01: every push says the switch too.
    assert_eq!(pushed["killed"], json!(false));
    assert_eq!(pushed["local_only"], json!(false));
    env.done().await;
}

/// G-01: a kill or local-only reaches the Mac at once, with no chat and no run behind it, and
/// so does clearing it.
#[tokio::test]
async fn switch_pushed_when_it_changes() {
    use alexia_core::commands;
    let env = env("switch").await;
    env.fallback
        .attach(&env.tracker, &env.cancel, Duration::from_secs(3600));
    let pushed = |n: usize| {
        let fake = env.fake.clone();
        async move {
            eventually("a switch push", || {
                let fake = fake.clone();
                async move { fake.contexts.lock().unwrap().len() >= n }
            })
            .await;
            fake.contexts.lock().unwrap()[n - 1].clone()
        }
    };
    // Let the watch take its first look (this runtime is single-threaded).
    tokio::time::sleep(Duration::from_millis(500)).await;
    // Written by another process: only the hub's look sees it.
    commands::set_killed(&env.store, "pc", now_ms()).unwrap();
    let p = pushed(1).await;
    assert_eq!(
        (p["killed"].clone(), p["local_only"].clone()),
        (json!(true), json!(false))
    );
    assert!(p.get("chat").is_none(), "no owner chat yet: {p}");
    commands::clear_killed(&env.store).unwrap();
    commands::set_local_only(&env.store, true).unwrap();
    let p = pushed(2).await;
    assert_eq!(p["killed"], json!(false));
    let mut last = p;
    if last["local_only"] != json!(true) {
        // The two writes fell in two looks.
        last = pushed(3).await;
    }
    assert_eq!(last["local_only"], json!(true));
    let n = env.fake.contexts.lock().unwrap().len();
    commands::set_local_only(&env.store, false).unwrap();
    let p = pushed(n + 1).await;
    assert_eq!(
        (p["killed"].clone(), p["local_only"].clone()),
        (json!(false), json!(false))
    );
    env.done().await;
}

#[tokio::test]
async fn say_only_when_something_synced() {
    let env = env("say").await;
    let mut events = env.bus.subscribe();

    // Nothing to collect: nothing is said.
    assert_eq!(env.fallback.sync(MAC).await, 0);
    assert!(said(&mut events).is_empty());

    // The Mac answered two messages while the PC was off; the limb coming online brings them.
    env.fake.add(1, "user", "q1");
    env.fake.add(2, "assistant", "a1");
    env.fake.add(3, "user", "q2");
    env.fake.add(4, "assistant", "a2");
    env.fallback
        .attach(&env.tracker, &env.cancel, Duration::from_secs(3600));
    env.bus.publish(Event::PeerOnline {
        at: now_ms(),
        peer: MAC.into(),
    });
    let store = env.store.clone();
    eventually("the turns to arrive", || {
        let store = store.clone();
        async move {
            owner_session(&store)
                .and_then(|s| store.history(s, None))
                .is_ok_and(|h| h.len() == 4)
        }
    })
    .await;
    // The Say follows the append; wait for it.
    let mut all = vec![];
    let end = tokio::time::Instant::now() + WAIT;
    while all.is_empty() {
        assert!(tokio::time::Instant::now() < end, "no Say arrived");
        tokio::time::sleep(Duration::from_millis(100)).await;
        all.extend(said(&mut events));
    }
    assert_eq!(
        all,
        vec!["While the PC was off I answered 2 messages from the Mac. \
             They're in your conversation now."
            .to_string()]
    );

    // Coming online again with everything collected says nothing more.
    env.bus.publish(Event::PeerOnline {
        at: now_ms(),
        peer: MAC.into(),
    });
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(said(&mut events).is_empty());
    env.done().await;
}

/// (G-03, CEO #30, SECURITY) Core's `/kill` holds all but the device servers; the hub's switch
/// tells the Mac it is killed and only then holds the Mac's server, which closes its link. The
/// Mac keeps `killed` although the link is gone, so its fallback stays off if the PC is then
/// switched off. No `Fallback` runs here: only the switch can tell the Mac.
#[tokio::test]
async fn core_kill_reaches_the_mac_before_its_link_closes() {
    use alexia_core::commands;
    let env = env("kill-race").await;
    let parts = kill::Parts::new(
        env.store.clone(),
        env.bus.clone(),
        env.host.clone(),
        &env.cancel,
    );
    parts.spawn(&env.tracker, env.cancel.clone());
    // Let the switch take its first look (this runtime is single-threaded).
    tokio::time::sleep(Duration::from_millis(500)).await;

    // Core's `/kill`, its own steps.
    env.fake.seen.lock().unwrap().clear();
    commands::kill_switch(&env.store, &env.bus, &env.host, "window")
        .await
        .unwrap();
    let fake = env.fake.clone();
    eventually("the Mac's link closed", || {
        let fake = fake.clone();
        async move { fake.seen.lock().unwrap().contains(&"closed") }
    })
    .await;
    assert_eq!(
        env.fake.switch.lock().unwrap().get("killed"),
        Some(&json!(true)),
        "the Mac keeps killed"
    );
    let seen = env.fake.seen.lock().unwrap().clone();
    assert_eq!(
        seen.first(),
        Some(&"killed"),
        "told before the link closed: {seen:?}"
    );
    // And the Mac's server is held for the kill: a call to it is refused.
    let mac = alexia_mcp::PluginId(MAC.into());
    let call = env
        .host
        .call_tool(
            &mac,
            "fallback.turns",
            Map::new(),
            alexia_mcp::CallCtx::default(),
        )
        .await;
    assert!(call.is_err(), "the Mac's server is held");
    env.done().await;
}

/// (G-03) The same through the hub's own kill (a limb's kill operation, `alexia-hub kill`).
#[tokio::test]
async fn hub_kill_reaches_the_mac_before_its_link_closes() {
    let env = env("kill-hub").await;
    let parts = kill::Parts::new(
        env.store.clone(),
        env.bus.clone(),
        env.host.clone(),
        &env.cancel,
    );
    env.fake.seen.lock().unwrap().clear();
    kill::kill(&parts, "device").await;
    let fake = env.fake.clone();
    eventually("the Mac's link closed", || {
        let fake = fake.clone();
        async move { fake.seen.lock().unwrap().contains(&"closed") }
    })
    .await;
    assert_eq!(
        env.fake.switch.lock().unwrap().get("killed"),
        Some(&json!(true))
    );
    let seen = env.fake.seen.lock().unwrap().clone();
    assert_eq!(
        seen.first(),
        Some(&"killed"),
        "told before the link closed: {seen:?}"
    );
    env.done().await;
}
