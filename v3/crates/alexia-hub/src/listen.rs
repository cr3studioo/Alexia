// SPDX-License-Identifier: AGPL-3.0-only
//! (P6-11, VO-01, VO-15) The hub's ears: the speech engine's session (`voice.session`, D-P6-3),
//! the PC's own microphone as source `hub`, and the Mac's and the iPhone's voice links
//! (`Node::accept_voice`, D-P6-4) under their device ids. It also plays her voice on the PC's
//! speaker or down a device's link, and tells the engine when a game takes the GPU (D-P6-12).
//!
//! It understands nothing it hears: every engine line goes out as [`ListenEvent::Engine`] for
//! the speech side (P6-12). Audio and heard text are never logged; only counts and errors.
// P6-12 (speech.rs) is the user of `events`, `play`, `stop` and `state`; until it lands the
// binary reaches only part of this module.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use alexia_core::chat::Caps;
use alexia_mesh::link::Link;
use alexia_mesh::voice::{self, VoiceDown, VoiceUp, VOICE_PCM_MAX};
use alexia_mesh::DeviceId;
use alexia_store::{now_ms, Ms, Store};
use alexia_voice::device::{Mic, Speaker};
use alexia_voice::engine::{
    parse_session, valid_src, EngineDown, EngineUp, Mode, Session, SRC_CALL, SRC_HUB,
};
use alexia_voice::pcm;
use alexia_voice::policy::VoiceSettings;
use serde_json::{json, Map, Value};
use tokio::sync::{broadcast, mpsc};
use tokio::time::{Instant, Interval, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

/// The capability that opens the engine (capabilities.md, P6-01).
const SESSION: &str = "voice.session";
/// How often `run` looks at the settings and the provider, and writes the status.
const TICK: Duration = Duration::from_secs(5);
const BACKOFF_MIN: Duration = Duration::from_secs(5);
const BACKOFF_MAX: Duration = Duration::from_secs(5 * 60);
/// Events held for a slow listener.
const EVENTS: usize = 256;
/// A voice link whose first line is not `hello` within this is closed.
const HELLO_WITHIN: Duration = Duration::from_secs(10);
/// A served voice link reads its device's row at most this often, and at least this often
/// while the device is silent: a revoke closes the link within it (P7-44).
const PAIRED_EVERY: Duration = Duration::from_secs(1);
/// Samples in one engine `audio` line: 100 ms at the wire's rate.
const BATCH: usize = (pcm::RATE / 10) as usize;
/// Samples in one `play` line down a link: VOICE_PCM_MAX bytes of i16.
const PLAY_SAMPLES: usize = VOICE_PCM_MAX / 2;
/// `run`'s snapshot for `alexia-hub voice status`.
pub const STATUS_NS: &str = "_core";
pub const STATUS_KEY: &str = "voice_status";
/// The mic is silent at or under this level...
const SILENT_DBFS: f32 = -90.0;
/// ...for this long...
const SILENT_MS: Ms = 60_000;
/// ...and the owner's log hears about it at most this often.
const DAY_MS: Ms = 24 * 60 * 60 * 1000;
const SILENT_SENTENCE: &str =
    "The PC's microphone gives only silence. Check Settings → Privacy → Microphone.";

/// What the speech side hears from `Listen`.
#[derive(Clone, Debug)]
pub enum ListenEvent {
    /// Every engine line, in order.
    Engine(EngineDown),
    /// A device (or the PC) finished playing `id`.
    Played { src: String, id: String },
    /// A phone's Call screen (`VoiceUp::Call`).
    Call { src: String, on: bool },
    /// The engine session came.
    Opened,
    /// The engine session went.
    Closed,
}

/// Opens the PC's mic: `Mic::open` in the hub, `None` in tests (no sound device).
type OpenMic = fn(Option<&str>) -> alexia_voice::Result<(Mic, mpsc::Receiver<Vec<i16>>)>;

pub struct Listen {
    store: Arc<Store>,
    caps: Arc<dyn Caps>,
    app_version: String,
    open_mic: Option<OpenMic>,
    /// The open session's sender. Lock order: `links` before `session`.
    session: Mutex<Option<mpsc::Sender<EngineUp>>>,
    links: Mutex<HashMap<String, VoiceLink>>,
    /// The PC's speaker, opened on the first `play`.
    speaker: Mutex<Option<Speaker>>,
    /// The last `set_gpu`; None = never said.
    gpu: Mutex<Option<bool>>,
    mic_on: AtomicBool,
    events: broadcast::Sender<ListenEvent>,
}

/// One device's voice link, after its `hello`.
#[derive(Clone)]
struct VoiceLink {
    /// Lines to the device, in order (a forwarder task writes them to the link).
    out: mpsc::UnboundedSender<String>,
    closed: CancellationToken,
    speaker: bool,
}

/// How a session ended.
enum End {
    /// The hub is stopping.
    Cancelled,
    /// Listening was turned off.
    Off,
    /// The engine went away.
    Lost,
}

enum Step {
    Cancelled,
    Down(Option<EngineDown>),
    Frame(Option<Vec<i16>>),
    Tick,
}

impl Listen {
    pub fn new(store: Arc<Store>, caps: Arc<dyn Caps>, app_version: String) -> Arc<Listen> {
        Listen::with_mic(store, caps, app_version, Some(Mic::open))
    }

    fn with_mic(
        store: Arc<Store>,
        caps: Arc<dyn Caps>,
        app_version: String,
        open_mic: Option<OpenMic>,
    ) -> Arc<Listen> {
        Arc::new(Listen {
            store,
            caps,
            app_version,
            open_mic,
            session: Mutex::default(),
            links: Mutex::default(),
            speaker: Mutex::default(),
            gpu: Mutex::default(),
            mic_on: AtomicBool::new(false),
            events: broadcast::channel(EVENTS).0,
        })
    }

    /// Until `cancel`: every 5 s, if listening is on, `voice.session` is answered and no session
    /// is open, opens one. A lost session waits 5 s, doubling to 5 min, reset on success.
    pub async fn run(self: Arc<Self>, cancel: CancellationToken) {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut backoff = BACKOFF_MIN;
        let mut not_before = Instant::now();
        let mut silence = Silence::default();
        loop {
            tokio::select! {
                () = cancel.cancelled() => return,
                _ = tick.tick() => {}
            }
            self.publish_status();
            if Instant::now() < not_before {
                continue;
            }
            let settings = VoiceSettings::load(&self.store);
            if !settings.listening || !self.caps.answers(SESSION) {
                continue;
            }
            let session = tokio::select! {
                () = cancel.cancelled() => return,
                s = self.connect(&cancel) => s,
            };
            let Some(session) = session else {
                not_before = Instant::now() + backoff;
                backoff = (backoff * 2).min(BACKOFF_MAX);
                continue;
            };
            backoff = BACKOFF_MIN;
            match self
                .serve(session, &settings, &mut tick, &mut silence, &cancel)
                .await
            {
                End::Cancelled => return,
                End::Off => {}
                End::Lost => {
                    tracing::info!("the speech engine closed; trying again in {backoff:?}");
                    not_before = Instant::now() + backoff;
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                }
            }
        }
    }

    async fn connect(&self, cancel: &CancellationToken) -> Option<Session> {
        let text = self
            .caps
            .call(SESSION, Map::new(), cancel.child_token())
            .await?;
        let Some(info) = parse_session(&text) else {
            tracing::warn!("voice.session answered something that is not a port and a token");
            return None;
        };
        match Session::connect(&info, &self.app_version).await {
            Ok(s) => Some(s),
            Err(e) => {
                tracing::debug!("the speech engine: {e}");
                None
            }
        }
    }

    /// One open session, until it ends.
    async fn serve(
        &self,
        session: Session,
        settings: &VoiceSettings,
        tick: &mut Interval,
        silence: &mut Silence,
        cancel: &CancellationToken,
    ) -> End {
        let Session { tx, mut rx, .. } = session;
        self.emit(ListenEvent::Opened);
        {
            let links = lock(&self.links);
            *lock(&self.session) = Some(tx.clone());
            let mut first = Vec::new();
            if let Some(allowed) = *lock(&self.gpu) {
                first.push(EngineUp::Gpu { allowed });
            }
            first.push(open_up(SRC_HUB));
            first.extend(links.keys().map(|d| open_up(d.as_str())));
            // The queue is new and holds 256: these fit.
            for up in first {
                let _ = tx.try_send(up);
            }
        }
        drop(tx);

        let mut mic = None;
        let mut frames = None;
        if let Some(open) = self.open_mic {
            let name = settings.mic.clone();
            match tokio::task::spawn_blocking(move || open(name.as_deref())).await {
                Ok(Ok((m, f))) => {
                    mic = Some(m);
                    frames = Some(f);
                    self.mic_on.store(true, Ordering::Relaxed);
                }
                Ok(Err(e)) => tracing::warn!("the PC's microphone can't be opened: {e}"),
                Err(e) => tracing::warn!("the PC's microphone can't be opened: {e}"),
            }
        }
        self.publish_status();

        let mut batch = Batch::default();
        let mut lines: u64 = 0;
        let end = loop {
            let step = tokio::select! {
                () = cancel.cancelled() => Step::Cancelled,
                d = rx.recv() => Step::Down(d),
                f = next_frame(&mut frames) => Step::Frame(f),
                _ = tick.tick() => Step::Tick,
            };
            match step {
                Step::Cancelled => break End::Cancelled,
                Step::Down(None) => break End::Lost,
                Step::Down(Some(down)) => self.emit(ListenEvent::Engine(down)),
                Step::Frame(Some(frame)) => {
                    for chunk in batch.push(&frame) {
                        if silence.hear(pcm::dbfs(&chunk), now_ms()) {
                            tracing::warn!("{SILENT_SENTENCE}");
                        }
                        if self.send(EngineUp::Audio {
                            src: SRC_HUB.to_owned(),
                            pcm: pcm::encode(&chunk),
                        }) {
                            lines += 1;
                        }
                    }
                }
                Step::Frame(None) => {
                    tracing::warn!("the PC's microphone stopped");
                    frames = None;
                    mic = None;
                    self.mic_on.store(false, Ordering::Relaxed);
                }
                Step::Tick => {
                    self.publish_status();
                    if !VoiceSettings::load(&self.store).listening {
                        break End::Off;
                    }
                }
            }
        };

        let last = {
            let links = lock(&self.links);
            let last = lock(&self.session).take();
            let close = !matches!(end, End::Lost);
            if let Some(tx) = last.as_ref().filter(|_| close) {
                for src in std::iter::once(SRC_HUB).chain(links.keys().map(String::as_str)) {
                    let _ = tx.try_send(EngineUp::Close {
                        src: src.to_owned(),
                    });
                }
            }
            last
        };
        // The last sender: the engine's writer sends what is queued, then closes the socket.
        drop(last);
        drop(mic);
        self.mic_on.store(false, Ordering::Relaxed);
        tracing::info!("the speech engine session ended after {lines} lines of the PC's sound");
        self.emit(ListenEvent::Closed);
        self.publish_status();
        end
    }

    /// From `Node::accept_voice`: serves the link until it closes. A newer link from the same
    /// device replaces the old.
    pub fn attach(self: &Arc<Self>, device: DeviceId, link: Link) {
        let me = self.clone();
        tokio::spawn(async move { me.serve_link(device.0, link).await });
    }

    async fn serve_link(&self, src: String, link: Link) {
        let Link { mut rx, tx, closed } = link;
        if !valid_src(&src) {
            tracing::warn!("a voice link from a device whose id the engine can't take");
            closed.cancel();
            return;
        }
        if is_hub_src(&src) {
            // This PC's own sources: a device with such an id would be mixed up with this
            // PC's mic and speaker, and its turns taken for the owner's (P6-21).
            tracing::warn!("a voice link from a device whose id is the hub's own; refused");
            closed.cancel();
            return;
        }
        let first = tokio::select! {
            () = closed.cancelled() => return,
            l = tokio::time::timeout(HELLO_WITHIN, rx.recv()) => l,
        };
        let Ok(Some(line)) = first else {
            tracing::debug!(device = %src, "a voice link closed before its hello");
            closed.cancel();
            return;
        };
        let Some(VoiceUp::Hello { speaker, .. }) = voice::parse_up(&line) else {
            tracing::debug!(device = %src, "a voice link's first line was not a hello");
            closed.cancel();
            return;
        };

        let (out, mut out_rx) = mpsc::unbounded_channel::<String>();
        let forward = closed.clone();
        tokio::spawn(async move {
            loop {
                let line = tokio::select! {
                    () = forward.cancelled() => break,
                    l = out_rx.recv() => l,
                };
                let Some(line) = line else { break };
                if tx.send(line).await.is_err() {
                    break;
                }
            }
            forward.cancel();
        });
        let live = VoiceLink {
            out,
            closed: closed.clone(),
            speaker,
        };
        {
            let mut links = lock(&self.links);
            if let Some(old) = links.insert(src.clone(), live.clone()) {
                old.closed.cancel();
            }
            if let Some(session) = &*lock(&self.session) {
                let _ = session.try_send(open_up(&src));
            }
        }

        let mut batch = Batch::default();
        let mut audio: u64 = 0;
        // Due at once: the row is read before the first line is handled.
        let mut next_check = Instant::now();
        loop {
            let line = tokio::select! {
                () = closed.cancelled() => break,
                () = tokio::time::sleep_until(next_check) => None,
                l = rx.recv() => match l {
                    Some(l) => Some(l),
                    None => break,
                },
            };
            // A silent device is checked on the timer; a talking one before its line.
            if Instant::now() >= next_check {
                if !self.paired(&src) {
                    tracing::info!("a revoked device's voice link was closed");
                    break;
                }
                next_check = Instant::now() + PAIRED_EVERY;
            }
            let Some(line) = line else { continue };
            match voice::parse_up(&line) {
                Some(VoiceUp::Audio { pcm: b64 }) => {
                    let Some(samples) = pcm::decode(&b64) else {
                        continue;
                    };
                    for chunk in batch.push(&samples) {
                        if self.send(EngineUp::Audio {
                            src: src.clone(),
                            pcm: pcm::encode(&chunk),
                        }) {
                            audio += 1;
                        }
                    }
                }
                Some(VoiceUp::Played { id }) => self.emit(ListenEvent::Played {
                    src: src.clone(),
                    id,
                }),
                Some(VoiceUp::Call { on }) => self.emit(ListenEvent::Call {
                    src: src.clone(),
                    on,
                }),
                Some(VoiceUp::Hello { .. }) | None => {}
            }
        }
        closed.cancel();
        tracing::debug!(device = %src, "a voice link closed after {audio} lines of sound");
        let mut links = lock(&self.links);
        if links
            .get(&src)
            .is_some_and(|l| l.out.same_channel(&live.out))
        {
            links.remove(&src);
            if let Some(session) = &*lock(&self.session) {
                let _ = session.try_send(EngineUp::Close { src });
            }
        }
    }

    /// The device's row is there, readable and not revoked; anything else ends its voice link.
    fn paired(&self, src: &str) -> bool {
        matches!(self.store.device(src), Ok(Some(r)) if r.revoked_at.is_none())
    }

    pub fn events(&self) -> broadcast::Receiver<ListenEvent> {
        self.events.subscribe()
    }

    fn emit(&self, event: ListenEvent) {
        // No listener yet is fine: nothing is waiting for it.
        let _ = self.events.send(event);
    }

    /// To the engine; false when no session is open (or its queue is full).
    pub fn send(&self, up: EngineUp) -> bool {
        lock(&self.session)
            .as_ref()
            .is_some_and(|tx| tx.try_send(up).is_ok())
    }

    /// Plays on the PC speaker (src `hub`, `hub:call`) or down `src`'s link. False when `src`
    /// has no speaker (no link, or `hello.speaker` false).
    pub fn play(&self, src: &str, id: &str, samples: &[i16], rate: u32, volume: f32) -> bool {
        if src == SRC_HUB || src == SRC_CALL {
            return self.pc_play(id, samples, rate, volume);
        }
        let Some(link) = self.link(src).filter(|l| l.speaker) else {
            return false;
        };
        let chunks: Vec<&[i16]> = if samples.is_empty() {
            vec![samples]
        } else {
            samples.chunks(PLAY_SAMPLES).collect()
        };
        chunks.into_iter().all(|chunk| {
            link.out
                .send(voice::encode(&VoiceDown::Play {
                    id: id.to_owned(),
                    pcm: pcm::encode(chunk),
                    rate,
                    volume,
                }))
                .is_ok()
        })
    }

    fn pc_play(&self, id: &str, samples: &[i16], rate: u32, volume: f32) -> bool {
        let mut speaker = lock(&self.speaker);
        if speaker.is_none() {
            let output = VoiceSettings::load(&self.store).output;
            match Speaker::open(output.as_deref()) {
                Ok((s, mut finished)) => {
                    let events = self.events.clone();
                    tokio::spawn(async move {
                        while let Some(id) = finished.recv().await {
                            let _ = events.send(ListenEvent::Played {
                                src: SRC_HUB.to_owned(),
                                id,
                            });
                        }
                    });
                    *speaker = Some(s);
                }
                Err(e) => {
                    tracing::warn!("the PC's speaker can't be opened: {e}");
                    return false;
                }
            }
        }
        speaker.as_ref().is_some_and(|s| {
            s.play(id, samples, rate, volume);
            true
        })
    }

    pub fn stop(&self, src: &str, id: Option<&str>) {
        if src == SRC_HUB || src == SRC_CALL {
            if let Some(s) = &*lock(&self.speaker) {
                s.stop(id);
            }
            return;
        }
        self.down(
            src,
            &VoiceDown::Stop {
                id: id.map(str::to_owned),
            },
        );
    }

    /// `VoiceDown::State` to a device's link, for its indicator.
    pub fn state(&self, src: &str, listening: bool, speaking: bool) {
        self.down(
            src,
            &VoiceDown::State {
                listening,
                speaking,
            },
        );
    }

    fn down(&self, src: &str, line: &VoiceDown) {
        if let Some(link) = self.link(src) {
            let _ = link.out.send(voice::encode(line));
        }
    }

    fn link(&self, src: &str) -> Option<VoiceLink> {
        lock(&self.links)
            .get(src)
            .filter(|l| !l.closed.is_cancelled())
            .cloned()
    }

    /// D-P6-12: `gpu {allowed}` now and on every reopen until changed.
    pub fn set_gpu(&self, allowed: bool) {
        *lock(&self.gpu) = Some(allowed);
        self.send(EngineUp::Gpu { allowed });
    }

    /// `{open, sources, gpu, mic}`: `sources` is `hub` while a session is open, then every
    /// attached device.
    pub fn status(&self) -> Value {
        let mut sources: Vec<String> = lock(&self.links).keys().cloned().collect();
        sources.sort();
        let open = lock(&self.session).is_some();
        if open {
            sources.insert(0, SRC_HUB.to_owned());
        }
        json!({
            "open": open,
            "sources": sources,
            "gpu": lock(&self.gpu).unwrap_or(true),
            "mic": self.mic_on.load(Ordering::Relaxed),
        })
    }

    /// `status()` with `at`, into kv for the CLI.
    fn publish_status(&self) {
        let mut status = self.status();
        status["at"] = json!(now_ms());
        if let Err(e) = self.store.kv_set(STATUS_NS, STATUS_KEY, &status) {
            tracing::warn!("the listening status was not saved: {e}");
        }
    }
}

fn open_up(src: &str) -> EngineUp {
    EngineUp::Open {
        src: src.to_owned(),
        mode: Mode::Converse,
    }
}

async fn next_frame(frames: &mut Option<mpsc::Receiver<Vec<i16>>>) -> Option<Vec<i16>> {
    match frames {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

/// Samples in, 100 ms engine lines out.
#[derive(Default)]
struct Batch(Vec<i16>);

impl Batch {
    fn push(&mut self, samples: &[i16]) -> Vec<Vec<i16>> {
        self.0.extend_from_slice(samples);
        let mut out = Vec::new();
        while self.0.len() >= BATCH {
            out.push(self.0.drain(..BATCH).collect());
        }
        out
    }
}

/// The PC mic's silence: true once after 60 s at or under −90 dBFS, then not again for a day.
#[derive(Default)]
struct Silence {
    since: Option<Ms>,
    warned: Option<Ms>,
}

impl Silence {
    fn hear(&mut self, dbfs: f32, now: Ms) -> bool {
        if dbfs > SILENT_DBFS {
            self.since = None;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        let due = now - since >= SILENT_MS && self.warned.is_none_or(|w| now - w >= DAY_MS);
        if due {
            self.warned = Some(now);
        }
        due
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether `src` is one of this PC's own engine sources (`hub`, `hub:call`, `hub:screen`,
/// any `hub:*`), which no device's voice link may claim.
fn is_hub_src(src: &str) -> bool {
    src == SRC_HUB || src.starts_with("hub:")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;
    use std::sync::atomic::AtomicUsize;

    use alexia_mesh::node::{Node, NodeConfig};
    use alexia_mesh::{MeshEvent, Reach, Role, KEYCHAIN_HUB, KEYCHAIN_LIMB};
    use alexia_store::DeviceRow;
    use alexia_voice::engine::{encode_line, parse_up};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    /// Generous: a loaded Windows machine, real sockets, real 5 s ticks.
    const WAIT: Duration = Duration::from_secs(60);
    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    // ---- the fake engine (D-P6-3) ----

    #[derive(Debug)]
    enum Seen {
        /// Connection `n` said a good hello and got `ready`.
        Conn(usize, Instant),
        Up(EngineUp),
        Eof(usize),
    }

    struct Engine {
        port: u16,
        seen: mpsc::UnboundedReceiver<Seen>,
    }

    impl Engine {
        /// `hang_up_first`: connection 0 is closed right after its `ready`.
        async fn start(hang_up_first: bool) -> Engine {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let (seen_tx, seen) = mpsc::unbounded_channel();
            tokio::spawn(async move {
                let mut n = 0;
                while let Ok((stream, _)) = listener.accept().await {
                    let (read, mut write) = stream.into_split();
                    let mut lines = BufReader::new(read).lines();
                    let Ok(Some(first)) = lines.next_line().await else {
                        continue;
                    };
                    let good = matches!(
                        parse_up(&first),
                        Some(EngineUp::Hello { token, .. }) if token == TOKEN
                    );
                    if !good {
                        continue;
                    }
                    let ready = EngineDown::Ready {
                        wake: "alexia".into(),
                        langs: vec!["en".into()],
                        enrolled: false,
                    };
                    let line = format!("{}\n", encode_line(&ready));
                    if write.write_all(line.as_bytes()).await.is_err() {
                        continue;
                    }
                    let _ = seen_tx.send(Seen::Conn(n, Instant::now()));
                    if hang_up_first && n == 0 {
                        n += 1;
                        continue;
                    }
                    let tx = seen_tx.clone();
                    tokio::spawn(async move {
                        let _write = write;
                        while let Ok(Some(line)) = lines.next_line().await {
                            if let Some(up) = parse_up(&line) {
                                let _ = tx.send(Seen::Up(up));
                            }
                        }
                        let _ = tx.send(Seen::Eof(n));
                    });
                    n += 1;
                }
            });
            Engine { port, seen }
        }

        /// The first thing seen that `f` takes, within WAIT.
        async fn until<T>(&mut self, mut f: impl FnMut(&Seen) -> Option<T>) -> T {
            tokio::time::timeout(WAIT, async {
                loop {
                    let seen = self.seen.recv().await.expect("the fake engine runs");
                    if let Some(t) = f(&seen) {
                        return t;
                    }
                }
            })
            .await
            .expect("the engine saw it in time")
        }

        async fn up(&mut self, want: EngineUp) {
            self.until(|s| matches!(s, Seen::Up(up) if *up == want).then_some(()))
                .await;
        }

        async fn conn(&mut self) -> (usize, Instant) {
            self.until(|s| match s {
                Seen::Conn(n, at) => Some((*n, *at)),
                _ => None,
            })
            .await
        }
    }

    struct FakeCaps {
        answers: AtomicBool,
        port: u16,
        calls: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl Caps for FakeCaps {
        fn answers(&self, cap: &str) -> bool {
            cap == SESSION && self.answers.load(Ordering::Relaxed)
        }
        async fn call(
            &self,
            cap: &str,
            _: Map<String, Value>,
            _: CancellationToken,
        ) -> Option<String> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            (cap == SESSION).then(|| json!({ "port": self.port, "token": TOKEN }).to_string())
        }
    }

    struct Rig {
        listen: Arc<Listen>,
        store: Arc<Store>,
        caps: Arc<FakeCaps>,
        cancel: CancellationToken,
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            self.cancel.cancel();
        }
    }

    /// A `Listen` with no PC mic, its provider pointing at `port`; `run` started.
    fn rig(port: u16, answers: bool, listening: bool) -> Rig {
        let store = Arc::new(Store::open_in_memory().unwrap());
        VoiceSettings {
            listening,
            ..VoiceSettings::default()
        }
        .save(&store)
        .unwrap();
        let caps = Arc::new(FakeCaps {
            answers: AtomicBool::new(answers),
            port,
            calls: AtomicUsize::new(0),
        });
        let listen = Listen::with_mic(store.clone(), caps.clone(), "3.0.0-test".into(), None);
        let cancel = CancellationToken::new();
        tokio::spawn(listen.clone().run(cancel.clone()));
        Rig {
            listen,
            store,
            caps,
            cancel,
        }
    }

    fn set_listening(store: &Store, on: bool) {
        let mut s = VoiceSettings::load(store);
        s.listening = on;
        s.save(store).unwrap();
    }

    async fn event(
        rx: &mut broadcast::Receiver<ListenEvent>,
        mut f: impl FnMut(&ListenEvent) -> bool,
    ) -> ListenEvent {
        tokio::time::timeout(WAIT, async {
            loop {
                match rx.recv().await {
                    Ok(e) if f(&e) => return e,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(e) => panic!("events ended: {e}"),
                }
            }
        })
        .await
        .expect("the event came in time")
    }

    async fn until(what: &str, mut f: impl FnMut() -> bool) {
        tokio::time::timeout(WAIT, async {
            while !f() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{what} in time"));
    }

    fn hub_open() -> EngineUp {
        open_up(SRC_HUB)
    }

    #[tokio::test]
    async fn opens_when_answered_and_listening() {
        let mut engine = Engine::start(false).await;
        let r = rig(engine.port, true, true);
        let mut events = r.listen.events();
        engine.conn().await;
        engine.up(hub_open()).await;
        event(&mut events, |e| matches!(e, ListenEvent::Opened)).await;
        assert_eq!(r.listen.status()["open"], json!(true));
        assert_eq!(r.listen.status()["sources"], json!(["hub"]));
        // The engine's lines reach the speech side.
        let ready = event(&mut events, |e| matches!(e, ListenEvent::Engine(_))).await;
        assert!(matches!(
            ready,
            ListenEvent::Engine(EngineDown::Ready { .. })
        ));
        assert!(r.listen.send(EngineUp::Follow {
            src: SRC_HUB.into(),
            ms: 0
        }));
        engine
            .up(EngineUp::Follow {
                src: SRC_HUB.into(),
                ms: 0,
            })
            .await;
        until("the status snapshot", || {
            r.store
                .kv_get(STATUS_NS, STATUS_KEY)
                .unwrap()
                .is_some_and(|v| v["open"] == json!(true))
        })
        .await;
    }

    #[tokio::test]
    async fn does_not_open_when_off() {
        let mut engine = Engine::start(false).await;
        let r = rig(engine.port, true, false);
        // More than two ticks.
        tokio::time::sleep(Duration::from_secs(12)).await;
        assert!(
            engine.seen.try_recv().is_err(),
            "nothing dialled the engine"
        );
        assert_eq!(r.caps.calls.load(Ordering::Relaxed), 0);
        assert!(!r.listen.send(hub_open()), "no session");
        // Turned on, the running hub picks it up.
        set_listening(&r.store, true);
        engine.conn().await;
        engine.up(hub_open()).await;
    }

    #[tokio::test]
    async fn no_provider_opens_nothing() {
        let mut engine = Engine::start(false).await;
        let r = rig(engine.port, false, true);
        tokio::time::sleep(Duration::from_secs(12)).await;
        assert!(
            engine.seen.try_recv().is_err(),
            "nothing dialled the engine"
        );
        assert_eq!(r.caps.calls.load(Ordering::Relaxed), 0);
        assert_eq!(r.listen.status()["open"], json!(false));
        // A provider appears: it opens.
        r.caps.answers.store(true, Ordering::Relaxed);
        engine.conn().await;
    }

    #[tokio::test]
    async fn reconnects_with_backoff() {
        let mut engine = Engine::start(true).await;
        let r = rig(engine.port, true, true);
        let mut events = r.listen.events();
        let (first, at_first) = engine.conn().await;
        assert_eq!(first, 0);
        event(&mut events, |e| matches!(e, ListenEvent::Closed)).await;
        let (second, at_second) = engine.conn().await;
        assert_eq!(second, 1);
        assert!(
            at_second - at_first >= Duration::from_secs(4),
            "it waited for the backoff: {:?}",
            at_second - at_first
        );
        engine.up(hub_open()).await;
        event(&mut events, |e| matches!(e, ListenEvent::Opened)).await;
    }

    #[tokio::test]
    async fn gpu_sent_on_open_and_change() {
        let mut engine = Engine::start(false).await;
        let store = Arc::new(Store::open_in_memory().unwrap());
        let caps = Arc::new(FakeCaps {
            answers: AtomicBool::new(true),
            port: engine.port,
            calls: AtomicUsize::new(0),
        });
        let listen = Listen::with_mic(store, caps, "3.0.0-test".into(), None);
        listen.set_gpu(false);
        let cancel = CancellationToken::new();
        tokio::spawn(listen.clone().run(cancel.clone()));
        engine.up(EngineUp::Gpu { allowed: false }).await;
        engine.up(hub_open()).await;
        assert_eq!(listen.status()["gpu"], json!(false));
        listen.set_gpu(true);
        engine.up(EngineUp::Gpu { allowed: true }).await;
        assert_eq!(listen.status()["gpu"], json!(true));
        cancel.cancel();
    }

    #[tokio::test]
    async fn turning_off_closes_sources() {
        let mut engine = Engine::start(false).await;
        let r = rig(engine.port, true, true);
        let mut events = r.listen.events();
        engine.up(hub_open()).await;
        event(&mut events, |e| matches!(e, ListenEvent::Opened)).await;
        set_listening(&r.store, false);
        engine
            .up(EngineUp::Close {
                src: SRC_HUB.into(),
            })
            .await;
        engine
            .until(|s| matches!(s, Seen::Eof(0)).then_some(()))
            .await;
        event(&mut events, |e| matches!(e, ListenEvent::Closed)).await;
        assert_eq!(r.listen.status()["open"], json!(false));
        assert_eq!(r.listen.status()["mic"], json!(false));
        assert!(!r.listen.send(hub_open()));
    }

    #[test]
    fn silence_warns_once_a_day() {
        let mut s = Silence::default();
        assert!(!s.hear(-100.0, 0));
        assert!(!s.hear(-95.0, SILENT_MS - 1));
        assert!(s.hear(-100.0, SILENT_MS), "60 s of silence");
        assert!(!s.hear(-100.0, SILENT_MS + 1), "once");
        assert!(!s.hear(-20.0, 2 * SILENT_MS), "sound resets it");
        assert!(!s.hear(-100.0, 3 * SILENT_MS));
        assert!(!s.hear(-100.0, 4 * SILENT_MS), "not again the same day");
        assert!(s.hear(-100.0, SILENT_MS + DAY_MS), "again a day later");
    }

    #[test]
    fn batches_are_100_ms() {
        let mut b = Batch::default();
        assert!(b.push(&[1; 320]).is_empty());
        let out = b.push(&[2; 3_200]);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|c| c.len() == BATCH));
        assert_eq!(b.0.len(), 320 + 3_200 - 2 * BATCH);
    }

    // ---- voice links: two ephemeral mesh nodes, as alexia-mesh/tests/voice.rs ----

    async fn node(role: Role, keychain: &str) -> (Arc<Node>, Arc<Store>) {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let cfg = NodeConfig {
            keychain: keychain.to_string(),
            name: format!("test {role:?}"),
            role,
            ephemeral: true,
            extra_addresses: vec![],
        };
        let node = Node::start(cfg, store.clone()).await.expect("node starts");
        (node, store)
    }

    fn row(id: &str, endpoint: &str, role: &str, platform: &str, hints: Value) -> DeviceRow {
        DeviceRow {
            id: id.into(),
            name: id.into(),
            endpoint: endpoint.into(),
            role: role.into(),
            platform: platform.into(),
            hello: json!({}),
            hints,
            paired_at: now_ms(),
            last_seen: None,
            revoked_at: None,
        }
    }

    /// Where `node` answers on this machine: its IPv4 sockets' ports on 127.0.0.1.
    async fn loopback_hints(node: &Node) -> Value {
        let status = node.status().await.expect("status");
        let addresses: Vec<String> = status["boundAddresses"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| a.as_str()?.parse::<SocketAddr>().ok())
            .filter(|a| a.is_ipv4() && a.ip().is_unspecified())
            .map(|a| format!("127.0.0.1:{}", a.port()))
            .collect();
        assert!(!addresses.is_empty(), "an IPv4 socket: {status}");
        json!({ "directAddresses": addresses })
    }

    async fn wait_online(rx: &mut broadcast::Receiver<MeshEvent>, device: &str) {
        tokio::time::timeout(WAIT, async {
            loop {
                match rx.recv().await {
                    Ok(MeshEvent::Online { device: d, reach }) if d.0 == device => {
                        assert_ne!(reach, Reach::Offline);
                        return;
                    }
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(e) => panic!("events ended: {e}"),
                }
            }
        })
        .await
        .expect("the device comes online in time")
    }

    /// A hub node whose voice links go to `listen`, and a Mac ("d" at the hub) that knows the
    /// hub as "h". Both online.
    async fn mesh(listen: &Arc<Listen>) -> (Arc<Node>, Arc<Node>) {
        let (hub, hub_store) = node(Role::Hub, KEYCHAIN_HUB).await;
        let (device, device_store) = node(Role::Limb, KEYCHAIN_LIMB).await;
        let device_hints = loopback_hints(&device).await;
        let hub_hints = loopback_hints(&hub).await;
        let d_row = row(
            "d",
            &device.endpoint().0,
            "limb",
            "macos",
            device_hints,
        );
        hub_store.device_put(&d_row).unwrap();
        // The ears read the row too (P7-44): a link from a device they don't know closes.
        listen.store.device_put(&d_row).unwrap();
        device_store
            .device_put(&row("h", &hub.endpoint().0, "hub", "test", hub_hints))
            .unwrap();
        hub.sync_allowlist().await.unwrap();
        device.sync_allowlist().await.unwrap();
        let (mut hub_rx, mut device_rx) = (hub.events(), device.events());
        device
            .connect(&DeviceId("h".into()))
            .await
            .expect("connects");
        wait_online(&mut hub_rx, "d").await;
        wait_online(&mut device_rx, "h").await;
        let l = listen.clone();
        hub.accept_voice(move |d, link| l.attach(d, link))
            .await
            .expect("the hub serves voice");
        (hub, device)
    }

    /// The device dials the hub's voice operation and says hello.
    async fn dial(device: &Node, speaker: bool) -> Link {
        let link = tokio::time::timeout(WAIT, device.dial_voice(&DeviceId("h".into())))
            .await
            .expect("dial_voice answers in time")
            .expect("dial_voice succeeds");
        let hello = VoiceUp::Hello {
            mic: true,
            speaker,
            app_version: "1.2".into(),
        };
        link.tx.send(voice::encode(&hello)).await.unwrap();
        link
    }

    async fn recv_down(link: &mut Link) -> VoiceDown {
        let line = tokio::time::timeout(WAIT, link.rx.recv())
            .await
            .expect("a line in time")
            .expect("the link is open");
        voice::parse_down(&line).expect("a voice line")
    }

    fn samples(n: usize) -> Vec<i16> {
        (0..n).map(|i| (i % 1000) as i16 - 500).collect()
    }

    fn d() -> String {
        "d".to_owned()
    }

    /// A `Listen` with no engine: `run` is never started.
    fn idle() -> Arc<Listen> {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let caps = Arc::new(FakeCaps {
            answers: AtomicBool::new(false),
            port: 1,
            calls: AtomicUsize::new(0),
        });
        Listen::with_mic(store, caps, "3.0.0-test".into(), None)
    }

    #[tokio::test]
    async fn link_audio_reaches_engine_as_its_device() {
        let mut engine = Engine::start(false).await;
        let r = rig(engine.port, true, true);
        let (_hub, device) = mesh(&r.listen).await;
        let link = dial(&device, false).await;
        engine.up(open_up("d")).await;
        let sent = samples(BATCH);
        let line = VoiceUp::Audio {
            pcm: pcm::encode(&sent),
        };
        link.tx.send(voice::encode(&line)).await.unwrap();
        let heard = engine
            .until(|s| match s {
                Seen::Up(EngineUp::Audio { src, pcm: b64 }) if src == "d" => pcm::decode(b64),
                _ => None,
            })
            .await;
        assert_eq!(heard, sent);
        assert!(r.listen.status()["sources"]
            .as_array()
            .unwrap()
            .contains(&json!("d")));

        // The link closing closes its source.
        link.closed.cancel();
        engine.up(EngineUp::Close { src: d() }).await;
    }

    /// A link handed to `attach` as if from the mesh, with its hello already sent: the far
    /// ends to send on and to watch for the close.
    async fn attached(listen: &Arc<Listen>, src: &str) -> (mpsc::Sender<String>, Link) {
        let (up_tx, up_rx) = mpsc::channel(16);
        let (down_tx, down_rx) = mpsc::channel(16);
        let closed = CancellationToken::new();
        let hello = VoiceUp::Hello {
            mic: true,
            speaker: true,
            app_version: "1.2".into(),
        };
        up_tx.send(voice::encode(&hello)).await.unwrap();
        listen.attach(
            DeviceId(src.into()),
            Link {
                rx: up_rx,
                tx: down_tx,
                closed: closed.clone(),
            },
        );
        (
            up_tx,
            Link {
                rx: down_rx,
                tx: mpsc::channel(1).0,
                closed,
            },
        )
    }

    /// How soon a link sees its device revoked or gone (P7-44: within a second, plus slack).
    const REVOKED_WITHIN: Duration = Duration::from_millis(1_500);

    /// (P7-44) A revoked device that keeps talking is cut off: its link closes and nothing it
    /// sends afterwards can reach the engine.
    #[tokio::test]
    async fn revoked_device_link_closes() {
        let mut engine = Engine::start(false).await;
        let r = rig(engine.port, true, true);
        r.store
            .device_put(&row("d", "e", "limb", "macos", json!({})))
            .unwrap();
        let (up, far) = attached(&r.listen, "d").await;
        engine.up(open_up("d")).await;
        let audio = |s: &[i16]| {
            voice::encode(&VoiceUp::Audio {
                pcm: pcm::encode(s),
            })
        };
        let sent = samples(BATCH);
        up.send(audio(&sent)).await.unwrap();
        let heard = engine
            .until(|s| match s {
                Seen::Up(EngineUp::Audio { src, pcm: b64 }) if src == "d" => pcm::decode(b64),
                _ => None,
            })
            .await;
        assert_eq!(heard, sent);

        assert!(r.store.device_revoke("d", now_ms()).unwrap());
        // The device keeps talking; its lines are what the check runs before.
        let talking = {
            let up = up.clone();
            let line = audio(&samples(BATCH));
            tokio::spawn(async move {
                while up.send(line.clone()).await.is_ok() {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
        };
        tokio::time::timeout(REVOKED_WITHIN, far.closed.cancelled())
            .await
            .expect("the revoked device's link closes within a second");
        engine.up(EngineUp::Close { src: d() }).await;
        until("the link stops reading", || up.is_closed()).await;
        assert!(
            up.send(audio(&sent)).await.is_err(),
            "nothing more is read from the link"
        );
        tokio::time::timeout(WAIT, talking)
            .await
            .expect("the talker stops")
            .unwrap();
        assert!(!lock(&r.listen.links).contains_key("d"));
        assert!(!r.listen.status()["sources"]
            .as_array()
            .unwrap()
            .contains(&json!("d")));
    }

    /// (P7-44) A revoked device that says nothing more is cut off on the timer.
    #[tokio::test]
    async fn silent_revoked_device_link_closes() {
        let listen = idle();
        listen
            .store
            .device_put(&row("d", "e", "limb", "macos", json!({})))
            .unwrap();
        let (up, far) = attached(&listen, "d").await;
        until("the link is served", || lock(&listen.links).contains_key("d")).await;
        // Past at least one check that found the row paired.
        tokio::time::sleep(PAIRED_EVERY + Duration::from_millis(200)).await;
        assert!(!far.closed.is_cancelled(), "a paired device's link stays open");

        assert!(listen.store.device_revoke("d", now_ms()).unwrap());
        tokio::time::timeout(REVOKED_WITHIN, far.closed.cancelled())
            .await
            .expect("the silent revoked device's link closes within a second");
        until("the link is let go", || {
            !lock(&listen.links).contains_key("d") && up.is_closed()
        })
        .await;
    }

    /// (P7-44) A link from a device id with no row closes at once.
    #[tokio::test]
    async fn unknown_device_link_closes() {
        let listen = idle();
        let (up, far) = attached(&listen, "stranger").await;
        tokio::time::timeout(REVOKED_WITHIN, far.closed.cancelled())
            .await
            .expect("a link from an unknown device closes within a second");
        until("the link is let go", || {
            !lock(&listen.links).contains_key("stranger") && up.is_closed()
        })
        .await;
    }

    /// (P6-21) A device whose id is the hub's own source is refused: its link is closed and
    /// never stands for this PC's mic or speaker. Any other device id is served.
    #[tokio::test]
    async fn link_with_the_hubs_own_src_is_refused() {
        assert!(is_hub_src("hub") && is_hub_src("hub:call") && is_hub_src("hub:screen"));
        assert!(!is_hub_src("hub-2") && !is_hub_src("d"));
        let listen = idle();
        for src in ["hub", "hub:call"] {
            let (_up, far) = attached(&listen, src).await;
            tokio::time::timeout(WAIT, far.closed.cancelled())
                .await
                .expect("the link is closed");
            assert!(!lock(&listen.links).contains_key(src), "{src} not served");
        }
        listen
            .store
            .device_put(&row("hub-2", "e", "limb", "macos", json!({})))
            .unwrap();
        let (_up, far) = attached(&listen, "hub-2").await;
        until("a device link is served", || {
            lock(&listen.links).contains_key("hub-2")
        })
        .await;
        assert!(!far.closed.is_cancelled());
        assert!(!listen.status()["sources"]
            .as_array()
            .unwrap()
            .contains(&json!("hub")));
    }

    #[tokio::test]
    async fn newer_link_replaces_older() {
        let listen = idle();
        let (_hub, device) = mesh(&listen).await;
        let old = dial(&device, true).await;
        until("the first link attached", || {
            listen.status()["sources"] == json!(["d"])
        })
        .await;
        let mut new = dial(&device, true).await;
        tokio::time::timeout(WAIT, old.closed.cancelled())
            .await
            .expect("the older link is closed");
        until("the newer link attached", || {
            listen.status()["sources"] == json!(["d"])
                && listen.play("d", "u-2", &samples(10), 16_000, 1.0)
        })
        .await;
        match recv_down(&mut new).await {
            VoiceDown::Play { id, .. } => assert_eq!(id, "u-2"),
            other => panic!("not a play: {other:?}"),
        }
    }

    #[tokio::test]
    async fn play_goes_down_the_link() {
        let listen = idle();
        assert!(
            !listen.play("d", "u-1", &samples(10), 24_000, 0.5),
            "no link"
        );
        let (_hub, device) = mesh(&listen).await;
        let mut link = dial(&device, true).await;
        let sent = samples(2_400);
        until("the link attached", || {
            listen.play("d", "u-1", &sent, 24_000, 0.5)
        })
        .await;
        assert_eq!(
            recv_down(&mut link).await,
            VoiceDown::Play {
                id: "u-1".into(),
                pcm: pcm::encode(&sent),
                rate: 24_000,
                volume: 0.5,
            }
        );
        listen.stop("d", Some("u-1"));
        assert_eq!(
            recv_down(&mut link).await,
            VoiceDown::Stop {
                id: Some("u-1".into())
            }
        );
        listen.state("d", true, false);
        assert_eq!(
            recv_down(&mut link).await,
            VoiceDown::State {
                listening: true,
                speaking: false
            }
        );
    }

    #[tokio::test]
    async fn played_becomes_an_event() {
        let listen = idle();
        let mut events = listen.events();
        let (_hub, device) = mesh(&listen).await;
        let link = dial(&device, true).await;
        let played = VoiceUp::Played { id: "u-1".into() };
        link.tx.send(voice::encode(&played)).await.unwrap();
        let got = event(&mut events, |e| matches!(e, ListenEvent::Played { .. })).await;
        assert!(
            matches!(&got, ListenEvent::Played { src, id } if src == "d" && id == "u-1"),
            "{got:?}"
        );
    }

    #[tokio::test]
    async fn call_line_becomes_an_event() {
        let listen = idle();
        let mut events = listen.events();
        let (_hub, device) = mesh(&listen).await;
        let link = dial(&device, false).await;
        for on in [true, false] {
            link.tx
                .send(voice::encode(&VoiceUp::Call { on }))
                .await
                .unwrap();
            let got = event(&mut events, |e| matches!(e, ListenEvent::Call { .. })).await;
            assert!(
                matches!(&got, ListenEvent::Call { src, on: o } if src == "d" && *o == on),
                "{got:?}"
            );
        }
    }
}
