// SPDX-License-Identifier: AGPL-3.0-only
//! (P4-39, TR-07, TR-10) The kill switch and local-only, on the hub.
//!
//! kv is the truth: `_core`/`killed` and `_core`/`local_only`. They are written by core's
//! `/kill`, `/resume` and `/localonly`, by `alexia-hub kill|resume|localonly` from another
//! process, and here, for a limb's kill operation (`Event::Killed` from `devices`).
//! [`Parts::sync`] makes the hub match them: every run's token cancelled ([`Killable`] ties each
//! turn to [`Parts::runs`], and refuses turns while stopped, which also pauses the scheduler),
//! plugins held (device servers too, which closes their links), Telegram paused ([`Pausable`]).
//! It runs on every `Killed`, `Resumed` and `SettingsChanged`, and once a second.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use alexia_core::agent::{owner_chat, primary_counts};
use alexia_core::lane::lane;
use alexia_core::{commands, permissions};
use alexia_core::{Brain, BrainError, Budget, Bus, DraftSink, Event, Lane, Origin, Reply, Turn};
use alexia_gateway::{Channel, ChatRef, Error as GwError, Inbound, MsgRef, Outbound, CHAT_CHANNEL};
use alexia_mcp::{CallCtx, Hold, McpHost, PluginId};
use alexia_store::{now_ms, Ms, Store};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

/// How often kv is read again: another process (`alexia-hub kill`) is heard within this.
pub const LOOK: Duration = Duration::from_secs(1);
/// How long local-only waits for its one Telegram message to go out (the reply to a
/// `/localonly on` typed there) before sending it to the primary chat itself.
pub const LAST_WORD: Duration = Duration::from_secs(5);
/// (G-03) The longest a kill waits for each paired Mac to hear it is killed (`fallback.context`)
/// before the device servers are held, which closes their links.
pub const TELL_CAP: Duration = Duration::from_secs(2);
/// kv `killed.from` for a limb's kill operation (the event does not say which device).
pub const DEVICE: &str = "device";
/// What `resume` says to anyone but the owner.
pub const NOT_OWNER: &str =
    "Only the owner can start Alexia again: from their own chat, this PC's window or `alexia-hub resume`.";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The switch's parts.
pub struct Parts {
    pub store: Arc<Store>,
    pub bus: Bus,
    pub host: McpHost,
    root: CancellationToken,
    /// Every turn's token is a child of this. A kill cancels it; a resume puts a fresh child of
    /// `root` in its place.
    runs: Mutex<CancellationToken>,
    /// What `sync` last carried out: (killed, local-only).
    applied: tokio::sync::Mutex<(bool, bool)>,
    /// The channels local-only pauses.
    paused: Mutex<Vec<Arc<Pausable>>>,
    /// When the last resume was: a `Killed` from before it is not a kill any more.
    resumed_at: Mutex<Ms>,
}

impl Parts {
    pub fn new(store: Arc<Store>, bus: Bus, host: McpHost, root: &CancellationToken) -> Arc<Parts> {
        Arc::new(Parts {
            store,
            bus,
            host,
            root: root.clone(),
            runs: Mutex::new(root.child_token()),
            applied: tokio::sync::Mutex::new((false, false)),
            paused: Mutex::default(),
            resumed_at: Mutex::new(0),
        })
    }

    /// The token runs are tied to now.
    pub fn runs(&self) -> CancellationToken {
        lock(&self.runs).clone()
    }

    pub fn killed(&self) -> bool {
        commands::is_killed(&self.store)
    }

    /// `c` as the gateway should get it: the chat channel wrapped so local-only can pause it,
    /// and its name kept as the one guests join on (kv `_core`/`chat_channel`, G-03).
    pub fn channel(&self, c: Arc<dyn Channel>) -> Arc<dyn Channel> {
        if c.name() != CHAT_CHANNEL {
            return c;
        }
        if let Err(why) = commands::set_chat_channel(&self.store, c.name()) {
            tracing::warn!("{why}");
        }
        let p = Arc::new(Pausable::new(c, self.store.clone()));
        lock(&self.paused).push(p.clone());
        p
    }

