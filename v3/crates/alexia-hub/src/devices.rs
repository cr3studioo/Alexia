// SPDX-License-Identifier: AGPL-3.0-only
//! (P4-37) The owner's devices on the hub (HB-02, HB-03, HB-05, HB-06, HB-09): the mesh node,
//! each paired device hosted as a `run: "mesh"` server through [`MeshDial`], where the owner is
//! ([`Presence`], D-P4-7), which device a capability runs on ([`order`], D-P4-9) and where
//! unprompted words go ([`Mesh::follow`], D-P4-8).
//!
//! The hub never names a device: ids come from the store's `devices` rows at runtime.

use std::collections::{BTreeSet, HashMap};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use alexia_core::tools::Prefer;
use alexia_core::{Bus, Event, Origin};
use alexia_mcp::{CallCtx, Dial, DialError, McpHost, PluginId, PluginState};
use alexia_mesh::link::into_stdio;
use alexia_mesh::node::{Node, NodeConfig};
use alexia_mesh::ops::HubOp;
use alexia_mesh::presence::{self, Here, Said, Seen};
use alexia_mesh::{DeviceId, Hello, MeshEvent, Reach, Role, KEYCHAIN_HUB, PLATFORM_IOS};
use alexia_store::{now_ms, DeviceRow, Ms, Store};
use serde_json::{json, Value};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::face::{DeviceChannel, DEVICE};

/// What `call_capability_on` and a `device` argument call this PC.
pub const HUB: &str = "hub";
/// `entry.run` of a server on another device (P4-11).
pub const MESH: &str = "mesh";
/// D-P4-9: capabilities that belong where the owner is.
pub const INTERACTIVE: &[&str] = &[
    "computer.",
    "screen.",
    "clipboard.",
    "notify.",
    "browser.",
    "window.",
];
/// The longest a dial may take before the device counts as offline. `McpHost` holds the
/// server's spawn lock while it waits, so a hung link must never outlast this.
pub const DIAL_WITHIN: Duration = Duration::from_secs(5);
/// How often offline devices are tried again and the device list is re-read.
pub const EVERY: Duration = Duration::from_secs(30);
/// A presence report this fresh is a sign of the owner (`Event::Active`).
const ACTIVE_MS: u64 = 60_000;
/// kv `_core` keys: `McpHost`'s added servers (read, never written here), and what the
/// running hub last saw of each device, for `alexia-hub devices`.
const SERVERS: &str = "servers";
pub const LIVE: &str = "devices.live";
/// kv `_core`: each device's last vitals and presence, and the hub's own, with `at` (Devices page).
pub const VITALS: &str = "devices.vitals";
/// (P5-07) The phone's gateway channel; its chat is the device id.
pub const PHONE: &str = "phone";

/// (P5-07) The phone channel as the mesh sees it. A trait so this file builds without
/// `phone.rs` (tests/devices.rs compiles it alone).
pub trait Phones: Send + Sync {
    /// The phones with a live link now.
    fn connected(&self) -> Vec<String>;
    /// Close `device`'s link, if it has one.
    fn close(&self, device: &str);
}

type PhonesCell = Arc<OnceLock<Arc<dyn Phones>>>;

/// (P5-07) A phone is a paired device but never a server: it dials the hub (D-P5-1).
pub fn is_phone(row: &DeviceRow) -> bool {
    row.platform == PLATFORM_IOS
}

/// What `alexia-hub devices` shows in the platform column.
pub fn platform(row: &DeviceRow) -> &str {
    if is_phone(row) {
        PHONE
    } else {
        &row.platform
    }
}

fn phone_id(store: &Store, device: &str) -> bool {
    matches!(store.device(device), Ok(Some(row)) if is_phone(&row))
}

/// `HostConfig.dial`: opens a device's link through the mesh node, once the node is set.
pub struct MeshDial {
    store: Arc<Store>,
    node: OnceLock<Arc<Node>>,
    within: Duration,
}

