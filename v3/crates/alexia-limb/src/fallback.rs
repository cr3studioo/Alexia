// SPDX-License-Identifier: AGPL-3.0-only
//! (P4-36, D-P4-6) The Mac's fallback brain. While the hub is gone the limb answers the owner on
//! Telegram itself: the limb's store, the free providers whose keys are in this Mac's keychain,
//! the Mac's own plugins, and the recent messages the hub pushed down (`fallback.context`).
//! No scheduler, no memory, no approvals: anything that needs a yes is "I'll do that when the PC
//! is back." Telegram is the lock: a 409 means the hub polls again, and the watcher stops this.
//!
//! Every turn is kept in the limb's store (a session per owner chat) for the hub to collect
//! (`fallback.turns`, `fallback.ack`). Line contents are conversations and are never logged.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use alexia_core::agent::{Agent, AgentParts};
use alexia_core::catalog::Catalog;
use alexia_core::chat::Caps;
use alexia_core::checker::Checker;
use alexia_core::free::FreeRow;
use alexia_core::router::Router;
use alexia_core::tools::McpTooling;
use alexia_core::{Ask, Brain, Budget, Bus, Limits, Origin, OutFile, Provider, Question};
use alexia_gateway::channels::telegram::api::Api;
use alexia_gateway::channels::telegram::Telegram;
use alexia_gateway::{
    Channel, ChannelSet, ChatRef, Error as GwError, Gateway, GatewayConfig, InFile, InKind,
    Inbound, Media, MsgRef, Outbound,
};
use alexia_mcp::{McpHost, PluginId};
use alexia_store::{now_ms, Content, Layout, MessageBody, Role, SessionId, Store};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// kv namespace and key of what the fallback keeps: the seeded sessions and the ack floor.
pub const KV_NS: &str = "_limb";
pub const KV_STATE: &str = "fallback";
/// kv key of the one sentence `status` can show about the fallback.
pub const KV_STATUS: &str = "fallback_status";
/// kv key of the hub's switch as it last pushed it: `{killed, local_only}`.
pub const KV_SWITCH: &str = "hub_switch";
/// Why the fallback does not run while the hub is killed (TR-07).
pub const KILLED: &str = "Alexia is stopped, so the Mac does not answer on Telegram.";
/// Why it does not run while local-only is on (D-P4-11): no cloud model, Telegram paused.
pub const LOCAL_ONLY: &str = "Local-only is on, so the Mac does not answer on Telegram.";
/// What the first fallback reply in each chat starts with.
pub const BANNER: &str = "(The PC is off, so I'm answering from the Mac with less to go on.)";
/// What the owner is told when a step needed their yes.
pub const LATER: &str = "I'll do that when the PC is back.";
pub const NO_TOKEN: &str = "The Mac has no Telegram bot token, so it can't answer while the PC is off. Set it on the Mac with `alexia-hub secret set telegram_bot_token`.";
pub const NO_KEYS: &str = "The Mac has no free model key, so it can't answer while the PC is off. Set one on the Mac with `alexia-hub secret set provider_<id>`.";
const TELEGRAM: &str = "telegram";
const TELEGRAM_API: &str = "https://api.telegram.org";
/// The newest messages of a chat the fallback keeps as context.
const CONTEXT_MAX: usize = 50;
/// Waits when Telegram is unreachable, before polling again.
const DOWN_WAIT: Duration = Duration::from_secs(5);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

// ---- the store side: context in, turns out ----

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Seed {
    /// The session this chat answers in while the fallback runs.
    session: i64,
    /// The newest message the hub's context put there; every later one is a fallback turn.
    from: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    chats: BTreeMap<String, Seed>,
    /// Turns up to this id were collected by the hub.
    #[serde(default)]
    acked: i64,
}

