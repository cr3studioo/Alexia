// SPDX-License-Identifier: AGPL-3.0-only
//! (P6-14, VO-11, VO-13) Two things that route sound on the PC.
//!
//! **Captions** (D-P6-14): what the owner says (partials and finals), her spoken sentences and,
//! when asked, what the PC plays go to the window's caption feed, only while someone watches.
//!
//! **In a call** (D-P6-13): the PC mic and her speech are mixed into the virtual cable the call
//! app uses as its microphone, and what the others say (the PC's output, as source `hub:call`)
//! is captioned. Her speech goes into the cable only as the reply to something the owner asked
//! by voice (chat `hub`); nothing unprompted is sent there: notices are not spoken while in a call (D214).
//!
//! Nothing heard or said is logged.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use alexia_api::{Caption, CaptionFeed};
use alexia_store::{now_ms, Ms, Store};
use alexia_voice::device::{Mic, Speaker};
use alexia_voice::engine::{EngineDown, EngineUp, Mode, SRC_CALL, SRC_HUB, SRC_SCREEN};
use alexia_voice::pcm;
use alexia_voice::policy::VoiceSettings;
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;

use crate::listen::{Listen, ListenEvent};
use crate::speech::SpeechChannel;

/// How often the settings are read again.
const TICK: Duration = Duration::from_secs(2);
/// The cable's id for the owner's own voice.
const PASS: &str = "pass";
/// Say ids remembered for the cable; a call that outlives this many replies forgets the oldest.
const IDS_MAX: usize = 256;

type Frames = mpsc::Receiver<Vec<i16>>;
/// Keeps a mic or loopback stream open while it lives.
type Guard = Box<dyn Send>;
/// What `Calls` reads to know whether the call mic and screen loopback need to be open:
/// (mic, output, call device).
type Key = (Option<String>, Option<String>, String);

// ---- the seams: the speech engine, the sound devices, the caption feed ----

/// The speech engine's side of `Listen` and `SpeechChannel` that `Calls` uses.
trait Engine: Send + Sync {
    fn send(&self, up: EngineUp) -> bool;
    fn events(&self) -> broadcast::Receiver<ListenEvent>;
    fn spoken(&self) -> broadcast::Receiver<(String, String, String)>;
}

struct Real {
    listen: Arc<Listen>,
    speech: Arc<SpeechChannel>,
}

impl Engine for Real {
    fn send(&self, up: EngineUp) -> bool {
        self.listen.send(up)
    }
    fn events(&self) -> broadcast::Receiver<ListenEvent> {
        self.listen.events()
    }
    fn spoken(&self) -> broadcast::Receiver<(String, String, String)> {
        self.speech.spoken()
    }
}

/// The virtual cable's speaker.
trait Cable: Send + Sync {
    fn play(&self, id: &str, samples: &[i16], rate: u32, volume: f32);
}

impl Cable for Speaker {
    fn play(&self, id: &str, samples: &[i16], rate: u32, volume: f32) {
        Speaker::play(self, id, samples, rate, volume);
    }
}

/// The PC's sound devices; the hub's are `Mic` and `Speaker`, tests pass fakes (CI has no audio).
trait Sound: Send + Sync {
    fn mic(&self, name: Option<&str>) -> Result<(Guard, Frames), String>;
    fn loopback(&self, output: Option<&str>) -> Result<(Guard, Frames), String>;
    fn cable(&self, device: &str) -> Result<Arc<dyn Cable>, String>;
}

struct Devices;

impl Sound for Devices {
    fn mic(&self, name: Option<&str>) -> Result<(Guard, Frames), String> {
        let (m, f) = Mic::open(name).map_err(|e| e.to_string())?;
        Ok((Box::new(m), f))
    }
    fn loopback(&self, output: Option<&str>) -> Result<(Guard, Frames), String> {
        let (m, f) = Mic::loopback(output).map_err(|e| e.to_string())?;
        Ok((Box::new(m), f))
    }
    fn cable(&self, device: &str) -> Result<Arc<dyn Cable>, String> {
        // The receiver is dropped: nobody waits for the cable to finish a sound.
        let (s, _finished) = Speaker::open(Some(device)).map_err(|e| e.to_string())?;
        Ok(Arc::new(s))
    }
}