impl MeshDial {
    pub fn new(store: Arc<Store>, within: Duration) -> Arc<MeshDial> {
        Arc::new(MeshDial {
            store,
            node: OnceLock::new(),
            within,
        })
    }

    /// Until this is called every dial is `Offline`. A second call does nothing.
    pub fn set_node(&self, node: Arc<Node>) {
        let _ = self.node.set(node);
    }

    /// The device a link for server `id` with `args` may go to: only a server `add_server`
    /// wrote (kv `_core`/`servers`, `run: "mesh"`, the same args) for a paired, not revoked
    /// device whose endpoint is its one argument. A folder plugin that says `run: "mesh"` is
    /// refused, whatever its args.
    fn device_for(&self, id: &PluginId, args: &[String]) -> Result<DeviceId, String> {
        const NOT_A_DEVICE: &str = "Only a paired device's server opens a device link.";
        let added = match self.store.kv_get("_core", SERVERS) {
            Ok(Some(Value::Array(list))) => list.iter().any(|s| {
                s["id"] == id.0.as_str()
                    && s["run"] == MESH
                    && s["args"].as_array().is_some_and(|a| {
                        a.len() == args.len() && a.iter().zip(args).all(|(x, y)| x == y.as_str())
                    })
            }),
            _ => false,
        };
        if !added {
            return Err(NOT_A_DEVICE.into());
        }
        match self.store.device(&id.0) {
            Ok(Some(row))
                if row.revoked_at.is_none() && args.len() == 1 && args[0] == row.endpoint =>
            {
                Ok(DeviceId(row.id))
            }
            _ => Err(NOT_A_DEVICE.into()),
        }
    }
}

/// `dial`, or `Offline` once `within` has passed.
pub async fn bounded<T>(
    within: Duration,
    dial: impl std::future::Future<Output = alexia_mesh::Result<T>>,
) -> Result<T, DialError> {
    match tokio::time::timeout(within, dial).await {
        Err(_) => Err(DialError::Offline),
        Ok(Ok(v)) => Ok(v),
        Ok(Err(alexia_mesh::Error::Refused(why))) => Err(DialError::Refused(why)),
        Ok(Err(e)) => {
            tracing::info!("a device link was not opened: {e}");
            Err(DialError::Offline)
        }
    }
}

#[async_trait::async_trait]
impl Dial for MeshDial {
    async fn dial(
        &self,
        id: &PluginId,
        args: &[String],
    ) -> Result<(ChildStdin, ChildStdout), DialError> {
        let device = self.device_for(id, args).map_err(DialError::Refused)?;
        let node = self.node.get().ok_or(DialError::Offline)?;
        let link = bounded(self.within, node.dial(&device)).await?;
        into_stdio(link).map_err(|e| DialError::Refused(format!("The link broke ({e}).")))
    }
}

/// Where the owner was last seen: each device's last presence report and the channel they
/// last wrote on. In memory: a restart starts with nobody anywhere.
#[derive(Default)]
pub struct Presence {
    /// device id → (idle ms, locked, when reported).
    seen: Mutex<HashMap<String, (u64, bool, Ms)>>,
    /// (channel, chat, when).
    said: Mutex<Option<(String, String, Ms)>>,
}

impl Presence {
    pub fn report(&self, device: &str, idle_ms: u64, locked: bool, at: Ms) {
        lock(&self.seen).insert(device.to_owned(), (idle_ms, locked, at));
    }

    pub fn said(&self, channel: &str, chat: &str, at: Ms) {
        *lock(&self.said) = Some((channel.to_owned(), chat.to_owned(), at));
    }

    pub fn forget(&self, device: &str) {
        lock(&self.seen).remove(device);
    }

    /// D-P4-7 at `now`: the hub first, then the devices by id.
    pub fn here(&self, now: Ms) -> Option<Here> {
        self.here_without(now, &BTreeSet::new())
    }

