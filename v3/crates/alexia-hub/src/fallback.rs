// SPDX-License-Identifier: AGPL-3.0-only
//! (P4-40, HB-11) The Mac's fallback turns come home. When a limb comes online the hub collects
//! every turn the Mac answered while the PC was off (`fallback.turns`), appends each to the
//! owner's conversation once (`fallback_synced` / `fallback_mark`), and acknowledges them
//! (`fallback.ack`). While the hub is up it pushes the last 50 messages of the owner chat to
//! each online limb (`fallback.context`), every 10 minutes and after each Telegram run.
//! (G-01) Each push also says whether the hub is killed or local-only, so the Mac's fallback
//! stays off then; it is pushed again within a second of either changing, and when a limb
//! comes online.
//!
//! The ids are the Mac's: they mean nothing here except as the key of the sync table. Message
//! text is never logged.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use alexia_core::{commands, permissions, Bus, Event, Origin, RunId, Urgency};
use alexia_gateway::{one_conversation, owner_session};
use alexia_mcp::{CallCtx, McpHost, PluginId};
use alexia_store::{now_ms, Content, MessageBody, Part, Role, SessionId, Store};
use serde_json::{json, Map, Value};
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

/// The only channel in fallback.
const TELEGRAM: &str = "telegram";
/// How often the context is pushed, besides after each run.
pub const EVERY: Duration = Duration::from_secs(600);
/// How often the switch is read again for a change (as `kill::LOOK`).
const LOOK: Duration = Duration::from_secs(1);
/// How many messages of the chat the Mac gets.
const CONTEXT: u32 = 50;

pub struct Fallback {
    host: McpHost,
    store: Arc<Store>,
    bus: Bus,
    /// One sync at a time, so two `PeerOnline`s never both append the same turn.
    syncing: tokio::sync::Mutex<()>,
}

impl Fallback {
    pub fn new(host: McpHost, store: Arc<Store>, bus: Bus) -> Arc<Fallback> {
        Arc::new(Fallback {
            host,
            store,
            bus,
            syncing: tokio::sync::Mutex::new(()),
        })
    }