fn load(store: &Store) -> Result<State, String> {
    match store.kv_get(KV_NS, KV_STATE) {
        Ok(None) => Ok(State::default()),
        Ok(Some(v)) => serde_json::from_value(v)
            .map_err(|_| "The Mac's fallback notes are not readable.".to_string()),
        Err(e) => Err(format!("The Mac's fallback notes could not be read ({e}).")),
    }
}

fn save(store: &Store, state: &State) -> Result<(), String> {
    let v = serde_json::to_value(state).map_err(|e| e.to_string())?;
    store
        .kv_set(KV_NS, KV_STATE, &v)
        .map_err(|e| format!("The Mac's fallback notes could not be saved ({e})."))
}

/// One message of an owner chat as the hub sends it.
#[derive(Clone, Debug, Deserialize)]
pub struct CtxMsg {
    pub role: String,
    pub text: String,
    #[serde(default)]
    pub at: i64,
}

/// One fallback turn, for the hub.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Turn {
    pub id: i64,
    pub chat: String,
    pub role: &'static str,
    pub text: String,
    pub at: i64,
}

fn plain(text: &str) -> MessageBody {
    MessageBody {
        content: Content::Text(text.to_owned()),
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

/// The turns of `seed`'s session newer than `floor`, as (id, role, text, at).
fn turns_of(
    store: &Store,
    seed: &Seed,
    floor: i64,
) -> Result<Vec<(i64, Role, String, i64)>, String> {
    let history = store
        .history(SessionId(seed.session), None)
        .map_err(|e| format!("The Mac's fallback turns could not be read ({e})."))?;
    Ok(history
        .into_iter()
        .filter(|m| m.id.0 > floor.max(seed.from))
        .filter(|m| matches!(m.role, Role::User | Role::Assistant))
        .map(|m| (m.id.0, m.role, m.body.content.text(), m.at))
        .filter(|(_, _, text, _)| !text.trim().is_empty())
        .collect())
}

/// `fallback.context`: the last messages of an owner chat, seeded as that chat's fallback
/// session. A chat that still holds turns the hub has not collected keeps its session (those
/// turns are newer than anything the hub could send); otherwise the old session is dropped and
/// a fresh one is seeded, so a push every 10 minutes leaves one session per chat.
pub fn context(store: &Store, chat: &str, messages: &[CtxMsg]) -> Result<usize, String> {
    if chat.trim().is_empty() {
        return Err("A fallback context needs a chat.".into());
    }
    let mut state = load(store)?;
    if let Some(seed) = state.chats.get(chat) {
        if !turns_of(store, seed, state.acked)?.is_empty() {
            return Ok(0);
        }
        // Nothing to lose: the seeds are the hub's own messages, the turns were collected.
        let _ = store.delete_session(SessionId(seed.session));
    }
    let session = store
        .new_channel_session(TELEGRAM, chat)
        .map_err(|e| format!("The Mac's fallback session could not be made ({e})."))?;
    let skip = messages.len().saturating_sub(CONTEXT_MAX);
    let mut last = 0;
    let mut kept = 0;
    for m in &messages[skip..] {
        let role = match m.role.as_str() {
            "user" => Role::User,
            "assistant" => Role::Assistant,
            _ => continue,
        };
        if m.text.trim().is_empty() {
            continue;
        }
        let id = store
            .append(session, role, None, &plain(&m.text))
            .map_err(|e| format!("The Mac's fallback context could not be saved ({e})."))?;
        last = id.0;
        kept += 1;
    }
    state.chats.insert(
        chat.to_owned(),
        Seed {
            session: session.0,
            from: last,
        },
    );
    save(store, &state)?;
    Ok(kept)
}

/// `fallback.turns`: every fallback turn with an id above `after` and above the ack floor,
/// oldest first.
pub fn turns(store: &Store, after: i64) -> Result<Vec<Turn>, String> {
    let state = load(store)?;
    let floor = state.acked.max(after);
    let mut out = Vec::new();
    for (chat, seed) in &state.chats {
        for (id, role, text, at) in turns_of(store, seed, floor)? {
            out.push(Turn {
                id,
                chat: chat.clone(),
                role: if role == Role::User {
                    "user"
                } else {
                    "assistant"
                },
                text,
                at,
            });
        }
    }
    out.sort_by_key(|t| t.id);
    Ok(out)
}

/// `fallback.ack`: the hub has these turns; they are not listed again.
pub fn ack(store: &Store, up_to: i64) -> Result<(), String> {
    let mut state = load(store)?;
    if up_to > state.acked {
        state.acked = up_to;
        save(store, &state)?;
    }
    Ok(())
}

/// Keeps the hub's `killed` / `local_only` from a `fallback.context` push. A push without one
/// of them leaves that one as it was.
pub fn set_switch(store: &Store, args: &Map<String, Value>) -> Result<(), String> {
    let mut now = match store.kv_get(KV_NS, KV_SWITCH) {
        Ok(Some(Value::Object(m))) => m,
        _ => Map::new(),
    };
    let mut changed = false;
    for key in ["killed", "local_only"] {
        if let Some(on) = args.get(key).and_then(Value::as_bool) {
            changed |= now.insert(key.into(), Value::Bool(on)) != Some(Value::Bool(on));
        }
    }
    if !changed {
        return Ok(());
    }
    store
        .kv_set(KV_NS, KV_SWITCH, &Value::Object(now))
        .map_err(|e| format!("The hub's switch could not be saved on the Mac ({e})."))
}

/// Why the fallback must not run now (the hub is killed or local-only), or None.
pub fn barred(store: &Store) -> Option<&'static str> {
    let switch = store.kv_get(KV_NS, KV_SWITCH).ok().flatten()?;
    if switch["killed"] == Value::Bool(true) {
        Some(KILLED)
    } else if switch["local_only"] == Value::Bool(true) {
        Some(LOCAL_ONLY)
    } else {
        None
    }
}

/// The owner chats the hub has pushed context for: the only chats the fallback answers.
fn known_chats(store: &Store) -> HashSet<i64> {
    load(store)
        .map(|s| s.chats.keys().filter_map(|c| c.parse().ok()).collect())
        .unwrap_or_default()
}

// ---- the three hidden tools ----

static TOOL_STORE: OnceLock<Arc<Store>> = OnceLock::new();

/// The store the hidden tools answer from (the limb's own, set once at start).
pub fn set_tool_store(store: Arc<Store>) {
    let _ = TOOL_STORE.set(store);
}

/// (name, description, input schema) of each hidden tool.
pub fn tool_specs() -> Vec<(&'static str, &'static str, Value)> {
    vec![
        (
            "fallback.context",
            "The hub's last messages of an owner chat, for the Mac to answer with while the PC is off, and whether the hub is killed or local-only.",
            json!({
                "type": "object",
                "properties": {
                    "killed": { "type": "boolean" },
                    "local_only": { "type": "boolean" },
                    "chat": { "type": "string" },
                    "messages": { "type": "array", "items": {
                        "type": "object",
                        "properties": {
                            "role": { "type": "string" },
                            "text": { "type": "string" },
                            "at": { "type": "integer" }
                        },
                        "required": ["role", "text"]
                    }}
                }
            }),
        ),
        (
            "fallback.turns",
            "The turns the Mac answered while the PC was off, oldest first.",
            json!({ "type": "object", "properties": { "after_id": { "type": "integer" } } }),
        ),
        (
            "fallback.ack",
            "Marks the Mac's fallback turns up to an id as collected.",
            json!({
                "type": "object",
                "properties": { "up_to_id": { "type": "integer" } },
                "required": ["up_to_id"]
            }),
        ),
    ]
}

/// A hidden tool call. None: `name` is not one of the three.
pub fn call_tool(name: &str, args: &Map<String, Value>) -> Option<Result<Value, String>> {
    if !matches!(name, "fallback.context" | "fallback.turns" | "fallback.ack") {
        return None;
    }
    let Some(store) = TOOL_STORE.get() else {
        return Some(Err(
            "The Mac's fallback is not running on this device.".into()
        ));
    };
    Some(run_tool(store, name, args))
}

pub fn run_tool(store: &Store, name: &str, args: &Map<String, Value>) -> Result<Value, String> {
    let int = |key: &str| args.get(key).and_then(Value::as_i64);
    match name {
        "fallback.context" => {
            set_switch(store, args)?;
            // The hub has no owner chat yet: only the switch came.
            let Some(chat) = args.get("chat").and_then(Value::as_str) else {
                return Ok(json!({ "kept": 0 }));
            };
            let messages: Vec<CtxMsg> =
                serde_json::from_value(args.get("messages").cloned().unwrap_or_else(|| json!([])))
                    .map_err(|_| "The messages are not a list of {role, text, at}.".to_string())?;
            let kept = context(store, chat, &messages)?;
            Ok(json!({ "kept": kept }))
        }
        "fallback.turns" => Ok(json!({ "turns": turns(store, int("after_id").unwrap_or(0))? })),
        _ => {
            ack(store, int("up_to_id").ok_or("An ack needs up_to_id.")?)?;
            Ok(json!({}))
        }
    }
}

// ---- Telegram, polled by this limb ----

/// The only channel in fallback. It polls itself (so a 409 is seen: the gateway's own channel
/// retries it quietly) and hands everything else to the gateway's `Telegram`. Only text from
/// chats the hub pushed context for gets an answer.
pub struct Tg {
    api: Api,
    inner: Telegram,
    store: Arc<Store>,
    offset: Mutex<i64>,
    poll_s: u32,
    /// Chats already told the PC is off.
    told: Mutex<HashSet<String>>,
    conflict: AtomicBool,
    refused: AtomicBool,
}

impl Tg {
    pub fn new(
        base: &str,
        token: &str,
        store: Arc<Store>,
        cache: std::path::PathBuf,
        poll_s: u32,
    ) -> Tg {
        Tg {
            api: Api::new(base, token.to_owned()),
            inner: Telegram::new(Api::new(base, token.to_owned()), store.clone(), cache),
            store,
            offset: Mutex::new(0),
            poll_s,
            told: Mutex::default(),
            conflict: AtomicBool::new(false),
            refused: AtomicBool::new(false),
        }
    }

    /// Telegram said 409: the hub reads this bot's messages again.
    pub fn conflicted(&self) -> bool {
        self.conflict.load(Ordering::Relaxed)
    }

    async fn pause(&self, cancel: &CancellationToken, wait: Duration) -> Result<(), GwError> {
        tokio::select! {
            () = cancel.cancelled() => Err(GwError::Cancelled),
            () = tokio::time::sleep(wait) => Ok(()),
        }
    }
}

#[async_trait::async_trait]
impl Channel for Tg {
    fn name(&self) -> &'static str {
        TELEGRAM
    }

    fn budget(&self) -> Budget {
        Budget::CHAT
    }

    async fn next(&self, cancel: CancellationToken) -> Result<Vec<Inbound>, GwError> {
        loop {
            if self.conflicted()
                || self.refused.load(Ordering::Relaxed)
                || barred(&self.store).is_some()
            {
                // Not polling again: the watcher is stopping this.
                cancel.cancelled().await;
                return Err(GwError::Cancelled);
            }
            let offset = *lock(&self.offset);
            match self.api.get_updates(offset, self.poll_s, &cancel).await {
                Ok(updates) => {
                    let at = now_ms();
                    let chats = known_chats(&self.store);
                    let mut out = Vec::new();
                    for u in updates {
                        {
                            let mut o = lock(&self.offset);
                            *o = (*o).max(u.update_id + 1);
                        }
                        let Some(m) = u.message else { continue };
                        let text = m.text.or(m.caption).unwrap_or_default();
                        if text.trim().is_empty()
                            || m.from.as_ref().is_some_and(|f| f.is_bot)
                            || !chats.contains(&m.chat.id)
                        {
                            continue;
                        }
                        out.push(Inbound {
                            chat: ChatRef {
                                chat: m.chat.id.to_string(),
                            },
                            msg: MsgRef {
                                id: m.message_id.to_string(),
                            },
                            kind: InKind::Message,
                            from_owner: true,
                            content: Content::Text(text),
                            files: Vec::new(),
                            at,
                            button: None,
                            reply_to: None,
                        });
                    }
                    if !out.is_empty() {
                        return Ok(out);
                    }
                }
                Err(GwError::Cancelled) => return Err(GwError::Cancelled),
                Err(GwError::Conflict) => {
                    tracing::warn!("fallback: the hub reads this bot's messages again");
                    self.conflict.store(true, Ordering::Relaxed);
                }
                Err(GwError::Unauthorized) => {
                    tracing::error!("fallback: the bot token was refused");
                    self.refused.store(true, Ordering::Relaxed);
                }
                Err(GwError::RateLimited { retry_after_ms }) => {
                    self.pause(&cancel, Duration::from_millis(retry_after_ms))
                        .await?;
                }
                Err(_) => self.pause(&cancel, DOWN_WAIT).await?,
            }
        }
    }

    async fn react(&self, chat: &ChatRef, msg: &MsgRef, emoji: &str) -> Result<(), GwError> {
        self.inner.react(chat, msg, emoji).await
    }

    async fn typing(&self, chat: &ChatRef) -> Result<(), GwError> {
        self.inner.typing(chat).await
    }

    async fn send(&self, chat: &ChatRef, out: &Outbound) -> Result<MsgRef, GwError> {
        if lock(&self.told).insert(chat.chat.clone()) {
            let mut said = out.clone();
            said.text = format!("{BANNER}\n\n{}", out.text);
            return self.inner.send(chat, &said).await;
        }
        self.inner.send(chat, out).await
    }

    async fn draft(&self, chat: &ChatRef, text: Option<&str>) -> Result<(), GwError> {
        self.inner.draft(chat, text).await
    }

    async fn edit(&self, chat: &ChatRef, msg: &MsgRef, text: &str) -> Result<(), GwError> {
        self.inner.edit(chat, msg, text).await
    }

    /// Never asks: the fallback's `Ask` answers no before it gets here.
    async fn ask(
        &self,
        _chat: &ChatRef,
        _text: &str,
        _cancel: CancellationToken,
    ) -> Result<Option<bool>, GwError> {
        Ok(Some(false))
    }
}