    /// `here` as if the devices in `skip` had never reported.
    pub fn here_without(&self, now: Ms, skip: &BTreeSet<String>) -> Option<Here> {
        let mut seen: Vec<Seen> = lock(&self.seen)
            .iter()
            .filter(|(d, _)| !skip.contains(*d))
            .map(|(d, (idle_ms, locked, at))| Seen {
                device: DeviceId(d.clone()),
                idle_ms: *idle_ms,
                locked: *locked,
                at: *at,
            })
            .collect();
        seen.sort_by(|a, b| {
            (a.device.0 != HUB, &a.device.0).cmp(&(b.device.0 != HUB, &b.device.0))
        });
        let said = lock(&self.said)
            .clone()
            .map(|(channel, chat, at)| Said { channel, chat, at });
        presence::here(&seen, said.as_ref(), now, presence::WINDOW_MS)
    }
}

/// D-P4-9 (the `device` argument is the host's): for an interactive capability the device the
/// owner is at, then the hub's own plugins, then the devices. `devices` are the paired ids.
pub fn order(
    cap: &str,
    providers: &[PluginId],
    devices: &BTreeSet<String>,
    here: Option<&Here>,
) -> Vec<PluginId> {
    let mut out: Vec<PluginId> = Vec::with_capacity(providers.len());
    if INTERACTIVE.iter().any(|p| cap.starts_with(p)) {
        if let Some(Here::Device(d)) = here {
            out.extend(providers.iter().filter(|p| p.0 == d.0).cloned());
        }
    }
    for local in [true, false] {
        for p in providers {
            if devices.contains(&p.0) != local && !out.contains(p) {
                out.push(p.clone());
            }
        }
    }
    out
}

/// D-P4-8: a device the owner is at is the `device` channel's chat; a channel is itself; the
/// hub (or nowhere) is None, so the gateway delivers as before.
pub fn origin(here: Option<Here>) -> Option<Origin> {
    match here? {
        Here::Device(d) if d.0 == HUB => None,
        Here::Device(d) => Some(Origin::Channel {
            channel: DEVICE.into(),
            chat: d.0,
        }),
        Here::Channel { channel, chat } => Some(Origin::Channel { channel, chat }),
    }
}

/// The node and what hangs off it. Built before `host.start`, attached after.
pub struct Mesh {
    pub node: Arc<Node>,
    pub presence: Arc<Presence>,
    pub face: Arc<DeviceChannel>,
    store: Arc<Store>,
    /// The device servers, to enable at `host.start`.
    pub servers: Vec<PluginId>,
    /// (P5-07) Set once the phone channel exists.
    phones: PhonesCell,
}

/// How `attach` runs: tests shorten the period and leave this PC's own input out.
pub struct Options {
    pub every: Duration,
    /// Read this PC's idle time every period (Windows, macOS).
    pub hub_idle: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            every: EVERY,
            hub_idle: true,
        }
    }
}

impl Mesh {
    /// INTERFACES §2.6 between steps 2 and 7: the node (step 1), the dialer's node (step 2),
    /// a server per device (step 3). None, logged, when the node does not start: the hub runs
    /// without its devices.
    pub async fn start(store: &Arc<Store>, host: &McpHost, dial: &MeshDial) -> Option<Mesh> {
        let cfg = NodeConfig {
            keychain: KEYCHAIN_HUB.into(),
            name: computer_name(),
            role: Role::Hub,
            ephemeral: alexia_store::secrets::in_memory(),
            extra_addresses: tailscale_addresses().await,
        };
        match Node::start(cfg, store.clone()).await {
            Ok(node) => Some(Mesh::with_node(node, store, host, dial).await),
            Err(e) => {
                tracing::warn!("the mesh did not start, so no device is reachable: {e}");
                None
            }
        }
    }

