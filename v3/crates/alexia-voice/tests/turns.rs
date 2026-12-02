// SPDX-License-Identifier: AGPL-3.0-only
//! P6-06: turn-taking, barge-in, follow-up (D-P6-6, D-P6-7). One test per row of the spec table.

use alexia_voice::engine::Speaker;
use alexia_voice::turns::{is_stop, In, Out, Turns, TurnsConfig};

const CFG: TurnsConfig = TurnsConfig {
    follow_ms: 6000,
    owner_only: false,
};

fn wake(src: &str) -> In {
    In::Wake { src: src.into() }
}

fn heard(src: &str, text: &str) -> In {
    heard_by(src, text, Speaker::Owner)
}

fn heard_by(src: &str, text: &str, speaker: Speaker) -> In {
    In::Heard {
        src: src.into(),
        text: text.into(),
        lang: "en".into(),
        speaker,
    }
}

fn speaking(src: &str, on: bool) -> In {
    In::Speaking {
        src: src.into(),
        on,
    }
}

fn call(src: &str, on: bool) -> In {
    In::Call {
        src: src.into(),
        on,
    }
}

fn turn(src: &str, text: &str, stop: bool) -> Out {
    Out::Turn {
        src: src.into(),
        text: text.into(),
        lang: "en".into(),
        stop,
    }
}

fn ignored(src: &str, text: &str) -> Out {
    Out::Ignored {
        src: src.into(),
        text: text.into(),
    }
}

fn follow(src: &str, ms: u64) -> Out {
    Out::Follow {
        src: src.into(),
        ms,
    }
}

fn playing(src: &str, on: bool) -> Out {
    Out::Playing {
        src: src.into(),
        on,
    }
}

fn stop_playback(src: &str) -> Out {
    Out::StopPlayback { src: src.into() }
}

#[test]
fn wake_then_heard_is_a_turn() {
    let mut t = Turns::new(CFG);
    assert_eq!(t.step(0, wake("hub")), vec![]);
    let out = t.step(
        100,
        In::Heard {
            src: "hub".into(),
            text: "what time is it".into(),
            lang: "cs".into(),
            speaker: Speaker::Owner,
        },
    );
    // `lang` passes through.
    assert_eq!(
        out,
        vec![Out::Turn {
            src: "hub".into(),
            text: "what time is it".into(),
            lang: "cs".into(),
            stop: false,
        }]
    );
    // Back to Idle: the next utterance needs the wake word again.
    assert_eq!(
        t.step(200, heard("hub", "and now")),
        vec![ignored("hub", "and now")]
    );
}

#[test]
fn heard_without_wake_is_ignored() {
    let mut t = Turns::new(CFG);
    // Unknown source starts Idle.
    assert_eq!(
        t.step(0, heard("hub", "hello")),
        vec![ignored("hub", "hello")]
    );
    // Speaking (no call): her own playback is not a turn either.
    t.step(10, speaking("hub", true));
    assert_eq!(
        t.step(20, heard("hub", "hello")),
        vec![ignored("hub", "hello")]
    );
}

#[test]
fn wake_while_speaking_stops_playback() {
    let mut t = Turns::new(CFG);
    t.step(0, speaking("hub", true));
    assert_eq!(t.step(10, wake("hub")), vec![stop_playback("hub")]);
    assert_eq!(
        t.step(20, heard("hub", "hi")),
        vec![turn("hub", "hi", false)]
    );
}

#[test]
fn barge_stops_and_rewakes() {
    let mut t = Turns::new(CFG);
    assert_eq!(t.step(0, speaking("hub", true)), vec![playing("hub", true)]);
    // Stop the sound first, then report it stopped.
    assert_eq!(
        t.step(100, In::Barge { src: "hub".into() }),
        vec![stop_playback("hub"), playing("hub", false)]
    );
    // The words after the barge are the next turn.
    assert_eq!(
        t.step(200, heard("hub", "no, the other one")),
        vec![turn("hub", "no, the other one", false)]
    );
}

#[test]
fn barge_when_silent_does_nothing() {
    let mut t = Turns::new(CFG);
    assert_eq!(t.step(0, In::Barge { src: "hub".into() }), vec![]);
    // Still Idle.
    assert_eq!(t.step(10, heard("hub", "x")), vec![ignored("hub", "x")]);
    // Woken: a barge changes nothing either.
    t.step(20, wake("hub"));
    assert_eq!(t.step(30, In::Barge { src: "hub".into() }), vec![]);
    assert_eq!(t.step(40, heard("hub", "y")), vec![turn("hub", "y", false)]);
}

