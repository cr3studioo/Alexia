// SPDX-License-Identifier: AGPL-3.0-only
//! (P7-32, CO-04, CO-06, CO-08) The orb's moods (D-P7-9): computed from what already happens on
//! the bus, in listening and in speech, and set on the window's `OrbFeed`. `music.now` is asked
//! only while someone watches; its title goes to the feed and nowhere else (not logged).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use alexia_api::{Mood, OrbFeed, OrbState};
use alexia_core::bus::RunOutcome;
use alexia_core::chat::Caps;
use alexia_core::local::LocalJobs;
use alexia_core::{Bus, Event, Origin, RunId, Urgency, Verdict};
use alexia_mcp::McpHost;
use alexia_scheduler::quiet::{held, local_hm, Proactive};
use alexia_store::{now_ms, Ms, Store};
use alexia_voice::engine::EngineDown;
use serde_json::{Map, Value};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio_util::sync::CancellationToken;

use crate::listen::{Listen, ListenEvent};
use crate::speech::SpeechChannel;

const MUSIC: &str = "music.now";
const MUSIC_EVERY: Duration = Duration::from_secs(5);
const MUSIC_WAIT: Duration = Duration::from_secs(4);
const REFRESH_MS: Ms = 30_000;
const CONCERNED_MS: Ms = 60_000;
const HAPPY_MS: Ms = 20_000;
const AWAY_MS: Ms = 30 * 60_000;
/// A background run longer than this is a long job.
const LONG_JOB_MS: Ms = 2 * 60_000;
/// A wake word with nothing heard after it stops counting.
const LISTEN_MS: Ms = 30_000;
/// A sentence never reported played stops counting.
const SPOKEN_MS: Ms = 60_000;

/// Pure: the mood from the facts, by priority Speaking > Listening > Thinking > Concerned >
/// Playful > Sleepy > Happy (for 20 s after a win) > Calm.
pub fn mood(f: &Facts) -> Mood {
    if f.speaking {
        Mood::Speaking
    } else if f.listening {
        Mood::Listening
    } else if f.runs > 0 {
        Mood::Thinking
    } else if f.now < f.concerned_until {
        Mood::Concerned
    } else if f.music {
        Mood::Playful
    } else if f.quiet_hours {
        Mood::Sleepy
    } else if f.now < f.happy_until {
        Mood::Happy
    } else {
        Mood::Calm
    }
}

#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub speaking: bool,
    pub listening: bool,
    pub runs: u32,
    pub concerned_until: Ms,
    pub happy_until: Ms,
    pub music: bool,
    pub quiet_hours: bool,
    pub now: Ms,
}

/// What has happened so far, as far as the mood cares.
struct Seen {
    /// Running runs: since when, and whether the scheduler started it.
    runs: HashMap<RunId, (Ms, bool)>,
    /// Sentence ids sent to be spoken and not yet played.
    speaking: HashMap<String, Ms>,
    listening_until: Ms,
    concerned_until: Ms,
    happy_until: Ms,
    last_active: Ms,
    paused: bool,
    /// Played once, with the next state.
    blink: Option<&'static str>,
}

impl Seen {
    fn new(now: Ms) -> Seen {
        Seen {
            runs: HashMap::new(),
            speaking: HashMap::new(),
            listening_until: 0,
            concerned_until: 0,
            happy_until: 0,
            last_active: now,
            paused: false,
            blink: None,
        }
    }