    /// Steps 2 and 3 for a node already started.
    pub async fn with_node(
        node: Arc<Node>,
        store: &Arc<Store>,
        host: &McpHost,
        dial: &MeshDial,
    ) -> Mesh {
        dial.set_node(node.clone());
        // What a hub that stopped had seen is no longer true.
        let _ = store.kv_set("_core", LIVE, &json!({}));
        let mut servers = vec![];
        for row in store.devices().unwrap_or_default() {
            if is_phone(&row) {
                continue;
            }
            if let Some(id) = register(host, &row).await {
                servers.push(id);
            }
        }
        Mesh {
            node,
            presence: Arc::default(),
            face: DeviceChannel::new(host.clone()),
            store: store.clone(),
            servers,
            phones: PhonesCell::default(),
        }
    }

    /// (P5-07) The phone channel: `follow` asks it which phones are connected, a revoked phone's
    /// link is closed. A second call does nothing.
    pub fn set_phones(&self, phones: Arc<dyn Phones>) {
        let _ = self.phones.set(phones);
    }

    /// `enabled` and the device servers.
    pub fn enabled(&self, enabled: &[PluginId]) -> Vec<PluginId> {
        let mut all = enabled.to_vec();
        all.extend(
            self.servers
                .iter()
                .filter(|s| !enabled.contains(s))
                .cloned(),
        );
        all
    }

    /// After `host.start`: hub operations (step 6), then mesh events, the periodic retry and
    /// the owner's channel words in one task (steps 4 and 5), until `cancel`.
    pub async fn attach(
        &self,
        host: &McpHost,
        bus: &Bus,
        tracker: &TaskTracker,
        cancel: &CancellationToken,
        opts: Options,
    ) {
        {
            let (presence, bus, face) = (self.presence.clone(), bus.clone(), self.face.clone());
            if let Err(e) = self
                .node
                .serve_ops(move |op| on_op(&presence, &bus, &face, op))
                .await
            {
                tracing::warn!("devices can't reach the hub: {e}");
            }
        }
        let task = Loop {
            node: self.node.clone(),
            host: host.clone(),
            store: self.store.clone(),
            bus: bus.clone(),
            presence: self.presence.clone(),
            phones: self.phones.clone(),
            known_phones: Mutex::new(phone_ids(&self.store)),
        };
        let (mut events, mut said) = (self.node.events(), bus.subscribe());
        let cancel = cancel.child_token();
        tracker.spawn(async move {
            let mut tick = tokio::time::interval(opts.every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    () = cancel.cancelled() => return,
                    e = events.recv() => match e {
                        Ok(e) => task.event(e).await,
                        Err(RecvError::Lagged(_)) => task.sync().await,
                        Err(RecvError::Closed) => return,
                    },
                    e = said.recv() => match e {
                        Ok(e) => task.said(&e),
                        Err(RecvError::Lagged(_)) => {}
                        Err(RecvError::Closed) => return,
                    },
                    _ = tick.tick() => {
                        task.sync().await;
                        task.retry().await;
                        task.vitals().await;
                        if opts.hub_idle {
                            if let Some(i) = presence::idle_now().await {
                                task.presence.report(HUB, i.idle_ms, i.locked, now_ms());
                            }
                        }
                    }
                }
            }
        });
    }

    /// Step 7: the order the host and the tooling try a capability's providers in.
    pub fn prefer(&self) -> Prefer {
        let (presence, store) = (self.presence.clone(), self.store.clone());
        Arc::new(move |cap, providers| {
            let devices: BTreeSet<String> = store
                .devices()
                .unwrap_or_default()
                .into_iter()
                .map(|d| d.id)
                .collect();
            order(cap, providers, &devices, presence.here(now_ms()).as_ref())
        })
    }

    /// Step 8: the gateway's `set_follow`. (P5-07) A phone the owner is at is the `phone`
    /// channel's chat while its link is up; otherwise the answer without that phone (HB-06).
    pub fn follow(&self) -> Arc<dyn Fn() -> Option<Origin> + Send + Sync> {
        let (presence, store, phones) = (
            self.presence.clone(),
            self.store.clone(),
            self.phones.clone(),
        );
        Arc::new(move || {
            let now = now_ms();
            let mut skip = BTreeSet::new();
            loop {
                let here = presence.here_without(now, &skip);
                let device = match &here {
                    Some(Here::Device(d)) if d.0 != HUB && phone_id(&store, &d.0) => d.0.clone(),
                    _ => return origin(here),
                };
                if phones
                    .get()
                    .is_some_and(|p| p.connected().contains(&device))
                {
                    return Some(Origin::Channel {
                        channel: PHONE.into(),
                        chat: device,
                    });
                }
                // Each pass skips one more device, so this ends.
                skip.insert(device);
            }
        })
    }
}