/// The caption feed; a fake in tests, which cannot subscribe to a real one.
trait Captions: Send + Sync {
    fn watching(&self) -> usize;
    fn push(&self, c: Caption);
}

impl Captions for CaptionFeed {
    fn watching(&self) -> usize {
        CaptionFeed::watching(self)
    }
    fn push(&self, c: Caption) {
        CaptionFeed::push(self, c);
    }
}

// ---- the caption mapping (pure) ----

/// `who` for a source: the owner at the PC, the call, the screen, or the paired device's name.
fn who(store: &Store, src: &str) -> String {
    match src {
        SRC_HUB => "you".to_owned(),
        SRC_CALL => "call".to_owned(),
        SRC_SCREEN => "screen".to_owned(),
        device => match store.device(device) {
            Ok(Some(row)) if !row.name.trim().is_empty() => row.name,
            _ => "you".to_owned(),
        },
    }
}

/// A partial or a heard line as a caption; every other engine line is none.
fn caption_of(down: &EngineDown, who: impl Fn(&str) -> String, at: Ms) -> Option<Caption> {
    let (src, text, done) = match down {
        EngineDown::Partial { src, text } => (src, text, false),
        EngineDown::Heard { src, text, .. } => (src, text, true),
        _ => return None,
    };
    if text.trim().is_empty() {
        return None;
    }
    Some(Caption {
        who: who(src),
        text: text.clone(),
        done,
        at,
    })
}

// ---- Calls ----

/// Stops a forwarder task when dropped.
struct Stop(CancellationToken);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

struct CallState {
    key: Key,
    /// The call's loopback as source `hub:call`; none when it could not be opened.
    source: Option<Stop>,
    /// The owner's mic into the cable; none when it could not be opened.
    _pass: Option<Stop>,
}

/// What `run` has open. Only `run` (or a test) touches it.
#[derive(Default)]
pub struct State {
    screen: Option<(Key, Stop)>,
    call: Option<CallState>,
    /// The missing-cable sentence was said for this stretch of in-call mode.
    told: bool,
}

/// The cable and the say ids whose audio is copied onto it. Only while in a call.
#[derive(Default)]
struct Reply {
    cable: Option<Arc<dyn Cable>>,
    ids: HashSet<String>,
}

pub struct Calls {
    engine: Arc<dyn Engine>,
    sound: Arc<dyn Sound>,
    captions: Arc<dyn Captions>,
    store: Arc<Store>,
    reply: Mutex<Reply>,
    /// Every sentence this says to the owner's log (also tracing), for the tests.
    told: Mutex<Vec<String>>,
}

impl Calls {
    pub fn new(
        listen: Arc<Listen>,
        speech: Arc<SpeechChannel>,
        captions: CaptionFeed,
        store: Arc<Store>,
    ) -> Arc<Calls> {
        Calls::with(
            Arc::new(Real { listen, speech }),
            Arc::new(Devices),
            Arc::new(captions),
            store,
        )
    }

    fn with(
        engine: Arc<dyn Engine>,
        sound: Arc<dyn Sound>,
        captions: Arc<dyn Captions>,
        store: Arc<Store>,
    ) -> Arc<Calls> {
        Arc::new(Calls {
            engine,
            sound,
            captions,
            store,
            reply: Mutex::default(),
            told: Mutex::default(),
        })
    }

