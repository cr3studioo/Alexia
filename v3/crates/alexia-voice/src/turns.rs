// SPDX-License-Identifier: AGPL-3.0-only
//! Turn-taking (D-P6-6, D-P6-7): one pure state machine per hub. It decides, per source, when
//! what the engine heard is a turn, when she must stop talking, when she listens without the
//! wake word, and when a voice is ignored. No I/O, no clock: `now` is the caller's.

use std::collections::BTreeMap;

use crate::engine::Speaker;
use crate::Ms;

#[derive(Clone, Debug, PartialEq)]
pub enum In {
    Wake {
        src: String,
    },
    Heard {
        src: String,
        text: String,
        lang: String,
        speaker: Speaker,
    },
    Barge {
        src: String,
    },
    Speaking {
        src: String,
        on: bool,
    },
    Call {
        src: String,
        on: bool,
    },
    Tick,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Turn {
        src: String,
        text: String,
        lang: String,
        stop: bool,
    },
    StopPlayback {
        src: String,
    },
    Follow {
        src: String,
        ms: u64,
    },
    Playing {
        src: String,
        on: bool,
    },
    Ignored {
        src: String,
        text: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnsConfig {
    pub follow_ms: u64,
    /// Only `Speaker::Owner` is a turn (enrolled, or in a call).
    pub owner_only: bool,
}

/// How long a wake word waits for the words after it.
const WOKEN_MS: Ms = 8000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Idle,
    Woken {
        at: Ms,
    },
    Speaking,
    Following {
        until: Ms,
    },
}

#[derive(Clone, Copy, Debug, Default)]
struct Source {
    state: State,
    call: bool,
}

pub struct Turns {
    cfg: TurnsConfig,
    // BTreeMap: a Tick that ends several sources reports them in a stable order.
    sources: BTreeMap<String, Source>,
}

impl Turns {
    pub fn new(cfg: TurnsConfig) -> Turns {
        Turns {
            cfg,
            sources: BTreeMap::new(),
        }
    }

    /// Applies to the next input; never changes a state.
    pub fn set_config(&mut self, cfg: TurnsConfig) {
        self.cfg = cfg;
    }

    /// One input in, what the hub must do out, in order (stopping the sound comes first).
    pub fn step(&mut self, now: Ms, input: In) -> Vec<Out> {
        let cfg = self.cfg;
        match input {
            In::Tick => self.tick(now),
            In::Wake { src } => {
                let s = self.sources.entry(src.clone()).or_default();
                let out = if s.state == State::Speaking {
                    vec![Out::StopPlayback { src }]
                } else {
                    vec![]
                };
                s.state = State::Woken { at: now };
                out
            }
            In::Heard {
                src,
                text,
                lang,
                speaker,
            } => {
                let s = self.sources.entry(src.clone()).or_default();
                let open = matches!(s.state, State::Woken { .. } | State::Following { .. });
                if !(s.call || open) || (cfg.owner_only && speaker != Speaker::Owner) {
                    // Captions only; the state is kept.
                    return vec![Out::Ignored { src, text }];
                }
                if !s.call {
                    s.state = State::Idle;
                }
                let stop = is_stop(&text);
                vec![Out::Turn {
                    src,
                    text,
                    lang,
                    stop,
                }]
            }
            In::Barge { src } => {
                let s = self.sources.entry(src.clone()).or_default();
                if s.state != State::Speaking {
                    return vec![];
                }
                // The words after the barge are the next turn.
                s.state = State::Woken { at: now };
                vec![
                    Out::StopPlayback { src: src.clone() },
                    Out::Playing { src, on: false },
                ]
            }
            In::Speaking { src, on: true } => {
                self.sources.entry(src.clone()).or_default().state = State::Speaking;
                vec![Out::Playing { src, on: true }]
            }
            In::Speaking { src, on: false } => {
                let s = self.sources.entry(src.clone()).or_default();
                if s.state != State::Speaking {
                    return vec![];
                }
                let mut out = vec![Out::Playing {
                    src: src.clone(),
                    on: false,
                }];
                // In a call she already listens until it ends: no shorter follow-up.
                if cfg.follow_ms == 0 || s.call {
                    s.state = State::Idle;
                } else {
                    let ms = Ms::try_from(cfg.follow_ms).unwrap_or(Ms::MAX);
                    s.state = State::Following {
                        until: now.saturating_add(ms),
                    };
                    out.push(Out::Follow {
                        src,
                        ms: cfg.follow_ms,
                    });
                }
                out
            }
            In::Call { src, on } => {
                let s = self.sources.entry(src.clone()).or_default();
                s.call = on;
                if on {
                    vec![Out::Follow { src, ms: u64::MAX }]
                } else {
                    s.state = State::Idle;
                    vec![Out::Follow { src, ms: 0 }]
                }
            }
        }
    }

    fn tick(&mut self, now: Ms) -> Vec<Out> {
        let mut out = vec![];
        for (src, s) in &mut self.sources {
            match s.state {
                State::Woken { at } if now.saturating_sub(at) > WOKEN_MS => s.state = State::Idle,
                State::Following { until } if now > until => {
                    s.state = State::Idle;
                    out.push(Out::Follow {
                        src: src.clone(),
                        ms: 0,
                    });
                }
                _ => {}
            }
        }
        out
    }
}

/// The stop words, after lowercasing and dropping punctuation.
const STOPS: [&str; 13] = [
    "stop",
    "stop it",
    "quiet",
    "be quiet",
    "enough",
    "shut up",
    "cancel",
    "stůj",
    "stop stop",
    "přestaň",
    "dost",
    "ticho",
    "zruš",
];

/// "Stop" alone (D-P6-6): the whole utterance, ignoring case and punctuation, is a stop word.
/// A longer sentence containing "stop" is not a stop.
pub fn is_stop(text: &str) -> bool {
    let cleaned: String = text
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let words = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    STOPS.contains(&words.as_str())
}