#[test]
fn follow_up_after_speaking() {
    let mut t = Turns::new(CFG);
    t.step(0, speaking("hub", true));
    assert_eq!(
        t.step(1000, speaking("hub", false)),
        vec![playing("hub", false), follow("hub", 6000)]
    );
    // No wake word needed inside the follow-up window.
    assert_eq!(
        t.step(3000, heard("hub", "and tomorrow?")),
        vec![turn("hub", "and tomorrow?", false)]
    );
    assert_eq!(
        t.step(3100, heard("hub", "more")),
        vec![ignored("hub", "more")]
    );
}

#[test]
fn follow_up_expires_on_tick() {
    let mut t = Turns::new(CFG);
    t.step(0, speaking("hub", true));
    t.step(1000, speaking("hub", false));
    // until = 7000: not past yet.
    assert_eq!(t.step(7000, In::Tick), vec![]);
    assert_eq!(t.step(7001, In::Tick), vec![follow("hub", 0)]);
    // Only once.
    assert_eq!(t.step(8000, In::Tick), vec![]);
    assert_eq!(
        t.step(8100, heard("hub", "late")),
        vec![ignored("hub", "late")]
    );
}

#[test]
fn woken_expires_after_8s() {
    let mut t = Turns::new(CFG);
    t.step(1000, wake("hub"));
    // Still woken at exactly 8 s.
    assert_eq!(t.step(9000, In::Tick), vec![]);
    // Woken ends silently.
    assert_eq!(t.step(9001, In::Tick), vec![]);
    assert_eq!(t.step(9100, heard("hub", "hm")), vec![ignored("hub", "hm")]);

    // A tick before 8 s keeps it.
    t.step(20_000, wake("hub"));
    t.step(27_000, In::Tick);
    assert_eq!(
        t.step(27_500, heard("hub", "ok")),
        vec![turn("hub", "ok", false)]
    );
}

#[test]
fn call_listens_until_it_ends() {
    let mut t = Turns::new(CFG);
    assert_eq!(
        t.step(0, call("call", true)),
        vec![follow("call", u64::MAX)]
    );
    // Every utterance is a turn, with no wake word, however long the call.
    assert_eq!(
        t.step(10, heard("call", "one")),
        vec![turn("call", "one", false)]
    );
    assert_eq!(
        t.step(20, heard("call", "two")),
        vec![turn("call", "two", false)]
    );
    t.step(1_000_000, In::Tick);
    assert_eq!(
        t.step(1_000_010, heard("call", "three")),
        vec![turn("call", "three", false)]
    );
    // Even while she speaks in the call.
    t.step(1_000_020, speaking("call", true));
    assert_eq!(
        t.step(1_000_030, heard("call", "four")),
        vec![turn("call", "four", false)]
    );
    assert_eq!(
        t.step(1_000_040, call("call", false)),
        vec![follow("call", 0)]
    );
    assert_eq!(
        t.step(1_000_050, heard("call", "five")),
        vec![ignored("call", "five")]
    );
}

#[test]
fn stranger_ignored_when_owner_only() {
    let mut t = Turns::new(TurnsConfig {
        follow_ms: 6000,
        owner_only: true,
    });
    t.step(0, wake("hub"));
    assert_eq!(
        t.step(10, heard_by("hub", "buy everything", Speaker::Other)),
        vec![ignored("hub", "buy everything")]
    );
    // The state is kept: the owner's next words are still the turn.
    assert_eq!(
        t.step(20, heard_by("hub", "what's on today", Speaker::Owner)),
        vec![turn("hub", "what's on today", false)]
    );
    // set_config applies to the next input and does not change a state.
    t.step(30, wake("hub"));
    t.set_config(CFG);
    assert_eq!(
        t.step(40, heard_by("hub", "hi", Speaker::Other)),
        vec![turn("hub", "hi", false)]
    );
}