    /// Until `cancel`: follows `listen.events()` and `speech.spoken()` into captions, and
    /// `VoiceSettings.in_call` / `.captions` (re-read every 2 s) into the loopbacks and the cable.
    pub async fn run(self: Arc<Self>, cancel: CancellationToken) {
        let mut events = self.engine.events();
        let mut spoken = self.engine.spoken();
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut state = State::default();
        loop {
            tokio::select! {
                () = cancel.cancelled() => break,
                _ = tick.tick() => self.reconcile(&mut state).await,
                e = events.recv() => match e {
                    Ok(ListenEvent::Engine(down)) => self.on_engine(&down),
                    Ok(ListenEvent::Opened) => self.reopen(&state),
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                s = spoken.recv() => match s {
                    Ok((chat, id, text)) => self.on_spoken(&chat, id, text),
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => break,
                },
            }
        }
        self.reconcile_off(&mut state);
    }

    fn reply(&self) -> MutexGuard<'_, Reply> {
        self.reply.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One sentence for the owner's log.
    fn tell(&self, sentence: String) {
        tracing::warn!("{sentence}");
        self.told
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(sentence);
    }

    // ---- captions ----

    fn on_engine(&self, down: &EngineDown) {
        match down {
            EngineDown::Partial { .. } | EngineDown::Heard { .. } => {
                if self.captions.watching() == 0 {
                    return;
                }
                if let Some(c) = caption_of(down, |src| who(&self.store, src), now_ms()) {
                    self.captions.push(c);
                }
            }
            EngineDown::Audio { id, pcm, rate } => {
                let cable = {
                    let r = self.reply();
                    r.cable.clone().filter(|_| r.ids.contains(id))
                };
                if let (Some(cable), Some(samples)) = (cable, pcm::decode(pcm)) {
                    cable.play(id, &samples, *rate, 1.0);
                }
            }
            EngineDown::Said { id } => {
                self.reply().ids.remove(id);
            }
            _ => {}
        }
    }

    fn on_spoken(&self, chat: &str, id: String, text: String) {
        {
            let mut r = self.reply();
            // Only her answers to the owner's own voice go into a call.
            if r.cable.is_some() && chat == SRC_HUB {
                if r.ids.len() >= IDS_MAX {
                    r.ids.clear();
                }
                r.ids.insert(id);
            }
        }
        if self.captions.watching() > 0 && !text.trim().is_empty() {
            self.captions.push(Caption {
                who: "alexia".to_owned(),
                text,
                done: true,
                at: now_ms(),
            });
        }
    }

    // ---- the loopbacks and the cable ----

    /// The engine session came back: it knows none of the sources opened before.
    fn reopen(&self, state: &State) {
        if state.screen.is_some() {
            self.engine.send(open(SRC_SCREEN));
        }
        if state.call.as_ref().is_some_and(|c| c.source.is_some()) {
            self.engine.send(open(SRC_CALL));
        }
    }

    /// Opens and closes what the settings now ask for.
    pub async fn reconcile(&self, state: &mut State) {
        let s = VoiceSettings::load(&self.store);
        let want_call = s.in_call;
        // The call's loopback is the same sound.
        let want_screen = s.captions && !s.in_call;

        let screen_key: Key = (None, s.output.clone(), String::new());
        let stale = state.screen.as_ref().is_some_and(|(k, _)| *k != screen_key);
        if (!want_screen || stale) && state.screen.take().is_some() {
            self.engine.send(EngineUp::Close {
                src: SRC_SCREEN.to_owned(),
            });
        }
        if want_screen && state.screen.is_none() {
            if let Some(stop) = self.open_source(SRC_SCREEN, s.output.clone()).await {
                state.screen = Some((screen_key, stop));
            }
        }

        let call_key: Key = (s.mic.clone(), s.output.clone(), s.call_device.clone());
        if !want_call || state.call.as_ref().is_some_and(|c| c.key != call_key) {
            self.close_call(state);
        }
        if !want_call {
            state.told = false;
        } else if state.call.is_none() {
            match self.sound.cable(&s.call_device) {
                Err(e) => {
                    tracing::debug!("the call device: {e}");
                    if !state.told {
                        state.told = true;
                        self.tell(format!(
                            "There's no '{}'. Install VB-CABLE, or set the call device.",
                            s.call_device
                        ));
                    }
                }
                Ok(cable) => {
                    let pass = self.open_pass(cable.clone(), s.mic.clone()).await;
                    let source = self.open_source(SRC_CALL, s.output.clone()).await;
                    self.reply().cable = Some(cable);
                    state.call = Some(CallState {
                        key: call_key,
                        source,
                        _pass: pass,
                    });
                }
            }
        }
    }

    /// Everything off, on the way out.
    fn reconcile_off(&self, state: &mut State) {
        if state.screen.take().is_some() {
            self.engine.send(EngineUp::Close {
                src: SRC_SCREEN.to_owned(),
            });
        }
        self.close_call(state);
    }

    /// Stops the passthrough at once and closes `hub:call`.
    fn close_call(&self, state: &mut State) {
        let Some(call) = state.call.take() else {
            return;
        };
        {
            let mut r = self.reply();
            r.cable = None;
            r.ids.clear();
        }
        if call.source.is_some() {
            self.engine.send(EngineUp::Close {
                src: SRC_CALL.to_owned(),
            });
        }
        // `call` drops here: its forwarders stop, their mic and loopback close.
    }

    /// The PC's output as source `src`, mode captions. None (and a warning) when it can't open.
    async fn open_source(&self, src: &'static str, output: Option<String>) -> Option<Stop> {
        let sound = self.sound.clone();
        let (guard, mut frames) = match blocking(move || sound.loopback(output.as_deref())).await {
            Ok(x) => x,
            Err(e) => {
                tracing::warn!("the PC's sound can't be captioned: {e}");
                return None;
            }
        };
        self.engine.send(open(src));
        let engine = self.engine.clone();
        let cancel = CancellationToken::new();
        let stop = Stop(cancel.clone());
        tokio::spawn(async move {
            let _guard = guard;
            loop {
                let frame = tokio::select! {
                    () = cancel.cancelled() => return,
                    f = frames.recv() => f,
                };
                let Some(frame) = frame else { return };
                engine.send(EngineUp::Audio {
                    src: src.to_owned(),
                    pcm: pcm::encode(&frame),
                });
            }
        });
        Some(stop)
    }

    /// The owner's mic, played continuously into the cable as `pass` at volume 1.0.
    // ponytail: a second mic stream of its own; a shared capture is the upgrade if two opens of
    // one mic misbehave on some drivers.
    async fn open_pass(&self, cable: Arc<dyn Cable>, mic: Option<String>) -> Option<Stop> {
        let sound = self.sound.clone();
        let (guard, mut frames) = match blocking(move || sound.mic(mic.as_deref())).await {
            Ok(x) => x,
            Err(e) => {
                tracing::warn!("the PC's microphone can't go into the call: {e}");
                return None;
            }
        };
        let cancel = CancellationToken::new();
        let stop = Stop(cancel.clone());
        tokio::spawn(async move {
            let _guard = guard;
            loop {
                let frame = tokio::select! {
                    () = cancel.cancelled() => return,
                    f = frames.recv() => f,
                };
                let Some(frame) = frame else { return };
                cable.play(PASS, &frame, pcm::RATE, 1.0);
            }
        });
        Some(stop)
    }
}

fn open(src: &str) -> EngineUp {
    EngineUp::Open {
        src: src.to_owned(),
        mode: Mode::Captions,
    }
}

/// Opening a device waits for its thread to start: off the async threads.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use alexia_store::DeviceRow;
    use alexia_voice::engine::Speaker as Who;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Generous: a loaded Windows machine.
    const WAIT: Duration = Duration::from_secs(30);