    fn bus(&mut self, event: &Event, now: Ms) {
        match event {
            Event::RunStarted { run, origin, .. } => {
                let background = matches!(origin, Origin::Scheduler { .. });
                self.runs.insert(run.clone(), (now, background));
            }
            Event::RunEnded { run, outcome, .. } => {
                if let Some((since, true)) = self.runs.remove(run) {
                    if *outcome == RunOutcome::Done && now - since > LONG_JOB_MS {
                        self.blink = Some("jobDone");
                    }
                }
            }
            Event::Say { urgency, .. } if *urgency >= Urgency::High => {
                self.concerned_until = now + CONCERNED_MS;
                self.blink = Some("notice");
            }
            Event::Feedback {
                verdict: Verdict::Useful | Verdict::Done,
                ..
            } => {
                self.happy_until = now + HAPPY_MS;
                self.blink = Some("win");
            }
            Event::Active { .. } => {
                if now - self.last_active >= AWAY_MS {
                    self.blink = Some("welcomeBack");
                }
                self.last_active = now;
            }
            _ => {}
        }
    }

    fn listen(&mut self, event: &ListenEvent, now: Ms) {
        match event {
            ListenEvent::Engine(EngineDown::Wake { .. } | EngineDown::Partial { .. }) => {
                self.listening_until = now + LISTEN_MS;
            }
            ListenEvent::Engine(EngineDown::Heard { .. }) => self.listening_until = 0,
            // She was cut off: what was playing will not be reported played.
            ListenEvent::Engine(EngineDown::Barge { .. }) => self.speaking.clear(),
            ListenEvent::Played { id, .. } => {
                self.speaking.remove(id);
            }
            ListenEvent::Closed => {
                self.listening_until = 0;
                self.speaking.clear();
            }
            _ => {}
        }
    }

    fn spoken(&mut self, id: String, now: Ms) {
        self.speaking.insert(id, now);
    }

    /// The game blink, when the local jobs have just been paused.
    fn gpu(&mut self, paused: bool) {
        if paused && !self.paused {
            self.blink = Some("game");
        }
        self.paused = paused;
    }

    fn facts(&mut self, now: Ms, music: bool, quiet_hours: bool) -> Facts {
        self.speaking.retain(|_, since| now - *since < SPOKEN_MS);
        Facts {
            speaking: !self.speaking.is_empty(),
            listening: now < self.listening_until,
            runs: u32::try_from(self.runs.len()).unwrap_or(u32::MAX),
            concerned_until: self.concerned_until,
            happy_until: self.happy_until,
            music,
            quiet_hours,
            now,
        }
    }

    /// How long until the mood may change with no event.
    fn next_change(&self, now: Ms) -> Duration {
        let ms = [self.listening_until, self.concerned_until, self.happy_until]
            .into_iter()
            .filter(|&until| until > now)
            .map(|until| until - now)
            .fold(REFRESH_MS, Ms::min);
        Duration::from_millis(u64::try_from(ms).unwrap_or(0))
    }
}

pub struct Moods {
    bus: Bus,
    feed: OrbFeed,
    store: Arc<Store>,
    host: Arc<dyn Caps>,
    listen: Option<Arc<Listen>>,
    speech: Option<Arc<SpeechChannel>>,
    jobs: Arc<LocalJobs>,
    music_every: Duration,
}

impl Moods {
    pub fn new(
        bus: Bus,
        feed: OrbFeed,
        store: Arc<Store>,
        host: McpHost,
        listen: Option<Arc<Listen>>,
        speech: Option<Arc<SpeechChannel>>,
        jobs: Arc<LocalJobs>,
    ) -> Arc<Moods> {
        Arc::new(Moods {
            bus,
            feed,
            store,
            host: Arc::new(host),
            listen,
            speech,
            jobs,
            music_every: MUSIC_EVERY,
        })
    }