/// Step 6: one operation from a device.
fn on_op(presence: &Presence, bus: &Bus, face: &DeviceChannel, op: HubOp) {
    match op {
        HubOp::Presence {
            from,
            idle_ms,
            locked,
        } => {
            let at = now_ms();
            presence.report(&from.0, idle_ms, locked, at);
            if idle_ms < ACTIVE_MS && !locked {
                bus.publish(Event::Active { at, via: from.0 });
            }
        }
        HubOp::Face {
            from,
            text,
            reply_to,
            data,
        } => face.face(&from.0, text, reply_to, data),
        // P4-39: the kill switch (`kill.rs`) hears the event and stops everything.
        HubOp::Kill { from } => {
            tracing::warn!(device = %from.0, "a device asked to stop everything");
            bus.publish(Event::Killed { at: now_ms() });
        }
    }
}

/// `row`'s server, added if absent, trusted (the owner paired it) and enabled. None when it
/// could not be added, or when the id is someone else's: a plugin, or a server that is not
/// this device's mesh server (G-04: never trust a server this did not add).
async fn register(host: &McpHost, row: &DeviceRow) -> Option<PluginId> {
    let id = PluginId(row.id.clone());
    match host.servers().iter().find(|s| s.id == row.id) {
        Some(s) if s.run == MESH && s.args == std::slice::from_ref(&row.endpoint) => {}
        Some(_) => {
            tracing::warn!(device = %row.id, "a server the owner added has this device's id; the device is not registered");
            return None;
        }
        None if host.plugins().iter().any(|p| p.id == id) => {
            tracing::warn!(device = %row.id, "a plugin has this device's id; the device is not registered");
            return None;
        }
        None => {}
    }
    if !host.servers().iter().any(|s| s.id == row.id) {
        if let Err(e) = host
            .add_server(
                &row.id,
                &row.name,
                MESH,
                std::slice::from_ref(&row.endpoint),
            )
            .await
        {
            tracing::warn!(device = %row.id, "the device's server was not added: {e}");
            return None;
        }
    }
    if let Err(e) = host.set_reviewed(&id, true) {
        tracing::warn!(device = %row.id, "the device was not marked as the owner's: {e}");
    }
    Some(id)
}

/// The one task behind `attach`.
struct Loop {
    node: Arc<Node>,
    host: McpHost,
    store: Arc<Store>,
    bus: Bus,
    presence: Arc<Presence>,
    phones: PhonesCell,
    /// The paired phones `sync` last saw, so a phone paired or revoked elsewhere still moves
    /// connect's allowlist although it never has a server.
    known_phones: Mutex<BTreeSet<String>>,
}

/// The ids of the paired, not revoked phones.
fn phone_ids(store: &Store) -> BTreeSet<String> {
    store
        .devices()
        .unwrap_or_default()
        .into_iter()
        .filter(is_phone)
        .map(|d| d.id)
        .collect()
}