// ---- the brain ----

/// D-P4-6: nothing that needs approval runs. The owner is told once and the step is refused.
pub struct Refuse(pub Arc<Tg>);

#[async_trait::async_trait]
impl Ask for Refuse {
    async fn confirm(&self, origin: &Origin, _q: &Question, _cancel: CancellationToken) -> bool {
        if let Origin::Channel { chat, .. } = origin {
            let out = Outbound {
                text: LATER.into(),
                files: Vec::new(),
                voice: false,
            };
            let _ = self.0.send(&ChatRef { chat: chat.clone() }, &out).await;
        }
        false
    }
}

/// No memory, no persona: the fallback calls no capability.
struct NoCaps;

#[async_trait::async_trait]
impl Caps for NoCaps {
    fn answers(&self, _: &str) -> bool {
        false
    }
    async fn call(&self, _: &str, _: Map<String, Value>, _: CancellationToken) -> Option<String> {
        None
    }
}

/// No voice either.
struct NoMedia;

#[async_trait::async_trait]
impl Media for NoMedia {
    async fn transcribe(
        &self,
        _: &InFile,
        _: CancellationToken,
    ) -> Result<Option<String>, GwError> {
        Ok(None)
    }
    async fn speak(&self, _: &str, _: CancellationToken) -> Result<Option<OutFile>, GwError> {
        Ok(None)
    }
}

