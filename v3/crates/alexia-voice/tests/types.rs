// SPDX-License-Identifier: AGPL-3.0-only
//! P6-02: pcm, the engine wire and Session, voice settings and the quiet-hours policy.

use std::time::Duration;

use alexia_store::Store;
use alexia_voice::engine::{
    encode_line, parse_down, parse_session, parse_up, valid_src, EngineDown, EngineUp, Mode,
    Session, SessionInfo, Speaker, LINE_MAX, SRC_CALL, SRC_HUB, SRC_SCREEN,
};
use alexia_voice::pcm;
use alexia_voice::policy::{self, VoiceSettings};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

const WAIT: Duration = Duration::from_secs(30);
const TOKEN: &str = "0123456789abcdef0123456789abcdef";

// ---- pcm ----

#[test]
fn pcm_round_trips() {
    let samples = vec![0i16, 1, -1, i16::MAX, i16::MIN, 1234, -4321];
    let text = pcm::encode(&samples);
    assert_eq!(pcm::decode(&text), Some(samples));
    // Little-endian: 1 is 01 00, -2 is FE FF.
    assert_eq!(pcm::encode(&[1, -2]), "AQD+/w==");
    assert_eq!(pcm::decode(""), Some(vec![]));
    assert_eq!(pcm::FRAME_MS * pcm::RATE / 1000, 320);
}

#[test]
fn decode_rejects_odd_bytes() {
    // Three bytes: base64 of [1, 0, 2].
    assert_eq!(pcm::decode("AQAC"), None);
    assert_eq!(pcm::decode("not base64!"), None);
}

#[test]
fn resample_48k_to_16k_length() {
    let input: Vec<i16> = (0..960).map(|i| (i % 100) as i16).collect();
    let out = pcm::resample(&input, 48_000, 16_000);
    assert_eq!(out.len(), 320);
    // Every third sample of the input, as the positions fall on whole samples.
    assert_eq!(out[1], input[3]);
    assert_eq!(pcm::resample(&input, 16_000, 16_000), input);
    let up = pcm::resample(&[0, 100], 8_000, 16_000);
    assert_eq!(up, vec![0, 50, 100, 100]);
    assert!(pcm::resample(&[], 48_000, 16_000).is_empty());
}

#[test]
fn mono_downmix_clamps() {
    // Stereo frames: averaged; out-of-range clamped; a trailing half frame dropped.
    let out = pcm::to_mono_i16(&[1.0, 1.0, 0.5, -0.5, 3.0, 3.0, -3.0, -3.0, 0.25], 2);
    assert_eq!(out, vec![32767, 0, 32767, -32767]);
    assert_eq!(pcm::to_mono_i16(&[0.5], 1), vec![16384]);
    let back = pcm::to_f32(&[16384, -32768, 0]);
    assert_eq!(back, vec![0.5, -1.0, 0.0]);
}

#[test]
fn mix_saturates() {
    let mut acc = vec![30_000i16, -30_000, 10, 7];
    pcm::mix_into(&mut acc, &[10_000, -10_000, 5]);
    assert_eq!(acc, vec![i16::MAX, i16::MIN, 15, 7]);
    let mut short = vec![1i16];
    pcm::mix_into(&mut short, &[1, 1, 1]);
    assert_eq!(short, vec![2]);
}

#[test]
fn gain_clamps() {
    let mut a = vec![1000i16, -1000];
    pcm::gain(&mut a, 5.0);
    assert_eq!(a, vec![2000, -2000], "volume is clamped to 2.0");
    let mut b = vec![1000i16];
    pcm::gain(&mut b, -1.0);
    assert_eq!(b, vec![0], "volume is clamped to 0.0");
    let mut c = vec![30_000i16, -30_000];
    pcm::gain(&mut c, 2.0);
    assert_eq!(c, vec![i16::MAX, i16::MIN], "samples saturate");
    let mut d = vec![1000i16];
    pcm::gain(&mut d, 0.5);
    assert_eq!(d, vec![500]);
}