    struct FakeEngine {
        ups: Mutex<Vec<EngineUp>>,
        events: broadcast::Sender<ListenEvent>,
        spoken: broadcast::Sender<(String, String, String)>,
    }

    impl Engine for FakeEngine {
        fn send(&self, up: EngineUp) -> bool {
            self.ups.lock().unwrap().push(up);
            true
        }
        fn events(&self) -> broadcast::Receiver<ListenEvent> {
            self.events.subscribe()
        }
        fn spoken(&self) -> broadcast::Receiver<(String, String, String)> {
            self.spoken.subscribe()
        }
    }

    #[derive(Default)]
    struct FakeCable {
        plays: Mutex<Vec<(String, usize, f32)>>,
    }

    impl Cable for FakeCable {
        fn play(&self, id: &str, samples: &[i16], _rate: u32, volume: f32) {
            self.plays
                .lock()
                .unwrap()
                .push((id.to_owned(), samples.len(), volume));
        }
    }

    type Opened = (&'static str, mpsc::Sender<Vec<i16>>);

    struct FakeSound {
        cable: Arc<FakeCable>,
        has_cable: AtomicBool,
        /// Opened streams: ("mic" | "loopback", the sender of its frames).
        opened: Mutex<Vec<Opened>>,
        cable_asked: Mutex<Vec<String>>,
    }

    impl FakeSound {
        fn stream(&self, kind: &'static str) -> Result<(Guard, Frames), String> {
            let (tx, rx) = mpsc::channel(16);
            self.opened.lock().unwrap().push((kind, tx));
            Ok((Box::new(()), rx))
        }
        fn sender(&self, kind: &str) -> Option<mpsc::Sender<Vec<i16>>> {
            let opened = self.opened.lock().unwrap();
            opened
                .iter()
                .rev()
                .find(|(k, _)| *k == kind)
                .map(|(_, t)| t.clone())
        }
    }

    impl Sound for FakeSound {
        fn mic(&self, _name: Option<&str>) -> Result<(Guard, Frames), String> {
            self.stream("mic")
        }
        fn loopback(&self, _output: Option<&str>) -> Result<(Guard, Frames), String> {
            self.stream("loopback")
        }
        fn cable(&self, device: &str) -> Result<Arc<dyn Cable>, String> {
            self.cable_asked.lock().unwrap().push(device.to_owned());
            if self.has_cable.load(Ordering::SeqCst) {
                Ok(self.cable.clone())
            } else {
                Err("no such device".to_owned())
            }
        }
    }

    #[derive(Default)]
    struct FakeFeed {
        watchers: Mutex<usize>,
        pushed: Mutex<Vec<Caption>>,
    }

    impl Captions for FakeFeed {
        fn watching(&self) -> usize {
            *self.watchers.lock().unwrap()
        }
        fn push(&self, c: Caption) {
            self.pushed.lock().unwrap().push(c);
        }
    }

    struct Rig {
        calls: Arc<Calls>,
        engine: Arc<FakeEngine>,
        sound: Arc<FakeSound>,
        feed: Arc<FakeFeed>,
        store: Arc<Store>,
    }

    fn rig(has_cable: bool, watchers: usize) -> Rig {
        let engine = Arc::new(FakeEngine {
            ups: Mutex::default(),
            events: broadcast::channel(64).0,
            spoken: broadcast::channel(64).0,
        });
        let sound = Arc::new(FakeSound {
            cable: Arc::default(),
            has_cable: AtomicBool::new(has_cable),
            opened: Mutex::default(),
            cable_asked: Mutex::default(),
        });
        let feed = Arc::new(FakeFeed::default());
        *feed.watchers.lock().unwrap() = watchers;
        let store = Arc::new(Store::open_in_memory().unwrap());
        let calls = Calls::with(engine.clone(), sound.clone(), feed.clone(), store.clone());
        Rig {
            calls,
            engine,
            sound,
            feed,
            store,
        }
    }

    impl Rig {
        fn settings(&self, change: impl FnOnce(&mut VoiceSettings)) {
            let mut s = VoiceSettings::load(&self.store);
            change(&mut s);
            s.save(&self.store).unwrap();
        }
        fn ups(&self) -> Vec<EngineUp> {
            self.engine.ups.lock().unwrap().clone()
        }
        fn pushed(&self) -> Vec<Caption> {
            self.feed.pushed.lock().unwrap().clone()
        }
        fn plays(&self) -> Vec<(String, usize, f32)> {
            self.sound.cable.plays.lock().unwrap().clone()
        }
    }

    async fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = tokio::time::Instant::now() + WAIT;
        while !ok() {
            assert!(tokio::time::Instant::now() < end, "timed out: {what}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn partial(src: &str, text: &str) -> EngineDown {
        EngineDown::Partial {
            src: src.into(),
            text: text.into(),
        }
    }

    fn heard(src: &str, text: &str) -> EngineDown {
        EngineDown::Heard {
            src: src.into(),
            text: text.into(),
            lang: "en".into(),
            speaker: Who::Owner,
        }
    }

    #[test]
    fn partial_and_heard_become_captions() {
        let name = |src: &str| src.to_owned();
        let p = caption_of(&partial("hub", "turn on"), name, 5).unwrap();
        assert_eq!(
            (p.who.as_str(), p.text.as_str(), p.done, p.at),
            ("hub", "turn on", false, 5)
        );
        let h = caption_of(&heard("hub:call", "turn on the light"), name, 6).unwrap();
        assert_eq!(
            (h.who.as_str(), h.text.as_str(), h.done),
            ("hub:call", "turn on the light", true)
        );
        // The real mapping of sources.
        let store = Store::open_in_memory().unwrap();
        assert_eq!(who(&store, SRC_HUB), "you");
        assert_eq!(who(&store, SRC_CALL), "call");
        assert_eq!(who(&store, SRC_SCREEN), "screen");
        // Other engine lines and empty text are not captions.
        assert!(caption_of(&EngineDown::Said { id: "a".into() }, name, 1).is_none());
        assert!(caption_of(&partial("hub", "  "), name, 1).is_none());
    }

    #[tokio::test]
    async fn spoken_sentence_is_alexia() {
        let r = rig(false, 1);
        let calls = r.calls.clone();
        let cancel = CancellationToken::new();
        let task = tokio::spawn(calls.run(cancel.clone()));
        // `run` subscribes first thing; keep sending until it has heard one.
        until("her sentence is captioned", || {
            let _ = r
                .engine
                .spoken
                .send(("hub".into(), "s1".into(), "It is noon.".into()));
            !r.pushed().is_empty()
        })
        .await;
        let c = r.pushed()[0].clone();
        assert_eq!(
            (c.who.as_str(), c.text.as_str(), c.done),
            ("alexia", "It is noon.", true)
        );
        cancel.cancel();
        task.await.unwrap();
    }

    #[test]
    fn no_watchers_no_work() {
        let r = rig(true, 0);
        r.calls.on_engine(&partial("hub", "good morning"));
        r.calls.on_engine(&heard("hub", "good morning"));
        r.calls.on_spoken("hub", "s1".into(), "Hi.".into());
        assert!(r.pushed().is_empty());
        // The moment someone watches, the same lines are captions.
        *r.feed.watchers.lock().unwrap() = 1;
        r.calls.on_engine(&heard("hub", "good morning"));
        assert_eq!(r.pushed().len(), 1);
    }

    #[test]
    fn device_name_for_a_mac() {
        let r = rig(true, 1);
        r.store
            .device_put(&DeviceRow {
                id: "mac-1".into(),
                name: "Studio Mac".into(),
                endpoint: "10.0.0.2:1".into(),
                role: "limb".into(),
                platform: "macos".into(),
                hello: serde_json::json!({}),
                hints: serde_json::json!({}),
                paired_at: 1,
                last_seen: None,
                revoked_at: None,
            })
            .unwrap();
        r.calls.on_engine(&heard("mac-1", "good morning"));
        // An id with no row is the owner at the PC.
        r.calls.on_engine(&partial("ghost-9", "hm"));
        let got: Vec<(String, bool)> = r.pushed().into_iter().map(|c| (c.who, c.done)).collect();
        assert_eq!(
            got,
            vec![("Studio Mac".to_owned(), true), ("you".to_owned(), false)]
        );
    }

    #[tokio::test]
    async fn screen_captions_open_and_close_a_source() {
        let r = rig(true, 1);
        let mut st = State::default();
        r.settings(|s| s.captions = true);
        r.calls.reconcile(&mut st).await;
        assert!(r.ups().contains(&open(SRC_SCREEN)));
        // Its sound goes to the engine under hub:screen.
        let tx = r.sound.sender("loopback").expect("loopback opened");
        tx.send(vec![1i16; 320]).await.unwrap();
        until("audio for hub:screen", || {
            r.ups()
                .iter()
                .any(|u| matches!(u, EngineUp::Audio { src, .. } if src == SRC_SCREEN))
        })
        .await;
        // Reconciling again changes nothing.
        r.calls.reconcile(&mut st).await;
        assert_eq!(r.sound.opened.lock().unwrap().len(), 1);
        // Off: closed, and the loopback stream is let go.
        r.settings(|s| s.captions = false);
        r.calls.reconcile(&mut st).await;
        assert!(r.ups().contains(&EngineUp::Close {
            src: SRC_SCREEN.into()
        }));
        until("the loopback is let go", || tx.is_closed()).await;
    }

    #[tokio::test]
    async fn in_call_opens_passthrough_and_call_loopback() {
        let r = rig(true, 0);
        let mut st = State::default();
        // Screen captions are on too, but not while in a call.
        r.settings(|s| {
            s.in_call = true;
            s.captions = true;
        });
        r.calls.reconcile(&mut st).await;
        assert_eq!(*r.sound.cable_asked.lock().unwrap(), ["CABLE Input"]);
        assert!(r.ups().contains(&open(SRC_CALL)));
        assert!(!r.ups().contains(&open(SRC_SCREEN)));
        let kinds: Vec<&str> = r
            .sound
            .opened
            .lock()
            .unwrap()
            .iter()
            .map(|(k, _)| *k)
            .collect();
        assert_eq!(kinds.iter().filter(|k| **k == "mic").count(), 1);
        assert_eq!(kinds.iter().filter(|k| **k == "loopback").count(), 1);
        // The owner's voice goes into the cable as `pass` at 1.0.
        let mic = r.sound.sender("mic").unwrap();
        mic.send(vec![3i16; 320]).await.unwrap();
        until("pass reaches the cable", || {
            r.plays().contains(&(PASS.to_owned(), 320, 1.0))
        })
        .await;
        // What the others say is sent to the engine as hub:call.
        let loopback = r.sound.sender("loopback").unwrap();
        loopback.send(vec![2i16; 320]).await.unwrap();
        until("audio for hub:call", || {
            r.ups()
                .iter()
                .any(|u| matches!(u, EngineUp::Audio { src, .. } if src == SRC_CALL))
        })
        .await;
    }

    #[tokio::test]
    async fn missing_cable_says_so_once() {
        let r = rig(false, 0);
        let mut st = State::default();
        r.settings(|s| s.in_call = true);
        for _ in 0..3 {
            r.calls.reconcile(&mut st).await;
        }
        assert_eq!(
            *r.calls.told.lock().unwrap(),
            ["There's no 'CABLE Input'. Install VB-CABLE, or set the call device."]
        );
        // It does nothing: no mic, no loopback, no source.
        assert!(r.sound.opened.lock().unwrap().is_empty());
        assert!(r.ups().is_empty());
        // Once the cable is there, it starts without a restart.
        r.sound.has_cable.store(true, Ordering::SeqCst);
        r.calls.reconcile(&mut st).await;
        assert!(r.ups().contains(&open(SRC_CALL)));
    }

    #[tokio::test]
    async fn reply_duplicated_into_the_cable() {
        let r = rig(true, 0);
        let mut st = State::default();
        r.settings(|s| s.in_call = true);
        r.calls.reconcile(&mut st).await;
        let audio = |id: &str| EngineDown::Audio {
            id: id.into(),
            pcm: pcm::encode(&[5i16; 160]),
            rate: pcm::RATE,
        };
        // A reply to the owner's voice (chat hub) is copied; another chat's is not.
        r.calls.on_spoken("hub", "say-1".into(), "Yes.".into());
        r.calls.on_spoken("phone-1", "say-2".into(), "No.".into());
        r.calls.on_engine(&audio("say-1"));
        r.calls.on_engine(&audio("say-2"));
        r.calls.on_engine(&audio("say-3"));
        assert_eq!(r.plays(), vec![("say-1".to_owned(), 160, 1.0)]);
        // Said: the id is forgotten.
        r.calls.on_engine(&EngineDown::Said { id: "say-1".into() });
        r.calls.on_engine(&audio("say-1"));
        assert_eq!(r.plays().len(), 1);
    }

    #[tokio::test]
    async fn off_stops_passthrough() {
        let r = rig(true, 0);
        let mut st = State::default();
        r.settings(|s| s.in_call = true);
        r.calls.reconcile(&mut st).await;
        r.calls.on_spoken("hub", "say-1".into(), "Yes.".into());
        let mic = r.sound.sender("mic").unwrap();
        let loopback = r.sound.sender("loopback").unwrap();
        r.settings(|s| s.in_call = false);
        r.calls.reconcile(&mut st).await;
        assert!(r.ups().contains(&EngineUp::Close {
            src: SRC_CALL.into()
        }));
        until("the passthrough mic is let go", || mic.is_closed()).await;
        until("the call loopback is let go", || loopback.is_closed()).await;
        // Replies no longer go into the cable.
        r.calls.on_engine(&EngineDown::Audio {
            id: "say-1".into(),
            pcm: pcm::encode(&[5i16; 160]),
            rate: pcm::RATE,
        });
        assert!(r.plays().iter().all(|(id, _, _)| id != "say-1"));
        // Turning it on again says nothing new and opens afresh.
        r.settings(|s| s.in_call = true);
        r.calls.reconcile(&mut st).await;
        assert!(st.call.is_some());
    }
}
