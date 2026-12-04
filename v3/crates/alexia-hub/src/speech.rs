// SPDX-License-Identifier: AGPL-3.0-only
//! (P6-12, VO-01, VO-05, VO-06, VO-08, VO-09, VO-10, VO-12) Speech as a face of the gateway
//! (D-P6-5): the channel `speech`, whose chat is the source that heard the owner (`hub`, a
//! device id). What the engine hears goes through [`Turns`] and becomes inbounds; the gateway's
//! reaction, drafts, replies and questions come back as speech, sentence by sentence while she is
//! still writing, at the volume for the hour, on the device that heard her, and stop the moment
//! she is interrupted. Heard and spoken text are never logged.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use alexia_core::{Budget, Urgency};
use alexia_gateway::{
    Channel, ChannelSet, ChatRef, Error, InKind, Inbound, MsgRef, Outbound, Result,
};
use alexia_scheduler::quiet::{held, local_hm, Proactive};
use alexia_store::{now_ms, Content, Store};
use alexia_voice::engine::{EngineDown, EngineUp, Speaker};
use alexia_voice::pcm;
use alexia_voice::policy::{self, VoiceSettings};
use alexia_voice::speak::{Next, Sentences};
use alexia_voice::turns::{In, Out, Turns, TurnsConfig};
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;

use crate::listen::{Listen, ListenEvent};

/// The channel's name (D-P6-5): a channel name, never a plugin id.
pub const SPEECH: &str = "speech";
/// How often `Turns` is ticked.
const TICK: Duration = Duration::from_millis(500);
/// Sentences held for a slow caption or call listener.
const SPOKEN: usize = 64;
/// How long a spoken question listens without the wake word once it has been said.
const ASK_FOLLOW_MS: u64 = 15_000;
/// One try at a spoken question: saying it, then the follow-up.
const ASK_WAIT: Duration = Duration::from_secs(45);
/// The shortest overlap that marks a reply's text as the one she was cut off in.
const OVERLAP_MIN: usize = 16;
const FILES_NOTE: &str = "I've put it in the chat.";
const ELSEWHERE: &str = "I'll ask on your phone.";
/// The chime: two 60 ms tones at the wire's rate.
const CHIME_TONES: [f32; 2] = [880.0, 1_320.0];
const CHIME_MS: u32 = 60;

const YES: [&str; 11] = [
    "yes", "yeah", "sure", "ok", "do it", "go ahead", "ano", "jo", "jasně", "dobře", "klidně",
];
const NO: [&str; 7] = ["no", "nope", "don't", "cancel", "ne", "nedělej", "zruš"];

/// What the channel needs of [`Listen`]: its public API, so the tests can fake it.
pub trait Ears: Send + Sync {
    fn events(&self) -> broadcast::Receiver<ListenEvent>;
    fn send(&self, up: EngineUp) -> bool;
    fn play(&self, src: &str, id: &str, samples: &[i16], rate: u32, volume: f32) -> bool;
    fn stop(&self, src: &str, id: Option<&str>);
    fn state(&self, src: &str, listening: bool, speaking: bool);
}

impl Ears for Listen {
    fn events(&self) -> broadcast::Receiver<ListenEvent> {
        Listen::events(self)
    }
    fn send(&self, up: EngineUp) -> bool {
        Listen::send(self, up)
    }
    fn play(&self, src: &str, id: &str, samples: &[i16], rate: u32, volume: f32) -> bool {
        Listen::play(self, src, id, samples, rate, volume)
    }
    fn stop(&self, src: &str, id: Option<&str>) {
        Listen::stop(self, src, id);
    }
    fn state(&self, src: &str, listening: bool, speaking: bool) {
        Listen::state(self, src, listening, speaking);
    }
}

/// One sentence sent to the engine.
struct Line {
    id: String,
    said: bool,
    played: bool,
}

/// One reply (or notice, or question) spoken in one chat.
struct Utterance {
    id: String,
    chat: String,
    sentences: Sentences,
    /// The next sentence's number.
    k: u32,
    lines: Vec<Line>,
    /// `send` came: nothing more will be added.
    finished: bool,
    /// The last draft.
    drafted: String,
    /// It was interrupted with this drafted: that part, and the rest of the step it was in, is not
    /// said; a reply after it is.
    cut: Option<String>,
    /// Read once, when it starts.
    volume: f32,
}

impl Utterance {
    fn done(&self) -> bool {
        self.finished && self.lines.iter().all(|l| l.said && l.played)
    }
}

struct Inner {
    turns: Turns,
    enrolled: bool,
    /// The last heard language per chat.
    langs: HashMap<String, String>,
    utterances: Vec<Utterance>,
    /// A spoken question waits on this chat for the owner's next words.
    asking: HashMap<String, mpsc::UnboundedSender<String>>,
    /// Chats where she is speaking, whichever utterance it is: one state per chat for `Turns`.
    speaking: HashSet<String>,
    /// A question was asked in this chat: listen this long without the wake word once nothing in
    /// it is left to play.
    follows: HashMap<String, u64>,
    /// In this call the owner was told once that nothing is obeyed until she is enrolled.
    call_warned: bool,
}

pub struct SpeechChannel {
    ears: Arc<dyn Ears>,
    store: Arc<Store>,
    channels: ChannelSet,
    inner: Mutex<Inner>,
    seq: AtomicU64,
    /// Listen events `run` has handled (the tests wait on it).
    handled: AtomicU64,
    spoken: broadcast::Sender<(String, String, String)>,
    tx: mpsc::UnboundedSender<Inbound>,
    rx: tokio::sync::Mutex<mpsc::UnboundedReceiver<Inbound>>,
}

impl SpeechChannel {
    pub fn new(listen: Arc<Listen>, store: Arc<Store>, channels: ChannelSet) -> Arc<SpeechChannel> {
        SpeechChannel::with_ears(listen, store, channels)
    }

    fn with_ears(
        ears: Arc<dyn Ears>,
        store: Arc<Store>,
        channels: ChannelSet,
    ) -> Arc<SpeechChannel> {
        let settings = VoiceSettings::load(&store);
        let (tx, rx) = mpsc::unbounded_channel();
        Arc::new(SpeechChannel {
            ears,
            store,
            channels,
            inner: Mutex::new(Inner {
                turns: Turns::new(TurnsConfig {
                    follow_ms: settings.follow_ms,
                    owner_only: false,
                }),
                enrolled: false,
                langs: HashMap::new(),
                utterances: Vec::new(),
                asking: HashMap::new(),
                speaking: HashSet::new(),
                follows: HashMap::new(),
                call_warned: false,
            }),
            seq: AtomicU64::new(0),
            handled: AtomicU64::new(0),
            spoken: broadcast::channel(SPOKEN).0,
            tx,
            rx: tokio::sync::Mutex::new(rx),
        })
    }