    /// Makes the hub match kv. With `announce`, a change found here (written by another
    /// process) is published as `Killed` / `Resumed`.
    pub async fn sync(&self, announce: bool) {
        let want = (
            commands::is_killed(&self.store),
            permissions::is_local_only(&self.store),
        );
        let mut applied = self.applied.lock().await;
        let was = *applied;
        if want == was {
            return;
        }
        if want.0 {
            lock(&self.runs).cancel();
        }
        if want.0 && !was.0 {
            // Core's `/kill` (or another process) held all but the device servers: each Mac
            // hears it is killed before `rehold` closes its link (G-03).
            tell_macs(&self.host, &self.store).await;
        } else if was.0 && !want.0 {
            *lock(&self.runs) = self.root.child_token();
        }
        if want.1 != was.1 {
            for p in lock(&self.paused).iter() {
                if want.1 {
                    p.pause();
                } else {
                    p.unpause();
                }
            }
        }
        // Each switch releases its own holds only: a game's GPU hold, or the other switch's,
        // stays.
        if was.0 && !want.0 {
            self.host.release_for(Hold::Kill);
        }
        if was.1 && !want.1 {
            self.host.release_for(Hold::LocalOnly);
        }
        self.rehold().await;
        *applied = want;
        drop(applied);
        if announce && want.0 != was.0 {
            let at = now_ms();
            self.bus.publish(if want.0 {
                Event::Killed { at }
            } else {
                Event::Resumed { at }
            });
        }
    }

    /// Holds what kv says must be held, each for its own reason. After a game ends this is a
    /// no-op in effect (the game releases only its own holds), and cheap.
    pub async fn rehold(&self) {
        if commands::is_killed(&self.store) {
            commands::hold_capped_for(&self.host, Hold::Kill, commands::all_plugins(&self.host))
                .await;
        }
        if permissions::is_local_only(&self.store) {
            commands::hold_capped_for(
                &self.host,
                Hold::LocalOnly,
                commands::net_plugins(&self.host),
            )
            .await;
        }
    }

    /// `sync` on every kill, resume and settings change, and every [`LOOK`], until `cancel`.
    /// The first look is at once, so a hub that starts killed stays killed. A `Killed` with no
    /// flag behind it is a limb's operation (`devices`), carried out with [`kill`]; a `Resumed`
    /// (core's `/resume`) is finished with [`resume`].
    pub fn spawn(self: &Arc<Self>, tracker: &TaskTracker, cancel: CancellationToken) {
        let me = self.clone();
        let mut rx = self.bus.subscribe();
        tracker.spawn(async move {
            let mut tick = tokio::time::interval(LOOK);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                let announce = tokio::select! {
                    () = cancel.cancelled() => return,
                    _ = tick.tick() => true,
                    e = rx.recv() => match e {
                        Ok(e) => match &*e {
                            Event::Killed { at } => {
                                let after_resume = *at > *lock(&me.resumed_at);
                                if after_resume && !me.killed() {
                                    kill(&me, DEVICE).await;
                                }
                                false
                            }
                            Event::Resumed { at } => {
                                {
                                    let mut last = lock(&me.resumed_at);
                                    *last = (*last).max(*at);
                                }
                                // Core only takes `/resume` from the owner.
                                if let Err(why) = resume(&me, &Origin::Desktop).await {
                                    tracing::warn!("{why}");
                                }
                                continue;
                            }
                            Event::SettingsChanged { .. } => false,
                            _ => continue,
                        },
                        Err(RecvError::Lagged(_)) => false,
                        Err(RecvError::Closed) => return,
                    },
                };
                me.sync(announce).await;
            }
        });
    }
}

/// Stops everything, from `from` (a face: the chat channel, "window", "pc", "device"): every
/// run's token first, then the flag, `Killed`, and every plugin but the device servers held;
/// then each paired Mac is told it is killed ([`tell_macs`], at most [`TELL_CAP`]), and only then
/// are the device servers held, which closes their links (G-03). Each hold waits at most
/// `commands::HOLD_CAP`; no model and no plugin is awaited past that; `sync` does the rest.
pub async fn kill(parts: &Parts, from: &str) {
    lock(&parts.runs).cancel();
    if let Err(why) = commands::kill_switch(&parts.store, &parts.bus, &parts.host, from).await {
        tracing::error!("{why}");
    }
    tell_macs(&parts.host, &parts.store).await;
    commands::hold_capped_for(
        &parts.host,
        Hold::Kill,
        commands::device_servers(&parts.host),
    )
    .await;
}

