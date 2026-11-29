// SPDX-License-Identifier: AGPL-3.0-only
//! Turn-taking (D-P6-6): one pure state machine per hub. Stub: P6-06 replaces this file.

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
    pub owner_only: bool,
}

pub struct Turns {
    _private: (),
}

impl Turns {
    pub fn new(_cfg: TurnsConfig) -> Turns {
        unimplemented!("P6-06")
    }

    pub fn set_config(&mut self, _cfg: TurnsConfig) {
        unimplemented!("P6-06")
    }

    pub fn step(&mut self, _now: Ms, _input: In) -> Vec<Out> {
        unimplemented!("P6-06")
    }
}

/// "Stop" alone (D-P6-6).
pub fn is_stop(_text: &str) -> bool {
    unimplemented!("P6-06")
}
