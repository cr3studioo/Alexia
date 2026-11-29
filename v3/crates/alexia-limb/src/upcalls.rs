// SPDX-License-Identifier: AGPL-3.0-only
//! (P4-14) The limb's `Upcalls`: what a plugin on this device asks of its host (a model, the
//! owner, a capability another device provides, host facts) goes to the hub as a server → client
//! request over the current link (D-P4-4). Storage and settings never come here: the limb's own
//! host answers those from this device's store. Roots are this device's own scope.
//!
//! The hub treats the limb as one reviewed server, so a forwarded request runs under the limb's
//! identity there and the hub's own checks apply; nothing here widens what a plugin could do.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use alexia_mcp::alexia::PrivacyMode;
use alexia_mcp::jsonrpc::{code, Id, Message, Notification, Outcome, Request, RpcError, V2};
use alexia_mcp::types::{
    CallToolResult, CancelledParams, ClientCapabilities, CreateMessageParams, ElicitationCaps,
    Empty, ProgressParams, ProgressToken, Root,
};
use alexia_mcp::{During, HostFacts, PluginId, ProgressSink, Upcalls};
use alexia_mesh::link::Link;
use alexia_store::Store;
use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// The sentence every forwarded request answers while no hub is linked.
pub const UNREACHABLE: &str = "The PC isn't reachable right now, so this can't be done on the Mac.";
/// kv namespace and key of the folders the owner chose on this device: `[{uri, name?}]`.
pub const KV_NS: &str = "_limb";
pub const KV_ROOTS: &str = "roots";
/// Lines from the hub held for `serve` before the link stops being read.
const HELD: usize = 64;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn unreachable() -> RpcError {
    RpcError::new(code::CAPABILITY_NOT_AVAILABLE, UNREACHABLE)
}

fn line(m: &impl serde::Serialize) -> String {
    serde_json::to_string(m).expect("a JSON-RPC message serializes")
}

/// One request to the hub waiting for its answer, and where its progress frames go.
struct Waiter {
    answer: oneshot::Sender<Outcome>,
    progress: Option<ProgressSink>,
}

/// Sends requests to the hub over one link and matches the hub's answers to them.
pub struct PeerRequests {
    tx: mpsc::Sender<String>,
    closed: CancellationToken,
    next: AtomicI64,
    waiting: Mutex<HashMap<i64, Waiter>>,
}

impl PeerRequests {
    pub fn new(tx: mpsc::Sender<String>, closed: CancellationToken) -> Arc<PeerRequests> {
        Arc::new(PeerRequests {
            tx,
            closed,
            next: AtomicI64::new(1),
            waiting: Mutex::default(),
        })
    }

    /// `method` to the hub. With `progress`, `params._meta.progressToken` is set to the id and
    /// the hub's frames for it go there. When `stop` completes first, the hub is sent
    /// `notifications/cancelled` and the answer is dropped.
    async fn request(
        &self,
        method: &str,
        mut params: Value,
        progress: Option<ProgressSink>,
        stop: impl Future<Output = ()>,
    ) -> Result<Value, RpcError> {
        if self.closed.is_cancelled() {
            return Err(unreachable());
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        if progress.is_some() {
            if !params.is_object() {
                params = json!({});
            }
            let meta = params
                .as_object_mut()
                .expect("an object")
                .entry("_meta")
                .or_insert_with(|| json!({}));
            if !meta.is_object() {
                *meta = json!({});
            }
            meta["progressToken"] = json!(id);
        }
        let (answer, answered) = oneshot::channel();
        lock(&self.waiting).insert(id, Waiter { answer, progress });
        let req = Request {
            jsonrpc: V2,
            id: Id::Num(id),
            method: method.into(),
            params: Some(params),
        };
        if self.tx.send(line(&req)).await.is_err() {
            lock(&self.waiting).remove(&id);
            return Err(unreachable());
        }
        tokio::select! {
            got = answered => match got {
                Ok(Outcome::Result(v)) => Ok(v),
                Ok(Outcome::Error(e)) => Err(e),
                // The link closed with the request unanswered.
                Err(_) => Err(unreachable()),
            },
            () = self.closed.cancelled() => {
                lock(&self.waiting).remove(&id);
                Err(unreachable())
            }
            () = stop => {
                lock(&self.waiting).remove(&id);
                let n = Notification {
                    jsonrpc: V2,
                    method: "notifications/cancelled".into(),
                    params: Some(serde_json::to_value(CancelledParams {
                        request_id: Id::Num(id),
                        reason: Some("The plugin stopped waiting.".into()),
                    }).expect("serializes")),
                };
                let _ = self.tx.send(line(&n)).await;
                Err(RpcError::new(code::INTERNAL_ERROR, "The request was cancelled."))
            }
        }
    }

    /// A hub answer to one of ours: delivered, and true. Otherwise false.
    fn answered(&self, id: &Id, outcome: Outcome) -> bool {
        let Id::Num(id) = id else { return false };
        match lock(&self.waiting).remove(id) {
            Some(w) => {
                let _ = w.answer.send(outcome);
                true
            }
            None => false,
        }
    }

    /// A hub progress frame for one of ours: handed on, and true. Otherwise false.
    fn progress(&self, frame: &ProgressParams) -> bool {
        let ProgressToken::Num(id) = frame.progress_token else {
            return false;
        };
        let sink = lock(&self.waiting)
            .get(&id)
            .and_then(|w| w.progress.clone());
        match sink {
            // A full sink drops the frame: the link is never held up by a slow plugin.
            Some(sink) => {
                let _ = sink.try_send(frame.clone());
                true
            }
            None => false,
        }
    }
}

/// What the hub said about itself at link start (`alexia/host/info`).
#[derive(Clone)]
struct HubFacts {
    display_name: String,
    privacy_mode: PrivacyMode,
    locale: String,
}

/// The limb's Upcalls: forwards over the current link, if any.
pub struct Forward {
    store: Arc<Store>,
    device_name: String,
    /// The active link's request sender, swapped when a new link arrives, and its number.
    peer: Mutex<Option<(u64, Arc<PeerRequests>)>>,
    links: AtomicU64,
    /// The client capabilities in the hub's last `initialize`.
    offered: Mutex<Option<ClientCapabilities>>,
    facts: Mutex<Option<HubFacts>>,
}

impl Forward {
    pub fn new(store: Arc<Store>, device_name: String) -> Arc<Forward> {
        Arc::new(Forward {
            store,
            device_name,
            peer: Mutex::default(),
            links: AtomicU64::new(0),
            offered: Mutex::default(),
            facts: Mutex::default(),
        })
    }