    /// Reads `listen.events()`, feeds `Turns`, ticks it every 500 ms, carries out its outs.
    pub async fn run(self: Arc<Self>, cancel: CancellationToken) {
        let mut events = self.ears.events();
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = cancel.cancelled() => return,
                _ = tick.tick() => {
                    let mut inner = self.inner();
                    let outs = inner.turns.step(now_ms(), In::Tick);
                    self.carry_out(&mut inner, outs);
                }
                e = events.recv() => match e {
                    Ok(e) => {
                        self.on_event(e);
                        self.handled.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!("speech: {n} engine events were missed");
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                },
            }
        }
    }

    /// Each sentence as it is sent to the engine: (chat, say id, text). 64 held.
    // P6-14 (captions, the call cable) is its first user outside the tests.
    #[allow(dead_code)]
    pub fn spoken(&self) -> broadcast::Receiver<(String, String, String)> {
        self.spoken.subscribe()
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn next_n(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::Relaxed)
    }

    /// Quiet hours now (unreadable → quiet).
    fn quiet(&self) -> bool {
        let p = Proactive::load(&self.store);
        p.unreadable
            || held(
                local_hm(now_ms(), &chrono::Local),
                &p.quiet,
                Urgency::Normal,
            )
    }

    fn on_event(&self, event: ListenEvent) {
        let mut inner = self.inner();
        let input = match event {
            ListenEvent::Engine(down) => match down {
                EngineDown::Ready { enrolled, .. } => {
                    inner.enrolled = enrolled;
                    let cfg = self.config(enrolled);
                    inner.turns.set_config(cfg);
                    return;
                }
                EngineDown::Wake { src } => In::Wake { src },
                EngineDown::Heard {
                    src,
                    text,
                    lang,
                    speaker,
                } => {
                    // A spoken question takes the owner's next words as its answer.
                    let waiter = inner.asking.get(&src).filter(|_| speaker == Speaker::Owner);
                    if waiter.is_some_and(|w| w.send(text.clone()).is_ok()) {
                        return;
                    }
                    In::Heard {
                        src,
                        text,
                        lang,
                        speaker,
                    }
                }
                EngineDown::Barge { src } => In::Barge { src },
                EngineDown::Audio { id, pcm, rate } => {
                    self.audio(&mut inner, &id, &pcm, rate);
                    return;
                }
                EngineDown::Said { id } => {
                    self.mark(&mut inner, &id, |l| l.said = true);
                    return;
                }
                // The sentence will not be heard: it is done.
                EngineDown::Error { id: Some(id), .. } => {
                    self.mark(&mut inner, &id, |l| {
                        l.said = true;
                        l.played = true;
                    });
                    return;
                }
                EngineDown::Error { id: None, .. } | EngineDown::Partial { .. } => return,
            },
            ListenEvent::Played { src, id } => {
                tracing::trace!(device = %src, "speech: a sentence finished playing");
                self.mark(&mut inner, &id, |l| l.played = true);
                return;
            }
            ListenEvent::Call { src, on } => In::Call { src, on },
            ListenEvent::Opened => return,
            // Nothing in flight will be said or played now.
            ListenEvent::Closed => {
                let chats: HashSet<String> = std::mem::take(&mut inner.utterances)
                    .into_iter()
                    .map(|u| u.chat)
                    .collect();
                for chat in chats {
                    self.settle(&mut inner, &chat);
                }
                return;
            }
        };
        let mut gated = false;
        if let In::Heard { src, lang, .. } = &input {
            inner.langs.insert(src.clone(), lang.clone());
            // In-call mode (kv, set by the call bridge) gates the very next utterance.
            let cfg = self.config(inner.enrolled);
            inner.turns.set_config(cfg);
            let in_call = VoiceSettings::load(&self.store).in_call;
            if !in_call {
                inner.call_warned = false;
            }
            gated = in_call && !inner.enrolled;
        }
        let outs = inner.turns.step(now_ms(), input);
        if gated && !inner.call_warned && outs.iter().any(|o| matches!(o, Out::Ignored { .. })) {
            tracing::warn!(
                "speech: in a call only your voice is obeyed, and Alexia doesn't know it yet: say \"Alexia, learn my voice\""
            );
            inner.call_warned = true;
        }
        self.carry_out(&mut inner, outs);
    }

    fn config(&self, enrolled: bool) -> TurnsConfig {
        let s = VoiceSettings::load(&self.store);
        TurnsConfig {
            follow_ms: s.follow_ms,
            owner_only: enrolled || s.in_call,
        }
    }

    fn carry_out(&self, inner: &mut Inner, outs: Vec<Out>) {
        for out in outs {
            match out {
                Out::Turn {
                    src, text, stop, ..
                } => {
                    let inbound = Inbound {
                        msg: MsgRef {
                            id: format!("{src}-{}", self.next_n()),
                        },
                        chat: ChatRef { chat: src },
                        kind: if stop { InKind::Stop } else { InKind::Message },
                        from_owner: true,
                        content: Content::Text(text),
                        files: vec![],
                        at: now_ms(),
                        button: None,
                        reply_to: None,
                    };
                    // The receiver lives as long as `self`.
                    let _ = self.tx.send(inbound);
                }
                Out::Ignored { .. } => {}
                Out::StopPlayback { src } => {
                    self.ears.stop(&src, None);
                    inner.speaking.remove(&src);
                    let mut kept = Vec::new();
                    for mut u in std::mem::take(&mut inner.utterances) {
                        if u.chat != src {
                            kept.push(u);
                            continue;
                        }
                        let said = !u.lines.is_empty();
                        for l in u.lines.drain(..) {
                            self.ears.send(EngineUp::Hush { id: Some(l.id) });
                        }
                        // The gateway goes on writing the reply: what it had is not said again.
                        if !u.finished {
                            if said && u.cut.is_none() {
                                u.cut = Some(u.drafted.trim_end().to_owned());
                            }
                            kept.push(u);
                        }
                    }
                    inner.utterances = kept;
                    self.settle(inner, &src);
                }
                // A question waiting on this chat keeps its follow-up open.
                Out::Follow { src, ms: 0 } if inner.asking.contains_key(&src) => {}
                Out::Follow { src, ms } => {
                    self.ears.send(EngineUp::Follow { src, ms });
                }
                Out::Playing { src, on } => {
                    self.ears.send(EngineUp::Playing { src, on });
                }
            }
        }
    }

    /// The engine rendered sentence `id`: play it where its chat heard her.
    fn audio(&self, inner: &mut Inner, id: &str, b64: &str, rate: u32) {
        let Some(at) = inner
            .utterances
            .iter()
            .position(|u| u.lines.iter().any(|l| l.id == id))
        else {
            return;
        };
        let Some(samples) = pcm::decode(b64) else {
            tracing::warn!("speech: the engine sent sound that is not PCM");
            return;
        };
        let u = &inner.utterances[at];
        let (chat, volume) = (u.chat.clone(), u.volume);
        let first = inner.speaking.insert(chat.clone());
        if !self.ears.play(&chat, id, &samples, rate, volume) {
            // Nowhere to play it: it will never be played, so it is done.
            self.mark(inner, id, |l| l.played = true);
        }
        if first {
            let outs = inner.turns.step(
                now_ms(),
                In::Speaking {
                    src: chat.clone(),
                    on: true,
                },
            );
            self.carry_out(inner, outs);
            self.ears.state(&chat, true, true);
        }
    }

    /// Changes sentence `id`, ends its utterance if that was the last of it, and settles its chat.
    fn mark(&self, inner: &mut Inner, id: &str, f: impl Fn(&mut Line)) {
        let Some(at) = inner
            .utterances
            .iter()
            .position(|u| u.lines.iter().any(|l| l.id == id))
        else {
            return;
        };
        if let Some(l) = inner.utterances[at].lines.iter_mut().find(|l| l.id == id) {
            f(l);
        }
        self.end_if_done(inner, at);
    }

    /// Drops utterance `at` if it is done, then settles its chat.
    fn end_if_done(&self, inner: &mut Inner, at: usize) {
        let chat = inner.utterances[at].chat.clone();
        if inner.utterances[at].done() {
            inner.utterances.remove(at);
        }
        self.settle(inner, &chat);
    }

    /// Once no line in `chat` is left to play: `Turns` hears she stopped, and a question asked
    /// there listens for its answer.
    fn settle(&self, inner: &mut Inner, chat: &str) {
        if inner
            .utterances
            .iter()
            .any(|u| u.chat == chat && u.lines.iter().any(|l| !l.played))
        {
            return;
        }
        if inner.speaking.remove(chat) {
            let cfg = self.config(inner.enrolled);
            inner.turns.set_config(cfg);
            let outs = inner.turns.step(
                now_ms(),
                In::Speaking {
                    src: chat.to_owned(),
                    on: false,
                },
            );
            self.carry_out(inner, outs);
            self.ears.state(chat, true, false);
        }
        if let Some(ms) = inner.follows.remove(chat) {
            self.ears.send(EngineUp::Follow {
                src: chat.to_owned(),
                ms,
            });
        }
    }

    /// The chat's utterance still being written, or a new one.
    fn current(&self, inner: &mut Inner, chat: &str) -> usize {
        if let Some(at) = inner
            .utterances
            .iter()
            .position(|u| u.chat == chat && !u.finished)
        {
            return at;
        }
        self.fresh(inner, chat)
    }

    /// A new utterance in `chat`.
    fn fresh(&self, inner: &mut Inner, chat: &str) -> usize {
        let volume = policy::volume(&VoiceSettings::load(&self.store), self.quiet());
        inner.utterances.push(Utterance {
            id: format!("{chat}-{}", self.next_n()),
            chat: chat.to_owned(),
            sentences: Sentences::new(),
            k: 0,
            lines: Vec::new(),
            finished: false,
            drafted: String::new(),
            cut: None,
            volume,
        });
        inner.utterances.len() - 1
    }

    /// Says what `next` gives, in utterance `at`; a restart first hushes and stops what was said.
    fn speak(&self, inner: &mut Inner, at: usize, next: Next) {
        let sentences = match next {
            Next::Say(s) => s,
            Next::Restarted(s) => {
                let u = &mut inner.utterances[at];
                // Only its own lines: a notice or question playing beside it goes on.
                for l in u.lines.drain(..) {
                    self.ears.stop(&u.chat, Some(&l.id));
                    self.ears.send(EngineUp::Hush { id: Some(l.id) });
                }
                s
            }
        };
        for text in sentences {
            self.say(inner, at, text);
        }
    }

    fn say(&self, inner: &mut Inner, at: usize, text: String) {
        let lang = inner.langs.get(&inner.utterances[at].chat).cloned();
        let u = &mut inner.utterances[at];
        let id = format!("{}-{}", u.id, u.k);
        u.k += 1;
        u.lines.push(Line {
            id: id.clone(),
            said: false,
            played: false,
        });
        let chat = u.chat.clone();
        self.ears.send(EngineUp::Say {
            id: id.clone(),
            text: text.clone(),
            lang,
            speed: None,
            mood: None,
        });
        // No listener is fine.
        let _ = self.spoken.send((chat, id, text));
    }

    /// Speaks `text` whole as one new utterance; its id.
    fn say_whole(&self, chat: &str, text: &str, then_follow: Option<u64>) -> String {
        let mut inner = self.inner();
        // Its own: a reply being written in this chat goes on as it was.
        let at = self.fresh(&mut inner, chat);
        let next = inner.utterances[at].sentences.finish(text);
        self.speak(&mut inner, at, next);
        if let Some(ms) = then_follow {
            let f = inner.follows.entry(chat.to_owned()).or_default();
            *f = (*f).max(ms);
        }
        let u = &mut inner.utterances[at];
        u.finished = true;
        let id = u.id.clone();
        self.end_if_done(&mut inner, at);
        id
    }

    /// Asks by voice: the question, then the owner's next words, twice at most.
    async fn ask_aloud(&self, chat: &str, text: &str, cancel: &CancellationToken) -> Option<bool> {
        let (tx, mut rx) = mpsc::unbounded_channel();
        // ponytail: one spoken question per chat at a time; a second replaces the first's ear.
        self.inner().asking.insert(chat.to_owned(), tx);
        let mut answer = None;
        for _ in 0..2 {
            self.say_whole(chat, text, Some(ASK_FOLLOW_MS));
            let heard = tokio::select! {
                () = cancel.cancelled() => break,
                h = tokio::time::timeout(ASK_WAIT, rx.recv()) => h,
            };
            let Ok(Some(heard)) = heard else { break };
            answer = yes_no(&heard);
            if answer.is_some() {
                break;
            }
        }
        {
            let mut inner = self.inner();
            inner.asking.remove(chat);
            // Asked and done: no follow-up still waits for it.
            inner.follows.remove(chat);
        }
        self.ears.send(EngineUp::Follow {
            src: chat.to_owned(),
            ms: 0,
        });
        answer
    }

    /// The first other channel with a primary chat, as `Asker` picks for a scheduled run.
    fn elsewhere(&self) -> Option<(Arc<dyn Channel>, ChatRef)> {
        self.channels
            .all()
            .into_iter()
            .filter(|c| c.name() != SPEECH)
            .find_map(|c| match self.store.primary_chat(c.name()) {
                Ok(chat) => chat.map(|chat| (c, ChatRef { chat })),
                Err(e) => {
                    tracing::error!(channel = c.name(), "speech: primary chat: {e}");
                    None
                }
            })
    }
}

