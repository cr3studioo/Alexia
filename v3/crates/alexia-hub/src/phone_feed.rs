// SPDX-License-Identifier: AGPL-3.0-only
//! (P5-08) What the hub feeds the phone and takes from it: a `Run` line for each run in the
//! owner's conversation (the Live Activity, PH-07), a `Status` line when anything the widget
//! shows changes (PH-06), and `Sense` batches handed to the capability that owns them
//! (D-P5-5). The hub calls by capability, never by plugin id.
//!
//! Location points and photo text are private: only counts and the capability name are logged.

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alexia_core::bus::RunOutcome;
use alexia_core::{Bus, Event};
use alexia_gateway::owner_session;
use alexia_mcp::{CallCtx, CallError, McpHost};
use alexia_mesh::phone::{PhoneDown, PhoneStatus, RunState};
use alexia_store::{now_ms, Role, Store};
use chrono::{Local, TimeZone};
use serde_json::{Map, Value};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::phone::PhoneChannel;

/// The only capabilities a phone may feed (D-P5-5), with each one's batch limit (P5-01).
pub const SENSE_CAPS: [(&str, usize); 3] = [
    ("location.record", 500),
    ("photos.index", 200),
    ("health.record", 500),
];

/// One Status push per this at most.
const STATUS_EVERY: Duration = Duration::from_secs(1);
/// A sense batch is given this long. The phone waits longer for its Took (45 s), so a slow
/// plugin is never sent the same batch while it still works on it.
const SENSE_WITHIN: Duration = Duration::from_secs(30);
const SUMMARY_MAX: usize = 120;
const NEXT_PROMPT_MAX: usize = 40;
const REPLY_MAX: usize = 200;
/// How far back to look for the last assistant message with words in it.
const REPLY_LOOKBACK: u32 = 50;

pub struct PhoneFeed {
    phone: Arc<PhoneChannel>,
    store: Arc<Store>,
    host: McpHost,
    last: Mutex<Option<PhoneStatus>>,
    /// Runs of the owner's conversation that a phone has been told about.
    runs: Mutex<HashSet<String>>,
    /// Sense batches handed to a provider since start.
    handed: AtomicUsize,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn cut_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// The first `limit` items of a batch.
fn cut(mut items: Vec<Value>, limit: usize) -> Vec<Value> {
    items.truncate(limit);
    items
}

fn same(a: &PhoneStatus, b: &PhoneStatus) -> bool {
    PhoneStatus { at: 0, ..a.clone() } == PhoneStatus { at: 0, ..b.clone() }
}

impl PhoneFeed {
    pub fn new(phone: Arc<PhoneChannel>, store: Arc<Store>, host: McpHost) -> Arc<PhoneFeed> {
        Arc::new(PhoneFeed {
            phone,
            store,
            host,
            last: Mutex::new(None),
            runs: Mutex::default(),
            handed: AtomicUsize::new(0),
        })
    }

    /// Until `cancel`: bus events → Run and Status lines to every connected phone.
    pub fn spawn(self: &Arc<Self>, bus: &Bus, cancel: CancellationToken) {
        let me = self.clone();
        let mut rx = bus.subscribe();
        tokio::spawn(async move {
            let mut pending = false;
            let mut next_ok = Instant::now();
            loop {
                if pending && Instant::now() >= next_ok {
                    pending = false;
                    next_ok = Instant::now() + STATUS_EVERY;
                    me.push_status_if_changed();
                }
                tokio::select! {
                    () = cancel.cancelled() => return,
                    () = tokio::time::sleep_until(next_ok), if pending => {}
                    ev = rx.recv() => match ev {
                        Ok(ev) => {
                            me.on_event(&ev);
                            pending |= matches!(
                                &*ev,
                                Event::RunStarted { .. }
                                    | Event::RunEnded { .. }
                                    | Event::Say { .. }
                                    | Event::Delivered { .. }
                                    | Event::Fired { .. }
                            );
                        }
                        // Events were lost: the store has the truth, so look again.
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => pending = true,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    },
                }
            }
        });
    }

    fn to_all(&self, down: &PhoneDown) {
        for device in self.phone.connected() {
            self.phone.push(&device, down);
        }
    }