    /// From now on, requests go over `peer`.
    pub fn attach(&self, peer: Arc<PeerRequests>) {
        let n = self.links.fetch_add(1, Ordering::Relaxed) + 1;
        *lock(&self.peer) = Some((n, peer));
    }

    /// No link: every forwarded request answers [`UNREACHABLE`].
    pub fn detach(&self) {
        *lock(&self.peer) = None;
    }

    fn current(&self) -> Option<Arc<PeerRequests>> {
        lock(&self.peer).as_ref().map(|(_, p)| p.clone())
    }

    /// Takes the hub's end of `link`: answers and progress for requests made here are taken
    /// out, every other line goes on to the returned link, which `serve` gets. The link is
    /// attached now and detached when it closes (unless a newer one replaced it by then).
    pub fn link(self: &Arc<Self>, link: Link) -> Link {
        let Link {
            rx: mut from_hub,
            tx,
            closed,
        } = link;
        let peer = PeerRequests::new(tx.clone(), closed.clone());
        self.attach(peer.clone());
        let n = self.links.load(Ordering::Relaxed);
        let (to_serve, rx) = mpsc::channel(HELD);
        let me = self.clone();
        let stop = closed.clone();
        tokio::spawn(async move {
            loop {
                let text = tokio::select! {
                    () = stop.cancelled() => break,
                    got = from_hub.recv() => match got {
                        Some(text) => text,
                        None => break,
                    },
                };
                if me.take(&peer, &text) {
                    continue;
                }
                if to_serve.send(text).await.is_err() {
                    break;
                }
            }
            let mut slot = lock(&me.peer);
            if slot.as_ref().is_some_and(|(m, _)| *m == n) {
                *slot = None;
            }
            drop(slot);
            // Requests still waiting get the sentence: their answers can no longer come.
            lock(&peer.waiting).clear();
        });
        Link { rx, tx, closed }
    }

    /// True when `text` was for us and is consumed. Watches `initialize` (what the hub offers)
    /// and `notifications/initialized` (then asks the hub for its facts) on the way through.
    fn take(self: &Arc<Self>, peer: &Arc<PeerRequests>, text: &str) -> bool {
        match serde_json::from_str::<Message>(text) {
            // `serve` never sends requests, so every answer on the link is to one of ours.
            Ok(Message::Response(r)) => {
                peer.answered(&r.id, r.outcome);
                true
            }
            Ok(Message::Notification(n)) if n.method == "notifications/progress" => n
                .params
                .and_then(|p| serde_json::from_value::<ProgressParams>(p).ok())
                .is_some_and(|f| peer.progress(&f)),
            Ok(Message::Request(r)) if r.method == "initialize" => {
                let caps = r
                    .params
                    .as_ref()
                    .and_then(|p| p.get("capabilities"))
                    .and_then(|c| serde_json::from_value::<ClientCapabilities>(c.clone()).ok());
                *lock(&self.offered) = Some(caps.unwrap_or_default());
                false
            }
            Ok(Message::Notification(n)) if n.method == "notifications/initialized" => {
                let (me, peer) = (self.clone(), peer.clone());
                tokio::spawn(async move { me.fetch_facts(&peer).await });
                false
            }
            _ => false,
        }
    }

