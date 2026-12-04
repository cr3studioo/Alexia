// SPDX-License-Identifier: AGPL-3.0-only
//! (P4-36, D-P4-6) Is the hub there? When it is gone the limb first wakes the PC, then, if the PC
//! stays gone, starts the Mac's fallback brain; when the hub is back (or Telegram says 409) the
//! brain stops.
//!
//! `Machine` is the whole policy as a pure function of "now", so it needs no clock of its own;
//! `run` ticks it and carries out what it says. Hub reachable = the hub answered a presence
//! operation within [`UP_WINDOW`] ([`hub_up`]); an open link alone is not enough, since a killed
//! hub closes its links but still answers. (G-01) While the hub's last push says it is killed or
//! local-only ([`fallback::barred`]) the fallback never starts, and a running one stops.
#![allow(dead_code)]

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use alexia_core::free;
use alexia_mcp::{HostConfig, McpHost, NoUpcalls, PluginId, Timings};
use alexia_mesh::node::Node;
use alexia_mesh::ops::HubOp;
use alexia_mesh::{wol, DeviceId};
use alexia_store::{now_ms, secrets, Layout, Store};
use serde_json::json;
use tokio_util::sync::{CancellationToken, DropGuard};

use super::fallback::{self, Parts, Running};

/// Every timer of the policy.
#[derive(Clone, Debug)]
pub struct Timers {
    /// The hub has been gone this long: send the wake packet.
    pub wake_after: Duration,
    /// Send it again if the hub is still gone this long after the last one.
    pub rewake_after: Duration,
    /// The hub is still gone this long after the first wake of the outage: start the fallback.
    pub fallback_after: Duration,
    /// How often the policy looks.
    pub tick: Duration,
    /// After a start that failed (no token, no key), the wait before trying again.
    pub retry_start: Duration,
    /// After a 409, the wait before the fallback may start again.
    pub after_conflict: Duration,
}

