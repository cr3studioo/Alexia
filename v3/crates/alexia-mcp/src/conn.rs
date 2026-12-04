// SPDX-License-Identifier: AGPL-3.0-only
//! JSON-RPC over a plugin's stdio, both directions: out-of-order answers, progress,
//! cancellation, and the plugin's own requests (INTERFACES.md §3.1).

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio::process::{ChildStdin, ChildStdout};
use tokio::sync::{mpsc, oneshot, Notify};
use tokio_util::sync::CancellationToken;

use crate::jsonrpc::{Id, Message, Notification, Outcome, Request, Response, RpcError, V2};
use crate::process::{read_lines, StderrLog};
use crate::types::{ProgressParams, ProgressToken};
use crate::{CallError, ProgressSink};

/// However often a call reports progress, it ends this long after it started (or after its own
/// timeout, if that is longer): a plugin cannot hold a call, and its elicitation slot, forever.
const CALL_CEILING: Duration = Duration::from_secs(30 * 60);

#[async_trait::async_trait]
pub trait Incoming: Send + Sync {
    /// A request from the plugin (alexia/*, roots/list, sampling/…, ping is answered by Conn).
    /// `cancel` fires on the plugin's `notifications/cancelled` (or when it goes away). With
    /// `_meta.progressToken` in `params`, frames sent to `progress` reach the plugin as
    /// `notifications/progress` under its token.
    async fn request(
        &self,
        method: String,
        params: Option<Value>,
        cancel: CancellationToken,
        progress: Option<ProgressSink>,
    ) -> Result<Value, RpcError>;
    /// A notification from the plugin other than progress and cancelled.
    async fn notification(&self, method: String, params: Option<Value>);
}

pub struct Conn {
    shared: Arc<Shared>,
    /// Stops the writer, which closes stdin: dropping the `Conn` is the polite stop.
    shutdown: CancellationToken,
}

struct Shared {
    out: mpsc::UnboundedSender<String>,
    next_id: AtomicI64,
    pending: Mutex<HashMap<i64, oneshot::Sender<Outcome>>>,
    progress: Mutex<HashMap<i64, Tracked>>,
    /// The plugin's own requests in flight, so its `notifications/cancelled` can stop them.
    incoming: Mutex<HashMap<Id, CancellationToken>>,
    closed: CancellationToken,
    born: Instant,
    heard_ms: AtomicU64,
}

/// A request that asked for progress: where its frames go, and the bell each frame rings so
/// the waiting `request` moves its deadline.
struct Tracked {
    sink: ProgressSink,
    beat: Arc<Notify>,
}

/// A poisoned lock still holds a usable map.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    fn send(&self, msg: &impl serde::Serialize) -> std::io::Result<()> {
        let line = serde_json::to_string(msg)?;
        self.out
            .send(line)
            .map_err(|_| std::io::ErrorKind::BrokenPipe.into())
    }

    fn notify(&self, method: &str, params: Option<Value>) -> std::io::Result<()> {
        self.send(&Notification {
            jsonrpc: V2,
            method: method.into(),
            params,
        })
    }

    fn answer(&self, id: Id, outcome: Outcome) {
        let _ = self.send(&Response {
            jsonrpc: V2,
            id,
            outcome,
        });
    }
}