#[test]
fn unknown_ignored_when_owner_only() {
    let mut t = Turns::new(TurnsConfig {
        follow_ms: 6000,
        owner_only: true,
    });
    t.step(0, wake("hub"));
    assert_eq!(
        t.step(10, heard_by("hub", "send the report", Speaker::Unknown)),
        vec![ignored("hub", "send the report")]
    );
    // Still woken: the owner's words are the turn.
    assert_eq!(
        t.step(20, heard_by("hub", "what's on today", Speaker::Owner)),
        vec![turn("hub", "what's on today", false)]
    );
}

#[test]
fn unknown_ignored_in_a_phone_call_when_owner_only() {
    let mut t = Turns::new(TurnsConfig {
        follow_ms: 6000,
        owner_only: true,
    });
    t.step(0, call("call", true));
    assert_eq!(
        t.step(10, heard_by("call", "send the report", Speaker::Unknown)),
        vec![ignored("call", "send the report")]
    );
    assert_eq!(
        t.step(20, heard_by("call", "what's on today", Speaker::Owner)),
        vec![turn("call", "what's on today", false)]
    );
}

#[test]
fn stranger_heard_when_not_enrolled() {
    let mut t = Turns::new(CFG);
    t.step(0, wake("hub"));
    assert_eq!(
        t.step(10, heard_by("hub", "hello", Speaker::Other)),
        vec![turn("hub", "hello", false)]
    );
    t.step(20, wake("hub"));
    assert_eq!(
        t.step(30, heard_by("hub", "hello", Speaker::Unknown)),
        vec![turn("hub", "hello", false)]
    );
}

#[test]
fn stop_alone_is_a_stop() {
    for s in [
        "stop",
        "Stop.",
        "  STOP!  ",
        "stop it",
        "Quiet",
        "be quiet",
        "enough",
        "Shut up!",
        "cancel",
        "Stůj!",
        "stop, stop",
        "Přestaň.",
        "dost",
        "Ticho!",
        "zruš",
    ] {
        assert!(is_stop(s), "{s:?} should be a stop");
    }
    let mut t = Turns::new(CFG);
    t.step(0, wake("hub"));
    assert_eq!(
        t.step(10, heard("hub", "Stop!")),
        vec![turn("hub", "Stop!", true)]
    );
}

#[test]
fn stop_in_a_sentence_is_not() {
    for s in [
        "stop the music in the kitchen",
        "where is the bus stop",
        "don't stop",
        "",
        "...",
        "quietly",
        "stop stop stop",
    ] {
        assert!(!is_stop(s), "{s:?} should not be a stop");
    }
    let mut t = Turns::new(CFG);
    t.step(0, wake("hub"));
    assert_eq!(
        t.step(10, heard("hub", "stop the timer")),
        vec![turn("hub", "stop the timer", false)]
    );
}

#[test]
fn sources_are_independent() {
    let mut t = Turns::new(CFG);
    t.step(0, wake("hub"));
    assert_eq!(
        t.step(10, heard("screen", "a")),
        vec![ignored("screen", "a")]
    );
    t.step(20, speaking("screen", true));
    // A barge on one source does not touch another.
    assert_eq!(t.step(30, In::Barge { src: "hub".into() }), vec![]);
    assert_eq!(t.step(40, heard("hub", "b")), vec![turn("hub", "b", false)]);
    // A call on one source does not open another.
    t.step(50, call("call", true));
    assert_eq!(t.step(60, heard("hub", "c")), vec![ignored("hub", "c")]);
    // Ticks expire each source on its own.
    t.step(100, wake("hub"));
    t.step(5000, speaking("screen", false));
    assert_eq!(t.step(8200, In::Tick), vec![]);
    assert_eq!(
        t.step(8200 + 1, heard("hub", "d")),
        vec![ignored("hub", "d")]
    );
    assert_eq!(
        t.step(10_000, heard("screen", "e")),
        vec![turn("screen", "e", false)]
    );
}

#[test]
fn zero_follow_ms_never_follows() {
    let mut t = Turns::new(TurnsConfig {
        follow_ms: 0,
        owner_only: false,
    });
    t.step(0, speaking("hub", true));
    assert_eq!(
        t.step(1000, speaking("hub", false)),
        vec![playing("hub", false)]
    );
    assert_eq!(t.step(1000, heard("hub", "x")), vec![ignored("hub", "x")]);
    assert_eq!(t.step(1001, In::Tick), vec![]);
}