    async fn fetch_facts(&self, peer: &PeerRequests) {
        let got = peer
            .request("alexia/host/info", json!({}), None, std::future::pending())
            .await;
        let info = match got {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("the hub did not say what it is: {e}");
                return;
            }
        };
        let privacy_mode = info
            .get("privacyMode")
            .and_then(|m| serde_json::from_value(m.clone()).ok())
            .unwrap_or(PrivacyMode::Local);
        let text = |k: &str, or: &str| {
            info.get(k)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(or)
                .to_string()
        };
        *lock(&self.facts) = Some(HubFacts {
            display_name: text("displayName", "Alexia"),
            privacy_mode,
            locale: text("locale", "en-GB"),
        });
    }

    async fn forward(
        &self,
        method: &str,
        params: Value,
        progress: Option<ProgressSink>,
        stop: impl Future<Output = ()>,
    ) -> Result<Value, RpcError> {
        match self.current() {
            Some(peer) => peer.request(method, params, progress, stop).await,
            None => Err(unreachable()),
        }
    }
}

#[async_trait::async_trait]
impl Upcalls for Forward {
    /// What the hub offered at its last `initialize`, roots always (they are this device's).
    /// Before any hub has been seen: sampling and form elicitation, since a plugin keeps what it
    /// was offered for its whole run and starts before the first link; while unlinked they
    /// answer [`UNREACHABLE`].
    fn offers(&self, _plugin: &PluginId) -> ClientCapabilities {
        let hub = lock(&self.offered).clone();
        let (sampling, elicitation) = match hub {
            Some(c) => (
                c.sampling,
                // The hub never opens links; neither does the limb.
                c.elicitation
                    .and_then(|e| e.form)
                    .map(|form| ElicitationCaps {
                        form: Some(form),
                        url: None,
                    }),
            ),
            None => (
                Some(Empty {}),
                Some(ElicitationCaps {
                    form: Some(Empty {}),
                    url: None,
                }),
            ),
        };
        ClientCapabilities {
            roots: Some(Empty {}),
            sampling,
            elicitation,
        }
    }

    fn host_facts(&self) -> HostFacts {
        let hub = lock(&self.facts).clone().unwrap_or(HubFacts {
            display_name: "Alexia".into(),
            // Not known yet: the strictest, so a plugin does not reach for the cloud.
            privacy_mode: PrivacyMode::Local,
            locale: "en-GB".into(),
        });
        HostFacts {
            display_name: format!("{} on {}", hub.display_name, self.device_name),
            privacy_mode: hub.privacy_mode,
            locale: hub.locale,
        }
    }

    async fn sample(
        &self,
        _plugin: &PluginId,
        params: CreateMessageParams,
        progress: Option<ProgressSink>,
        cancel: CancellationToken,
    ) -> Result<Value, RpcError> {
        let params = serde_json::to_value(params).expect("serializes");
        self.forward(
            "sampling/createMessage",
            params,
            progress,
            cancel.cancelled(),
        )
        .await
    }

    async fn elicit(
        &self,
        _plugin: &PluginId,
        params: Value,
        during: Option<During>,
        cancel: CancellationToken,
    ) -> Result<Value, RpcError> {
        // The question does not outlive the call it came in.
        let ended = during.map(|d| d.ended);
        let stop = async {
            match ended {
                Some(ended) => tokio::select! {
                    () = cancel.cancelled() => {}
                    () = ended.cancelled() => {}
                },
                None => cancel.cancelled().await,
            }
        };
        self.forward("elicitation/create", params, None, stop).await
    }

    /// kv `_limb`/`roots`: the folders the owner chose on this device. Absent or unreadable: none.
    async fn roots(&self, _plugin: &PluginId) -> Vec<Root> {
        match self.store.kv_get(KV_NS, KV_ROOTS) {
            Ok(Some(v)) => serde_json::from_value(v).unwrap_or_else(|_| {
                tracing::warn!("kv _limb/roots is not a list of roots; none used");
                vec![]
            }),
            Ok(None) => vec![],
            Err(e) => {
                tracing::warn!("kv _limb/roots could not be read: {e}");
                vec![]
            }
        }
    }

    /// A capability no plugin on this device provides: asked of the hub, which resolves it
    /// across its own plugins and devices.
    async fn host_call(
        &self,
        _plugin: &PluginId,
        cap: &str,
        args: Map<String, Value>,
        cancel: CancellationToken,
    ) -> Option<Result<CallToolResult, RpcError>> {
        let params = json!({ "cap": cap, "arguments": args });
        let got = self
            .forward("alexia/capability/call", params, None, cancel.cancelled())
            .await;
        Some(got.and_then(|v| {
            serde_json::from_value(v).map_err(|e| {
                RpcError::new(
                    code::INTERNAL_ERROR,
                    format!("The PC's answer to {cap} could not be read ({e})."),
                )
            })
        }))
    }
}
