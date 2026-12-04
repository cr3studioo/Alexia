// SPDX-License-Identifier: AGPL-3.0-only
//! (P7-06) Plugin channels found, wired and paired. `McpChat`'s mapping and `Bridges::sync` run
//! against a recorded fake host (no fixture binds `chat.*`); `alexia-hub pair` runs as the owner
//! runs it, with a tiny Node MCP server as the plugin (the same one tests/cli_p3.rs uses).
//! No service in these tests is real: "parrot", "magpie" and "wren" are made up.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alexia_core::{Bus, Event};
use alexia_gateway::bridge::{BridgeIn, BridgeOut, ChatPlugin, PluginChannel, RESERVED};
use alexia_gateway::{Channel, ChannelSet, ChatRef, Error, Outbound};
use alexia_mcp::types::{CallToolResult, Tool};
use alexia_mcp::{
    CallCtx, CallError, HostedTool, PluginEvent, PluginId, PluginState, PluginStatus, StopReason,
};
use alexia_store::{now_ms, Content, DeviceRow, Layout, Store};
use base64::Engine;
use serde_json::{json, Map, Value};
use tokio_util::sync::CancellationToken;

// The binary's own module, compiled into this test (a bin crate has no library to import).
#[allow(dead_code)]
#[path = "../src/bridges.rs"]
mod bridges;

use bridges::{Bridges, ChatHost, McpChat, MAX_PART};

/// Generous: a loaded Windows machine.
const WAIT: Duration = Duration::from_secs(30);

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// One recorded call: (plugin, tool, arguments).
type Call = (String, String, Value);

/// The host as `McpChat` and `Bridges` see it: a tool list that tests change, and an answer per
/// tool name (an empty result when none is set). Records every call.
#[derive(Default)]
struct Fake {
    tools: Mutex<Vec<HostedTool>>,
    plugins: Mutex<Vec<PluginStatus>>,
    answers: Mutex<HashMap<String, CallToolResult>>,
    calls: Mutex<Vec<Call>>,
}

impl Fake {
    fn set_tools(&self, tools: Vec<HostedTool>) {
        *self.tools.lock().unwrap() = tools;
    }