    fn on_event(&self, ev: &Event) {
        match ev {
            Event::RunStarted { run, session, .. } => {
                if owner_session(&self.store).is_ok_and(|s| s == *session) {
                    lock(&self.runs).insert(run.0.clone());
                    self.to_all(&PhoneDown::Run {
                        run: run.0.clone(),
                        state: RunState::Started,
                        step: 0,
                        summary: String::new(),
                    });
                }
            }
            Event::RunStep {
                run, step, summary, ..
            } => {
                if lock(&self.runs).contains(&run.0) {
                    self.to_all(&PhoneDown::Run {
                        run: run.0.clone(),
                        state: RunState::Step,
                        step: *step,
                        summary: cut_chars(summary, SUMMARY_MAX),
                    });
                }
            }
            Event::RunEnded { run, outcome, .. } if lock(&self.runs).remove(&run.0) => {
                let state = match outcome {
                    RunOutcome::Done => RunState::Done,
                    RunOutcome::Failed => RunState::Failed,
                    RunOutcome::Stopped | RunOutcome::Limit => RunState::Stopped,
                };
                self.to_all(&PhoneDown::Run {
                    run: run.0.clone(),
                    state,
                    step: 0,
                    summary: String::new(),
                });
            }
            _ => {}
        }
    }

    /// Computes the status and pushes it to every connected phone if it changed.
    fn push_status_if_changed(&self) {
        let now = self.status();
        {
            let mut last = lock(&self.last);
            if last.as_ref().is_some_and(|l| same(l, &now)) {
                return;
            }
            *last = Some(now.clone());
        }
        self.to_all(&PhoneDown::Status { status: now });
    }

    /// P5-07's `after_hello`: the current Status, then a `Run { state: Step, .. }` for each live
    /// run in the owner's session (so a Live Activity started earlier is brought up to date).
    pub fn after_hello(&self, device: &str) {
        // The live runs are read before the status goes out: once the phone has the status,
        // every run it does not hear about here reaches it through the bus.
        let live = owner_session(&self.store)
            .ok()
            .and_then(|owner| Some((owner, self.store.live_runs().ok()?)));
        let status = self.status();
        *lock(&self.last) = Some(status.clone());
        self.phone.push(device, &PhoneDown::Status { status });
        let Some((owner, live)) = live else {
            return;
        };
        for r in live.into_iter().filter(|r| r.session == owner) {
            lock(&self.runs).insert(r.run.clone());
            self.phone.push(
                device,
                &PhoneDown::Run {
                    run: r.run,
                    state: RunState::Step,
                    step: r.steps,
                    summary: String::new(),
                },
            );
        }
    }

    /// P5-07's `sense`: a batch for the capability that owns it, acknowledged with `Took` once
    /// it is kept, or can never be. true when Took was sent.
    pub async fn sense(&self, device: &str, id: &str, cap: &str, items: Vec<Value>) -> bool {
        let Some(&(cap, limit)) = SENSE_CAPS.iter().find(|(c, _)| *c == cap) else {
            tracing::debug!(device, cap, "phone: sense refused");
            return false;
        };
        let counted = items.len();
        let items = cut(items, limit);
        if items.len() < counted {
            tracing::warn!(
                device,
                cap,
                got = counted,
                kept = items.len(),
                "phone: sense batch cut to its limit"
            );
        }
        let cancel = CancellationToken::new();
        let timer = {
            let c = cancel.clone();
            tokio::spawn(async move {
                tokio::time::sleep(SENSE_WITHIN).await;
                c.cancel();
            })
        };
        let mut args = Map::new();
        args.insert("items".into(), Value::Array(items));
        let ctx = CallCtx {
            cancel,
            ..CallCtx::default()
        };
        self.handed.fetch_add(1, Ordering::SeqCst);
        let result = self.host.call_capability(cap, args, ctx).await;
        timer.abort();
        match result {
            Ok(r) if r.is_error != Some(true) => {
                self.took(device, id);
                return true;
            }
            Err(CallError::Off { .. }) => {
                tracing::info!(device, cap, "phone: no provider for {cap}, batch dropped");
                self.took(device, id);
                return true;
            }
            Ok(_) => tracing::warn!(device, cap, "phone: the provider refused a sense batch"),
            Err(e) => {
                let kind = match e {
                    CallError::Timeout => "timeout",
                    CallError::Gone => "gone",
                    CallError::Rpc(_) => "rpc error",
                    _ => "not finished",
                };
                tracing::warn!(device, cap, kind, "phone: a sense batch was not kept");
            }
        }
        false
    }