/// Is `text` (a reply's last step) the step that was drafted as `cut` when she was stopped? It
/// goes on from it, or starts with how `cut` ends.
fn same_step(cut: &str, text: &str) -> bool {
    if text.starts_with(cut) {
        return true;
    }
    // ponytail: a long enough overlap is taken as the same text, a short one as chance.
    let k = text
        .char_indices()
        .map(|(i, c)| i + c.len_utf8())
        .rfind(|&k| cut.ends_with(&text[..k]))
        .unwrap_or(0);
    k > 0 && k >= OVERLAP_MIN.min(text.len())
}

/// The owner's spoken yes or no; None when it is neither.
fn yes_no(heard: &str) -> Option<bool> {
    let cleaned: String = heard
        .to_lowercase()
        .replace('’', "'")
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '\'' {
                c
            } else {
                ' '
            }
        })
        .collect();
    let words = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let starts = |p: &&str| words == **p || words.starts_with(&format!("{p} "));
    if NO.iter().any(starts) {
        Some(false)
    } else if YES.iter().any(starts) {
        Some(true)
    } else {
        None
    }
}

/// Two short tones at the wire's rate, faded in and out so they do not click.
fn chime() -> Vec<i16> {
    let per = (pcm::RATE * CHIME_MS / 1000) as usize;
    let fade = per / 10;
    CHIME_TONES
        .iter()
        .flat_map(|&hz| {
            (0..per).map(move |i| {
                let edge = i.min(per - 1 - i).min(fade) as f32 / fade as f32;
                let t = i as f32 / pcm::RATE as f32;
                let s = (2.0 * std::f32::consts::PI * hz * t).sin() * 0.3 * edge;
                (s * f32::from(i16::MAX)) as i16
            })
        })
        .collect()
}