/// (G-01, G-03) Pushes the switch as kv has it now (`killed`, `local_only`) in a
/// `fallback.context` to every device that declares it (each paired Mac), all at once, waiting
/// at most [`TELL_CAP`] for each. No context rides along: `fallback::Fallback` pushes that; a
/// push without `chat` leaves the Mac's context as it was. A Mac that does not answer in time
/// is logged, not waited on.
pub async fn tell_macs(host: &McpHost, store: &Store) {
    let mut args = serde_json::Map::new();
    args.insert("killed".into(), commands::is_killed(store).into());
    args.insert(
        "local_only".into(),
        permissions::is_local_only(store).into(),
    );
    let Ok(tools) = tokio::time::timeout(TELL_CAP, host.tools()).await else {
        tracing::warn!("the devices' tools were not listed in time; no Mac was told of the switch");
        return;
    };
    let macs: Vec<PluginId> = tools
        .into_iter()
        .filter(|t| t.tool.name == "fallback.context")
        .map(|t| t.plugin)
        .collect();
    let calls: Vec<_> = macs
        .into_iter()
        .map(|id| {
            let (host, args) = (host.clone(), args.clone());
            tokio::spawn(async move {
                let call = host.call_tool(&id, "fallback.context", args, CallCtx::default());
                match tokio::time::timeout(TELL_CAP, call).await {
                    Ok(Ok(r)) if r.is_error != Some(true) => {}
                    Ok(_) => tracing::info!(device = %id.0, "a Mac refused the switch"),
                    Err(_) => {
                        tracing::info!(device = %id.0, "a Mac did not hear the switch in time")
                    }
                }
            })
        })
        .collect();
    for c in calls {
        let _ = c.await;
    }
}