    /// Subscribes to the bus, `listen.events()` and `speech.spoken()`; recomputes on each event
    /// and every 30 s; polls `music.now` every 5 s only while `feed.watching() > 0`.
    pub async fn run(self: Arc<Self>, cancel: CancellationToken) {
        let mut bus = self.bus.subscribe();
        // Stand-ins that never send, for a hub without ears or a voice.
        let (no_listen, _) = broadcast::channel::<ListenEvent>(1);
        let (no_speech, _) = broadcast::channel::<(String, String, String)>(1);
        let mut listen = match &self.listen {
            Some(l) => l.events(),
            None => no_listen.subscribe(),
        };
        let mut spoken = match &self.speech {
            Some(s) => s.spoken(),
            None => no_speech.subscribe(),
        };
        let mut poll = tokio::time::interval(self.music_every);
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut seen = Seen::new(now_ms());
        let mut music = None;
        loop {
            self.publish(&mut seen, &music);
            let wait = seen.next_change(now_ms());
            tokio::select! {
                () = cancel.cancelled() => return,
                e = bus.recv() => match e {
                    Ok(e) => seen.bus(&e, now_ms()),
                    // A missed `RunEnded` would leave her thinking for ever.
                    Err(RecvError::Lagged(_)) => seen.runs.clear(),
                    Err(RecvError::Closed) => return,
                },
                e = listen.recv() => match e {
                    Ok(e) => seen.listen(&e, now_ms()),
                    Err(RecvError::Lagged(_)) => seen.speaking.clear(),
                    Err(RecvError::Closed) => return,
                },
                s = spoken.recv() => match s {
                    // The chat and the words are not kept.
                    Ok((_, id, _)) => seen.spoken(id, now_ms()),
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => return,
                },
                _ = poll.tick() => {
                    music = if self.feed.watching() == 0 {
                        None
                    } else {
                        self.music(&cancel).await
                    };
                }
                () = tokio::time::sleep(wait) => {}
            }
        }
    }

    /// (title, artist) of what is playing; None when nothing is, or nobody can say.
    async fn music(&self, cancel: &CancellationToken) -> Option<(String, String)> {
        if !self.host.answers(MUSIC) {
            return None;
        }
        let call = self.host.call(MUSIC, Map::new(), cancel.child_token());
        let text = tokio::time::timeout(MUSIC_WAIT, call).await.ok()??;
        let now: Value = serde_json::from_str(&text).ok()?;
        if now["playing"] != true {
            return None;
        }
        let part = |key: &str| now[key].as_str().unwrap_or_default().to_owned();
        Some((part("title"), part("artist")))
    }

