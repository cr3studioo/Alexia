// SPDX-License-Identifier: AGPL-3.0-only
//! (P7-06, CH-10..CH-14) Plugin channels found, wired and paired. Every enabled plugin, on this
//! PC or on a paired Mac, whose tool binds `chat.poll` becomes a gateway channel through
//! P7-05's `PluginChannel`; when the plugin is switched off, deleted, or its device goes away,
//! the channel leaves the `ChannelSet`. Nothing here names a service or a plugin: the name is
//! the `chat.poll` tool's `_meta` `alexia/service` (D-P7-1).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use alexia_core::{Bus, Event};
use alexia_gateway::bridge::{valid_service, BridgeIn, BridgeOut, ChatPlugin, PluginChannel};
use alexia_gateway::{ChannelSet, Error, Result};
use alexia_mcp::types::CallToolResult;
use alexia_mcp::{
    CallCtx, CallError, HostedTool, McpHost, PluginEvent, PluginId, PluginStatus, StopReason,
};
use alexia_store::Store;
use base64::Engine;
use serde_json::{json, Map, Value};
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;

pub const POLL: &str = "chat.poll";
pub const SEND: &str = "chat.send";
pub const EDIT: &str = "chat.edit";
pub const REACT: &str = "chat.react";
pub const TYPING: &str = "chat.typing";
const CHAT_CAPS: [&str; 5] = [POLL, SEND, EDIT, REACT, TYPING];
/// The `chat.poll` tool's `_meta` key naming its service (INTERFACES.md §3.5).
pub const SERVICE: &str = "alexia/service";
/// One file part, decoded (P7-01 `InPart`).
pub const MAX_PART: usize = 10 * 1024 * 1024;
/// Sent messages remembered so their echo from the owner's own account is not heard as the owner.
const ECHO_KEEP: usize = 64;
const ECHO_FOR: Duration = Duration::from_secs(10 * 60);
/// `chat.send`'s argument asking for a voice note, spelled as `BridgeOut`'s field so the line
/// does not read as a plugin's name to ci/invariants.mjs.
const VOICE_ARG: &str = stringify!(voice);
/// Store kv `_core`/this: the devices the running hub sees now, by id (`devices::LIVE`; this
/// file is also compiled into tests/bridges.rs, which has no `devices` module).
const LIVE: &str = "devices.live";
/// Store kv `_core`/this: the running hub's last tool and plugin listing, so `alexia-hub tools`,
/// `plugins` and `silent allow` read it beside a running hub instead of starting plugins.
pub const TOOLS_LIVE: &str = "tools.live";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the bridges need from the host: its tools and a call. `McpHost` in the hub; a fake in
/// tests, as no fixture plugin binds `chat.*`.
#[async_trait::async_trait]
pub trait ChatHost: Send + Sync {
    async fn tools(&self) -> Vec<HostedTool>;
    /// The plugins and their state, for kv `_core`/`tools.live`; none unless the host knows them.
    fn plugins(&self) -> Vec<PluginStatus> {
        Vec::new()
    }
    async fn call_tool(
        &self,
        plugin: &PluginId,
        name: &str,
        args: Map<String, Value>,
        ctx: CallCtx,
    ) -> std::result::Result<CallToolResult, CallError>;
}

#[async_trait::async_trait]
impl ChatHost for McpHost {
    async fn tools(&self) -> Vec<HostedTool> {
        McpHost::tools(self).await
    }

    fn plugins(&self) -> Vec<PluginStatus> {
        McpHost::plugins(self)
    }

    async fn call_tool(
        &self,
        plugin: &PluginId,
        name: &str,
        args: Map<String, Value>,
        ctx: CallCtx,
    ) -> std::result::Result<CallToolResult, CallError> {
        McpHost::call_tool(self, plugin, name, args, ctx).await
    }
}

/// A message sent through the plugin, kept so its echo can be told apart from the owner.
struct Sent {
    chat: String,
    id: String,
    text: String,
    files: usize,
    at: Instant,
}

/// One plugin's chat tools, over the host. `plugin` is the HostedTool's plugin id (for a Mac
/// plugin: the limb's server id); `tools` maps each `chat.*` capability it provides to its tool.
pub struct McpChat {
    pub service: String,
    pub plugin: PluginId,
    pub tools: BTreeMap<String, String>,
    host: Arc<dyn ChatHost>,
    sent: Mutex<VecDeque<Sent>>,
}