/// Positively the owner's chat, failing closed (as `agent::guest_turn` decides): the channel's
/// primary chat (not on speech: [`primary_counts`]), or, when no guest has it, [`owner_chat`]
/// (shared with the agent): this PC's own mic on speech, a live paired device on a device face
/// (speech too) or, off speech, a chat in `_core/<channel>_owners`.
/// A store error, a guest's chat, a revoked device or an unknown chat is not the owner. The
/// window and this PC are the owner; the scheduler never is.
pub fn is_owner(store: &Store, origin: &Origin) -> bool {
    let Origin::Channel { channel, chat } = origin else {
        return matches!(origin, Origin::Window | Origin::Desktop);
    };
    if primary_counts(channel) {
        match store.primary_chat(channel) {
            Ok(Some(p)) if p == *chat => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    if !matches!(store.guest_of(channel, chat), Ok(None)) {
        return false;
    }
    matches!(owner_chat(store, channel, chat), Ok(true))
}

/// Starts again: the flag cleared, the kill's holds released (local-only's and a game's stay),
/// runs allowed, `Resumed`. Only from an owner face ([`is_owner`]): never a guest's or an
/// unknown chat, never the scheduler. Ok(false) when nothing was stopped.
pub async fn resume(parts: &Parts, origin: &Origin) -> Result<bool, String> {
    if !is_owner(&parts.store, origin) {
        return Err(NOT_OWNER.into());
    }
    *lock(&parts.resumed_at) = now_ms();
    let was = commands::clear_killed(&parts.store)?;
    {
        let mut runs = lock(&parts.runs);
        if runs.is_cancelled() {
            *runs = parts.root.child_token();
        }
    }
    parts.host.release_for(Hold::Kill);
    parts.sync(false).await;
    parts.rehold().await;
    if was {
        parts.bus.publish(Event::Resumed { at: now_ms() });
    }
    Ok(was)
}

/// The brain the gateway, the window and the scheduler get: each turn's token is tied to the
/// switch, and while stopped a turn is refused (a scheduled one quietly, as stopped). The
/// owner's commands always go through, so `/resume` can.
pub struct Killable {
    parts: Arc<Parts>,
    inner: Arc<dyn Brain>,
}

impl Killable {
    pub fn new(parts: &Arc<Parts>, inner: Arc<dyn Brain>) -> Arc<Killable> {
        Arc::new(Killable {
            parts: parts.clone(),
            inner,
        })
    }
}

#[async_trait::async_trait]
impl Brain for Killable {
    async fn reply(
        &self,
        turn: Turn,
        draft: DraftSink,
        cancel: CancellationToken,
    ) -> Result<Reply, BrainError> {
        let store = &self.parts.store;
        let owner_command = lane(&turn.content) == Lane::Command && is_owner(store, &turn.origin);
        if owner_command {
            return self.inner.reply(turn, draft, cancel).await;
        }
        let runs = self.parts.runs();
        if runs.is_cancelled() || commands::is_killed(store) {
            return Err(match turn.origin {
                Origin::Scheduler { .. } => BrainError::Cancelled,
                _ => BrainError::Unavailable(commands::STOPPED.into()),
            });
        }
        let tied = runs.child_token();
        let watcher = {
            let tied = tied.clone();
            tokio::spawn(async move {
                tokio::select! {
                    () = cancel.cancelled() => tied.cancel(),
                    () = tied.cancelled() => {}
                }
            })
        };
        let reply = self.inner.reply(turn, draft, tied).await;
        watcher.abort();
        reply
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gate {
    Open,
    /// Paused, but the one local-only message may still go out.
    LastWord,
    Shut,
}

/// A channel local-only can pause: while not open nothing is read, and nothing is sent but
/// `commands::LOCAL_ONLY_ON`, once.
pub struct Pausable {
    inner: Arc<dyn Channel>,
    store: Arc<Store>,
    gate: watch::Sender<Gate>,
}

impl Pausable {
    fn new(inner: Arc<dyn Channel>, store: Arc<Store>) -> Pausable {
        Pausable {
            inner,
            store,
            gate: watch::Sender::new(Gate::Open),
        }
    }

    fn gate(&self) -> Gate {
        *self.gate.borrow()
    }

    pub fn paused(&self) -> bool {
        self.gate() != Gate::Open
    }

    /// Stops reading now; after the one message (or [`LAST_WORD`], when it is sent here to the
    /// primary chat) stops sending too.
    pub fn pause(self: &Arc<Self>) {
        let opened = self.gate.send_if_modified(|g| {
            let open = *g == Gate::Open;
            if open {
                *g = Gate::LastWord;
            }
            open
        });
        if !opened {
            return;
        }
        let me = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(LAST_WORD).await;
            if me.gate() != Gate::LastWord {
                return;
            }
            match me.store.primary_chat(me.inner.name()) {
                Ok(Some(chat)) => {
                    let out = Outbound {
                        text: commands::LOCAL_ONLY_ON.into(),
                        files: Vec::new(),
                        voice: false,
                    };
                    let sent = tokio::time::timeout(
                        Duration::from_secs(10),
                        me.inner.send(&ChatRef { chat }, &out),
                    )
                    .await;
                    if !matches!(sent, Ok(Ok(_))) {
                        tracing::warn!("the local-only message did not reach Telegram");
                    }
                }
                Ok(None) => {}
                Err(e) => tracing::warn!("Telegram's primary chat could not be read: {e}"),
            }
            me.shut();
        });
    }

    pub fn unpause(&self) {
        self.gate.send_replace(Gate::Open);
    }

    fn shut(&self) {
        self.gate.send_if_modified(|g| {
            let last = *g == Gate::LastWord;
            if last {
                *g = Gate::Shut;
            }
            last
        });
    }

    /// Whether `text` may go out now.
    fn may_say(&self, text: &str) -> bool {
        match self.gate() {
            Gate::Open => true,
            Gate::LastWord => text == commands::LOCAL_ONLY_ON,
            Gate::Shut => false,
        }
    }

    /// After `text` went out: the last word shuts the gate.
    fn said(&self, text: &str) {
        if text == commands::LOCAL_ONLY_ON {
            self.shut();
        }
    }
}

#[async_trait::async_trait]
impl Channel for Pausable {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn budget(&self) -> Budget {
        self.inner.budget()
    }

    async fn next(&self, cancel: CancellationToken) -> Result<Vec<Inbound>, GwError> {
        let mut rx = self.gate.subscribe();
        if self.paused() {
            let open = async { rx.wait_for(|g| *g == Gate::Open).await.is_ok() };
            tokio::select! {
                () = cancel.cancelled() => {}
                _ = open => {}
            }
            return Ok(Vec::new());
        }
        // A pause cuts a long poll short; what it would have read is read after.
        let paused = async { rx.wait_for(|g| *g != Gate::Open).await.is_ok() };
        tokio::select! {
            got = self.inner.next(cancel.clone()) => got,
            _ = paused => Ok(Vec::new()),
        }
    }

    async fn react(&self, chat: &ChatRef, msg: &MsgRef, emoji: &str) -> Result<(), GwError> {
        if self.paused() {
            return Ok(());
        }
        self.inner.react(chat, msg, emoji).await
    }

    async fn typing(&self, chat: &ChatRef) -> Result<(), GwError> {
        if self.paused() {
            return Ok(());
        }
        self.inner.typing(chat).await
    }

    async fn send(&self, chat: &ChatRef, out: &Outbound) -> Result<MsgRef, GwError> {
        if !self.may_say(&out.text) {
            return Err(GwError::Unreachable);
        }
        let sent = self.inner.send(chat, out).await;
        self.said(&out.text);
        sent
    }

    async fn notify(
        &self,
        chat: &ChatRef,
        text: &str,
        buttons: &[(String, String)],
    ) -> Result<MsgRef, GwError> {
        if !self.may_say(text) {
            return Err(GwError::Unreachable);
        }
        let sent = self.inner.notify(chat, text, buttons).await;
        self.said(text);
        sent
    }

    async fn draft(&self, chat: &ChatRef, text: Option<&str>) -> Result<(), GwError> {
        if self.paused() {
            return Ok(());
        }
        self.inner.draft(chat, text).await
    }

    async fn edit(&self, chat: &ChatRef, msg: &MsgRef, text: &str) -> Result<(), GwError> {
        if !self.may_say(text) {
            return Err(GwError::Unreachable);
        }
        let edited = self.inner.edit(chat, msg, text).await;
        self.said(text);
        edited
    }

    async fn ask(
        &self,
        chat: &ChatRef,
        text: &str,
        cancel: CancellationToken,
    ) -> Result<Option<bool>, GwError> {
        if self.paused() {
            return Ok(None);
        }
        self.inner.ask(chat, text, cancel).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alexia_store::DeviceRow;
    use serde_json::{json, Value};

    fn paired(store: &Store, id: &str) {
        store
            .device_put(&DeviceRow {
                id: id.into(),
                name: id.into(),
                endpoint: format!("ep-{id}"),
                role: "limb".into(),
                platform: "test".into(),
                hello: Value::Null,
                hints: Value::Null,
                paired_at: 1,
                last_seen: None,
                revoked_at: None,
            })
            .unwrap();
    }

    /// A turn on the speech channel (named here: `kill.rs` is also included by path into
    /// tests that have no speech module).
    fn spoken(chat: &str) -> Origin {
        Origin::Channel {
            channel: "speech".into(),
            chat: chat.into(),
        }
    }

    #[test]
    fn spoken_owner_is_this_pc_or_a_live_device() {
        let store = Store::open_in_memory().unwrap();
        paired(&store, "mac1");
        paired(&store, "old");
        assert!(store.device_revoke("old", 2).unwrap());
        assert!(is_owner(&store, &spoken("hub")));
        assert!(is_owner(&store, &spoken("mac1")));
        assert!(!is_owner(&store, &spoken("old")));
        assert!(!is_owner(&store, &spoken("nobody")));
        // `hub` is this PC only on speech, not on another face.
        let elsewhere = Origin::Channel {
            channel: "device".into(),
            chat: "hub".into(),
        };
        assert!(!is_owner(&store, &elsewhere));
    }

    /// (P6-21) On speech, a chat in `_core/speech_owners` or the channel's primary chat is
    /// not the owner unless it is this PC or a live device. Other channels keep both rules.
    #[test]
    fn spoken_owner_ignores_owner_lists_and_the_primary_chat() {
        let store = Store::open_in_memory().unwrap();
        for channel in ["speech", "device"] {
            store
                .kv_set("_core", &format!("{channel}_owners"), &json!(["listed"]))
                .unwrap();
            store.channel_session(channel, "first").unwrap();
            assert_eq!(
                store.primary_chat(channel).unwrap().as_deref(),
                Some("first")
            );
        }
        for chat in ["listed", "first"] {
            assert!(!is_owner(&store, &spoken(chat)), "{chat} on speech");
            let elsewhere = Origin::Channel {
                channel: "device".into(),
                chat: chat.into(),
            };
            assert!(is_owner(&store, &elsewhere), "{chat} on device");
        }
        assert!(is_owner(&store, &spoken("hub")));
    }
}