#[test]
fn dbfs_silence_is_minus_100() {
    assert_eq!(pcm::dbfs(&[]), -100.0);
    assert_eq!(pcm::dbfs(&[0; 320]), -100.0);
    let full = pcm::dbfs(&[i16::MIN; 320]);
    assert!(full.abs() < 0.01, "full scale is 0 dBFS, got {full}");
    let half = pcm::dbfs(&[16384; 320]);
    assert!(
        (half + 6.02).abs() < 0.05,
        "half scale is about -6 dBFS, got {half}"
    );
}

// ---- the engine wire ----

fn up_round_trip(up: EngineUp, wire: &str) {
    assert_eq!(encode_line(&up), wire);
    assert_eq!(parse_up(wire), Some(up));
}

fn down_round_trip(down: EngineDown, wire: &str) {
    assert_eq!(encode_line(&down), wire);
    assert_eq!(parse_down(wire), Some(down));
}

#[test]
fn engine_lines_match_the_wire() {
    let s = |v: &str| v.to_string();
    up_round_trip(
        EngineUp::Hello {
            token: s(TOKEN),
            app_version: s("3.0.0"),
        },
        r#"{"t":"hello","token":"0123456789abcdef0123456789abcdef","appVersion":"3.0.0"}"#,
    );
    up_round_trip(
        EngineUp::Open {
            src: s(SRC_HUB),
            mode: Mode::Converse,
        },
        r#"{"t":"open","src":"hub","mode":"converse"}"#,
    );
    up_round_trip(
        EngineUp::Open {
            src: s(SRC_SCREEN),
            mode: Mode::Captions,
        },
        r#"{"t":"open","src":"hub:screen","mode":"captions"}"#,
    );
    up_round_trip(
        EngineUp::Audio {
            src: s(SRC_CALL),
            pcm: s("AQD+/w=="),
        },
        r#"{"t":"audio","src":"hub:call","pcm":"AQD+/w=="}"#,
    );
    up_round_trip(
        EngineUp::Close { src: s("hub") },
        r#"{"t":"close","src":"hub"}"#,
    );
    up_round_trip(
        EngineUp::Playing {
            src: s("hub"),
            on: true,
        },
        r#"{"t":"playing","src":"hub","on":true}"#,
    );
    up_round_trip(
        EngineUp::Follow {
            src: s("hub"),
            ms: 6000,
        },
        r#"{"t":"follow","src":"hub","ms":6000}"#,
    );
    up_round_trip(
        EngineUp::Say {
            id: s("s1"),
            text: s("Hello."),
            lang: Some(s("cs")),
            speed: Some(1.5),
            mood: Some(s("warm")),
        },
        r#"{"t":"say","id":"s1","text":"Hello.","lang":"cs","speed":1.5,"mood":"warm"}"#,
    );
    up_round_trip(
        EngineUp::Say {
            id: s("s2"),
            text: s("Hi."),
            lang: None,
            speed: None,
            mood: None,
        },
        r#"{"t":"say","id":"s2","text":"Hi."}"#,
    );
    up_round_trip(
        EngineUp::Hush { id: Some(s("s1")) },
        r#"{"t":"hush","id":"s1"}"#,
    );
    up_round_trip(EngineUp::Hush { id: None }, r#"{"t":"hush"}"#);
    up_round_trip(
        EngineUp::Gpu { allowed: false },
        r#"{"t":"gpu","allowed":false}"#,
    );

    down_round_trip(
        EngineDown::Ready {
            wake: s("alexia"),
            langs: vec![s("en"), s("cs")],
            enrolled: false,
        },
        r#"{"t":"ready","wake":"alexia","langs":["en","cs"],"enrolled":false}"#,
    );
    down_round_trip(
        EngineDown::Wake { src: s("hub") },
        r#"{"t":"wake","src":"hub"}"#,
    );
    down_round_trip(
        EngineDown::Partial {
            src: s("hub"),
            text: s("what is"),
        },
        r#"{"t":"partial","src":"hub","text":"what is"}"#,
    );
    down_round_trip(
        EngineDown::Heard {
            src: s("mac-1"),
            text: s("what time is it"),
            lang: s("en"),
            speaker: Speaker::Owner,
        },
        r#"{"t":"heard","src":"mac-1","text":"what time is it","lang":"en","speaker":"owner"}"#,
    );
    down_round_trip(
        EngineDown::Heard {
            src: s("hub"),
            text: s("x"),
            lang: s("cs"),
            speaker: Speaker::Other,
        },
        r#"{"t":"heard","src":"hub","text":"x","lang":"cs","speaker":"other"}"#,
    );
    down_round_trip(
        EngineDown::Heard {
            src: s("hub"),
            text: s("y"),
            lang: s("en"),
            speaker: Speaker::Unknown,
        },
        r#"{"t":"heard","src":"hub","text":"y","lang":"en","speaker":"unknown"}"#,
    );
    down_round_trip(
        EngineDown::Barge { src: s("hub") },
        r#"{"t":"barge","src":"hub"}"#,
    );
    down_round_trip(
        EngineDown::Audio {
            id: s("s1"),
            pcm: s("AQD+/w=="),
            rate: 24_000,
        },
        r#"{"t":"audio","id":"s1","pcm":"AQD+/w==","rate":24000}"#,
    );
    down_round_trip(
        EngineDown::Said { id: s("s1") },
        r#"{"t":"said","id":"s1"}"#,
    );
    down_round_trip(
        EngineDown::Error {
            id: Some(s("s1")),
            text: s("That voice isn't installed."),
        },
        r#"{"t":"error","id":"s1","text":"That voice isn't installed."}"#,
    );
    down_round_trip(
        EngineDown::Error {
            id: None,
            text: s("The model failed to load."),
        },
        r#"{"t":"error","id":null,"text":"The model failed to load."}"#,
    );
    // `id` may be left out of an error.
    assert_eq!(
        parse_down(r#"{"t":"error","text":"x"}"#),
        Some(EngineDown::Error {
            id: None,
            text: s("x")
        })
    );
}

#[test]
fn unknown_tag_and_bad_src_are_none() {
    assert_eq!(parse_down(r#"{"t":"sing","src":"hub"}"#), None);
    assert_eq!(parse_down(r#"{"src":"hub"}"#), None);
    assert_eq!(parse_down("not json"), None);
    assert_eq!(parse_down(r#"{"t":"wake","src":"Hub"}"#), None);
    assert_eq!(parse_down(r#"{"t":"wake","src":""}"#), None);
    assert_eq!(parse_down(r#"{"t":"wake","src":"hub screen"}"#), None);
    let long = "a".repeat(41);
    assert_eq!(
        parse_down(&format!(r#"{{"t":"barge","src":"{long}"}}"#)),
        None
    );
    assert_eq!(parse_down(r#"{"t":"said","id":""}"#), None);
    assert_eq!(parse_down(r#"{"t":"said","id":"a b"}"#), None);
    assert_eq!(parse_down(r#"{"t":"error","id":"a/b","text":"x"}"#), None);
    assert_eq!(
        parse_up(r#"{"t":"open","src":"HUB","mode":"converse"}"#),
        None
    );
    assert_eq!(parse_up(r#"{"t":"open","src":"hub","mode":"sing"}"#), None);
    assert_eq!(parse_up(r#"{"t":"hush","id":""}"#), None);
    assert!(valid_src(SRC_HUB) && valid_src(SRC_CALL) && valid_src(SRC_SCREEN));
    assert!(valid_src(&"a".repeat(40)) && valid_src("mac-2:mic"));
}

#[test]
fn line_over_max_is_none() {
    // A well-formed line just over the limit is refused; one just under is taken.
    let wrap = |n: usize| {
        format!(
            r#"{{"t":"audio","id":"s1","pcm":"{}","rate":16000}}"#,
            "A".repeat(n)
        )
    };
    let frame = wrap(0).len();
    let under = wrap(LINE_MAX - frame);
    assert_eq!(under.len(), LINE_MAX);
    assert!(parse_down(&under).is_some());
    let over = wrap(LINE_MAX - frame + 4);
    assert!(over.len() > LINE_MAX);
    assert_eq!(parse_down(&over), None);
    let up_over = format!(
        r#"{{"t":"audio","src":"hub","pcm":"{}"}}"#,
        "A".repeat(LINE_MAX)
    );
    assert_eq!(parse_up(&up_over), None);
}

#[test]
fn parse_session_exact() {
    let text = format!(r#"{{"port": 41234, "token": "{TOKEN}"}}"#);
    assert_eq!(
        parse_session(&text),
        Some(SessionInfo {
            port: 41234,
            token: TOKEN.to_string()
        })
    );
    for bad in [
        format!(r#"{{"port":41234,"token":"{TOKEN}","extra":1}}"#),
        format!(r#"{{"token":"{TOKEN}"}}"#),
        r#"{"port":41234}"#.to_string(),
        format!(r#"{{"port":70000,"token":"{TOKEN}"}}"#),
        format!(r#"{{"port":0,"token":"{TOKEN}"}}"#),
        format!(r#"{{"port":"41234","token":"{TOKEN}"}}"#),
        r#"{"port":41234,"token":"short"}"#.to_string(),
        r#"{"port":41234,"token":"zz23456789abcdef0123456789abcdef"}"#.to_string(),
        format!(r#"[41234,"{TOKEN}"]"#),
        "the engine is off".to_string(),
    ] {
        assert_eq!(parse_session(&bad), None, "{bad}");
    }
}

#[tokio::test]
async fn session_hello_first_then_pumps() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let engine = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let (read, mut write) = socket.into_split();
        let mut lines = BufReader::new(read).lines();
        let first = lines.next_line().await.unwrap().expect("a first line");
        assert_eq!(
            parse_up(&first),
            Some(EngineUp::Hello {
                token: TOKEN.to_string(),
                app_version: "3.0.0".to_string()
            })
        );
        write
            .write_all(
                concat!(
                    r#"{"t":"ready","wake":"alexia","langs":["en"],"enrolled":false}"#,
                    "\n{this is not json\n",
                    r#"{"t":"wake","src":"Not A Src"}"#,
                    "\n",
                    r#"{"t":"sing"}"#,
                    "\n",
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        // The writer pumps what the hub sends after Hello.
        let next = lines.next_line().await.unwrap().expect("a second line");
        assert_eq!(
            parse_up(&next),
            Some(EngineUp::Close {
                src: "hub".to_string()
            })
        );
        // Dropping both halves closes the socket.
    });

    let info = SessionInfo {
        port,
        token: TOKEN.to_string(),
    };
    let mut session = tokio::time::timeout(WAIT, Session::connect(&info, "3.0.0"))
        .await
        .expect("connect in time")
        .expect("connected");
    session
        .tx
        .send(EngineUp::Close {
            src: "hub".to_string(),
        })
        .await
        .unwrap();
    let got = tokio::time::timeout(WAIT, session.rx.recv()).await.unwrap();
    assert_eq!(
        got,
        Some(EngineDown::Ready {
            wake: "alexia".to_string(),
            langs: vec!["en".to_string()],
            enrolled: false
        })
    );
    tokio::time::timeout(WAIT, engine).await.unwrap().unwrap();
    tokio::time::timeout(WAIT, session.closed.cancelled())
        .await
        .expect("the engine closing fires closed");
    // Only `ready` came through: the reader ended without passing on the bad lines.
    let rest = tokio::time::timeout(WAIT, session.rx.recv()).await.unwrap();
    assert_eq!(rest, None);
}

#[tokio::test]
async fn session_refused_and_unanswered() {
    // Closed before any line: Refused.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let engine = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        drop(socket);
    });
    let info = SessionInfo {
        port,
        token: TOKEN.to_string(),
    };
    let refused = tokio::time::timeout(WAIT, Session::connect(&info, "3.0.0"))
        .await
        .unwrap();
    assert!(
        matches!(refused, Err(alexia_voice::Error::Refused)),
        "{:?}",
        refused.err()
    );
    engine.await.unwrap();

    // Nobody listening: Engine.
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let info = SessionInfo {
        port,
        token: TOKEN.to_string(),
    };
    let none = tokio::time::timeout(WAIT, Session::connect(&info, "3.0.0"))
        .await
        .unwrap();
    assert!(
        matches!(none, Err(alexia_voice::Error::Engine)),
        "{:?}",
        none.err()
    );
}

// ---- settings and policy ----

#[test]
fn settings_defaults_and_partial_json() {
    let store = Store::open_in_memory().unwrap();
    let defaults = VoiceSettings::load(&store);
    assert_eq!(defaults, VoiceSettings::default());
    assert!(defaults.listening && defaults.chime);
    assert!(!defaults.speak_notices && !defaults.in_call && !defaults.captions);
    assert_eq!(defaults.volume, 1.0);
    assert_eq!(defaults.quiet_volume, 0.35);
    assert_eq!(defaults.follow_ms, 6000);
    assert_eq!(defaults.call_device, "CABLE Input");
    assert_eq!(
        (defaults.mic.clone(), defaults.output.clone()),
        (None, None)
    );

    store
        .kv_set("_core", "voice_settings", &json!({ "volume": 0.5 }))
        .unwrap();
    let partial = VoiceSettings::load(&store);
    assert_eq!(
        partial,
        VoiceSettings {
            volume: 0.5,
            ..VoiceSettings::default()
        }
    );

    store
        .kv_set("_core", "voice_settings", &json!("loud"))
        .unwrap();
    assert_eq!(VoiceSettings::load(&store), VoiceSettings::default());

    let mine = VoiceSettings {
        listening: false,
        follow_ms: 9000,
        mic: Some("USB Mic".to_string()),
        ..VoiceSettings::default()
    };
    mine.save(&store).unwrap();
    assert_eq!(VoiceSettings::load(&store), mine);
    let stored = store.kv_get("_core", "voice_settings").unwrap().unwrap();
    assert_eq!(stored["followMs"], json!(9000));
    assert_eq!(stored["listening"], json!(false));
    assert_eq!(stored["mic"], json!("USB Mic"));
}

#[test]
fn quiet_policy() {
    let s = VoiceSettings::default();
    assert_eq!(policy::volume(&s, false), 1.0);
    assert_eq!(policy::volume(&s, true), 0.35);
    assert!(policy::chime(&s, false));
    assert!(!policy::chime(&s, true));
    let no_chime = VoiceSettings {
        chime: false,
        ..VoiceSettings::default()
    };
    assert!(!policy::chime(&no_chime, false));

    // speak_notices off: never unprompted.
    for (quiet, urgent) in [(false, false), (false, true), (true, false), (true, true)] {
        assert!(
            !policy::speak_unprompted(&s, quiet, urgent),
            "{quiet} {urgent}"
        );
    }
    let on = VoiceSettings {
        speak_notices: true,
        ..VoiceSettings::default()
    };
    assert!(policy::speak_unprompted(&on, false, false));
    assert!(policy::speak_unprompted(&on, false, true));
    assert!(!policy::speak_unprompted(&on, true, false));
    assert!(policy::speak_unprompted(&on, true, true));
}
