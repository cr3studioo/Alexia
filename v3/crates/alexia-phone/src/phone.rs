// SPDX-License-Identifier: AGPL-3.0-only
//! One `Phone`: pair from the hub's QR text, dial the phone link, `PhoneUp` out, `PhoneDown` in.
//!
//! Line contents are conversations and a pairing URI carries its code: neither is ever logged.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use alexia_mesh::link::Link;
use alexia_mesh::node::{Node, NodeConfig};
use alexia_mesh::phone::{encode, parse_down, PhoneDown, PhoneUp};
use alexia_mesh::{DeviceId, Hello, Role, KEYCHAIN_PHONE, PLATFORM_IOS};
use alexia_store::{DeviceRow, Ms, Store};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Events held for the app before the link's reader waits for it to call `next`.
const EVENTS_HELD: usize = 256;

pub struct PhoneConfig {
    /// The app's Application Support folder; `phone.db` lives here. Ignored when `ephemeral`.
    pub dir: PathBuf,
    /// Shown on the hub: the phone's name ("Vaclav's iPhone").
    pub name: String,
    pub app_version: String,
    /// Tests: an in-memory store and a fresh key, no keychain.
    pub ephemeral: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PhoneEvent {
    Down(PhoneDown),
    /// The link ended (either side).
    Closed,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Mesh(#[from] alexia_mesh::Error),
    #[error(transparent)]
    Store(#[from] alexia_store::Error),
    #[error("This iPhone isn't paired with your PC yet.")]
    NotPaired,
    #[error("Not connected to your PC right now.")]
    NotConnected,
    #[error("{0}")]
    Bad(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// The open link's sending half and its close signal; `generation` names the `connect` that made it.
struct Held {
    tx: mpsc::Sender<String>,
    closed: CancellationToken,
    generation: u64,
}

pub struct Phone {
    node: Arc<Node>,
    store: Arc<Store>,
    app_version: String,
    link: Arc<Mutex<Option<Held>>>,
    /// Bumped by every `connect`: a reader whose link was replaced says nothing when it ends.
    generation: Arc<AtomicU64>,
    events: tokio::sync::Mutex<mpsc::Receiver<PhoneEvent>>,
    events_tx: mpsc::Sender<PhoneEvent>,
}

impl Phone {
    /// Node::start with KEYCHAIN_PHONE, Role::Limb; Store::open(dir/phone.db) (open_in_memory if ephemeral).
    pub async fn start(cfg: PhoneConfig) -> Result<Arc<Phone>> {
        let store = Arc::new(if cfg.ephemeral {
            Store::open_in_memory()?
        } else {
            Store::open(&cfg.dir.join("phone.db"))?
        });
        let node = Node::start(
            NodeConfig {
                keychain: KEYCHAIN_PHONE.to_string(),
                name: cfg.name,
                role: Role::Limb,
                ephemeral: cfg.ephemeral,
                extra_addresses: vec![],
            },
            store.clone(),
        )
        .await?;
        let (events_tx, events) = mpsc::channel(EVENTS_HELD);
        Ok(Arc::new(Phone {
            node,
            store,
            app_version: cfg.app_version,
            link: Arc::new(Mutex::new(None)),
            generation: Arc::new(AtomicU64::new(0)),
            events: tokio::sync::Mutex::new(events),
            events_tx,
        }))
    }

    /// The store the phone keeps its hub in (tests, and the hub's phone_day test).
    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// The paired hub's row (role "hub", not revoked), if any.
    pub fn hub(&self) -> Result<Option<DeviceRow>> {
        Ok(self.store.devices()?.into_iter().find(|d| d.role == "hub"))
    }

    /// Join the hub whose QR said `uri`, then revoke any other hub: a phone has one PC.
    /// The old hub is revoked only once the new one is paired, so a failed pairing loses nothing.
    pub async fn pair(&self, uri: &str) -> Result<DeviceRow> {
        let hello = Hello {
            role: Role::Limb,
            platform: PLATFORM_IOS.to_string(),
            app_version: self.app_version.clone(),
            wake: vec![],
        };
        let row = self.node.pair_join(uri, &hello).await?;
        let older: Vec<DeviceRow> = self
            .store
            .devices()?
            .into_iter()
            .filter(|d| d.role == "hub" && d.id != row.id)
            .collect();
        if !older.is_empty() {
            self.disconnect().await;
        }
        for old in older {
            self.node.revoke(&DeviceId(old.id)).await?;
        }
        Ok(row)
    }

    /// dial_hub, send Hello { after, noticesSince, appVersion } as the first line, pump lines that
    /// parse as PhoneDown into events (others dropped with a debug log), Closed when the link ends.
    /// Connecting while connected closes the old link first.
    pub async fn connect(&self, after: i64, notices_since: Ms) -> Result<()> {
        let hub = self.hub()?.ok_or(Error::NotPaired)?;
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(old) = self.take_link() {
            old.closed.cancel();
        }
        let Link { mut rx, tx, closed } = self.node.dial_hub(&DeviceId(hub.id)).await?;
        let hello = PhoneUp::Hello {
            after,
            notices_since,
            app_version: self.app_version.clone(),
        };
        if tx.send(encode(&hello)).await.is_err() {
            closed.cancel();
            return Err(Error::NotConnected);
        }
        if self.generation.load(Ordering::SeqCst) != generation {
            // Another connect started while this one dialled; it wins.
            closed.cancel();
            return Err(Error::NotConnected);
        }
        *self.slot() = Some(Held {
            tx,
            closed: closed.clone(),
            generation,
        });

        let events = self.events_tx.clone();
        let (link, latest) = (self.link.clone(), self.generation.clone());
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    line = rx.recv() => match line {
                        Some(line) => match parse_down(&line) {
                            Some(down) => {
                                if events.send(PhoneEvent::Down(down)).await.is_err() {
                                    break;
                                }
                            }
                            None => tracing::debug!("a line from the hub that is not a PhoneDown was dropped"),
                        },
                        None => break,
                    },
                    () = closed.cancelled() => break,
                }
            }
            closed.cancel();
            {
                let mut held = link.lock().unwrap_or_else(PoisonError::into_inner);
                if held.as_ref().is_some_and(|h| h.generation == generation) {
                    *held = None;
                }
            }
            // A link a newer `connect` replaced ends quietly; any other end is the app's news.
            if latest.load(Ordering::SeqCst) == generation {
                let _ = events.send(PhoneEvent::Closed).await;
            }
        });
        Ok(())
    }

    pub fn connected(&self) -> bool {
        self.slot()
            .as_ref()
            .is_some_and(|h| !h.closed.is_cancelled())
    }

    /// One line; NotConnected if no link.
    pub async fn send(&self, up: &PhoneUp) -> Result<()> {
        let tx = self
            .slot()
            .as_ref()
            .filter(|h| !h.closed.is_cancelled())
            .map(|h| h.tx.clone())
            .ok_or(Error::NotConnected)?;
        tx.send(encode(up)).await.map_err(|_| Error::NotConnected)
    }

    /// The next event, or None after `wait`.
    pub async fn next(&self, wait: Duration) -> Option<PhoneEvent> {
        let mut events = self.events.lock().await;
        tokio::time::timeout(wait, events.recv())
            .await
            .ok()
            .flatten()
    }

    pub async fn disconnect(&self) {
        if let Some(old) = self.take_link() {
            old.closed.cancel();
        }
    }

    /// Revoke the hub (this side only) and disconnect.
    pub async fn unpair(&self) -> Result<()> {
        self.disconnect().await;
        if let Some(hub) = self.hub()? {
            self.node.revoke(&DeviceId(hub.id)).await?;
        }
        Ok(())
    }

    /// Disconnect, then close the node.
    pub async fn stop(self: Arc<Self>) {
        self.disconnect().await;
        self.node.clone().close().await;
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Held>> {
        self.link.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take_link(&self) -> Option<Held> {
        self.slot().take()
    }
}
