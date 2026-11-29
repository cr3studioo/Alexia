// SPDX-License-Identifier: AGPL-3.0-only
//! P6-04: this computer's sound devices. The ignored tests need a real mic and speaker; the
//! owner runs them in P6-22 (`cargo test -p alexia-voice -- --ignored`).

use std::time::{Duration, Instant};

use alexia_voice::device::{devices, Mic, Speaker};
use alexia_voice::pcm;

const WAIT: Duration = Duration::from_secs(30);

#[test]
fn devices_never_panics() {
    // CI has no sound devices: an empty list is fine, a panic is not.
    let list = devices();
    eprintln!("{} sound devices", list.len());
}

#[test]
#[ignore = "needs a real microphone"]
fn real_mic_gives_frames() {
    let (mic, mut rx) = Mic::open(None).expect("the default microphone opens");
    let first = rx.blocking_recv().expect("a first frame");
    assert_eq!(first.len(), 320);
    std::thread::sleep(Duration::from_secs(1));
    let mut frames = 0;
    while let Ok(frame) = rx.try_recv() {
        assert_eq!(frame.len(), 320);
        frames += 1;
    }
    assert!(frames >= 40, "only {frames} frames in 1 s");
    drop(mic);
    // Dropping the Mic ends the receiver.
    while rx.blocking_recv().is_some() {}
}

#[test]
#[ignore = "needs a real speaker"]
fn real_speaker_plays_a_tone() {
    let (speaker, mut finished) = Speaker::open(None).expect("the default speaker opens");
    let tone: Vec<i16> = (0..pcm::RATE / 2)
        .map(|i| {
            let t = f64::from(i) / f64::from(pcm::RATE);
            ((t * 440.0 * std::f64::consts::TAU).sin() * 8000.0) as i16
        })
        .collect();
    let start = Instant::now();
    speaker.play("tone", &tone, pcm::RATE, 0.5);
    assert!(speaker.playing());
    let id = loop {
        if let Ok(id) = finished.try_recv() {
            break id;
        }
        assert!(start.elapsed() < WAIT, "the tone never finished");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(id, "tone");
    assert!(
        start.elapsed() >= Duration::from_millis(300),
        "0.5 s of tone finished in {:?}",
        start.elapsed()
    );
    assert!(!speaker.playing());
}