impl Loop {
    /// Step 4.
    async fn event(&self, e: MeshEvent) {
        match e {
            MeshEvent::Online { device, reach } => {
                let id = PluginId(device.0.clone());
                if let Err(e) = self.host.restart(&id).await {
                    tracing::warn!(device = %device.0, "the device's server did not restart: {e}");
                }
                let plugins = plugins_on(&self.host, &id).await;
                self.live(&device.0, Some((reach, plugins)));
                self.bus.publish(Event::PeerOnline {
                    at: now_ms(),
                    peer: device.0,
                });
            }
            MeshEvent::Offline { device } => {
                self.live(&device.0, None);
                self.bus.publish(Event::PeerOffline {
                    at: now_ms(),
                    peer: device.0,
                });
            }
            MeshEvent::Paired { device } => {
                if let Ok(Some(row)) = self.store.device(&device.0) {
                    self.add(&row).await;
                }
            }
            MeshEvent::Revoked { device } => {
                if let Some(p) = self.phones.get() {
                    p.close(&device.0);
                }
                self.gone(&device.0).await
            }
        }
    }

    /// A device paired here or by `alexia-hub devices pair`: its server, enabled.
    async fn add(&self, row: &DeviceRow) {
        if is_phone(row) {
            return;
        }
        if let Some(id) = register(&self.host, row).await {
            if let Err(e) = self.host.set_enabled(&id, true).await {
                tracing::warn!(device = %row.id, "the device's server was not switched on: {e}");
            }
        }
    }

    async fn gone(&self, device: &str) {
        let id = PluginId(device.to_owned());
        if self.host.servers().iter().any(|s| s.id == device) {
            if let Err(e) = self.host.remove(&id).await {
                tracing::warn!(device, "the revoked device's server was not removed: {e}");
            }
        }
        self.presence.forget(device);
        self.live(device, None);
    }

    /// What another process changed (`devices pair`, `devices revoke`): new devices get a
    /// server, revoked ones lose theirs, and connect's allowlist follows the store.
    async fn sync(&self) {
        let rows = self.store.devices().unwrap_or_default();
        let servers = self.host.servers();
        let mut changed = false;
        let phones: BTreeSet<String> = rows
            .iter()
            .filter(|r| is_phone(r))
            .map(|r| r.id.clone())
            .collect();
        {
            let mut known = lock(&self.known_phones);
            if *known != phones {
                for gone in known.difference(&phones) {
                    if let Some(p) = self.phones.get() {
                        p.close(gone);
                    }
                    self.presence.forget(gone);
                }
                *known = phones;
                changed = true;
            }
        }
        for row in rows.iter().filter(|r| !is_phone(r)) {
            if !servers.iter().any(|s| s.id == row.id) {
                self.add(row).await;
                changed = true;
            }
        }
        for s in servers.iter().filter(|s| s.run == MESH) {
            if !rows.iter().any(|r| r.id == s.id) {
                self.gone(&s.id).await;
                changed = true;
            }
        }
        if changed {
            if let Err(e) = self.node.sync_allowlist().await {
                tracing::warn!("the mesh's allowlist was not updated: {e}");
            }
        }
    }

    /// Step 5: try each device whose server is not running; cheap when it is unreachable.
    async fn retry(&self) {
        let running: Vec<String> = self
            .host
            .plugins()
            .into_iter()
            .filter(|p| p.state == PluginState::Running)
            .map(|p| p.id.0)
            .collect();
        for row in self.store.devices().unwrap_or_default() {
            if running.contains(&row.id) || is_phone(&row) {
                continue;
            }
            let device = DeviceId(row.id);
            // A failure is just "not yet". Reached is handled as `Online` here, since connect
            // announces only a change, and it may have changed before `attach` was listening.
            if let Ok(reach @ (Reach::Direct | Reach::Relayed)) = self.node.connect(&device).await {
                self.event(MeshEvent::Online { device, reach }).await;
            }
        }
    }

