// SPDX-License-Identifier: AGPL-3.0-only
//! (P6-15, D216) The limb's voice: while this computer is in use and reaches the hub directly, its
//! microphone streams to the hub over the voice link and the hub's speech plays on its speakers.
//! The limb never listens for the wake word itself. Only state changes are logged, never audio.
//!
//! No `crate::` paths: the tests compile this file with `#[path]`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use alexia_mesh::link::Link;
use alexia_mesh::node::Node;
use alexia_mesh::presence::{self, Idle, WINDOW_MS};
use alexia_mesh::voice::{encode, parse_down, VoiceDown, VoiceUp};
use alexia_mesh::{DeviceId, Reach};
use alexia_store::Store;
use alexia_voice::pcm;
use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// kv namespace and key: `{"on": bool (default true), "mic": name?, "output": name?}`.
pub const KV_NS: &str = "_limb";
pub const KV_VOICE: &str = "speech";
/// One `audio` line: 100 ms at 16 kHz.
const CHUNK: usize = (pcm::RATE / 10) as usize;
/// A mic frame at or under this level is silence.
const SILENT_DBFS: f32 = -90.0;
/// How long the mic may stay silent before the one warning sentence: 60 s of samples.
const SILENT_SAMPLES: usize = pcm::RATE as usize * 60;
pub const SILENCE_SENTENCE: &str = "The Mac's microphone gives only silence. Allow alexia-limb in System Settings → Privacy & Security → Microphone.";
/// How long asking the hub's reach may take before it counts as offline.
const REACH_WAIT: Duration = Duration::from_secs(4);

/// The decision: stream only when switched on, this device is unlocked and was used within the
/// window, and the hub is reached directly. An idle time that cannot be read means no.
pub fn want(on: bool, idle: Option<Idle>, reach: Reach) -> bool {
    on && reach == Reach::Direct && idle.is_some_and(|i| !i.locked && i.idle_ms < WINDOW_MS)
}

/// What the speaker does, so tests need no sound device.
pub trait Out: Send + Sync {
    fn play(&self, id: &str, pcm: &[i16], rate: u32, volume: f32);
    fn stop(&self, id: Option<&str>);
}

impl Out for alexia_voice::device::Speaker {
    fn play(&self, id: &str, pcm: &[i16], rate: u32, volume: f32) {
        alexia_voice::device::Speaker::play(self, id, pcm, rate, volume);
    }
    fn stop(&self, id: Option<&str>) {
        alexia_voice::device::Speaker::stop(self, id);
    }
}

/// Mic frames (20 ms each) plus whatever keeps the mic open until it is dropped.
type MicOpen = (Box<dyn Send>, mpsc::Receiver<Vec<i16>>);
/// The speaker, and the ids it has finished.
type SpeakerOpen = (Arc<dyn Out>, mpsc::UnboundedReceiver<String>);

/// Everything outside the link that the voice reads or opens.
#[async_trait]
pub trait Seams: Send + Sync {
    async fn idle(&self) -> Option<Idle>;
    async fn reach(&self, hub: &DeviceId) -> Reach;
    fn open_mic(&self, name: Option<&str>) -> Result<MicOpen, String>;
    fn open_speaker(&self, name: Option<&str>) -> Result<SpeakerOpen, String>;
}

/// The real thing: this machine's idle time, the node's view of the hub, cpal.
struct Real(Arc<Node>);

#[async_trait]
impl Seams for Real {
    async fn idle(&self) -> Option<Idle> {
        presence::idle_now().await
    }
    async fn reach(&self, hub: &DeviceId) -> Reach {
        // `connect` answers at once for a hub already connected.
        match tokio::time::timeout(REACH_WAIT, self.0.connect(hub)).await {
            Ok(Ok(reach)) => reach,
            _ => Reach::Offline,
        }
    }
    fn open_mic(&self, name: Option<&str>) -> Result<MicOpen, String> {
        let (mic, rx) = alexia_voice::device::Mic::open(name).map_err(|e| e.to_string())?;
        Ok((Box::new(mic), rx))
    }
    fn open_speaker(&self, name: Option<&str>) -> Result<SpeakerOpen, String> {
        let (speaker, done) =
            alexia_voice::device::Speaker::open(name).map_err(|e| e.to_string())?;
        Ok((Arc::new(speaker), done))
    }
}

/// How often it decides, and how long a failed dial waits (doubling up to `backoff_max`).
#[derive(Clone, Copy)]
pub struct Timing {
    pub tick: Duration,
    pub backoff_min: Duration,
    pub backoff_max: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            tick: Duration::from_secs(5),
            backoff_min: Duration::from_secs(5),
            backoff_max: Duration::from_secs(300),
        }
    }
}

/// The limb's voice, kv `_limb`/`voice` {"on": bool (default true), "mic": name?, "output": name?}.
pub struct LimbVoice {
    node: Arc<Node>,
    hub: DeviceId,
    store: Arc<Store>,
    seams: Arc<dyn Seams>,
    timing: Timing,
    dials: Arc<AtomicUsize>,
}

struct Settings {
    on: bool,
    mic: Option<String>,
    output: Option<String>,
}

fn settings(store: &Store) -> Settings {
    let v = store.kv_get(KV_NS, KV_VOICE).ok().flatten();
    let text = |k: &str| {
        v.as_ref()
            .and_then(|v| v[k].as_str())
            .map(str::to_owned)
            .filter(|s| !s.is_empty())
    };
    Settings {
        on: v.as_ref().and_then(|v| v["on"].as_bool()).unwrap_or(true),
        mic: text("mic"),
        output: text("output"),
    }
}