#[async_trait::async_trait]
impl Channel for SpeechChannel {
    fn name(&self) -> &'static str {
        SPEECH
    }

    fn budget(&self) -> Budget {
        Budget {
            first_byte_ms: 1_500,
        }
    }

    async fn next(&self, cancel: CancellationToken) -> Result<Vec<Inbound>> {
        let mut rx = self.rx.lock().await;
        let first = tokio::select! {
            () = cancel.cancelled() => return Err(Error::Cancelled),
            m = rx.recv() => m,
        };
        let Some(first) = first else {
            return Err(Error::Cancelled);
        };
        let mut batch = vec![first];
        while let Ok(m) = rx.try_recv() {
            batch.push(m);
        }
        Ok(batch)
    }

    /// A short chime that says she heard, unless it is off or quiet hours.
    async fn react(&self, chat: &ChatRef, _: &MsgRef, _: &str) -> Result<()> {
        let settings = VoiceSettings::load(&self.store);
        let quiet = self.quiet();
        if policy::chime(&settings, quiet) {
            let id = format!("chime-{}", self.next_n());
            self.ears.play(
                &chat.chat,
                &id,
                &chime(),
                pcm::RATE,
                policy::volume(&settings, quiet),
            );
        }
        Ok(())
    }

    async fn typing(&self, _: &ChatRef) -> Result<()> {
        Ok(())
    }

    async fn send(&self, chat: &ChatRef, out: &Outbound) -> Result<MsgRef> {
        let mut inner = self.inner();
        let at = self.current(&mut inner, &chat.chat);
        let u = &mut inner.utterances[at];
        if let Some(cut) = u.cut.take() {
            if same_step(&cut, &out.text) {
                // All of it is the reply she was stopped in: it ends here, unsaid.
                u.finished = true;
                let id = u.id.clone();
                self.end_if_done(&mut inner, at);
                return Ok(MsgRef { id });
            }
            // A later step (the answer to a steer): said whole, none of it was said yet.
            u.sentences = Sentences::new();
        }
        let next = inner.utterances[at].sentences.finish(&out.text);
        self.speak(&mut inner, at, next);
        // Files are not spoken.
        if !out.files.is_empty() {
            self.say(&mut inner, at, FILES_NOTE.to_owned());
        }
        inner.utterances[at].finished = true;
        let id = inner.utterances[at].id.clone();
        self.end_if_done(&mut inner, at);
        Ok(MsgRef { id })
    }

    /// Unprompted words (a notice, a plain say): spoken only as the policy allows.
    async fn unprompted(
        &self,
        chat: &ChatRef,
        text: &str,
        _: Option<&[(String, String)]>,
        urgency: Urgency,
    ) -> Result<MsgRef> {
        let settings = VoiceSettings::load(&self.store);
        // In a call nothing unprompted is said: it could reach the call (D214).
        if !settings.in_call
            && policy::speak_unprompted(&settings, self.quiet(), urgency == Urgency::Urgent)
        {
            let id = self.say_whole(&chat.chat, text, None);
            return Ok(MsgRef { id });
        }
        Ok(MsgRef {
            id: format!("{}-{}", chat.chat, self.next_n()),
        })
    }

    async fn notify(&self, chat: &ChatRef, text: &str, b: &[(String, String)]) -> Result<MsgRef> {
        self.unprompted(chat, text, Some(b), Urgency::Normal).await
    }

    async fn draft(&self, chat: &ChatRef, text: Option<&str>) -> Result<()> {
        let mut inner = self.inner();
        let Some(text) = text else {
            // The turn is over: an interrupted reply it never sent ends with it.
            inner
                .utterances
                .retain(|u| u.chat != chat.chat || u.finished || u.cut.is_none());
            self.settle(&mut inner, &chat.chat);
            return Ok(());
        };
        let at = self.current(&mut inner, &chat.chat);
        let u = &mut inner.utterances[at];
        if let Some(cut) = &u.cut {
            if text.starts_with(cut.as_str()) {
                // ponytail: the interrupted step and a steered one look alike in a draft, so the
                // steered answer is said whole on `send`, not sentence by sentence.
                u.drafted = text.to_owned();
                return Ok(());
            }
            // A different reply (the turn started over): it is said.
            u.cut = None;
            u.sentences = Sentences::new();
        }
        u.drafted = text.to_owned();
        let next = u.sentences.draft(text);
        self.speak(&mut inner, at, next);
        // A restart may have left nothing to play.
        self.settle(&mut inner, &chat.chat);
        Ok(())
    }

    /// Spoken words can't be edited.
    async fn edit(&self, _: &ChatRef, _: &MsgRef, _: &str) -> Result<()> {
        Ok(())
    }

    async fn ask(
        &self,
        chat: &ChatRef,
        text: &str,
        cancel: CancellationToken,
    ) -> Result<Option<bool>> {
        let enrolled = self.inner().enrolled;
        if enrolled {
            return Ok(self.ask_aloud(&chat.chat, text, &cancel).await);
        }
        // Her voice can't tell the owner from anyone else: a yes is asked where only they are.
        let Some((ch, there)) = self.elsewhere() else {
            return Ok(None);
        };
        self.say_whole(&chat.chat, ELSEWHERE, None);
        ch.ask(&there, text, cancel).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alexia_core::OutFile;
    use alexia_scheduler::quiet::Quiet;

    /// Generous: a loaded Windows machine.
    const WAIT: Duration = Duration::from_secs(30);

    #[derive(Clone, Debug, PartialEq)]
    enum Act {
        Send(EngineUp),
        Play {
            src: String,
            id: String,
            len: usize,
            rate: u32,
            volume: f32,
        },
        Stop(String, Option<String>),
        State(String, bool, bool),
    }

    struct FakeEars {
        events: broadcast::Sender<ListenEvent>,
        acts: Mutex<Vec<Act>>,
    }

    impl Ears for FakeEars {
        fn events(&self) -> broadcast::Receiver<ListenEvent> {
            self.events.subscribe()
        }
        fn send(&self, up: EngineUp) -> bool {
            self.acts.lock().unwrap().push(Act::Send(up));
            true
        }
        fn play(&self, src: &str, id: &str, samples: &[i16], rate: u32, volume: f32) -> bool {
            self.acts.lock().unwrap().push(Act::Play {
                src: src.into(),
                id: id.into(),
                len: samples.len(),
                rate,
                volume,
            });
            true
        }
        fn stop(&self, src: &str, id: Option<&str>) {
            self.acts
                .lock()
                .unwrap()
                .push(Act::Stop(src.into(), id.map(str::to_owned)));
        }
        fn state(&self, src: &str, listening: bool, speaking: bool) {
            self.acts
                .lock()
                .unwrap()
                .push(Act::State(src.into(), listening, speaking));
        }
    }

    struct Rig {
        ears: Arc<FakeEars>,
        speech: Arc<SpeechChannel>,
        store: Arc<Store>,
        cancel: CancellationToken,
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            self.cancel.cancel();
        }
    }

    impl Rig {
        fn new() -> Rig {
            Rig::with_channels(ChannelSet::new())
        }

        fn with_channels(channels: ChannelSet) -> Rig {
            let store = Arc::new(Store::open_in_memory().unwrap());
            let ears = Arc::new(FakeEars {
                events: broadcast::channel(256).0,
                acts: Mutex::new(Vec::new()),
            });
            let speech = SpeechChannel::with_ears(ears.clone(), store.clone(), channels.clone());
            channels.add(speech.clone());
            let cancel = CancellationToken::new();
            tokio::spawn(speech.clone().run(cancel.clone()));
            Rig {
                ears,
                speech,
                store,
                cancel,
            }
        }

        /// One engine line, and waits until `run` has taken it in.
        async fn engine(&self, down: EngineDown) {
            self.event(ListenEvent::Engine(down)).await;
        }

        async fn event(&self, e: ListenEvent) {
            // `run` subscribes when it starts: wait for it.
            until("run listens", || self.ears.events.receiver_count() > 0).await;
            let before = self.speech.handled.load(Ordering::Relaxed);
            self.ears.events.send(e).unwrap();
            until("run handled it", || {
                self.speech.handled.load(Ordering::Relaxed) > before
            })
            .await;
        }

        fn acts(&self) -> Vec<Act> {
            self.ears.acts.lock().unwrap().clone()
        }

        fn clear(&self) {
            self.ears.acts.lock().unwrap().clear();
        }

        /// The `Say` lines so far: (id, text, lang).
        fn says(&self) -> Vec<(String, String, Option<String>)> {
            self.acts()
                .into_iter()
                .filter_map(|a| match a {
                    Act::Send(EngineUp::Say { id, text, lang, .. }) => Some((id, text, lang)),
                    _ => None,
                })
                .collect()
        }

        async fn until_act(&self, what: &str, f: impl Fn(&Act) -> bool) {
            until(what, || self.acts().iter().any(&f)).await;
        }

        async fn next(&self) -> Inbound {
            let batch = tokio::time::timeout(WAIT, self.speech.next(CancellationToken::new()))
                .await
                .expect("an inbound in time")
                .unwrap();
            batch.into_iter().next().unwrap()
        }

        /// Wake, then heard from the owner.
        async fn hear(&self, src: &str, text: &str, lang: &str, speaker: Speaker) {
            self.engine(EngineDown::Wake { src: src.into() }).await;
            self.engine(EngineDown::Heard {
                src: src.into(),
                text: text.into(),
                lang: lang.into(),
                speaker,
            })
            .await;
        }

        /// The sentence `id` is rendered, said and played.
        async fn render(&self, src: &str, id: &str) {
            self.engine(audio(id)).await;
            self.engine(EngineDown::Said { id: id.into() }).await;
            self.event(ListenEvent::Played {
                src: src.into(),
                id: id.into(),
            })
            .await;
        }
    }

    async fn until(what: &str, mut f: impl FnMut() -> bool) {
        tokio::time::timeout(WAIT, async {
            while !f() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{what} in time"));
    }

    fn chat(c: &str) -> ChatRef {
        ChatRef { chat: c.into() }
    }

    fn out(text: &str) -> Outbound {
        Outbound {
            text: text.into(),
            files: vec![],
            voice: false,
        }
    }

    fn audio(id: &str) -> EngineDown {
        EngineDown::Audio {
            id: id.into(),
            pcm: pcm::encode(&[1, 2, 3, 4]),
            rate: 24_000,
        }
    }

    fn text(i: &Inbound) -> &str {
        match &i.content {
            Content::Text(t) => t,
            Content::Parts(_) => panic!("text"),
        }
    }

    fn msg() -> MsgRef {
        MsgRef { id: "m".into() }
    }

    /// Quiet hours now, for the next hour, letting only Urgent through.
    fn quiet_now(store: &Store) {
        let (h, m) = local_hm(now_ms(), &chrono::Local);
        let to = ((h + 1) % 24, m);
        let p = Proactive {
            quiet: Quiet {
                from: (h, m),
                to,
                lets_through: Urgency::Urgent,
            },
            ..Proactive::default()
        };
        p.save(store).unwrap();
    }

    #[tokio::test]
    async fn wake_then_heard_is_an_inbound() {
        let r = Rig::new();
        r.hear("hub", "What time is it?", "en", Speaker::Unknown)
            .await;
        let i = r.next().await;
        assert_eq!(i.chat, chat("hub"));
        assert!(i.msg.id.starts_with("hub-"), "{}", i.msg.id);
        assert_eq!(i.kind, InKind::Message);
        assert!(i.from_owner);
        assert_eq!(text(&i), "What time is it?");
        assert!(i.files.is_empty() && i.button.is_none() && i.reply_to.is_none());
    }

    #[tokio::test]
    async fn stop_word_is_instream_stop() {
        let r = Rig::new();
        r.hear("hub", "Stop!", "en", Speaker::Owner).await;
        assert_eq!(r.next().await.kind, InKind::Stop);
    }

    #[tokio::test]
    async fn stranger_ignored_when_enrolled() {
        let r = Rig::new();
        r.engine(EngineDown::Ready {
            wake: "alexia".into(),
            langs: vec!["en".into()],
            enrolled: true,
        })
        .await;
        r.hear("hub", "order a pizza", "en", Speaker::Other).await;
        r.hear("hub", "good morning", "en", Speaker::Owner).await;
        let i = r.next().await;
        assert_eq!(
            text(&i),
            "good morning",
            "the stranger's words were not a turn"
        );
    }

    #[tokio::test]
    async fn first_sentence_said_from_draft() {
        let r = Rig::new();
        r.speech
            .draft(&chat("hub"), Some("Hello there. How are"))
            .await
            .unwrap();
        let says = r.says();
        assert_eq!(says.len(), 1, "{says:?}");
        assert_eq!(says[0].1, "Hello there.");
        assert!(says[0].0.starts_with("hub-") && says[0].0.ends_with("-0"));
        // `None` does nothing.
        r.speech.draft(&chat("hub"), None).await.unwrap();
        assert_eq!(r.says().len(), 1);
    }

    #[tokio::test]
    async fn rest_said_on_send() {
        let r = Rig::new();
        r.speech
            .draft(&chat("hub"), Some("Hello there. How are"))
            .await
            .unwrap();
        let sent = r
            .speech
            .send(&chat("hub"), &out("Hello there. How are you?"))
            .await
            .unwrap();
        let texts: Vec<String> = r.says().into_iter().map(|s| s.1).collect();
        assert_eq!(texts, ["Hello there.", "How are you?"]);
        assert!(r.says().iter().all(|s| s.0.starts_with(&sent.id)));
    }

    #[tokio::test]
    async fn restart_hushes_and_resays() {
        let r = Rig::new();
        r.speech
            .draft(&chat("hub"), Some("Hello there. More"))
            .await
            .unwrap();
        let first = r.says()[0].0.clone();
        r.clear();
        r.speech
            .draft(&chat("hub"), Some("Bye now. Then"))
            .await
            .unwrap();
        let acts = r.acts();
        let hush = acts
            .iter()
            .position(|a| {
                *a == Act::Send(EngineUp::Hush {
                    id: Some(first.clone()),
                })
            })
            .expect("the old sentence is hushed");
        let stop = acts
            .iter()
            .position(|a| *a == Act::Stop("hub".into(), Some(first.clone())))
            .expect("its playback stops");
        let say = acts
            .iter()
            .position(|a| matches!(a, Act::Send(EngineUp::Say { text, .. }) if text == "Bye now."))
            .expect("the new sentence is said");
        assert!(hush < say && stop < say, "{acts:?}");
        assert_ne!(r.says()[0].0, first, "a new id");
    }

    #[tokio::test]
    async fn audio_played_where_heard() {
        let r = Rig::new();
        r.hear("mac-1", "hi", "en", Speaker::Unknown).await;
        let i = r.next().await;
        r.speech.send(&i.chat, &out("Hi.")).await.unwrap();
        let id = r.says()[0].0.clone();
        r.engine(audio(&id)).await;
        let acts = r.acts();
        assert!(acts.contains(&Act::Play {
            src: "mac-1".into(),
            id: id.clone(),
            len: 4,
            rate: 24_000,
            volume: 1.0,
        }));
        assert!(acts.contains(&Act::State("mac-1".into(), true, true)));
        assert!(acts.contains(&Act::Send(EngineUp::Playing {
            src: "mac-1".into(),
            on: true
        })));
    }

    #[tokio::test]
    async fn quiet_hours_volume_and_no_chime() {
        let r = Rig::new();
        r.speech.react(&chat("hub"), &msg(), "👀").await.unwrap();
        assert!(
            r.acts().iter().any(|a| matches!(a,
                Act::Play { src, len: 1_920, rate: 16_000, volume, .. }
                    if src == "hub" && *volume == 1.0)),
            "a 120 ms chime outside quiet hours: {:?}",
            r.acts()
        );
        r.clear();
        quiet_now(&r.store);
        r.speech.react(&chat("hub"), &msg(), "👀").await.unwrap();
        assert!(r.acts().is_empty(), "no chime in quiet hours");
        r.speech
            .send(&chat("hub"), &out("Good night."))
            .await
            .unwrap();
        let id = r.says()[0].0.clone();
        r.engine(audio(&id)).await;
        let quiet = VoiceSettings::default().quiet_volume;
        assert!(r
            .acts()
            .iter()
            .any(|a| matches!(a, Act::Play { volume, .. } if *volume == quiet)));
    }

    #[tokio::test]
    async fn barge_stops_playback_and_hushes() {
        let r = Rig::new();
        r.speech
            .draft(&chat("hub"), Some("A long answer. Still going"))
            .await
            .unwrap();
        let id = r.says()[0].0.clone();
        r.engine(audio(&id)).await;
        r.clear();
        r.engine(EngineDown::Barge { src: "hub".into() }).await;
        let acts = r.acts();
        assert!(acts.contains(&Act::Stop("hub".into(), None)), "{acts:?}");
        assert!(acts.contains(&Act::Send(EngineUp::Hush { id: Some(id) })));
        assert!(acts.contains(&Act::Send(EngineUp::Playing {
            src: "hub".into(),
            on: false
        })));
        // The words after the barge are the next turn.
        r.engine(EngineDown::Heard {
            src: "hub".into(),
            text: "wait".into(),
            lang: "en".into(),
            speaker: Speaker::Unknown,
        })
        .await;
        assert_eq!(text(&r.next().await), "wait");
    }

    #[tokio::test]
    async fn interrupted_reply_not_said_again() {
        let r = Rig::new();
        r.speech
            .draft(&chat("hub"), Some("A long answer. Still going"))
            .await
            .unwrap();
        let id = r.says()[0].0.clone();
        r.engine(audio(&id)).await;
        r.engine(EngineDown::Barge { src: "hub".into() }).await;
        r.clear();
        // The gateway goes on writing it, then sends it (or the kept draft, on a steer).
        r.speech
            .draft(&chat("hub"), Some("A long answer. Still going on. More"))
            .await
            .unwrap();
        r.speech
            .send(&chat("hub"), &out("A long answer. Still going on. More."))
            .await
            .unwrap();
        assert!(r.says().is_empty(), "{:?}", r.says());
        // The next reply is said.
        r.speech.send(&chat("hub"), &out("Sure.")).await.unwrap();
        let texts: Vec<String> = r.says().into_iter().map(|s| s.1).collect();
        assert_eq!(texts, ["Sure."]);
    }

    fn said(r: &Rig) -> Vec<String> {
        r.says().into_iter().map(|s| s.1).collect()
    }

    fn id_of(r: &Rig, text: &str) -> String {
        r.says().into_iter().find(|s| s.1 == text).expect(text).0
    }

    fn playing_off(r: &Rig) -> usize {
        let off = Act::Send(EngineUp::Playing {
            src: "hub".into(),
            on: false,
        });
        r.acts().iter().filter(|a| **a == off).count()
    }

    #[tokio::test]
    async fn barge_then_steer_answer_is_spoken() {
        let r = Rig::new();
        r.speech
            .draft(&chat("hub"), Some("A long answer. Still going"))
            .await
            .unwrap();
        let id = r.says()[0].0.clone();
        r.engine(audio(&id)).await;
        r.engine(EngineDown::Barge { src: "hub".into() }).await;
        r.engine(EngineDown::Heard {
            src: "hub".into(),
            text: "what about tomorrow".into(),
            lang: "en".into(),
            speaker: Speaker::Unknown,
        })
        .await;
        assert_eq!(text(&r.next().await), "what about tomorrow");
        r.clear();
        // It steers into the running turn: the old step runs out, then the answer is written.
        r.speech
            .draft(
                &chat("hub"),
                Some("A long answer. Still going on. More.Tomorrow is"),
            )
            .await
            .unwrap();
        r.speech
            .send(&chat("hub"), &out("Tomorrow is sunny. Take a hat."))
            .await
            .unwrap();
        assert_eq!(said(&r), ["Tomorrow is sunny.", "Take a hat."]);
    }

    #[tokio::test]
    async fn cancelled_without_send_then_new_reply_is_spoken() {
        let r = Rig::new();
        r.speech.send(&chat("hub"), &out("Done.")).await.unwrap();
        r.engine(audio(&r.says()[0].0)).await;
        // The next turn shows only its status when the owner talks over her (CH-09): it is
        // cancelled, never sends, and starts over.
        r.speech
            .draft(&chat("hub"), Some("Thinking…"))
            .await
            .unwrap();
        r.engine(EngineDown::Barge { src: "hub".into() }).await;
        // A reply cut in its first sentence, then started over without a send, too.
        r.speech
            .draft(&chat("hub"), Some("One moment. Checking"))
            .await
            .unwrap();
        r.engine(audio(&id_of(&r, "One moment."))).await;
        r.engine(EngineDown::Barge { src: "hub".into() }).await;
        r.clear();
        r.speech
            .draft(&chat("hub"), Some("Sure. Let"))
            .await
            .unwrap();
        r.speech
            .send(&chat("hub"), &out("Sure. Let me look."))
            .await
            .unwrap();
        assert_eq!(said(&r), ["Sure.", "Let me look."]);
    }

    #[tokio::test]
    async fn notice_during_reply_keeps_speaking() {
        let r = Rig::new();
        VoiceSettings {
            speak_notices: true,
            ..VoiceSettings::default()
        }
        .save(&r.store)
        .unwrap();
        r.speech
            .draft(&chat("hub"), Some("Hello there. How are"))
            .await
            .unwrap();
        let hello = id_of(&r, "Hello there.");
        r.engine(audio(&hello)).await;
        r.speech
            .notify(&chat("hub"), "The build finished.", &[])
            .await
            .unwrap();
        r.render("hub", &id_of(&r, "The build finished.")).await;
        assert_eq!(playing_off(&r), 0, "the reply still plays: {:?}", r.acts());
        r.render("hub", &hello).await;
        assert_eq!(playing_off(&r), 1, "off once both played: {:?}", r.acts());
        r.speech
            .send(&chat("hub"), &out("Hello there. How are you?"))
            .await
            .unwrap();
        r.render("hub", &id_of(&r, "How are you?")).await;
        assert_eq!(playing_off(&r), 2, "{:?}", r.acts());
        // A notice that ends first leaves the barge working.
        r.speech
            .draft(&chat("hub"), Some("Next one. And"))
            .await
            .unwrap();
        let next = id_of(&r, "Next one.");
        r.engine(audio(&next)).await;
        r.speech
            .notify(&chat("hub"), "Mail came.", &[])
            .await
            .unwrap();
        r.render("hub", &id_of(&r, "Mail came.")).await;
        r.clear();
        r.engine(EngineDown::Barge { src: "hub".into() }).await;
        let acts = r.acts();
        assert!(acts.contains(&Act::Stop("hub".into(), None)), "{acts:?}");
        assert!(acts.contains(&Act::Send(EngineUp::Hush { id: Some(next) })));
    }

    #[tokio::test]
    async fn notice_leaves_the_reply_alone() {
        let r = Rig::new();
        VoiceSettings {
            speak_notices: true,
            ..VoiceSettings::default()
        }
        .save(&r.store)
        .unwrap();
        r.speech
            .draft(&chat("hub"), Some("Hello there. How are"))
            .await
            .unwrap();
        r.speech
            .notify(&chat("hub"), "The build finished.", &[])
            .await
            .unwrap();
        r.speech
            .send(&chat("hub"), &out("Hello there. How are you?"))
            .await
            .unwrap();
        let texts: Vec<String> = r.says().into_iter().map(|s| s.1).collect();
        assert_eq!(
            texts,
            ["Hello there.", "The build finished.", "How are you?"]
        );
        assert!(
            !r.acts()
                .iter()
                .any(|a| matches!(a, Act::Send(EngineUp::Hush { .. }))),
            "{:?}",
            r.acts()
        );
    }

    #[tokio::test]
    async fn follow_up_after_playback() {
        let r = Rig::new();
        r.speech.send(&chat("hub"), &out("Done.")).await.unwrap();
        let id = r.says()[0].0.clone();
        r.render("hub", &id).await;
        let follow = VoiceSettings::default().follow_ms;
        let acts = r.acts();
        assert!(acts.contains(&Act::Send(EngineUp::Playing {
            src: "hub".into(),
            on: false
        })));
        assert!(acts.contains(&Act::Send(EngineUp::Follow {
            src: "hub".into(),
            ms: follow
        })));
        assert!(acts.contains(&Act::State("hub".into(), true, false)));
        // No wake word: still a turn.
        r.engine(EngineDown::Heard {
            src: "hub".into(),
            text: "and tomorrow".into(),
            lang: "en".into(),
            speaker: Speaker::Unknown,
        })
        .await;
        assert_eq!(text(&r.next().await), "and tomorrow");
    }

    #[tokio::test]
    async fn ask_by_voice_when_enrolled() {
        let r = Rig::new();
        r.engine(EngineDown::Ready {
            wake: "alexia".into(),
            langs: vec!["en".into()],
            enrolled: true,
        })
        .await;
        let speech = r.speech.clone();
        let asked = tokio::spawn(async move {
            speech
                .ask(&chat("hub"), "Delete the file?", CancellationToken::new())
                .await
        });
        let question = |a: &Act| matches!(a, Act::Send(EngineUp::Say { text, .. }) if text == "Delete the file?");
        r.until_act("the question is said", question).await;
        let id = r.says()[0].0.clone();
        r.render("hub", &id).await;
        r.until_act("it listens 15 s", |a| {
            *a == Act::Send(EngineUp::Follow {
                src: "hub".into(),
                ms: ASK_FOLLOW_MS,
            })
        })
        .await;
        let owner = |t: &str| EngineDown::Heard {
            src: "hub".into(),
            text: t.into(),
            lang: "en".into(),
            speaker: Speaker::Owner,
        };
        // Neither: asked once more.
        r.engine(owner("maybe later")).await;
        until("asked again", || {
            r.acts().iter().filter(|a| question(a)).count() == 2
        })
        .await;
        r.engine(owner("Yeah, go ahead.")).await;
        let answer = tokio::time::timeout(WAIT, asked).await.unwrap().unwrap();
        assert_eq!(answer.unwrap(), Some(true));
        // The answer was not a turn of its own.
        let next = tokio::time::timeout(
            Duration::from_millis(300),
            r.speech.next(CancellationToken::new()),
        )
        .await;
        assert!(next.is_err(), "no inbound");
        assert_eq!(yes_no("Don't do it"), Some(false));
        assert_eq!(yes_no("jasně"), Some(true));
        assert_eq!(yes_no("Ne."), Some(false));
        assert_eq!(yes_no("nevím"), None);
    }

    #[tokio::test]
    async fn question_during_unfinished_reply_follows_up() {
        let r = Rig::new();
        r.engine(EngineDown::Ready {
            wake: "alexia".into(),
            langs: vec!["en".into()],
            enrolled: true,
        })
        .await;
        r.speech
            .draft(&chat("hub"), Some("Hello there. How are"))
            .await
            .unwrap();
        let hello = id_of(&r, "Hello there.");
        r.engine(audio(&hello)).await;
        // The turn asks while its reply is still being written: it never finishes it meanwhile.
        let speech = r.speech.clone();
        let asked = tokio::spawn(async move {
            speech
                .ask(&chat("hub"), "Delete the file?", CancellationToken::new())
                .await
        });
        let question = |a: &Act| matches!(a, Act::Send(EngineUp::Say { text, .. }) if text == "Delete the file?");
        r.until_act("the question is said", question).await;
        r.render("hub", &id_of(&r, "Delete the file?")).await;
        let follow = Act::Send(EngineUp::Follow {
            src: "hub".into(),
            ms: ASK_FOLLOW_MS,
        });
        assert!(!r.acts().contains(&follow), "the reply still plays");
        r.event(ListenEvent::Played {
            src: "hub".into(),
            id: hello,
        })
        .await;
        r.until_act("it listens 15 s", |a| *a == follow).await;
        assert_eq!(playing_off(&r), 1, "{:?}", r.acts());
        r.engine(EngineDown::Heard {
            src: "hub".into(),
            text: "yes".into(),
            lang: "en".into(),
            speaker: Speaker::Owner,
        })
        .await;
        let answer = tokio::time::timeout(WAIT, asked).await.unwrap().unwrap();
        assert_eq!(answer.unwrap(), Some(true));
    }

    #[tokio::test]
    async fn restart_leaves_a_notice_playing() {
        let r = Rig::new();
        VoiceSettings {
            speak_notices: true,
            ..VoiceSettings::default()
        }
        .save(&r.store)
        .unwrap();
        r.speech
            .draft(&chat("hub"), Some("Hello there. More"))
            .await
            .unwrap();
        r.speech
            .notify(&chat("hub"), "Mail came.", &[])
            .await
            .unwrap();
        r.engine(audio(&id_of(&r, "Mail came."))).await;
        r.clear();
        r.speech
            .draft(&chat("hub"), Some("Bye now. Then"))
            .await
            .unwrap();
        assert!(
            !r.acts().iter().any(|a| matches!(a, Act::Stop(_, None))),
            "{:?}",
            r.acts()
        );
    }

    struct Elsewhere {
        asked: Mutex<Vec<(String, String)>>,
    }

    #[async_trait::async_trait]
    impl Channel for Elsewhere {
        fn name(&self) -> &'static str {
            "chat"
        }
        fn budget(&self) -> Budget {
            Budget::CHAT
        }
        async fn next(&self, cancel: CancellationToken) -> Result<Vec<Inbound>> {
            cancel.cancelled().await;
            Err(Error::Cancelled)
        }
        async fn react(&self, _: &ChatRef, _: &MsgRef, _: &str) -> Result<()> {
            Ok(())
        }
        async fn typing(&self, _: &ChatRef) -> Result<()> {
            Ok(())
        }
        async fn send(&self, _: &ChatRef, _: &Outbound) -> Result<MsgRef> {
            Ok(msg())
        }
        async fn draft(&self, _: &ChatRef, _: Option<&str>) -> Result<()> {
            Ok(())
        }
        async fn edit(&self, _: &ChatRef, _: &MsgRef, _: &str) -> Result<()> {
            Ok(())
        }
        async fn ask(&self, c: &ChatRef, t: &str, _: CancellationToken) -> Result<Option<bool>> {
            self.asked.lock().unwrap().push((c.chat.clone(), t.into()));
            Ok(Some(false))
        }
    }

    #[tokio::test]
    async fn ask_elsewhere_when_not_enrolled() {
        let channels = ChannelSet::new();
        let other = Arc::new(Elsewhere {
            asked: Mutex::new(Vec::new()),
        });
        channels.add(other.clone());
        let r = Rig::with_channels(channels);
        r.store.channel_session("chat", "42").unwrap();
        r.store.set_primary_chat("chat", "42").unwrap();
        let answer = r
            .speech
            .ask(&chat("hub"), "Send it?", CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(answer, Some(false), "the other channel's answer");
        assert_eq!(
            *other.asked.lock().unwrap(),
            [("42".to_owned(), "Send it?".to_owned())]
        );
        let texts: Vec<String> = r.says().into_iter().map(|s| s.1).collect();
        assert_eq!(texts, [ELSEWHERE]);
    }

    fn ready(enrolled: bool) -> EngineDown {
        EngineDown::Ready {
            wake: "alexia".into(),
            langs: vec!["en".into()],
            enrolled,
        }
    }

    fn in_call(store: &Store, on: bool) {
        VoiceSettings {
            in_call: on,
            ..VoiceSettings::default()
        }
        .save(store)
        .unwrap();
    }

    /// No inbound within 300 ms.
    async fn no_inbound(r: &Rig) {
        let next = tokio::time::timeout(
            Duration::from_millis(300),
            r.speech.next(CancellationToken::new()),
        )
        .await;
        assert!(next.is_err(), "no inbound");
    }

    #[tokio::test]
    async fn unknown_voice_ignored_when_enrolled() {
        let r = Rig::new();
        r.engine(ready(true)).await;
        r.hear("hub", "send the report", "en", Speaker::Unknown)
            .await;
        no_inbound(&r).await;
        r.engine(EngineDown::Heard {
            src: "hub".into(),
            text: "good morning".into(),
            lang: "en".into(),
            speaker: Speaker::Owner,
        })
        .await;
        assert_eq!(text(&r.next().await), "good morning");
        no_inbound(&r).await;
    }

    #[tokio::test]
    async fn stranger_yes_neither_answers_nor_turns() {
        let r = Rig::new();
        r.engine(ready(true)).await;
        let speech = r.speech.clone();
        let asked = tokio::spawn(async move {
            speech
                .ask(&chat("hub"), "Delete the file?", CancellationToken::new())
                .await
        });
        let question = |a: &Act| matches!(a, Act::Send(EngineUp::Say { text, .. }) if text == "Delete the file?");
        r.until_act("the question is said", question).await;
        let id = r.says()[0].0.clone();
        r.render("hub", &id).await;
        r.until_act("it listens 15 s", |a| {
            *a == Act::Send(EngineUp::Follow {
                src: "hub".into(),
                ms: ASK_FOLLOW_MS,
            })
        })
        .await;
        let yes = |speaker| EngineDown::Heard {
            src: "hub".into(),
            text: "yes".into(),
            lang: "en".into(),
            speaker,
        };
        r.engine(yes(Speaker::Unknown)).await;
        r.engine(yes(Speaker::Other)).await;
        no_inbound(&r).await;
        assert!(!asked.is_finished(), "a stranger's yes is not the answer");
        r.engine(yes(Speaker::Owner)).await;
        let answer = tokio::time::timeout(WAIT, asked).await.unwrap().unwrap();
        assert_eq!(answer.unwrap(), Some(true));
        no_inbound(&r).await;
    }

    #[tokio::test]
    async fn in_call_obeys_no_one_until_enrolled() {
        let r = Rig::new();
        in_call(&r.store, true);
        r.engine(ready(false)).await;
        r.hear("hub", "send the report", "en", Speaker::Unknown)
            .await;
        no_inbound(&r).await;
        assert!(r.speech.inner().call_warned, "the owner was told once");
    }

    #[tokio::test]
    async fn in_call_obeys_the_enrolled_owner_only() {
        let r = Rig::new();
        in_call(&r.store, true);
        r.engine(ready(true)).await;
        r.hear("hub", "good morning", "en", Speaker::Owner).await;
        assert_eq!(text(&r.next().await), "good morning");
        r.hear("hub", "send the report", "en", Speaker::Unknown)
            .await;
        no_inbound(&r).await;
        assert!(!r.speech.inner().call_warned, "enrolled: nothing to tell");
    }

    #[tokio::test]
    async fn in_call_switched_on_applies_to_the_next_utterance() {
        let r = Rig::new();
        r.engine(ready(false)).await;
        r.hear("hub", "what's on today", "en", Speaker::Unknown)
            .await;
        assert_eq!(text(&r.next().await), "what's on today");
        // The call bridge writes kv; no `Ready` follows.
        in_call(&r.store, true);
        r.hear("hub", "send the report", "en", Speaker::Unknown)
            .await;
        no_inbound(&r).await;
        // The call ends: the warning may come again in the next one, and any voice is heard.
        in_call(&r.store, false);
        r.hear("hub", "thanks", "en", Speaker::Unknown).await;
        assert_eq!(text(&r.next().await), "thanks");
        assert!(!r.speech.inner().call_warned);
    }

    fn speak_notices(store: &Store, in_call: bool) {
        VoiceSettings {
            speak_notices: true,
            in_call,
            ..VoiceSettings::default()
        }
        .save(store)
        .unwrap();
    }

    #[tokio::test]
    async fn urgent_notice_spoken_in_quiet_hours() {
        let r = Rig::new();
        speak_notices(&r.store, false);
        quiet_now(&r.store);
        r.speech
            .unprompted(&chat("hub"), "Mail came.", None, Urgency::Normal)
            .await
            .unwrap();
        assert!(r.says().is_empty(), "{:?}", r.says());
        r.speech
            .unprompted(&chat("hub"), "The pipe burst.", None, Urgency::Urgent)
            .await
            .unwrap();
        let texts: Vec<String> = r.says().into_iter().map(|s| s.1).collect();
        assert_eq!(texts, ["The pipe burst."]);
    }

    #[tokio::test]
    async fn plain_say_obeys_the_policy() {
        let r = Rig::new();
        r.speech
            .unprompted(&chat("hub"), "Mail came.", None, Urgency::Normal)
            .await
            .unwrap();
        assert!(r.says().is_empty(), "{:?}", r.says());
    }

    #[tokio::test]
    async fn unprompted_never_spoken_in_a_call() {
        let r = Rig::new();
        speak_notices(&r.store, true);
        r.speech
            .unprompted(&chat("hub"), "The pipe burst.", None, Urgency::Urgent)
            .await
            .unwrap();
        assert!(r.says().is_empty(), "{:?}", r.says());
    }

    #[tokio::test]
    async fn notice_not_spoken_in_a_call() {
        let r = Rig::new();
        VoiceSettings {
            speak_notices: true,
            in_call: true,
            ..VoiceSettings::default()
        }
        .save(&r.store)
        .unwrap();
        r.speech
            .notify(&chat("hub"), "The build finished.", &[])
            .await
            .unwrap();
        assert!(r.says().is_empty());
    }

    #[tokio::test]
    async fn notice_not_spoken_by_default() {
        let r = Rig::new();
        r.speech
            .notify(&chat("hub"), "The build finished.", &[])
            .await
            .unwrap();
        assert!(r.says().is_empty());
        VoiceSettings {
            speak_notices: true,
            ..VoiceSettings::default()
        }
        .save(&r.store)
        .unwrap();
        r.speech
            .notify(&chat("hub"), "The build finished.", &[])
            .await
            .unwrap();
        let texts: Vec<String> = r.says().into_iter().map(|s| s.1).collect();
        assert_eq!(texts, ["The build finished."]);
    }

    #[tokio::test]
    async fn language_carried_to_say() {
        let r = Rig::new();
        r.hear("hub", "Kolik je hodin?", "cs", Speaker::Unknown)
            .await;
        let i = r.next().await;
        r.speech.send(&i.chat, &out("Je poledne.")).await.unwrap();
        assert_eq!(r.says()[0].2.as_deref(), Some("cs"));
    }

    #[tokio::test]
    async fn files_get_one_sentence() {
        let r = Rig::new();
        let file = OutFile {
            name: "report.pdf".into(),
            mime: "application/pdf".into(),
            path: "report.pdf".into(),
        };
        let o = Outbound {
            text: "Here is the report.".into(),
            files: vec![file],
            voice: false,
        };
        r.speech.send(&chat("hub"), &o).await.unwrap();
        let texts: Vec<String> = r.says().into_iter().map(|s| s.1).collect();
        assert_eq!(texts, ["Here is the report.", FILES_NOTE]);
        assert!(!texts.iter().any(|t| t.contains("report.pdf")));
    }

    #[tokio::test]
    async fn spoken_sentences_broadcast() {
        let r = Rig::new();
        let mut spoken = r.speech.spoken();
        r.speech
            .draft(&chat("mac-1"), Some("One. Two"))
            .await
            .unwrap();
        let (c, id, t) = spoken.try_recv().unwrap();
        assert_eq!((c.as_str(), t.as_str()), ("mac-1", "One."));
        assert_eq!(id, r.says()[0].0);
    }
}