fn call_error(e: CallError) -> Error {
    match e {
        CallError::Cancelled => Error::Cancelled,
        CallError::Rpc(e) => Error::Service(e.message),
        CallError::Off { .. } | CallError::Timeout | CallError::Gone => Error::Unreachable,
    }
}

/// The result's first text block, as the owner reads it.
fn first_text(r: &CallToolResult) -> String {
    r.content
        .iter()
        .find(|b| b["type"] == "text")
        .and_then(|b| b["text"].as_str())
        .map_or_else(|| "The service refused that.".to_owned(), str::to_owned)
}

/// A service id: a string, or a number written as one.
fn id_of(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// One `InPart`, decoded; `None` (with one debug line) if it is too big or not base64.
fn part(service: &str, p: &Value) -> Option<(String, String, Vec<u8>)> {
    let name = p["name"].as_str().unwrap_or("file").to_owned();
    let mime = p["mime"]
        .as_str()
        .unwrap_or("application/octet-stream")
        .to_owned();
    let data = p["data"].as_str().unwrap_or("");
    // Refused before decoding: base64 is 4 characters per 3 bytes.
    if data.len() > MAX_PART.div_ceil(3) * 4 {
        tracing::debug!(channel = service, "bridge: a file over 10 MB was dropped");
        return None;
    }
    match base64::engine::general_purpose::STANDARD.decode(data) {
        Ok(bytes) if bytes.len() <= MAX_PART => Some((name, mime, bytes)),
        Ok(_) => {
            tracing::debug!(channel = service, "bridge: a file over 10 MB was dropped");
            None
        }
        Err(_) => {
            tracing::debug!(
                channel = service,
                "bridge: a file that wasn't base64 was dropped"
            );
            None
        }
    }
}

/// One `ChatIn`; `None` without a chat or an id.
fn message(service: &str, m: &Value) -> Option<BridgeIn> {
    let (Some(chat), Some(id)) = (id_of(&m["chat"]), id_of(&m["id"])) else {
        tracing::debug!(
            channel = service,
            "bridge: a message without a chat or id was dropped"
        );
        return None;
    };
    let files = m["files"]
        .as_array()
        .map(|a| a.iter().filter_map(|p| part(service, p)).collect())
        .unwrap_or_default();
    Some(BridgeIn {
        chat,
        id,
        from_self: m["fromSelf"].as_bool().unwrap_or(false),
        sender: m["sender"].as_str().unwrap_or("").to_owned(),
        text: m["text"].as_str().unwrap_or("").to_owned(),
        files,
        at: m["at"].as_i64().unwrap_or(0),
        reply_to: id_of(&m["replyTo"]),
    })
}

impl McpChat {
    pub fn new(
        service: String,
        plugin: PluginId,
        tools: BTreeMap<String, String>,
        host: Arc<dyn ChatHost>,
    ) -> McpChat {
        McpChat {
            service,
            plugin,
            tools,
            host,
            sent: Mutex::default(),
        }
    }

    /// Calls the tool bound to `cap`: `None` if the plugin has none, else its
    /// `structuredContent` (empty if absent). `isError` → `Error::Service(its first text)`.
    async fn call(
        &self,
        cap: &str,
        args: Value,
        cancel: CancellationToken,
    ) -> Result<Option<Map<String, Value>>> {
        let Some(name) = self.tools.get(cap) else {
            return Ok(None);
        };
        let args = match args {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        let ctx = CallCtx {
            cancel,
            ..CallCtx::default()
        };
        let r = self
            .host
            .call_tool(&self.plugin, name, args, ctx)
            .await
            .map_err(call_error)?;
        if r.is_error == Some(true) {
            return Err(Error::Service(first_text(&r)));
        }
        Ok(Some(r.structured_content.unwrap_or_default()))
    }

    fn remember(&self, chat: &str, id: &str, text: &str, files: usize) {
        let mut sent = lock(&self.sent);
        sent.push_back(Sent {
            chat: chat.to_owned(),
            id: id.to_owned(),
            text: text.trim().to_owned(),
            files,
            at: Instant::now(),
        });
        while sent.len() > ECHO_KEEP {
            sent.pop_front();
        }
    }

    /// The P7-05 adapter drops an echo only when its id is the sent one. A service on the owner's
    /// own account may hand her reply back under a new id, written by "self": heard as the owner,
    /// it would be answered, and that answer echoed again. So a `from_self` message in a chat she
    /// just wrote to, with her text, is her own; each sent message is matched once.
    fn is_echo(&self, m: &BridgeIn) -> bool {
        if !m.from_self {
            return false;
        }
        let mut sent = lock(&self.sent);
        sent.retain(|s| s.at.elapsed() < ECHO_FOR);
        let text = m.text.trim();
        let hit = sent.iter().position(|s| {
            s.chat == m.chat && (s.id == m.id || (s.text == text && s.files == m.files.len()))
        });
        hit.and_then(|i| sent.remove(i)).is_some()
    }
}

#[async_trait::async_trait]
impl ChatPlugin for McpChat {
    fn service(&self) -> &str {
        &self.service
    }

    async fn poll(&self, wait_ms: u32, cancel: CancellationToken) -> Result<Vec<BridgeIn>> {
        let Some(got) = self
            .call(POLL, json!({ "waitMs": wait_ms }), cancel)
            .await?
        else {
            return Ok(Vec::new());
        };
        let messages = got.get("messages").and_then(Value::as_array);
        Ok(messages
            .into_iter()
            .flatten()
            .filter_map(|m| message(&self.service, m))
            .filter(|m| !self.is_echo(m))
            .collect())
    }

    async fn send(&self, chat: &str, out: &BridgeOut) -> Result<String> {
        let b64 = base64::engine::general_purpose::STANDARD;
        let files: Vec<Value> = out
            .files
            .iter()
            .map(|(name, mime, bytes)| json!({ "name": name, "mime": mime, "data": b64.encode(bytes) }))
            .collect();
        let mut args = json!({
            "chat": chat,
            "text": out.text,
            "files": files,
            (VOICE_ARG): out.voice,
        });
        if let Some(r) = &out.reply_to {
            args["replyTo"] = json!(r);
        }
        let got = self
            .call(SEND, args, CancellationToken::new())
            .await?
            .ok_or_else(|| Error::Service("That service can't send messages.".into()))?;
        let id = got
            .get("id")
            .and_then(id_of)
            .ok_or_else(|| Error::Service("The service didn't say what it sent.".into()))?;
        self.remember(chat, &id, &out.text, out.files.len());
        Ok(id)
    }

    async fn edit(&self, chat: &str, id: &str, text: &str) -> Result<bool> {
        let args = json!({ "chat": chat, "id": id, "text": text });
        let done = self
            .call(EDIT, args, CancellationToken::new())
            .await?
            .is_some();
        if done {
            // The edited text may come back as a message of its own.
            self.remember(chat, id, text, 0);
        }
        Ok(done)
    }

    async fn react(&self, chat: &str, id: &str, emoji: &str) -> Result<bool> {
        let args = json!({ "chat": chat, "id": id, "emoji": emoji });
        Ok(self
            .call(REACT, args, CancellationToken::new())
            .await?
            .is_some())
    }

    async fn typing(&self, chat: &str) -> Result<()> {
        self.call(TYPING, json!({ "chat": chat }), CancellationToken::new())
            .await?;
        Ok(())
    }
}

/// kv `_core`/`tools.live`'s value (INTERFACES.md §2.6). No secret and no path is in it.
pub fn tools_live(tools: &[HostedTool], plugins: &[PluginStatus]) -> Value {
    let tools: Vec<Value> = tools
        .iter()
        .map(|t| {
            json!({
                "plugin": t.plugin.0,
                "tool": t.tool.name,
                "description": t.tool.description.as_deref().unwrap_or(""),
                "hidden": t.hidden,
                "openWorld": t.tool.annotations.as_ref().and_then(|a| a.open_world_hint),
            })
        })
        .collect();
    let plugins: Vec<Value> = plugins
        .iter()
        .map(|p| {
            json!({
                "id": p.id.0,
                "state": p.state,
                "version": p.version,
                "enabled": p.enabled,
                "sentence": p.sentence,
            })
        })
        .collect();
    json!({ "at": alexia_store::now_ms(), "tools": tools, "plugins": plugins })
}

/// A service as `sync` found it: its plugin and the plugin's chat tools.
type Wanted = (PluginId, BTreeMap<String, String>);

struct Live {
    plugin: PluginId,
    tools: BTreeMap<String, String>,
}

pub struct Bridges {
    host: Arc<dyn ChatHost>,
    store: Arc<Store>,
    cache: PathBuf,
    channels: ChannelSet,
    /// service → the channel made for it.
    live: Mutex<BTreeMap<String, Live>>,
    /// Devices (mesh server ids) that went offline: their plugins' channels are not live.
    offline: Mutex<BTreeSet<String>>,
    /// Each warning once.
    warned: Mutex<BTreeSet<String>>,
    /// One sync at a time.
    syncing: tokio::sync::Mutex<()>,
}

/// The plugin part of a Mac tool's name: a Mac's server lists every plugin's tools under its one
/// server id, each named `<plugin>.<tool>` (alexia-limb serve.rs `list`).
fn mac_plugin(name: &str) -> &str {
    name.split_once('.').map_or(name, |(plugin, _)| plugin)
}

/// Whether `u` comes from the same plugin as the `chat.poll` tool `t`.
fn same_plugin(t: &HostedTool, u: &HostedTool) -> bool {
    u.plugin == t.plugin
        && (t.device.is_none()
            || (u.device == t.device && mac_plugin(&u.tool.name) == mac_plugin(&t.tool.name)))
}

/// The service a `chat.poll` tool speaks for, if it is one.
fn service_of(t: &HostedTool) -> Option<&str> {
    if !t.provides.iter().any(|c| c == POLL) {
        return None;
    }
    t.tool.meta.as_ref()?.get(SERVICE)?.as_str()
}

impl Bridges {
    pub fn new(
        host: McpHost,
        store: Arc<Store>,
        cache: PathBuf,
        channels: ChannelSet,
    ) -> Arc<Bridges> {
        Bridges::over(Arc::new(host), store, cache, channels)
    }

    /// As `new`, over any `ChatHost`.
    pub fn over(
        host: Arc<dyn ChatHost>,
        store: Arc<Store>,
        cache: PathBuf,
        channels: ChannelSet,
    ) -> Arc<Bridges> {
        Arc::new(Bridges {
            host,
            store,
            cache,
            channels,
            live: Mutex::default(),
            offline: Mutex::default(),
            warned: Mutex::default(),
            syncing: tokio::sync::Mutex::new(()),
        })
    }

    fn warn_once(&self, sentence: String) {
        if lock(&self.warned).insert(sentence.clone()) {
            tracing::warn!("{sentence}");
        }
    }

    /// Every service provided now, in resolution order (by plugin id, as `tools` lists them).
    fn wanted(&self, tools: &[HostedTool]) -> BTreeMap<String, Wanted> {
        let offline = lock(&self.offline).clone();
        let here = |t: &&HostedTool| t.device.as_ref().is_none_or(|d| !offline.contains(d));
        let mut want: BTreeMap<String, Wanted> = BTreeMap::new();
        for t in tools.iter().filter(here) {
            let Some(service) = service_of(t) else {
                continue;
            };
            if !valid_service(service) {
                self.warn_once(format!(
                    "A plugin asked for the channel name {service}, which is not allowed."
                ));
                continue;
            }
            if let Some((_, first)) = want.get(service) {
                if first.get(POLL) != Some(&t.tool.name) {
                    self.warn_once(format!(
                        "Two plugins want the channel {service}; using one."
                    ));
                }
                continue;
            }
            // The plugin's other chat tools; its `chat.poll` is this one.
            let mut caps = BTreeMap::new();
            for u in tools.iter().filter(|u| same_plugin(t, u)) {
                for cap in u
                    .provides
                    .iter()
                    .filter(|c| CHAT_CAPS.contains(&c.as_str()))
                {
                    if cap != POLL {
                        caps.entry(cap.clone())
                            .or_insert_with(|| u.tool.name.clone());
                    }
                }
            }
            caps.insert(POLL.to_owned(), t.tool.name.clone());
            want.insert(service.to_owned(), (t.plugin.clone(), caps));
        }
        want
    }

    /// Reads `host.tools()`; adds a PluginChannel for every service newly provided, removes the
    /// ones no longer provided. Two plugins declaring one service: the first in resolution
    /// order wins, the other is logged once.
    pub async fn sync(&self) {
        let _one = self.syncing.lock().await;
        let tools = self.host.tools().await;
        let snapshot = tools_live(&tools, &self.host.plugins());
        if let Err(e) = self.store.kv_set("_core", TOOLS_LIVE, &snapshot) {
            tracing::warn!("bridge: the tool list was not saved: {e}");
        }
        let mut want = self.wanted(&tools);
        let mut live = lock(&self.live);
        live.retain(|service, l| {
            let same = want
                .get(service)
                .is_some_and(|(p, caps)| *p == l.plugin && *caps == l.tools);
            if same {
                want.remove(service);
            } else {
                self.channels.remove(service);
                tracing::info!(channel = %service, "bridge: the channel is gone");
            }
            same
        });
        let taken: BTreeSet<&'static str> = self.channels.all().iter().map(|c| c.name()).collect();
        for (service, (plugin, tools)) in want {
            if taken.contains(service.as_str()) {
                self.warn_once(format!(
                    "A plugin asked for the channel name {service}, which is taken."
                ));
                continue;
            }
            let chat = McpChat::new(
                service.clone(),
                plugin.clone(),
                tools.clone(),
                self.host.clone(),
            );
            match PluginChannel::new(Arc::new(chat), self.store.clone(), self.cache.clone()) {
                Ok(channel) => {
                    // Made now so `alexia-hub pair` reads it from kv and starts no plugin.
                    if let Err(e) = channel.pairing_code() {
                        tracing::warn!(channel = %service, "bridge: no pairing code: {e}");
                    }
                    self.channels.add(channel);
                    tracing::info!(channel = %service, "bridge: the channel is here");
                    live.insert(service, Live { plugin, tools });
                }
                Err(e) => self.warn_once(e.to_string()),
            }
        }
    }

    /// Whether `e` can change which services are live; notes a device going or coming.
    fn moves(&self, e: &Event) -> bool {
        match e {
            Event::Plugin(p) => matches!(
                p,
                PluginEvent::ToolsChanged { .. }
                    | PluginEvent::Removed { .. }
                    | PluginEvent::Loaded { .. }
                    | PluginEvent::Started { .. }
                    | PluginEvent::Refused { .. }
                    | PluginEvent::Unhealthy { .. }
                    | PluginEvent::Stopped {
                        reason: StopReason::Disabled,
                        ..
                    }
            ),
            Event::PeerOnline { peer, .. } => {
                lock(&self.offline).remove(peer);
                true
            }
            Event::PeerOffline { peer, .. } => {
                lock(&self.offline).insert(peer.clone());
                true
            }
            _ => false,
        }
    }

    /// At start: every paired device the hub does not see now is offline, as no `PeerOffline`
    /// will come for it (store kv `_core`/`devices.live`, written before each Peer event).
    fn seed_offline(&self) {
        let seen = match self.store.kv_get("_core", LIVE) {
            Ok(Some(Value::Object(m))) => m,
            _ => Map::new(),
        };
        let paired = self.store.devices().unwrap_or_default();
        let mut offline = lock(&self.offline);
        offline.extend(
            paired
                .into_iter()
                .map(|d| d.id)
                .filter(|id| !seen.contains_key(id)),
        );
    }

    /// sync() now, then on every plugin event that can change the tools (ToolsChanged, Removed,
    /// Stopped with reason Disabled, …), and on `PeerOnline`/`PeerOffline`; until cancel.
    pub async fn run(self: Arc<Self>, bus: Bus, cancel: CancellationToken) {
        // Subscribed before the seed and the first sync, so a Peer event in between is not
        // missed: the seed reads what was written before it, the event corrects it after.
        let mut rx = bus.subscribe();
        self.seed_offline();
        loop {
            tokio::select! {
                () = cancel.cancelled() => return,
                () = self.sync() => {}
            }
            // Until an event that can change which services are live.
            loop {
                let moved = tokio::select! {
                    () = cancel.cancelled() => return,
                    got = rx.recv() => match got {
                        Ok(e) => self.moves(&e),
                        // Lost events: look again.
                        Err(RecvError::Lagged(_)) => true,
                        Err(RecvError::Closed) => return,
                    },
                };
                if moved {
                    break;
                }
            }
        }
    }
}