impl Conn {
    /// `log` receives stdout lines that are not JSON (as `[not json] …`).
    pub fn start(
        stdin: ChildStdin,
        stdout: ChildStdout,
        log: StderrLog,
        incoming: Arc<dyn Incoming>,
    ) -> Conn {
        let (out, rx) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            out,
            next_id: AtomicI64::new(1),
            pending: Mutex::default(),
            progress: Mutex::default(),
            incoming: Mutex::default(),
            closed: CancellationToken::new(),
            born: Instant::now(),
            heard_ms: AtomicU64::new(0),
        });
        let shutdown = CancellationToken::new();
        tokio::spawn(write_loop(stdin, rx, shutdown.clone()));
        let s = Arc::clone(&shared);
        tokio::spawn(async move {
            read_lines(stdout, |line| on_line(&s, &log, &incoming, line)).await;
            s.closed.cancel();
            // Dropping the senders resolves every waiting caller to `Gone`.
            lock(&s.pending).clear();
            lock(&s.progress).clear();
            for (_, t) in lock(&s.incoming).drain() {
                t.cancel();
            }
        });
        Conn { shared, shutdown }
    }

    /// Ids count from 1 per Conn. With `progress`, sets `params._meta.progressToken` to the id
    /// and forwards matching `notifications/progress` there. On `cancel`: sends
    /// `notifications/cancelled {requestId}` and returns `CallError::Cancelled`. On timeout:
    /// sends the same and returns `CallError::Timeout`. Stdout EOF → `CallError::Gone`.
    /// `timeout` counts from the start or from this request's latest progress frame, but the
    /// wait never runs past `CALL_CEILING` (or `timeout`, if longer) after the start.
    pub async fn request(
        &self,
        method: &str,
        params: Option<Value>,
        progress: Option<ProgressSink>,
        cancel: &CancellationToken,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        let s = &self.shared;
        if s.closed.is_cancelled() {
            return Err(CallError::Gone);
        }
        // A year stands for "no limit": `Instant + Duration::MAX` would panic.
        let timeout = timeout.min(Duration::from_secs(365 * 24 * 3600));
        let start = tokio::time::Instant::now();
        let ceiling = start + timeout.max(CALL_CEILING);
        let id = s.next_id.fetch_add(1, Ordering::Relaxed);
        let mut params = params;
        let beat = Arc::new(Notify::new());
        if let Some(sink) = progress {
            let p = params.get_or_insert_with(|| json!({}));
            if !p.is_object() {
                *p = json!({});
            }
            let meta = p
                .as_object_mut()
                .expect("object")
                .entry("_meta")
                .or_insert_with(|| json!({}));
            if !meta.is_object() {
                *meta = json!({});
            }
            meta["progressToken"] = json!(id);
            let beat = Arc::clone(&beat);
            lock(&s.progress).insert(id, Tracked { sink, beat });
        }
        let (tx, mut rx) = oneshot::channel();
        lock(&s.pending).insert(id, tx);
        // Removes this call's entries however the wait below ends.
        let _cleanup = Cleanup(s, id);

        let sent = s.send(&Request {
            jsonrpc: V2,
            id: Id::Num(id),
            method: method.into(),
            params,
        });
        if sent.is_err() {
            return Err(CallError::Gone);
        }
        let cancelled = |err: CallError| {
            let _ = s.notify("notifications/cancelled", Some(json!({"requestId": id})));
            Err(err)
        };
        let mut deadline = start + timeout;
        loop {
            tokio::select! {
                biased;
                r = &mut rx => return match r {
                    Ok(Outcome::Result(v)) => Ok(v),
                    Ok(Outcome::Error(e)) => Err(CallError::Rpc(e)),
                    Err(_) => Err(CallError::Gone),
                },
                () = cancel.cancelled() => return cancelled(CallError::Cancelled),
                () = tokio::time::sleep_until(deadline) => return cancelled(CallError::Timeout),
                // Never rings for a request without progress: only `Tracked` holds another `beat`.
                () = beat.notified() => {
                    deadline = (tokio::time::Instant::now() + timeout).min(ceiling);
                }
            }
        }
    }

    pub async fn notify(&self, method: &str, params: Option<Value>) -> std::io::Result<()> {
        self.shared.notify(method, params)
    }

    /// Cancelled when stdout reaches EOF or the reader fails.
    pub fn closed(&self) -> CancellationToken {
        self.shared.closed.clone()
    }

    /// Millis since the plugin last sent anything (for idle and heartbeat, P0-12).
    pub fn quiet_ms(&self) -> u64 {
        let now = self.shared.born.elapsed().as_millis() as u64;
        now.saturating_sub(self.shared.heard_ms.load(Ordering::Relaxed))
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

struct Cleanup<'a>(&'a Shared, i64);

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        lock(&self.0.pending).remove(&self.1);
        lock(&self.0.progress).remove(&self.1);
    }
}

/// The one writer: each message is one `\n`-terminated line.
async fn write_loop(
    mut stdin: ChildStdin,
    mut rx: mpsc::UnboundedReceiver<String>,
    shutdown: CancellationToken,
) {
    loop {
        let line = tokio::select! {
            biased;
            () = shutdown.cancelled() => break,
            line = rx.recv() => match line {
                Some(line) => line,
                None => break,
            },
        };
        let mut bytes = line.into_bytes();
        bytes.push(b'\n');
        if stdin.write_all(&bytes).await.is_err() || stdin.flush().await.is_err() {
            break;
        }
    }
    // Dropping `stdin` closes it; `rx` goes too, so later sends report BrokenPipe.
}