    /// kv `devices.vitals`: the hub's own vitals and each running device's `device.presence`.
    /// A device that does not answer keeps its last entry, so the page can say when it was.
    async fn vitals(&self) {
        let mut all = match self.store.kv_get("_core", VITALS) {
            Ok(Some(Value::Object(m))) => m,
            _ => serde_json::Map::new(),
        };
        let mut hub = alexia_mesh::vitals::now().await;
        hub["at"] = json!(now_ms());
        all.insert(HUB.into(), hub);
        let running: Vec<String> = self
            .host
            .plugins()
            .into_iter()
            .filter(|p| p.state == PluginState::Running)
            .map(|p| p.id.0)
            .collect();
        for row in self.store.devices().unwrap_or_default() {
            if is_phone(&row) || !running.contains(&row.id) {
                continue;
            }
            let id = PluginId(row.id.clone());
            let call = self.host.call_tool(
                &id,
                "device.presence",
                serde_json::Map::new(),
                CallCtx::default(),
            );
            if let Ok(Ok(r)) = tokio::time::timeout(Duration::from_secs(10), call).await {
                if let Some(mut s) = r.structured_content {
                    // device.presence nests the readings under `vitals`; the page reads them flat.
                    if let Some(Value::Object(inner)) = s.remove("vitals") {
                        s.extend(inner);
                    }
                    s.insert("at".into(), json!(now_ms()));
                    all.insert(row.id, Value::Object(s));
                }
            }
        }
        if let Err(e) = self.store.kv_set("_core", VITALS, &Value::Object(all)) {
            tracing::warn!("the devices' vitals were not saved: {e}");
        }
    }

    /// D-P4-7: a message on a channel counts as that channel.
    fn said(&self, e: &Event) {
        if let Event::RunStarted {
            at,
            origin: Origin::Channel { channel, chat },
            ..
        } = e
        {
            if channel != DEVICE {
                self.presence.said(channel, chat, *at);
            }
        }
    }

    /// kv `_core`/`devices.live`: `device` online with its reach and plugins, or offline.
    fn live(&self, device: &str, now: Option<(Reach, Vec<String>)>) {
        let mut all = match self.store.kv_get("_core", LIVE) {
            Ok(Some(Value::Object(m))) => m,
            _ => serde_json::Map::new(),
        };
        match now {
            Some((reach, plugins)) => {
                all.insert(device.into(), json!({ "reach": reach, "plugins": plugins }));
            }
            None => {
                all.remove(device);
            }
        }
        if let Err(e) = self.store.kv_set("_core", LIVE, &Value::Object(all)) {
            tracing::warn!("what the devices are doing was not saved: {e}");
        }
    }
}

/// The plugins behind a device's server: its tools are `<plugin>.<tool>` (P4-09).
async fn plugins_on(host: &McpHost, id: &PluginId) -> Vec<String> {
    let names: BTreeSet<String> = host
        .tools()
        .await
        .into_iter()
        .filter(|t| &t.plugin == id)
        .map(|t| match t.tool.name.split_once('.') {
            Some((plugin, _)) => plugin.to_owned(),
            None => t.tool.name,
        })
        .collect();
    names.into_iter().collect()
}

/// What this hub says about itself at pairing.
pub async fn hello() -> Hello {
    Hello {
        role: Role::Hub,
        platform: if cfg!(windows) {
            "win32".into()
        } else {
            std::env::consts::OS.into()
        },
        app_version: env!("CARGO_PKG_VERSION").into(),
        wake: alexia_mesh::wol::own_macs().await,
    }
}

/// What the other device shows this PC as.
pub fn computer_name() -> String {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .map(|n| n.trim().to_owned())
        .find(|n| !n.is_empty())
        .unwrap_or_else(|| "Alexia hub".into())
}

/// This PC's Tailscale addresses (100.64.0.0/10), from `tailscale ip -4`; none when Tailscale
/// is not installed or does not answer in 5 s.
async fn tailscale_addresses() -> Vec<IpAddr> {
    let mut cmd = tokio::process::Command::new("tailscale");
    cmd.args(["ip", "-4"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(5), cmd.output()).await else {
        return vec![];
    };
    if !out.status.success() {
        return vec![];
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.trim().parse::<IpAddr>().ok())
        .filter(|ip| matches!(ip, IpAddr::V4(v) if v.octets()[0] == 100 && (64..128).contains(&v.octets()[1])))
        .collect()
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