impl Default for Timers {
    fn default() -> Timers {
        Timers {
            wake_after: Duration::from_secs(30),
            rewake_after: Duration::from_secs(600),
            fallback_after: Duration::from_millis(120_000),
            tick: Duration::from_secs(5),
            retry_start: Duration::from_secs(60),
            after_conflict: Duration::from_secs(300),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Wake,
    Start,
    Stop,
}

/// The policy's state. `step` says what to do now; `started` and `stopped` report what happened.
#[derive(Debug)]
pub struct Machine {
    t: Timers,
    lost_since: Option<Instant>,
    first_wake: Option<Instant>,
    last_wake: Option<Instant>,
    on: bool,
    no_start_before: Option<Instant>,
    /// The hub is killed or local-only: never start, stop a running fallback.
    barred: bool,
}

impl Machine {
    pub fn new(t: Timers) -> Machine {
        Machine {
            t,
            lost_since: None,
            first_wake: None,
            last_wake: None,
            on: false,
            no_start_before: None,
            barred: false,
        }
    }

    pub fn running(&self) -> bool {
        self.on
    }

    /// The hub's switch as the limb last heard it: true while killed or local-only.
    pub fn bar(&mut self, barred: bool) {
        self.barred = barred;
    }

    pub fn step(&mut self, now: Instant, reachable: bool, conflict: bool) -> Vec<Action> {
        let mut out = Vec::new();
        if reachable {
            self.lost_since = None;
            self.first_wake = None;
            self.last_wake = None;
            self.no_start_before = None;
            if self.on {
                out.push(Action::Stop);
            }
            return out;
        }
        let lost = *self.lost_since.get_or_insert(now);
        if self.on && conflict {
            // The hub reads Telegram again; leave it be for a while even if no link is open yet.
            self.no_start_before = Some(now + self.t.after_conflict);
            out.push(Action::Stop);
            return out;
        }
        let waited = |since: Instant| now.saturating_duration_since(since);
        if waited(lost) >= self.t.wake_after
            && self
                .last_wake
                .is_none_or(|w| waited(w) >= self.t.rewake_after)
        {
            out.push(Action::Wake);
            self.first_wake.get_or_insert(now);
            self.last_wake = Some(now);
        }
        if self.barred {
            if self.on {
                out.push(Action::Stop);
            }
            return out;
        }
        if !self.on
            && self
                .first_wake
                .is_some_and(|w| waited(w) >= self.t.fallback_after)
            && self.no_start_before.is_none_or(|b| now >= b)
        {
            out.push(Action::Start);
        }
        out
    }

    /// The outcome of a `Start`.
    pub fn started(&mut self, now: Instant, ok: bool) {
        self.on = ok;
        if !ok {
            self.no_start_before = Some(now + self.t.retry_start);
        }
    }

    /// A `Stop` was carried out.
    pub fn stopped(&mut self) {
        self.on = false;
    }
}

/// How many links from the hub are open.
static LINKS: AtomicUsize = AtomicUsize::new(0);

/// Held by `serve` for as long as it serves one link.
pub struct LinkGuard(());

pub fn link() -> LinkGuard {
    LINKS.fetch_add(1, Ordering::SeqCst);
    LinkGuard(())
}

impl Drop for LinkGuard {
    fn drop(&mut self) {
        LINKS.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn link_open() -> bool {
    LINKS.load(Ordering::SeqCst) > 0
}

/// The hub answered an operation this recently: it is up (killed or not).
pub const UP_WINDOW: Duration = Duration::from_secs(20);
/// When the hub last answered one (`now_ms`), 0 for never.
static HEARD: AtomicI64 = AtomicI64::new(0);
/// The limb's mesh node, set by `run` once it is up: the watcher's probe goes through it.
static NODE: OnceLock<Arc<Node>> = OnceLock::new();

pub fn set_node(node: Arc<Node>) {
    let _ = NODE.set(node);
}

/// The hub answered just now.
pub fn heard() {
    HEARD.store(now_ms(), Ordering::SeqCst);
}

/// The hub answered within [`UP_WINDOW`].
pub fn hub_up() -> bool {
    let window = i64::try_from(UP_WINDOW.as_millis()).unwrap_or(i64::MAX);
    now_ms().saturating_sub(HEARD.load(Ordering::SeqCst)) < window
}

/// One presence report to each paired hub; [`heard`] when one answers.
async fn probe(node: &Node, store: &Store) {
    let hubs = store
        .devices()
        .unwrap_or_default()
        .into_iter()
        .filter(|d| d.role == "hub" && d.revoked_at.is_none());
    let idle = alexia_mesh::presence::idle_now().await;
    for hub in hubs {
        let hub = DeviceId(hub.id);
        // Unknown idle: idle for ever, so the probe never makes the owner "here".
        let op = HubOp::Presence {
            from: hub.clone(),
            idle_ms: idle.as_ref().map_or(u64::MAX, |i| i.idle_ms),
            locked: idle.as_ref().is_some_and(|i| i.locked),
        };
        match node.send_op(&hub, &op).await {
            Ok(()) => heard(),
            Err(e) => tracing::debug!("the hub did not answer: {e}"),
        }
    }
}

/// What the watcher starts and stops.
#[async_trait::async_trait]
pub trait Control: Send + Sync {
    /// `Err` is the sentence `status` shows for why the fallback is not running.
    async fn start(&self) -> Result<(), String>;
    async fn stop(&self);
    /// Telegram said 409 to the running fallback.
    fn conflicted(&self) -> bool;
    /// The hub is killed or local-only: the fallback must not run.
    fn barred(&self) -> bool {
        false
    }
}

pub type Wake = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// Ticks `Machine` until `cancel`, then stops the fallback.
pub async fn run(
    t: Timers,
    reachable: Arc<dyn Fn() -> bool + Send + Sync>,
    wake: Wake,
    control: Arc<dyn Control>,
    cancel: CancellationToken,
) {
    let tick = t.tick;
    let mut machine = Machine::new(t);
    loop {
        tokio::select! {
            () = cancel.cancelled() => break,
            () = tokio::time::sleep(tick) => {}
        }
        machine.bar(control.barred());
        let actions = machine.step(Instant::now(), reachable(), control.conflicted());
        for action in actions {
            match action {
                Action::Wake => wake().await,
                Action::Start => {
                    let started = control.start().await;
                    machine.started(Instant::now(), started.is_ok());
                }
                Action::Stop => {
                    control.stop().await;
                    machine.stopped();
                }
            }
        }
    }
    control.stop().await;
}

/// Builds a fresh `Parts` each time the fallback starts (a stopped host is not reused).
pub type Make = Box<dyn Fn() -> Pin<Box<dyn Future<Output = Parts> + Send>> + Send + Sync>;

/// The real `Control`: one fallback brain at a time, its why in kv `_limb`/`fallback_status`.
pub struct Live {
    make: Make,
    store: Option<Arc<Store>>,
    now: Mutex<Option<Running>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Live {
    pub fn new(make: Make, store: Option<Arc<Store>>) -> Live {
        Live {
            make,
            store,
            now: Mutex::new(None),
        }
    }

    pub fn running(&self) -> bool {
        lock(&self.now).is_some()
    }

    fn say(&self, running: bool, why: &str) {
        if let Some(store) = &self.store {
            let v = json!({ "running": running, "why": why, "at": now_ms() });
            if let Err(e) = store.kv_set(fallback::KV_NS, fallback::KV_STATUS, &v) {
                tracing::warn!("the fallback's status could not be saved: {e}");
            }
        }
    }
}

#[async_trait::async_trait]
impl Control for Live {
    async fn start(&self) -> Result<(), String> {
        if self.running() {
            return Ok(());
        }
        if let Some(why) = self.store.as_deref().and_then(fallback::barred) {
            self.say(false, why);
            return Err(why.into());
        }
        let result = fallback::start((self.make)().await).await;
        match result {
            Ok(r) => {
                *lock(&self.now) = Some(r);
                tracing::info!("the PC is gone: the Mac answers on Telegram until it is back");
                self.say(true, "The PC is off, so the Mac is answering on Telegram.");
                Ok(())
            }
            Err(why) => {
                tracing::info!("the Mac's fallback did not start: {why}");
                self.say(false, &why);
                Err(why)
            }
        }
    }

    async fn stop(&self) {
        let running = lock(&self.now).take();
        if let Some(r) = running {
            r.stop().await;
            tracing::info!("the Mac's fallback stopped");
            let why = self.store.as_deref().and_then(fallback::barred);
            self.say(
                false,
                why.unwrap_or("The PC is back, so the fallback is off."),
            );
        }
    }

    fn conflicted(&self) -> bool {
        lock(&self.now).as_ref().is_some_and(Running::conflicted)
    }

    fn barred(&self) -> bool {
        self.store.as_deref().and_then(fallback::barred).is_some()
    }
}

/// The hub's wake addresses (its Hello, stored at pairing), as the packet wants them.
fn hub_macs(store: &Store) -> Vec<[u8; 6]> {
    store
        .devices()
        .unwrap_or_default()
        .into_iter()
        .filter(|d| d.role == "hub")
        .flat_map(|d| {
            d.hello
                .get("wake")
                .and_then(|w| w.as_array().cloned())
                .unwrap_or_default()
        })
        .filter_map(|m| m.as_str().and_then(wol::parse_mac))
        .collect()
}

fn enabled(store: &Store) -> Vec<PluginId> {
    store
        .kv_get("_limb", "enabled")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .map(|ids| ids.into_iter().map(PluginId).collect())
        .unwrap_or_default()
}

/// The limb's data folder, as `cli::layout` has it.
fn layout() -> Layout {
    Layout::new(alexia_store::data_dir().join("limb"))
}

/// What the fallback is built from on this Mac: its store, its keychain, its plugins.
async fn parts(store: Arc<Store>) -> Parts {
    let layout = layout();
    let free: Vec<_> = free::configured()
        .into_iter()
        .filter(|p| free::key_for(p.row()).is_some())
        .collect();
    let rows = free.iter().map(|p| p.row().clone()).collect();
    let providers = free
        .into_iter()
        .map(|p| Arc::new(p) as Arc<dyn alexia_core::Provider>)
        .collect();
    let mut plugin_dirs = vec![layout.extensions()];
    plugin_dirs.extend(std::env::var_os("ALEXIA_PLUGINS_DIR").map(PathBuf::from));
    let host = McpHost::new(
        HostConfig {
            layout: Layout::new(layout.root.clone()),
            plugin_dirs,
            node: std::env::var_os("ALEXIA_NODE").map_or_else(|| "node".into(), PathBuf::from),
            timings: Timings::default(),
            dial: None,
        },
        store.clone(),
        Arc::new(NoUpcalls),
        Arc::new(|_| {}),
    );
    Parts {
        enabled: enabled(&store),
        token: secrets::get("_core", "telegram_bot_token").ok().flatten(),
        api_base: std::env::var("ALEXIA_TELEGRAM_API")
            .ok()
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| "https://api.telegram.org".into()),
        poll_s: 50,
        store,
        layout,
        host,
        providers,
        rows,
    }
}

/// Starts the watcher for `alexia-limb run`. It ends when the returned guard is dropped.
pub fn spawn() -> DropGuard {
    let cancel = CancellationToken::new();
    let guard = cancel.clone().drop_guard();
    let store = match Store::open(&layout().db()) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            tracing::warn!("the Mac's fallback is off: the limb's data could not be opened ({e})");
            return guard;
        }
    };
    fallback::set_tool_store(store.clone());
    let make: Make = {
        let store = store.clone();
        Box::new(move || {
            let store = store.clone();
            Box::pin(parts(store))
        })
    };
    let control = Arc::new(Live::new(make, Some(store.clone())));
    {
        let (store, cancel, every) = (store.clone(), cancel.clone(), Timers::default().tick);
        tokio::spawn(async move {
            loop {
                if let Some(node) = NODE.get() {
                    probe(node, &store).await;
                }
                tokio::select! {
                    () = cancel.cancelled() => return,
                    () = tokio::time::sleep(every) => {}
                }
            }
        });
    }
    let wake: Wake = Arc::new(move || {
        let macs = hub_macs(&store);
        Box::pin(async move {
            if macs.is_empty() {
                return;
            }
            tracing::info!("the hub is gone: waking the PC");
            if let Err(e) = wol::wake(&macs).await {
                tracing::warn!("the wake packet could not be sent: {e}");
            }
        })
    });
    tokio::spawn(run(
        Timers::default(),
        Arc::new(hub_up),
        wake,
        control,
        cancel,
    ));
    guard
}