fn on_line(s: &Arc<Shared>, log: &StderrLog, incoming: &Arc<dyn Incoming>, line: &str) {
    s.heard_ms
        .store(s.born.elapsed().as_millis() as u64, Ordering::Relaxed);
    if line.trim().is_empty() {
        return;
    }
    let msg = match serde_json::from_str::<Message>(line) {
        Ok(msg) => msg,
        Err(_) => {
            log.push_cut(&format!("[not json] {line}"), "[not json] ".len() + 200);
            return;
        }
    };
    match msg {
        Message::Response(r) => {
            if let Id::Num(n) = r.id {
                // Taken out before sending so the lock is never held past this line.
                let tx = lock(&s.pending).remove(&n);
                if let Some(tx) = tx {
                    let _ = tx.send(r.outcome);
                }
            }
        }
        Message::Request(r) if r.method == "ping" => s.answer(r.id, Outcome::Result(json!({}))),
        Message::Request(r) => {
            let token = CancellationToken::new();
            lock(&s.incoming).insert(r.id.clone(), token.clone());
            let progress = r
                .params
                .as_ref()
                .and_then(|p| serde_json::from_value(p["_meta"]["progressToken"].clone()).ok())
                .map(|t| forward_progress(s, t, token.clone()));
            let (s, incoming) = (Arc::clone(s), Arc::clone(incoming));
            tokio::spawn(async move {
                let request = incoming.request(r.method, r.params, token.clone(), progress);
                // Biased, request first: a cancel read in the same chunk as its request has
                // already fired the token before this task runs. Unbiased, `select!` could pick
                // the cancel and drop `request` unpolled, so the handler never saw its token.
                // A handler that never yields still lets a cancel through: after its
                // `Pending`, the next poll checks the token.
                tokio::select! {
                    biased;
                    out = request => {
                        let outcome = match out {
                            Ok(v) => Outcome::Result(v),
                            Err(e) => Outcome::Error(e),
                        };
                        s.answer(r.id.clone(), outcome);
                    }
                    () = token.cancelled() => {}
                }
                lock(&s.incoming).remove(&r.id);
                // Ends this request's progress forwarding, whoever still holds the sink.
                token.cancel();
            });
        }
        Message::Notification(n) if n.method == "notifications/progress" => {
            let Some(p) = n
                .params
                .and_then(|p| serde_json::from_value::<ProgressParams>(p).ok())
            else {
                return;
            };
            let ProgressToken::Num(id) = p.progress_token else {
                return;
            };
            let tracked = lock(&s.progress)
                .get(&id)
                .map(|t| (t.sink.clone(), Arc::clone(&t.beat)));
            if let Some((sink, beat)) = tracked {
                // The call is alive: its deadline moves even when the frame below is dropped.
                // `notify_one` keeps a permit if `request` is not waiting at this moment.
                beat.notify_one();
                // Progress is lossy: a full sink drops a frame rather than stall the reader.
                let _ = sink.try_send(p);
            }
        }
        Message::Notification(n) if n.method == "notifications/cancelled" => {
            let id = n
                .params
                .and_then(|p| serde_json::from_value::<Id>(p["requestId"].clone()).ok());
            if let Some(token) = id.and_then(|id| lock(&s.incoming).remove(&id)) {
                token.cancel();
            }
        }
        Message::Notification(n) => {
            // On its own task: a handler may well call back into this Conn (tools/list).
            let incoming = Arc::clone(incoming);
            tokio::spawn(async move { incoming.notification(n.method, n.params).await });
        }
    }
}

/// A sink whose frames go to the plugin as `notifications/progress` under its own `token`.
/// The forwarder ends when every sender is dropped or `done` fires (the request finished or
/// was cancelled); it holds the connection only weakly, so a stray sink keeps nothing alive.
fn forward_progress(
    s: &Arc<Shared>,
    token: ProgressToken,
    done: CancellationToken,
) -> ProgressSink {
    let (tx, mut rx) = mpsc::channel::<ProgressParams>(16);
    let s = Arc::downgrade(s);
    tokio::spawn(async move {
        loop {
            // Frames already queued go out before `done` is honoured.
            let frame = tokio::select! {
                biased;
                f = rx.recv() => f,
                () = done.cancelled() => None,
            };
            let (Some(mut frame), Some(s)) = (frame, s.upgrade()) else {
                break;
            };
            frame.progress_token = token.clone();
            let params = serde_json::to_value(frame).expect("serializable");
            if s.notify("notifications/progress", Some(params)).is_err() {
                break;
            }
        }
    });
    tx
}