impl LimbVoice {
    pub fn new(node: Arc<Node>, hub: DeviceId, store: Arc<Store>) -> LimbVoice {
        let seams = Arc::new(Real(node.clone()));
        Self::with_seams(node, hub, store, seams, Timing::default())
    }

    /// For tests: other seams and faster timing.
    pub fn with_seams(
        node: Arc<Node>,
        hub: DeviceId,
        store: Arc<Store>,
        seams: Arc<dyn Seams>,
        timing: Timing,
    ) -> LimbVoice {
        LimbVoice {
            node,
            hub,
            store,
            seams,
            timing,
            dials: Arc::default(),
        }
    }

    /// How many times `run` has dialled the hub (for tests).
    #[allow(dead_code)]
    pub fn dials(&self) -> Arc<AtomicUsize> {
        self.dials.clone()
    }

    async fn wants(&self, on: bool) -> bool {
        if !on {
            return false;
        }
        let Some(idle) = self.seams.idle().await else {
            return false;
        };
        want(on, Some(idle), self.seams.reach(&self.hub).await)
    }

    /// Until `cancel`. Every tick decide [`want`]; want and no link → dial the hub, say hello,
    /// stream the mic and play what comes back; not want → close the link and the mic.
    /// Dial failures back off from `backoff_min` to `backoff_max`.
    pub async fn run(self, cancel: CancellationToken) {
        let mut backoff = self.timing.backoff_min;
        let mut failing = false;
        loop {
            let s = settings(&self.store);
            let pause = if self.wants(s.on).await {
                match self.connect(&s).await {
                    Ok(link) => {
                        backoff = self.timing.backoff_min;
                        failing = false;
                        tracing::info!("The voice link to the hub is open.");
                        self.session(link, &cancel).await;
                        tracing::info!("The voice link to the hub is closed.");
                        self.timing.tick
                    }
                    Err(e) => {
                        if !failing {
                            tracing::info!("The voice link could not be opened: {e}");
                            failing = true;
                        }
                        let wait = backoff;
                        backoff = (backoff * 2).min(self.timing.backoff_max);
                        wait
                    }
                }
            } else {
                self.timing.tick
            };
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep(pause) => {}
            }
        }
    }

    /// Dial, then open the mic and speaker (so a refused dial never touches the microphone).
    async fn connect(&self, s: &Settings) -> Result<Opened, String> {
        self.dials.fetch_add(1, Ordering::SeqCst);
        let link = self
            .node
            .dial_voice(&self.hub)
            .await
            .map_err(|e| e.to_string())?;
        let opened = (|| {
            let (mic, frames) = self.seams.open_mic(s.mic.as_deref())?;
            let (speaker, done) = self.seams.open_speaker(s.output.as_deref())?;
            Ok::<_, String>((mic, frames, speaker, done))
        })();
        match opened {
            Ok((mic, frames, speaker, done)) => Ok(Opened {
                link,
                _mic: mic,
                frames,
                speaker,
                done,
            }),
            Err(e) => {
                link.closed.cancel();
                Err(e)
            }
        }
    }

    /// One open link, until it closes, `cancel`, or the decision turns to no.
    async fn session(&self, o: Opened, cancel: &CancellationToken) {
        let Opened {
            mut link,
            _mic,
            mut frames,
            speaker,
            mut done,
        } = o;
        let hello = VoiceUp::Hello {
            mic: true,
            speaker: true,
            app_version: env!("CARGO_PKG_VERSION").into(),
        };
        if link.tx.send(encode(&hello)).await.is_err() {
            link.closed.cancel();
            return;
        }
        let mut check = tokio::time::interval(self.timing.tick);
        check.tick().await; // the first tick is immediate
        let mut pending: Vec<i16> = Vec::new();
        let mut silent = 0usize;
        let mut warned = false;
        loop {
            let up = tokio::select! {
                _ = cancel.cancelled() => break,
                _ = link.closed.cancelled() => break,
                _ = check.tick() => {
                    if self.wants(settings(&self.store).on).await { continue } else { break }
                }
                line = link.rx.recv() => match line {
                    None => break,
                    Some(line) => {
                        match parse_down(&line) {
                            Some(VoiceDown::Play { id, pcm: data, rate, volume }) => {
                                if let Some(samples) = pcm::decode(&data) {
                                    speaker.play(&id, &samples, rate, volume);
                                }
                            }
                            Some(VoiceDown::Stop { id }) => speaker.stop(id.as_deref()),
                            Some(VoiceDown::State { .. }) | None => {}
                        }
                        continue;
                    }
                },
                id = done.recv() => match id {
                    Some(id) => Some(VoiceUp::Played { id }),
                    None => break,
                },
                frame = frames.recv() => match frame {
                    None => break,
                    Some(frame) => {
                        if pcm::dbfs(&frame) <= SILENT_DBFS {
                            silent += frame.len();
                            if silent >= SILENT_SAMPLES && !warned {
                                warned = true;
                                tracing::warn!("{SILENCE_SENTENCE}");
                            }
                        } else {
                            silent = 0;
                        }
                        pending.extend_from_slice(&frame);
                        if pending.len() < CHUNK { continue }
                        let chunk: Vec<i16> = pending.drain(..CHUNK).collect();
                        Some(VoiceUp::Audio { pcm: pcm::encode(&chunk) })
                    }
                },
            };
            if let Some(up) = up {
                if link.tx.send(encode(&up)).await.is_err() {
                    break;
                }
            }
        }
        speaker.stop(None);
        link.closed.cancel();
    }
}

/// An open link with its devices.
struct Opened {
    link: Link,
    _mic: Box<dyn Send>,
    frames: mpsc::Receiver<Vec<i16>>,
    speaker: Arc<dyn Out>,
    done: mpsc::UnboundedReceiver<String>,
}
