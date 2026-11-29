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

use alexia_core::lane::lane;
use alexia_core::{commands, permissions};
use alexia_core::{Brain, BrainError, Budget, Bus, DraftSink, Event, Lane, Origin, Reply, Turn};
use alexia_gateway::{Channel, ChatRef, Error as GwError, Inbound, MsgRef, Outbound};
use alexia_mcp::{Hold, McpHost, PluginId};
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
/// The channel local-only pauses.
pub const TELEGRAM: &str = "telegram";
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

    /// `c` as the gateway should get it: Telegram wrapped so local-only can pause it.
    pub fn channel(&self, c: Arc<dyn Channel>) -> Arc<dyn Channel> {
        if c.name() != TELEGRAM {
            return c;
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
        } else if was.0 {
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
            hold_capped(&self.host, Hold::Kill, commands::all_plugins(&self.host)).await;
        }
        if permissions::is_local_only(&self.store) {
            hold_capped(&self.host, Hold::LocalOnly, net_plugins(&self.host)).await;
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

/// Stops everything, from `from` (a face: "telegram", "window", "pc", "device"): every run's
/// token first, then the flag, `Killed`, and every plugin held, waiting at most
/// `commands::HOLD_CAP`. No model and no plugin is awaited past that; `sync` does the rest.
pub async fn kill(parts: &Parts, from: &str) {
    lock(&parts.runs).cancel();
    let at = now_ms();
    if let Err(why) = commands::set_killed(&parts.store, from, at) {
        tracing::error!("{why}");
    }
    parts.bus.publish(Event::Killed { at });
    hold_capped(&parts.host, Hold::Kill, commands::all_plugins(&parts.host)).await;
}

/// Local-only's plugins: each whose manifest requires one of `commands::NET_CAPS`.
fn net_plugins(host: &McpHost) -> Vec<PluginId> {
    host.manifests()
        .into_iter()
        .filter(|d| {
            d.manifest
                .requires
                .iter()
                .any(|r| commands::NET_CAPS.contains(&r.cap.as_str()))
        })
        .map(|d| PluginId(d.manifest.id))
        .collect()
}

/// `commands::hold_capped` for `why`: each of `ids` held at once, waiting at most
/// `commands::HOLD_CAP`; a stop still under way goes on in the background.
async fn hold_capped(host: &McpHost, why: Hold, ids: Vec<PluginId>) {
    let stops: Vec<_> = ids
        .into_iter()
        .map(|id| {
            let host = host.clone();
            tokio::spawn(async move { host.hold_for(why, &[id]).await })
        })
        .collect();
    let all = async {
        for s in stops {
            let _ = s.await;
        }
    };
    if tokio::time::timeout(commands::HOLD_CAP, all).await.is_err() {
        tracing::warn!("some plugins were still stopping after 2 s; they stop in the background");
    }
}

/// Positively the owner's chat, failing closed (as `agent::guest_turn` decides): the channel's
/// primary chat, or, when no guest has it, a live paired device on a device face or a chat in
/// `_core/<channel>_owners`. A store error, a guest's chat or an unknown chat is not the owner.
/// The window and this PC are the owner; the scheduler never is.
pub fn is_owner(store: &Store, origin: &Origin) -> bool {
    let Origin::Channel { channel, chat } = origin else {
        return matches!(origin, Origin::Window | Origin::Desktop);
    };
    match store.primary_chat(channel) {
        Ok(Some(p)) if p == *chat => return true,
        Ok(_) => {}
        Err(_) => return false,
    }
    if !matches!(store.guest_of(channel, chat), Ok(None)) {
        return false;
    }
    if ["device", "phone"].contains(&channel.as_str())
        && matches!(store.device(chat), Ok(Some(d)) if d.revoked_at.is_none())
    {
        return true;
    }
    matches!(
        store.kv_get("_core", &format!("{channel}_owners")),
        Ok(Some(serde_json::Value::Array(ids))) if ids.iter().any(|id| match id {
            serde_json::Value::String(s) => s == chat,
            serde_json::Value::Number(n) => n.to_string() == *chat,
            _ => false,
        })
    )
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
        let owner_command =
            lane(&turn.content) == Lane::Command && is_owner(store, &turn.origin);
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