    /// How many sense batches went to a provider since start (a duplicate never does).
    #[cfg(test)]
    pub fn batches_handed(&self) -> usize {
        self.handed.load(Ordering::SeqCst)
    }

    fn took(&self, device: &str, id: &str) {
        self.phone
            .push(device, &PhoneDown::Took { id: id.to_owned() });
    }

    /// The widget's numbers, from the store (pure apart from the reads).
    pub fn status(&self) -> PhoneStatus {
        let running = self.store.live_runs().map_or(0, |all| {
            all.iter()
                .filter(|r| !r.background && r.parent.is_none())
                .count() as u32
        });
        let next = self.store.jobs().ok().and_then(|jobs| {
            let job = jobs
                .into_iter()
                .filter(|j| j.cancelled_at.is_none())
                .filter_map(|j| j.next_at.map(|at| (at, j.prompt)))
                .min_by_key(|(at, _)| *at)?;
            let when = Local.timestamp_millis_opt(job.0).single()?;
            Some(format!(
                "{} {}",
                when.format("%H:%M"),
                cut_chars(&job.1, NEXT_PROMPT_MAX)
            ))
        });
        let unread = self.store.notices_live().map_or(0, |all| {
            all.iter()
                .filter(|n| n.said_at.is_some() && n.seen_at.is_none())
                .count() as u32
        });
        let last_reply = owner_session(&self.store)
            .and_then(|s| self.store.history(s, Some(REPLY_LOOKBACK)))
            .ok()
            .and_then(|all| {
                all.into_iter()
                    .rev()
                    .filter(|m| m.role == Role::Assistant)
                    .map(|m| m.body.content.text())
                    .find(|t| !t.is_empty())
            })
            .map(|t| cut_chars(&t, REPLY_MAX));
        PhoneStatus {
            running,
            next,
            unread,
            last_reply,
            at: now_ms(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alexia_core::RunId;
    use alexia_mcp::{EventSink, HostConfig, NoUpcalls, PluginId, Timings};
    use alexia_mesh::link::Link;
    use alexia_mesh::phone::{encode, parse_down, PhoneUp};
    use alexia_mesh::DeviceId;
    use alexia_store::{DeviceRow, Layout, LiveRunRow, MessageBody, NewNotice, SessionId};
    use serde_json::json;
    use std::path::{Path, PathBuf};
    use tokio::sync::mpsc;

    /// Generous: a loaded Windows machine.
    const WAIT: Duration = Duration::from_secs(30);
    const DEVICE: &str = "iphone-1";

    struct Phone {
        up: mpsc::Sender<String>,
        down: mpsc::Receiver<String>,
    }

    impl Phone {
        async fn say(&self, up: &PhoneUp) {
            self.up.send(encode(up)).await.expect("the hub reads");
        }

        async fn read(&mut self) -> PhoneDown {
            let line = tokio::time::timeout(WAIT, self.down.recv())
                .await
                .expect("a line in time")
                .expect("the link is open");
            parse_down(&line).expect("a hub line parses")
        }

        /// The next line within `within`, or none.
        async fn maybe(&mut self, within: Duration) -> Option<PhoneDown> {
            let line = tokio::time::timeout(within, self.down.recv())
                .await
                .ok()??;
            parse_down(&line)
        }

        /// The next `Run` line, skipping Status lines.
        async fn run(&mut self) -> (String, RunState, u32, String) {
            loop {
                if let PhoneDown::Run {
                    run,
                    state,
                    step,
                    summary,
                } = self.read().await
                {
                    return (run, state, step, summary);
                }
            }
        }
    }

    struct Rig {
        store: Arc<Store>,
        bus: Bus,
        feed: Arc<PhoneFeed>,
        phone: Phone,
        owner: SessionId,
        cancel: CancellationToken,
        root: PathBuf,
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            self.cancel.cancel();
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn fixture_exe() -> PathBuf {
        let exe = std::env::current_exe().unwrap();
        let path = exe
            .parent()
            .and_then(Path::parent)
            .unwrap()
            .join(format!("mcp-fixture{}", std::env::consts::EXE_SUFFIX));
        assert!(
            path.is_file(),
            "run `cargo build -p alexia-mcp --bins` first"
        );
        path
    }

    /// `<root>/ext/fixture/` running the fixture as the provider of `cap`, answering `answer`.
    fn fixture_plugin(root: &Path, cap: &str, answer: &str) {
        let dir = root.join("ext").join("fixture");
        std::fs::create_dir_all(&dir).unwrap();
        let src = fixture_exe();
        let exe = src.file_name().unwrap().to_str().unwrap();
        std::fs::copy(&src, dir.join(exe)).unwrap();
        let manifest = json!({
            "manifest_version": 1,
            "id": "fixture",
            "name": "Plugin fixture",
            "summary": "A plugin that exists for tests.",
            "version": "0.1.0",
            "license": "AGPL-3.0-only",
            "entry": { "run": exe, "args": ["provide", "--cap", cap, "--answer", answer] },
            "alexia_protocol": 2,
            "mcp_protocol": "2025-11-25",
            "provides": [cap]
        });
        std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    }

    /// A connected phone, the feed running; `provider` is a capability the fixture provides.
    async fn rig(name: &str, provider: Option<&str>) -> Rig {
        let root = std::env::temp_dir().join(format!(
            "alexia-p5-08-{name}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(root.join("ext")).unwrap();
        let mut on = vec![];
        if let Some(cap) = provider {
            fixture_plugin(&root, cap, r#"{"added":3,"skipped":0}"#);
            on.push(PluginId("fixture".into()));
        }
        let store = Arc::new(Store::open_in_memory().expect("a store"));
        store
            .device_put(&DeviceRow {
                id: DEVICE.into(),
                name: "Phone".into(),
                endpoint: "endpoint-1".into(),
                role: "limb".into(),
                platform: alexia_mesh::PLATFORM_IOS.into(),
                hello: json!({}),
                hints: json!({}),
                paired_at: 1,
                last_seen: None,
                revoked_at: None,
            })
            .expect("a device row");
        let owner = store.create_session(None).unwrap();
        store
            .kv_set("_core", "conversation", &json!(owner.0))
            .unwrap();
        let sink: EventSink = Arc::new(|_| {});
        let cfg = HostConfig {
            layout: Layout::new(root.join("data")),
            plugin_dirs: vec![root.join("ext")],
            node: PathBuf::from("node"),
            timings: Timings {
                start_ms: 60_000,
                ..Timings::default()
            },
            dial: None,
        };
        let host = McpHost::new(cfg, store.clone(), Arc::new(NoUpcalls), sink);
        host.start(&on).await.expect("the host starts");

        let bus = Bus::new(64);
        let channel = PhoneChannel::new(store.clone(), bus.clone(), root.clone(), Arc::default());
        let feed = PhoneFeed::new(channel.clone(), store.clone(), host);
        channel.set_feed(feed.clone());
        let cancel = CancellationToken::new();
        feed.spawn(&bus, cancel.clone());

        let (up_tx, up_rx) = mpsc::channel(64);
        let (down_tx, down_rx) = mpsc::channel(64);
        channel.attach(
            DeviceId(DEVICE.into()),
            Link {
                rx: up_rx,
                tx: down_tx,
                closed: CancellationToken::new(),
            },
        );
        let mut phone = Phone {
            up: up_tx,
            down: down_rx,
        };
        phone
            .say(&PhoneUp::Hello {
                after: 0,
                notices_since: 0,
                app_version: "1".into(),
            })
            .await;
        assert!(matches!(phone.read().await, PhoneDown::History { .. }));
        assert!(matches!(phone.read().await, PhoneDown::Notices { .. }));
        assert!(matches!(phone.read().await, PhoneDown::Status { .. }));
        Rig {
            store,
            bus,
            feed,
            phone,
            owner,
            cancel,
            root,
        }
    }

    fn started(run: &str, session: SessionId) -> Event {
        Event::RunStarted {
            at: now_ms(),
            run: RunId(run.into()),
            session,
            origin: alexia_core::Origin::Desktop,
        }
    }

    fn step(run: &str, n: u32) -> Event {
        Event::RunStep {
            at: now_ms(),
            run: RunId(run.into()),
            step: n,
            summary: format!("step {n}"),
        }
    }

    fn say() -> Event {
        Event::Say {
            at: now_ms(),
            text: "good morning".into(),
            urgency: alexia_core::Urgency::Normal,
            job: None,
            notice: None,
            to: None,
        }
    }

    fn live(run: &str, session: SessionId, background: bool, parent: Option<&str>) -> LiveRunRow {
        LiveRunRow {
            run: run.into(),
            session,
            origin: "desktop".into(),
            started_at: now_ms(),
            touched_at: now_ms(),
            steps: 2,
            background,
            parent: parent.map(str::to_owned),
        }
    }

    fn said_notice(store: &Store, key: &str) -> i64 {
        let (id, _) = store
            .notice_upsert(
                &NewNotice {
                    key,
                    source: "watch",
                    text: "a notice",
                    why: "a test",
                    urgency: "normal",
                    due_at: None,
                    not_before: None,
                },
                now_ms(),
            )
            .unwrap();
        store.notice_said(id, "chat", now_ms()).unwrap();
        id
    }

    fn batch(n: usize) -> Vec<Value> {
        (0..n).map(|i| json!({ "n": i })).collect()
    }

    fn sense_line(id: &str, cap: &str, n: usize) -> PhoneUp {
        PhoneUp::Sense {
            id: id.into(),
            cap: cap.into(),
            items: batch(n),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn run_lines_follow_the_owners_run() {
        let mut r = rig("runs", None).await;
        r.bus.publish(started("run-1", r.owner));
        r.bus.publish(step("run-1", 1));
        r.bus.publish(step("run-1", 2));
        r.bus.publish(Event::RunEnded {
            at: now_ms(),
            run: RunId("run-1".into()),
            outcome: RunOutcome::Done,
        });
        let got = [
            r.phone.run().await,
            r.phone.run().await,
            r.phone.run().await,
            r.phone.run().await,
        ];
        let states: Vec<(RunState, u32)> = got.iter().map(|g| (g.1, g.2)).collect();
        assert_eq!(
            states,
            [
                (RunState::Started, 0),
                (RunState::Step, 1),
                (RunState::Step, 2),
                (RunState::Done, 0)
            ]
        );
        assert!(got.iter().all(|g| g.0 == "run-1"));
        assert_eq!(got[2].3, "step 2");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn other_sessions_runs_are_not_sent() {
        let mut r = rig("guest", None).await;
        let guest = r.store.create_session(None).unwrap();
        r.bus.publish(started("guest-run", guest));
        r.bus.publish(step("guest-run", 1));
        r.bus.publish(started("mine", r.owner));
        // The first Run line is the owner's: the guest's were not sent.
        assert_eq!(r.phone.run().await.0, "mine");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn status_is_sent_once_per_change() {
        let mut r = rig("once", None).await;
        said_notice(&r.store, "a");
        r.bus.publish(say());
        r.bus.publish(say());
        match r.phone.read().await {
            PhoneDown::Status { status } => assert_eq!(status.unread, 1),
            other => panic!("a Status first, got {other:?}"),
        }
        // A marker, so the line after it would be a second Status.
        r.bus.publish(started("marker", r.owner));
        assert_eq!(r.phone.run().await.0, "marker");
        assert_eq!(r.phone.maybe(Duration::from_millis(2500)).await, None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn status_counts() {
        let r = rig("counts", None).await;
        r.store
            .live_begin(&live("top", r.owner, false, None))
            .unwrap();
        r.store
            .live_begin(&live("bg", r.owner, true, None))
            .unwrap();
        r.store
            .live_begin(&live("child", r.owner, false, Some("top")))
            .unwrap();
        let seen = said_notice(&r.store, "seen");
        r.store.notice_seen(seen, None, now_ms()).unwrap();
        said_notice(&r.store, "unseen");
        let body: MessageBody = serde_json::from_value(json!({ "content": "an answer" })).unwrap();
        r.store
            .append(r.owner, Role::Assistant, None, &body)
            .unwrap();
        let in_an_hour = now_ms() + 3_600_000;
        r.store
            .job_add(
                "at",
                "water the plants",
                "normal",
                "desktop",
                Some(in_an_hour),
                1,
            )
            .unwrap();

        let s = r.feed.status();
        assert_eq!(s.running, 1);
        assert_eq!(s.unread, 1);
        assert_eq!(s.last_reply.as_deref(), Some("an answer"));
        let next = s.next.expect("a next job");
        assert!(next.ends_with(" water the plants"), "{next}");
        assert_eq!(next.find(':'), Some(2), "{next}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sense_reaches_the_provider_and_is_took() {
        let mut r = rig("sense", Some("location.record")).await;
        r.phone
            .say(&sense_line("batch-1", "location.record", 3))
            .await;
        assert_eq!(
            r.phone.read().await,
            PhoneDown::Took {
                id: "batch-1".into()
            }
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sense_without_provider_is_took_and_dropped() {
        let mut r = rig("noprovider", None).await;
        r.phone.say(&sense_line("batch-2", "photos.index", 3)).await;
        assert_eq!(
            r.phone.read().await,
            PhoneDown::Took {
                id: "batch-2".into()
            }
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn health_record_is_a_sense_cap() {
        assert!(SENSE_CAPS.contains(&("health.record", 500)));
        let mut r = rig("health", Some("health.record")).await;
        r.phone
            .say(&sense_line("batch-h", "health.record", 3))
            .await;
        assert_eq!(
            r.phone.read().await,
            PhoneDown::Took {
                id: "batch-h".into()
            }
        );
        assert_eq!(r.feed.batches_handed(), 1, "the provider got it");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sense_for_another_cap_is_refused() {
        let mut r = rig("refused", Some("files.read")).await;
        r.phone.say(&sense_line("batch-3", "files.read", 3)).await;
        assert_eq!(r.phone.maybe(Duration::from_secs(1)).await, None);
    }

    /// G-04: a batch sent again (its Took was missed) gets Took, and is not written twice.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sense_sent_twice_is_kept_once() {
        let mut r = rig("dedup", Some("location.record")).await;
        let took = PhoneDown::Took {
            id: "batch-d".into(),
        };
        r.phone
            .say(&sense_line("batch-d", "location.record", 3))
            .await;
        assert_eq!(r.phone.read().await, took);
        r.phone
            .say(&sense_line("batch-d", "location.record", 3))
            .await;
        assert_eq!(r.phone.read().await, took);
        assert_eq!(r.feed.batches_handed(), 1, "the provider got it once");
        // A new id is written as usual.
        r.phone
            .say(&sense_line("batch-e", "location.record", 3))
            .await;
        assert_eq!(
            r.phone.read().await,
            PhoneDown::Took {
                id: "batch-e".into()
            }
        );
        assert_eq!(r.feed.batches_handed(), 2);
    }

    /// G-04: both sent at once (the phone gave up waiting while the first was still kept):
    /// one write, both answered with Took.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sense_resent_while_in_flight_is_kept_once() {
        let mut r = rig("inflight", Some("location.record")).await;
        let line = sense_line("batch-f", "location.record", 3);
        r.phone.say(&line).await;
        r.phone.say(&line).await;
        let took = PhoneDown::Took {
            id: "batch-f".into(),
        };
        assert_eq!(r.phone.read().await, took);
        assert_eq!(r.phone.read().await, took);
        assert_eq!(r.feed.batches_handed(), 1, "the provider got it once");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sense_is_cut_to_the_limit() {
        assert_eq!(cut(batch(600), 500).len(), 500);
        assert_eq!(cut(batch(10), 500).len(), 10);
        assert_eq!(cut(batch(600), 500)[499], json!({ "n": 499 }));
        // Called straight (the wire's own parser refuses over 500): 600 are cut, then taken.
        let mut r = rig("cut", Some("location.record")).await;
        r.feed
            .sense(DEVICE, "big", "location.record", batch(600))
            .await;
        assert_eq!(r.phone.read().await, PhoneDown::Took { id: "big".into() });
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn after_hello_sends_status_and_live_runs() {
        let mut r = rig("greeted", None).await;
        let guest = r.store.create_session(None).unwrap();
        r.store
            .live_begin(&live("mine", r.owner, false, None))
            .unwrap();
        r.store
            .live_begin(&live("theirs", guest, false, None))
            .unwrap();
        r.feed.after_hello(DEVICE);
        assert!(matches!(r.phone.read().await, PhoneDown::Status { .. }));
        assert_eq!(
            r.phone.read().await,
            PhoneDown::Run {
                run: "mine".into(),
                state: RunState::Step,
                step: 2,
                summary: String::new()
            }
        );
        // And the run goes on: its next step reaches the phone.
        r.bus.publish(step("mine", 3));
        assert_eq!(r.phone.run().await.2, 3);
    }
}