/// Everything the brain is built from.
pub struct Parts {
    pub store: Arc<Store>,
    pub layout: Layout,
    /// The Mac's own plugins' host: not started yet, with its upcalls still unset.
    pub host: McpHost,
    pub enabled: Vec<PluginId>,
    /// Only providers whose keys are in this Mac's keychain.
    pub providers: Vec<Arc<dyn Provider>>,
    pub rows: Vec<FreeRow>,
    /// `_core.telegram_bot_token` from this Mac's keychain.
    pub token: Option<String>,
    pub api_base: String,
    /// Telegram's long-poll seconds (50 in production).
    pub poll_s: u32,
}

/// A fallback brain that is answering.
pub struct Running {
    cancel: CancellationToken,
    tasks: Vec<JoinHandle<()>>,
    tg: Arc<Tg>,
    host: McpHost,
}

impl Running {
    /// Telegram said 409 since this started.
    pub fn conflicted(&self) -> bool {
        self.tg.conflicted()
    }

    /// Stops polling, ends the turns going and stops the Mac's plugins.
    pub async fn stop(self) {
        self.cancel.cancel();
        for t in self.tasks {
            let _ = tokio::time::timeout(Duration::from_secs(10), t).await;
        }
        self.host.shutdown().await;
    }
}

/// Builds the pieces as the hub's `run` does (INTERFACES §2.6 order), minus the scheduler, the
/// memory and the approvals, and starts answering. `Err` is the sentence `status` shows.
pub async fn start(parts: Parts) -> Result<Running, String> {
    let token = parts
        .token
        .filter(|t| !t.trim().is_empty())
        .ok_or(NO_TOKEN)?;
    if parts.providers.is_empty() {
        return Err(NO_KEYS.into());
    }
    let Parts {
        store,
        layout,
        host,
        enabled,
        providers,
        rows,
        api_base,
        poll_s,
        ..
    } = parts;
    // 3. Providers → catalog → router → the one channel → asker → checker.
    let catalog = Arc::new(Catalog::new(
        providers.clone(),
        rows,
        layout.cache().join("v3-free-models.json"),
    ));
    let _ = std::fs::create_dir_all(layout.cache());
    let _ = tokio::time::timeout(Duration::from_secs(20), catalog.refresh()).await;
    let router = Arc::new(Router::new(providers, catalog.clone(), store.clone()));
    let tg = Arc::new(Tg::new(
        &api_base,
        &token,
        store.clone(),
        layout.cache(),
        poll_s,
    ));
    let channels = ChannelSet::new();
    channels.add(tg.clone());
    // 4, 5. The Mac's plugins' tools, and the agent that uses them.
    let tooling = Arc::new(McpTooling::new(host.clone(), vec![]));
    let bus = Bus::new(256);
    let agent = Agent::new(AgentParts {
        router,
        tools: tooling,
        store: store.clone(),
        bus: bus.clone(),
        ask: Arc::new(Refuse(tg.clone())),
        checker: Arc::new(Checker::new(None)),
        caps: Arc::new(NoCaps),
        layout: Layout::new(layout.root.clone()),
        limits: Limits::default(),
        host: host.clone(),
    });
    // 7. Plugins spawned from here on get the agent's offers.
    host.set_upcalls(agent.clone());
    host.start(&enabled)
        .await
        .map_err(|e| format!("The Mac's plugins could not be started ({e})."))?;
    let gateway = Gateway::with_channels(
        GatewayConfig::default(),
        store,
        bus,
        agent as Arc<dyn Brain>,
        Arc::new(NoMedia),
        channels,
    );
    let cancel = CancellationToken::new();
    let mut tasks = Vec::new();
    {
        let c = cancel.child_token();
        tasks.push(tokio::spawn(async move { catalog.run(c).await }));
    }
    {
        let c = cancel.child_token();
        tasks.push(tokio::spawn(async move {
            if let Err(e) = gateway.run(c).await {
                tracing::warn!("fallback: the gateway stopped: {e}");
            }
        }));
    }
    Ok(Running {
        cancel,
        tasks,
        tg,
        host,
    })
}