    fn publish(&self, seen: &mut Seen, music: &Option<(String, String)>) {
        let now = now_ms();
        seen.gpu(self.jobs.paused());
        let p = Proactive::load(&self.store);
        // As `speech` does: unreadable counts as quiet.
        let quiet_hours =
            p.unreadable || held(local_hm(now, &chrono::Local), &p.quiet, Urgency::Normal);
        let quiet = self
            .store
            .kv_get("_core", "orb")
            .ok()
            .flatten()
            .is_some_and(|v| v["quiet"] == true);
        let facts = seen.facts(now, music.is_some(), quiet_hours);
        self.feed.set(OrbState {
            mood: mood(&facts),
            blink: seen.blink.take().map(str::to_owned),
            music: music.clone(),
            quiet,
            at: now,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use alexia_core::catalog::Catalog;
    use alexia_core::local::Runtime;
    use alexia_core::router::Router;
    use alexia_scheduler::quiet::Quiet;
    use alexia_store::Layout;

    use super::*;

    /// Generous: a loaded Windows machine.
    const WAIT: Duration = Duration::from_secs(30);

    #[derive(Default)]
    struct FakeMusic {
        calls: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl Caps for FakeMusic {
        fn answers(&self, cap: &str) -> bool {
            cap == MUSIC
        }
        async fn call(
            &self,
            _: &str,
            _: Map<String, Value>,
            _: CancellationToken,
        ) -> Option<String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Some(r#"{"playing":true,"title":"A Song","artist":"A Band"}"#.into())
        }
    }

    fn moods(host: Arc<dyn Caps>) -> Arc<Moods> {
        let root = std::env::temp_dir().join(format!("alexia-orb-hub-{}", std::process::id()));
        let store = Arc::new(Store::open_in_memory().unwrap());
        let catalog = Arc::new(Catalog::new(vec![], vec![], root.join("catalog.json")));
        let router = Arc::new(Router::new(vec![], catalog, store.clone()));
        let runtime = Runtime::new(Layout::new(root), reqwest::Client::new());
        Arc::new(Moods {
            bus: Bus::new(16),
            feed: OrbFeed::default(),
            jobs: LocalJobs::new(runtime, store.clone(), router),
            store,
            host,
            listen: None,
            speech: None,
            music_every: Duration::from_millis(50),
        })
    }

    #[test]
    fn speaking_beats_everything() {
        let mut f = Facts {
            speaking: true,
            listening: true,
            runs: 2,
            concerned_until: 10,
            happy_until: 10,
            music: true,
            quiet_hours: true,
            now: 1,
        };
        assert_eq!(mood(&f), Mood::Speaking);
        f.speaking = false;
        assert_eq!(mood(&f), Mood::Listening);
        f.listening = false;
        assert_eq!(mood(&f), Mood::Thinking);
        f.runs = 0;
        assert_eq!(mood(&f), Mood::Concerned);
        f.concerned_until = 0;
        assert_eq!(mood(&f), Mood::Playful);
        f.music = false;
        assert_eq!(mood(&f), Mood::Sleepy);
        f.quiet_hours = false;
        assert_eq!(mood(&f), Mood::Happy);
        f.happy_until = 0;
        assert_eq!(mood(&f), Mood::Calm);
    }

    #[test]
    fn win_makes_happy_for_20s() {
        let mut seen = Seen::new(1_000);
        let win = Event::Feedback {
            at: 1_000,
            notice: 1,
            verdict: Verdict::Done,
        };
        seen.bus(&win, 1_000);
        assert_eq!(seen.blink, Some("win"));
        assert_eq!(mood(&seen.facts(20_999, false, false)), Mood::Happy);
        assert_eq!(mood(&seen.facts(21_000, false, false)), Mood::Calm);
    }

    #[test]
    fn urgent_say_concerned() {
        let say = |urgency| Event::Say {
            at: 0,
            text: "look".into(),
            urgency,
            job: None,
            notice: None,
            to: None,
        };
        let mut seen = Seen::new(0);
        seen.bus(&say(Urgency::Normal), 0);
        assert_eq!(mood(&seen.facts(1, false, false)), Mood::Calm);
        seen.bus(&say(Urgency::Urgent), 0);
        assert_eq!(mood(&seen.facts(59_999, false, false)), Mood::Concerned);
        assert_eq!(mood(&seen.facts(60_000, false, false)), Mood::Calm);
    }

    #[tokio::test]
    async fn music_playful_only_while_watched() {
        let fake = Arc::new(FakeMusic::default());
        let m = moods(fake.clone());
        // Playful beats sleepy, so the time of day does not matter.
        let cancel = CancellationToken::new();
        let task = tokio::spawn(m.clone().run(cancel.clone()));
        // Many polls' worth of time with nobody watching.
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
        let mut watcher = m.feed.subscribe();
        tokio::time::timeout(WAIT, watcher.wait_for(|s| s.mood == Mood::Playful))
            .await
            .expect("playful in time")
            .unwrap();
        assert!(fake.calls.load(Ordering::SeqCst) > 0);
        assert_eq!(
            m.feed.current().music,
            Some(("A Song".into(), "A Band".into()))
        );
        cancel.cancel();
        task.await.unwrap();
    }

    #[tokio::test]
    async fn quiet_hours_sleepy() {
        let m = moods(Arc::new(FakeMusic::default()));
        let (h, min) = local_hm(now_ms(), &chrono::Local);
        Proactive {
            quiet: Quiet {
                from: (h, min),
                to: ((h + 1) % 24, min),
                lets_through: Urgency::Urgent,
            },
            ..Proactive::default()
        }
        .save(&m.store)
        .unwrap();
        m.publish(&mut Seen::new(now_ms()), &None);
        assert_eq!(m.feed.current().mood, Mood::Sleepy);
    }
}