    fn answer(&self, tool: &str, r: CallToolResult) {
        self.answers.lock().unwrap().insert(tool.to_owned(), r);
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl ChatHost for Fake {
    async fn tools(&self) -> Vec<HostedTool> {
        self.tools.lock().unwrap().clone()
    }

    fn plugins(&self) -> Vec<PluginStatus> {
        self.plugins.lock().unwrap().clone()
    }

    async fn call_tool(
        &self,
        plugin: &PluginId,
        name: &str,
        args: Map<String, Value>,
        _ctx: CallCtx,
    ) -> Result<CallToolResult, CallError> {
        self.calls
            .lock()
            .unwrap()
            .push((plugin.0.clone(), name.to_owned(), Value::Object(args)));
        Ok(self
            .answers
            .lock()
            .unwrap()
            .get(name)
            .cloned()
            .unwrap_or_else(|| structured(json!({}))))
    }
}

fn structured(v: Value) -> CallToolResult {
    serde_json::from_value(json!({ "content": [], "structuredContent": v })).unwrap()
}

/// A tool of `plugin` named `name`, providing `caps`; `service` goes in its `_meta`.
fn tool(
    plugin: &str,
    name: &str,
    caps: &[&str],
    service: Option<&str>,
    device: Option<&str>,
) -> HostedTool {
    let mut meta = json!({ "alexia/provides": caps });
    if let Some(s) = service {
        meta["alexia/service"] = json!(s);
    }
    let tool: Tool = serde_json::from_value(json!({
        "name": name,
        "inputSchema": { "type": "object" },
        "_meta": meta,
    }))
    .unwrap();
    HostedTool {
        plugin: PluginId(plugin.to_owned()),
        tool,
        provides: caps.iter().map(|c| (*c).to_owned()).collect(),
        hidden: false,
        reviewed: true,
        device: device.map(str::to_owned),
    }
}

/// A plugin's poll and send tools, its poll speaking for `service`.
fn chat_plugin(plugin: &str, service: &str, device: Option<&str>) -> Vec<HostedTool> {
    vec![
        tool(plugin, "poll", &["chat.poll"], Some(service), device),
        tool(plugin, "send", &["chat.send"], None, device),
    ]
}

fn caps(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(c, t)| ((*c).to_owned(), (*t).to_owned()))
        .collect()
}

fn chat(fake: &Arc<Fake>, tools: &[(&str, &str)]) -> McpChat {
    McpChat::new(
        "parrot".into(),
        PluginId("p1".into()),
        caps(tools),
        fake.clone(),
    )
}

const POLL_SEND: [(&str, &str); 2] = [("chat.poll", "poll"), ("chat.send", "send")];

fn scratch(name: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("alexia-hub-bridges-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn store() -> Arc<Store> {
    Arc::new(Store::open_in_memory().unwrap())
}

fn names(channels: &ChannelSet) -> Vec<&'static str> {
    channels.all().iter().map(|c| c.name()).collect()
}

/// kv `_core`/`bridge_code.<service>`, where `alexia-hub pair` reads a channel's code.
fn code(store: &Store, service: &str) -> Option<String> {
    store
        .kv_get("_core", &format!("bridge_code.{service}"))
        .unwrap()
        .and_then(|v| v.as_str().map(str::to_owned))
}

/// Every service with a code in kv, sorted.
fn coded(store: &Store) -> Vec<String> {
    store
        .kv_keys("_core", "bridge_code.")
        .unwrap()
        .into_iter()
        .map(|k| k["bridge_code.".len()..].to_owned())
        .collect()
}

/// Until `f` holds, checking every 50 ms, at most `WAIT`.
async fn until(what: &str, f: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + WAIT;
    while !f() {
        assert!(tokio::time::Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

// ---- McpChat ----

#[tokio::test]
async fn poll_maps_messages_and_decodes_files() {
    let fake = Arc::new(Fake::default());
    fake.answer(
        "poll",
        structured(json!({ "messages": [
            {
                "chat": "c1", "id": "m1", "fromSelf": true, "sender": "Ann", "text": "hi there",
                "files": [{ "name": "a.txt", "mime": "text/plain", "data": b64(b"hello") }],
                "at": 1_700_000_000_000_i64, "replyTo": "m0"
            },
            // Numbers for ids, nothing optional.
            { "chat": 42, "id": 7, "text": "two" },
            // No chat: dropped.
            { "id": "x", "text": "lost" },
        ]})),
    );
    let got = chat(&fake, &POLL_SEND)
        .poll(1234, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        got,
        vec![
            BridgeIn {
                chat: "c1".into(),
                id: "m1".into(),
                from_self: true,
                sender: "Ann".into(),
                text: "hi there".into(),
                files: vec![("a.txt".into(), "text/plain".into(), b"hello".to_vec())],
                at: 1_700_000_000_000,
                reply_to: Some("m0".into()),
            },
            BridgeIn {
                chat: "42".into(),
                id: "7".into(),
                from_self: false,
                sender: String::new(),
                text: "two".into(),
                files: vec![],
                at: 0,
                reply_to: None,
            },
        ]
    );
    assert_eq!(
        fake.calls(),
        vec![("p1".into(), "poll".into(), json!({ "waitMs": 1234 }))]
    );
}

#[tokio::test]
async fn oversized_part_dropped() {
    let fake = Arc::new(Fake::default());
    let at_limit = vec![7u8; MAX_PART];
    let over = vec![7u8; MAX_PART + 1];
    fake.answer(
        "poll",
        structured(json!({ "messages": [{
            "chat": "c1", "id": "m1", "text": "files",
            "files": [
                { "name": "big.bin", "mime": "application/octet-stream", "data": b64(&over) },
                { "name": "junk.bin", "mime": "application/octet-stream", "data": "%% not base64 %%" },
                { "name": "ok.bin", "mime": "application/octet-stream", "data": b64(&at_limit) },
                { "name": "small.txt", "mime": "text/plain", "data": b64(b"tiny") },
            ],
        }]})),
    );
    let got = chat(&fake, &POLL_SEND)
        .poll(0, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(got.len(), 1, "the message itself is kept");
    let files: Vec<(&str, usize)> = got[0]
        .files
        .iter()
        .map(|(name, _, bytes)| (name.as_str(), bytes.len()))
        .collect();
    assert_eq!(files, vec![("ok.bin", MAX_PART), ("small.txt", 4)]);
}

#[tokio::test]
async fn send_maps_arguments() {
    let fake = Arc::new(Fake::default());
    fake.answer("send", structured(json!({ "id": "s9" })));
    let c = chat(&fake, &POLL_SEND);
    let out = BridgeOut {
        text: "hey".into(),
        files: vec![("r.pdf".into(), "application/pdf".into(), b"PDF".to_vec())],
        voice: true,
        reply_to: Some("m1".into()),
    };
    assert_eq!(c.send("c1", &out).await.unwrap(), "s9");
    let plain = BridgeOut {
        text: "plain".into(),
        files: vec![],
        voice: false,
        reply_to: None,
    };
    assert_eq!(c.send("c2", &plain).await.unwrap(), "s9");
    assert_eq!(
        fake.calls(),
        vec![
            (
                "p1".into(),
                "send".into(),
                json!({
                    "chat": "c1",
                    "text": "hey",
                    "files": [{ "name": "r.pdf", "mime": "application/pdf", "data": "UERG" }],
                    "voice": true,
                    "replyTo": "m1",
                })
            ),
            (
                "p1".into(),
                "send".into(),
                json!({ "chat": "c2", "text": "plain", "files": [], "voice": false })
            ),
        ]
    );
    // An answer without an id is an error, not an empty id.
    fake.answer("send", structured(json!({})));
    assert!(matches!(c.send("c1", &plain).await, Err(Error::Service(_))));
}

#[tokio::test]
async fn missing_edit_is_false() {
    let fake = Arc::new(Fake::default());
    let c = chat(&fake, &POLL_SEND);
    assert!(!c.edit("c1", "m1", "new").await.unwrap());
    assert!(!c.react("c1", "m1", "👍").await.unwrap());
    c.typing("c1").await.unwrap();
    assert!(fake.calls().is_empty(), "{:?}", fake.calls());

    // With the tools, each is called with its arguments.
    let c = chat(
        &fake,
        &[
            ("chat.poll", "poll"),
            ("chat.send", "send"),
            ("chat.edit", "edit"),
            ("chat.react", "react"),
            ("chat.typing", "typing"),
        ],
    );
    assert!(c.edit("c1", "m1", "new").await.unwrap());
    assert!(c.react("c1", "m1", "👍").await.unwrap());
    c.typing("c1").await.unwrap();
    assert_eq!(
        fake.calls(),
        vec![
            (
                "p1".into(),
                "edit".into(),
                json!({ "chat": "c1", "id": "m1", "text": "new" })
            ),
            (
                "p1".into(),
                "react".into(),
                json!({ "chat": "c1", "id": "m1", "emoji": "👍" })
            ),
            ("p1".into(), "typing".into(), json!({ "chat": "c1" })),
        ]
    );
}

#[tokio::test]
async fn is_error_is_service_error() {
    let fake = Arc::new(Fake::default());
    let refused: CallToolResult = serde_json::from_value(json!({
        "content": [
            { "type": "image", "data": "", "mimeType": "image/png" },
            { "type": "text", "text": "That chat isn't yours." },
            { "type": "text", "text": "A second block." },
        ],
        "isError": true,
    }))
    .unwrap();
    fake.answer("send", refused.clone());
    fake.answer("poll", refused);
    let c = chat(&fake, &POLL_SEND);
    let out = BridgeOut {
        text: "hi".into(),
        files: vec![],
        voice: false,
        reply_to: None,
    };
    match c.send("c9", &out).await {
        Err(Error::Service(s)) => assert_eq!(s, "That chat isn't yours."),
        other => panic!("{other:?}"),
    }
    match c.poll(0, CancellationToken::new()).await {
        Err(Error::Service(s)) => assert_eq!(s, "That chat isn't yours."),
        other => panic!("{other:?}"),
    }
}

/// P7-05's adapter drops an echo only by its id. A service on the owner's own account that hands
/// her reply back under a new id must not have it heard as the owner (she would answer herself,
/// forever): through the real `PluginChannel`, the echo is dropped once and the owner's next
/// words are heard.
#[tokio::test]
async fn self_echo_with_new_id_is_not_heard() {
    let fake = Arc::new(Fake::default());
    fake.answer("send", structured(json!({ "id": "s1" })));
    let store = store();
    store
        .kv_set("_core", "bridge_owners.parrot", &json!(["c1"]))
        .unwrap();
    store
        .kv_set("_core", "bridge_self.parrot", &json!(true))
        .unwrap();
    let cache = scratch("echo");
    let channel =
        PluginChannel::new(Arc::new(chat(&fake, &POLL_SEND)), store, cache.clone()).unwrap();
    let reply = Outbound {
        text: "Done, see you at six.".into(),
        files: vec![],
        voice: false,
    };
    let sent = channel
        .send(&ChatRef { chat: "c1".into() }, &reply)
        .await
        .unwrap();
    assert_eq!(sent.id, "s1");

    let batch = json!({ "messages": [
        { "chat": "c1", "id": "e1", "fromSelf": true, "text": "Done, see you at six." },
        { "chat": "c1", "id": "m2", "fromSelf": true, "text": "thanks" },
    ]});
    fake.answer("poll", structured(batch));
    let texts = |got: Vec<alexia_gateway::Inbound>| -> Vec<Content> {
        got.into_iter().map(|i| i.content).collect()
    };
    let got = tokio::time::timeout(WAIT, channel.next(CancellationToken::new()))
        .await
        .expect("a poll in time")
        .unwrap();
    assert_eq!(texts(got), vec![Content::Text("thanks".into())]);

    // Each sent message is matched once: the same words again are the owner's.
    let got = tokio::time::timeout(WAIT, channel.next(CancellationToken::new()))
        .await
        .expect("a poll in time")
        .unwrap();
    assert_eq!(
        texts(got),
        vec![
            Content::Text("Done, see you at six.".into()),
            Content::Text("thanks".into()),
        ]
    );
    let _ = std::fs::remove_dir_all(&cache);
}

// ---- Bridges ----

struct Rig {
    b: Arc<Bridges>,
    channels: ChannelSet,
    store: Arc<Store>,
    cache: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.cache);
    }
}

fn rig(fake: &Arc<Fake>, name: &str) -> Rig {
    let (channels, store, cache) = (ChannelSet::new(), store(), scratch(name));
    let b = Bridges::over(fake.clone(), store.clone(), cache.clone(), channels.clone());
    Rig {
        b,
        channels,
        store,
        cache,
    }
}

#[tokio::test]
async fn sync_adds_and_removes_channels() {
    let fake = Arc::new(Fake::default());
    let mut tools = chat_plugin("p1", "parrot", None);
    tools.extend(chat_plugin("mac-1", "magpie", Some("mac-1")));
    // Not a chat plugin.
    tools.push(tool("p3", "greet", &["demo.greet"], None, None));
    fake.set_tools(tools.clone());
    let rig = rig(&fake, "sync");
    let (b, channels, store) = (&rig.b, &rig.channels, &rig.store);

    b.sync().await;
    let mut got = names(channels);
    got.sort_unstable();
    assert_eq!(got, vec!["magpie", "parrot"]);
    assert_eq!(coded(store), vec!["magpie", "parrot"]);
    let parrot = code(store, "parrot").unwrap();
    // Unchanged tools: the same channels, not made again.
    let before = channels.all();
    b.sync().await;
    let after = channels.all();
    assert_eq!(before.len(), after.len());
    assert!(before.iter().zip(&after).all(|(x, y)| Arc::ptr_eq(x, y)));

    // Driven by the bus from here.
    let bus = Bus::new(64);
    let cancel = CancellationToken::new();
    let task = tokio::spawn(b.clone().run(bus.clone(), cancel.clone()));

    // The Mac goes away: its channel goes, the PC's stays (the host may still list it, cached).
    // Sent until seen, as `run` subscribes on its own task.
    until("the Mac's channel leaves", || {
        bus.publish(Event::PeerOffline {
            at: now_ms(),
            peer: "mac-1".into(),
        });
        names(channels) == ["parrot"]
    })
    .await;
    // And comes back.
    bus.publish(Event::PeerOnline {
        at: now_ms(),
        peer: "mac-1".into(),
    });
    until("the Mac's channel returns", || names(channels).len() == 2).await;

    // The PC's plugin is switched off: its tools are no longer listed.
    fake.set_tools(chat_plugin("mac-1", "magpie", Some("mac-1")));
    bus.publish(Event::Plugin(PluginEvent::Stopped {
        plugin: PluginId("p1".into()),
        reason: StopReason::Disabled,
    }));
    until("the switched-off channel leaves", || {
        names(channels) == ["magpie"]
    })
    .await;

    // Back, with an edit tool now: the channel is made again.
    let mut back = chat_plugin("p1", "parrot", None);
    back.push(tool("p1", "edit", &["chat.edit"], None, None));
    back.extend(chat_plugin("mac-1", "magpie", Some("mac-1")));
    fake.set_tools(back);
    bus.publish(Event::Plugin(PluginEvent::ToolsChanged {
        plugin: PluginId("p1".into()),
    }));
    until("the channel is back", || names(channels).len() == 2).await;
    // Made again, it keeps the code the owner may already have.
    assert_eq!(code(store, "parrot"), Some(parrot));

    // The folder is deleted: everything goes.
    fake.set_tools(vec![]);
    bus.publish(Event::Plugin(PluginEvent::Removed {
        plugin: PluginId("p1".into()),
    }));
    until("every bridge leaves", || channels.all().is_empty()).await;

    cancel.cancel();
    tokio::time::timeout(WAIT, task)
        .await
        .expect("run ends on cancel")
        .unwrap();
}

#[tokio::test]
async fn duplicate_service_uses_first() {
    let fake = Arc::new(Fake::default());
    let mut tools = vec![];
    for p in ["p1", "p2"] {
        tools.extend(chat_plugin(p, "parrot", None));
        tools.push(tool(p, "typing", &["chat.typing"], None, None));
    }
    fake.set_tools(tools);
    let rig = rig(&fake, "dupe");
    rig.b.sync().await;
    rig.b.sync().await;
    assert_eq!(names(&rig.channels), vec!["parrot"]);

    // Which plugin it speaks through: a paired chat's typing reaches p1, never p2.
    rig.store
        .kv_set("_core", "bridge_owners.parrot", &json!(["c1"]))
        .unwrap();
    let channel = rig.channels.all().remove(0);
    channel
        .typing(&ChatRef { chat: "c1".into() })
        .await
        .unwrap();
    let typed: Vec<String> = fake
        .calls()
        .into_iter()
        .filter(|(_, name, _)| name == "typing")
        .map(|(p, _, _)| p)
        .collect();
    assert_eq!(typed, vec!["p1".to_owned()]);
}

#[tokio::test]
async fn reserved_service_never_added() {
    let fake = Arc::new(Fake::default());
    let mut tools = vec![];
    for (i, name) in RESERVED.iter().enumerate() {
        tools.extend(chat_plugin(&format!("r{i}"), name, None));
    }
    tools.extend(chat_plugin("bad", "Not A Name", None));
    tools.extend(chat_plugin("ok", "wren", None));
    fake.set_tools(tools);
    let rig = rig(&fake, "reserved");
    rig.b.sync().await;
    assert_eq!(names(&rig.channels), vec!["wren"]);
    assert_eq!(coded(&rig.store), vec!["wren".to_owned()]);
}

/// The running hub mints the code when the channel goes live, so `alexia-hub pair` has one to
/// read without starting a plugin (P7-41).
#[tokio::test]
async fn synced_channel_has_kv_code() {
    let fake = Arc::new(Fake::default());
    fake.set_tools(chat_plugin("p1", "parrot", None));
    let rig = rig(&fake, "kvcode");
    assert_eq!(code(&rig.store, "parrot"), None);
    rig.b.sync().await;
    let got = code(&rig.store, "parrot").expect("sync leaves bridge_code.parrot");
    assert!(
        got.len() == 6 && got.bytes().all(|c| c.is_ascii_digit()),
        "{got}"
    );
    // A second sync of the same channel keeps it.
    rig.b.sync().await;
    assert_eq!(code(&rig.store, "parrot"), Some(got));
}

/// A Mac's chat plugin as the hub sees it: under the Mac's one server id, tools `<plugin>.<tool>`.
fn mac_chat_plugin(mac: &str, plugin: &str, service: &str) -> Vec<HostedTool> {
    let name = |t: &str| format!("{plugin}.{t}");
    vec![
        tool(mac, &name("poll"), &["chat.poll"], Some(service), Some(mac)),
        tool(mac, &name("send"), &["chat.send"], None, Some(mac)),
        tool(mac, &name("edit"), &["chat.edit"], None, Some(mac)),
        tool(mac, &name("typing"), &["chat.typing"], None, Some(mac)),
    ]
}

#[tokio::test]
async fn two_chat_plugins_on_one_mac() {
    let fake = Arc::new(Fake::default());
    let mut tools = mac_chat_plugin("mac-1", "alpha", "parrot");
    tools.extend(mac_chat_plugin("mac-1", "beta", "magpie"));
    fake.set_tools(tools);
    for p in ["alpha", "beta"] {
        fake.answer(&format!("{p}.send"), structured(json!({ "id": "s1" })));
    }
    let rig = rig(&fake, "mac-two");
    rig.b.sync().await;
    let mut got = names(&rig.channels);
    got.sort_unstable();
    assert_eq!(got, vec!["magpie", "parrot"]);

    // Each channel's send, edit and typing reach its own plugin's tools on the Mac.
    for (service, plugin) in [("parrot", "alpha"), ("magpie", "beta")] {
        rig.store
            .kv_set("_core", &format!("bridge_owners.{service}"), &json!(["c1"]))
            .unwrap();
        let channel = rig
            .channels
            .all()
            .into_iter()
            .find(|c| c.name() == service)
            .unwrap();
        let to = ChatRef { chat: "c1".into() };
        channel.typing(&to).await.unwrap();
        let out = Outbound {
            text: "hi".into(),
            files: vec![],
            voice: false,
        };
        let sent = channel.send(&to, &out).await.unwrap();
        channel.edit(&to, &sent, "hello").await.unwrap();
        let (_, last, _) = fake.calls().pop().unwrap();
        assert_eq!(last, format!("{plugin}.edit"));
    }
    let calls: Vec<(String, String)> = fake
        .calls()
        .into_iter()
        .map(|(p, name, _)| (p, name))
        .collect();
    for (p, name) in &calls {
        assert_eq!(p, "mac-1");
        assert!(!name.ends_with(".poll"), "{name}");
    }
    let mut names: Vec<&str> = calls.iter().map(|(_, n)| n.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        vec![
            "alpha.edit",
            "alpha.send",
            "alpha.typing",
            "beta.edit",
            "beta.send",
            "beta.typing"
        ]
    );
}

#[tokio::test]
async fn mac_offline_at_start_gets_no_channel() {
    let fake = Arc::new(Fake::default());
    let mut tools = chat_plugin("p1", "parrot", None);
    tools.extend(mac_chat_plugin("mac-1", "alpha", "magpie"));
    tools.extend(mac_chat_plugin("mac-2", "beta", "wren"));
    fake.set_tools(tools);
    let rig = rig(&fake, "mac-offline");
    // Both Macs are paired; only mac-2 is seen by the hub (the host still lists mac-1's tools).
    for id in ["mac-1", "mac-2"] {
        rig.store
            .device_put(&DeviceRow {
                id: id.into(),
                name: format!("Test {id}"),
                endpoint: format!("endpoint-{id}"),
                role: "limb".into(),
                platform: "macos".into(),
                hello: json!({}),
                hints: json!({}),
                paired_at: now_ms(),
                last_seen: None,
                revoked_at: None,
            })
            .unwrap();
    }
    rig.store
        .kv_set(
            "_core",
            "devices.live",
            &json!({ "mac-2": { "reach": "direct", "plugins": ["beta"] } }),
        )
        .unwrap();

    let bus = Bus::new(64);
    let cancel = CancellationToken::new();
    let task = tokio::spawn(rig.b.clone().run(bus.clone(), cancel.clone()));
    until("the PC's and the online Mac's channels", || {
        names(&rig.channels).len() == 2
    })
    .await;
    let mut got = names(&rig.channels);
    got.sort_unstable();
    assert_eq!(got, vec!["parrot", "wren"]);

    // mac-1 comes online: its channel is added.
    bus.publish(Event::PeerOnline {
        at: now_ms(),
        peer: "mac-1".into(),
    });
    until("the returning Mac's channel", || {
        names(&rig.channels).len() == 3
    })
    .await;

    cancel.cancel();
    tokio::time::timeout(WAIT, task)
        .await
        .expect("run ends on cancel")
        .unwrap();
}

// ---- alexia-hub pair ----

/// A tiny MCP server: lists the tools in `tools.json`; every call gets an empty result.
const SERVER: &str = r#"
const fs = require('fs')
const path = require('path')
const here = path.dirname(process.argv[1])
const tools = JSON.parse(fs.readFileSync(path.join(here, 'tools.json'), 'utf8'))
const send = (m) => process.stdout.write(JSON.stringify(m) + '\n')
const rl = require('readline').createInterface({ input: process.stdin })
rl.on('line', (line) => {
  const m = JSON.parse(line)
  if (m.id === undefined) return
  let result = {}
  if (m.method === 'initialize') {
    result = { protocolVersion: '2025-11-25', serverInfo: { name: 'fake', version: '0' }, capabilities: { tools: {} } }
  } else if (m.method === 'tools/list') {
    result = { tools: tools.map((t) => ({ inputSchema: { type: 'object' }, ...t })) }
  } else if (m.method === 'tools/call') {
    result = { content: [], structuredContent: { messages: [] } }
  }
  send({ jsonrpc: '2.0', id: m.id, result })
})
rl.on('close', () => process.exit(0))
"#;

/// `<root>/plugins/<id>` serving `tools`.
fn node_plugin(root: &std::path::Path, id: &str, provides: &[&str], tools: Value) {
    let dir = root.join("plugins").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = json!({
        "manifest_version": 1,
        "id": id,
        "name": format!("Plugin {id}"),
        "summary": "A plugin that exists for tests.",
        "version": "0.1.0",
        "license": "AGPL-3.0-only",
        "entry": { "run": "node", "args": ["server.cjs"] },
        "alexia_protocol": 2,
        "mcp_protocol": "2025-11-25",
        "provides": provides,
    });
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.join("server.cjs"), SERVER).unwrap();
    std::fs::write(dir.join("tools.json"), tools.to_string()).unwrap();
}

fn pair(root: &std::path::Path) -> Output {
    let (data, plugins) = (root.join("data"), root.join("plugins"));
    std::fs::create_dir_all(&data).unwrap();
    Command::new(env!("CARGO_BIN_EXE_alexia-hub"))
        .arg("pair")
        .env("ALEXIA_V3_DATA", &data)
        .env("ALEXIA_PLUGINS_DIR", &plugins)
        .env("ALEXIA_SECRETS_IN_MEMORY", "1")
        .env_remove("ALEXIA_HUB_STOP_ON_EOF")
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn pair_lists_bridge_codes() {
    let root = scratch("pair");
    let chat_tools = |service: &str| {
        json!([
            { "name": "poll", "_meta": { "alexia/provides": ["chat.poll"], "alexia/service": service } },
            { "name": "send", "_meta": { "alexia/provides": ["chat.send"] } },
        ])
    };
    let both = ["chat.poll", "chat.send"];
    node_plugin(&root, "bridge-one", &both, chat_tools("parrot"));
    // A built-in face's name is never a plugin channel.
    node_plugin(&root, "bridge-two", &both, chat_tools(RESERVED[0]));
    // P7-41: `pair` starts no plugin; it prints the code the running hub stored.
    std::fs::create_dir_all(root.join("data")).unwrap();
    let db = Store::open(&Layout::new(root.join("data")).db()).unwrap();
    db.kv_set("_core", "bridge_code.parrot", &json!("482915"))
        .unwrap();
    drop(db);

    let o = pair(&root);
    let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(o.status.success(), "{stdout}{stderr}");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines, ["parrot\t482915"], "{stdout}{stderr}");

    // The code is kept: the next `pair` shows the same one.
    let again = pair(&root);
    assert!(again.status.success());
    assert_eq!(String::from_utf8_lossy(&again.stdout).trim(), lines[0]);
    let _ = std::fs::remove_dir_all(&root);
}

/// P7-51: every listing is kept in kv `_core`/`tools.live`, so `alexia-hub tools` reads it
/// beside a running hub instead of starting plugins.
#[tokio::test]
async fn sync_writes_tools_live() {
    let fake = Arc::new(Fake::default());
    let mut tools = chat_plugin("p1", "parrot", None);
    let mut fetch = tool("p2", "fetch", &[], None, None);
    fetch.tool.description = Some("Reads a page.".into());
    fetch.tool.annotations =
        Some(serde_json::from_value(json!({ "openWorldHint": true })).unwrap());
    tools.push(fetch);
    fake.set_tools(tools);
    *fake.plugins.lock().unwrap() = vec![PluginStatus {
        id: PluginId("p2".into()),
        name: "P2".into(),
        version: "1.2.3".into(),
        enabled: true,
        state: PluginState::Unhealthy,
        sentence: Some("It stopped answering.".into()),
        provides: vec![],
    }];
    let rig = rig(&fake, "toolslive");
    assert_eq!(
        rig.store.kv_get("_core", bridges::TOOLS_LIVE).unwrap(),
        None
    );
    rig.b.sync().await;
    let live = rig
        .store
        .kv_get("_core", bridges::TOOLS_LIVE)
        .unwrap()
        .expect("no tools.live");
    assert!(live["at"].as_i64().is_some_and(|at| at > 0), "{live}");
    assert_eq!(
        live["tools"],
        json!([
            { "plugin": "p1", "tool": "poll", "description": "", "hidden": false, "openWorld": null },
            { "plugin": "p1", "tool": "send", "description": "", "hidden": false, "openWorld": null },
            { "plugin": "p2", "tool": "fetch", "description": "Reads a page.", "hidden": false,
              "openWorld": true },
        ])
    );
    assert_eq!(
        live["plugins"],
        json!([{ "id": "p2", "state": "unhealthy", "version": "1.2.3", "enabled": true,
                 "sentence": "It stopped answering." }])
    );

    // The next listing replaces it.
    fake.set_tools(chat_plugin("p1", "parrot", None));
    rig.b.sync().await;
    let live = rig
        .store
        .kv_get("_core", bridges::TOOLS_LIVE)
        .unwrap()
        .unwrap();
    assert_eq!(live["tools"].as_array().map(Vec::len), Some(2), "{live}");
}