    /// Until `cancel`: sync on `PeerOnline`, push the context after a Telegram run ends and
    /// every `every`.
    pub fn attach(
        self: &Arc<Self>,
        tracker: &TaskTracker,
        cancel: &CancellationToken,
        every: Duration,
    ) {
        let (me, cancel) = (self.clone(), cancel.child_token());
        let mut events = self.bus.subscribe();
        let tasks = tracker.clone();
        tracker.spawn(async move {
            let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut telegram: HashSet<RunId> = HashSet::new();
            // What the last push said of the switch: a change is pushed at once.
            let mut switch = Some(me.switch());
            let mut look = tokio::time::interval(LOOK);
            look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    () = cancel.cancelled() => return,
                    _ = tick.tick() => {
                        switch = Some(me.switch());
                        me.push_context().await;
                    }
                    _ = look.tick() => {
                        let now = me.switch();
                        if switch.replace(now) != Some(now) {
                            me.push_context().await;
                        }
                    }
                    e = events.recv() => match e {
                        Ok(e) => match &*e {
                            Event::PeerOnline { peer, .. } => {
                                let (me, peer) = (me.clone(), peer.clone());
                                tasks.spawn(async move {
                                    me.sync(&peer).await;
                                    // A limb back after a resume hears it is not killed any more.
                                    me.push_context().await;
                                });
                            }
                            // Before the kill's holds close the links, if it can.
                            Event::Killed { .. }
                            | Event::Resumed { .. }
                            | Event::SettingsChanged { .. } => {
                                switch = Some(me.switch());
                                let me = me.clone();
                                tasks.spawn(async move { me.push_context().await });
                            }
                            Event::RunStarted {
                                run,
                                origin: Origin::Channel { channel, .. },
                                ..
                            } if channel == TELEGRAM => {
                                telegram.insert(run.clone());
                            }
                            Event::RunEnded { run, .. } if telegram.remove(run) => {
                                let me = me.clone();
                                tasks.spawn(async move { me.push_context().await });
                            }
                            _ => {}
                        },
                        Err(RecvError::Lagged(_)) => {}
                        Err(RecvError::Closed) => return,
                    },
                }
            }
        });
    }

    /// Collects `device`'s fallback turns. Returns how many answers (assistant turns) were
    /// appended; says so to the owner when that is more than none. A device that has no
    /// fallback (a phone) or does not answer is 0.
    pub async fn sync(&self, device: &str) -> usize {
        let _one = self.syncing.lock().await;
        let id = PluginId(device.to_owned());
        let mut after = 0_i64;
        let mut answers = 0;
        loop {
            let args = obj(json!({ "after_id": after }));
            let Some(listed) = self.call(&id, "fallback.turns", args).await else {
                break;
            };
            let turns = listed["turns"].as_array().cloned().unwrap_or_default();
            let mut top = after;
            for t in &turns {
                let Some(remote) = t["id"].as_i64() else {
                    continue;
                };
                top = top.max(remote);
                match self.store.fallback_synced(device, remote) {
                    Ok(Some(_)) => continue,
                    Ok(None) => {}
                    Err(e) => {
                        tracing::warn!("a fallback turn's sync state was not read: {e}");
                        return answers;
                    }
                }
                match self.append(device, remote, t) {
                    Ok(assistant) => answers += usize::from(assistant),
                    Err(e) => {
                        // Not acknowledged: the Mac lists it again next time.
                        tracing::warn!("a fallback turn was not appended: {e}");
                        return answers;
                    }
                }
            }
            if top <= after {
                break;
            }
            // Only once every turn up to `top` is in the conversation.
            let ack = obj(json!({ "up_to_id": top }));
            if self.call(&id, "fallback.ack", ack).await.is_none() {
                break;
            }
            after = top;
        }
        if answers > 0 {
            self.bus.publish(Event::Say {
                at: now_ms(),
                text: format!(
                    "While the PC was off I answered {answers} messages from the Mac. \
                     They're in your conversation now."
                ),
                urgency: Urgency::Normal,
                job: None,
                notice: None,
                to: None,
            });
        }
        answers
    }

    /// One turn into the owner's conversation for its chat, then marked. True when it was an
    /// answer (an assistant turn).
    // ponytail: a crash between the append and the mark appends this turn again on the next
    // sync; one transaction needs a store call that is not in this task's paths.
    // The store stamps `at` when it appends: the turn keeps its order, not its original time.
    fn append(&self, device: &str, remote: i64, turn: &Value) -> Result<bool, String> {
        let chat = turn["chat"].as_str().unwrap_or_default();
        let (role, assistant) = match turn["role"].as_str() {
            Some("assistant") => (Role::Assistant, true),
            Some("user") => (Role::User, false),
            _ => return Err("a fallback turn had no role".into()),
        };
        let text = turn["text"].as_str().unwrap_or_default();
        let session = self.session(chat).map_err(|e| e.to_string())?;
        let local = self
            .store
            .append(session, role, None, &plain(text))
            .map_err(|e| e.to_string())?;
        self.store
            .fallback_mark(
                device,
                remote,
                local.0,
                turn["at"].as_i64().unwrap_or_else(now_ms),
            )
            .map_err(|e| e.to_string())?;
        Ok(assistant)
    }

    /// The session the gateway would use for this Telegram chat.
    fn session(&self, chat: &str) -> alexia_store::Result<SessionId> {
        if one_conversation(&self.store) {
            owner_session(&self.store)
        } else {
            self.store.channel_session(TELEGRAM, chat)
        }
    }

    /// (killed, local-only), as kv has them now.
    fn switch(&self) -> (bool, bool) {
        (
            commands::is_killed(&self.store),
            permissions::is_local_only(&self.store),
        )
    }

    /// The switch and the last 50 messages of the owner's Telegram chat (when there is one), to
    /// each online limb that declares `fallback.context`.
    pub async fn push_context(&self) {
        let (killed, local_only) = self.switch();
        let mut args = obj(json!({ "killed": killed, "local_only": local_only }));
        if let Some((chat, messages)) = self.context() {
            args.insert("chat".into(), Value::String(chat));
            args.insert("messages".into(), Value::Array(messages));
        }
        let limbs: Vec<PluginId> = self
            .host
            .tools()
            .await
            .into_iter()
            .filter(|t| t.tool.name == "fallback.context")
            .map(|t| t.plugin)
            .collect();
        for id in limbs {
            self.call(&id, "fallback.context", args.clone()).await;
        }
    }

    /// The owner's Telegram chat and its last 50 messages, or None when there is no such chat.
    fn context(&self) -> Option<(String, Vec<Value>)> {
        let chat = self.store.primary_chat(TELEGRAM).ok().flatten()?;
        let session = self.session(&chat).ok()?;
        let history = self.store.history(session, Some(CONTEXT)).ok()?;
        let messages: Vec<Value> = history
            .iter()
            .filter_map(|m| {
                let role = match m.role {
                    Role::User => "user",
                    Role::Assistant => "assistant",
                    _ => return None,
                };
                let text = words(&m.body.content);
                (!text.trim().is_empty()).then(|| json!({ "role": role, "text": text, "at": m.at }))
            })
            .collect();
        Some((chat, messages))
    }

    /// The tool's answer as JSON, or None (logged without its content) when it failed.
    async fn call(&self, id: &PluginId, tool: &str, args: Map<String, Value>) -> Option<Value> {
        match self
            .host
            .call_tool(id, tool, args, CallCtx::default())
            .await
        {
            Ok(r) if r.is_error != Some(true) => Some(match r.structured_content {
                Some(m) => Value::Object(m),
                None => r
                    .content
                    .iter()
                    .find_map(|c| c["text"].as_str())
                    .and_then(|t| serde_json::from_str(t).ok())
                    .unwrap_or(Value::Null),
            }),
            Ok(_) => {
                tracing::info!(device = %id.0, tool, "the device refused a fallback call");
                None
            }
            Err(e) => {
                tracing::info!(device = %id.0, tool, "a fallback call failed: {e}");
                None
            }
        }
    }
}

/// The text of a message, an image as "[file]".
fn words(content: &Content) -> String {
    match content {
        Content::Text(t) => t.clone(),
        Content::Parts(parts) => parts
            .iter()
            .map(|p| match p {
                Part::Text { text } => text.as_str(),
                Part::Image { .. } => "[file]",
            })
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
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
