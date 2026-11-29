// SPDX-License-Identifier: AGPL-3.0-only
//! The voice link's wire: what a device and its hub say on VOICE_PATH (D-P6-4).
//!
//! One JSON object per line, tagged by `"t"`, field names in camelCase, like phone.rs. Device →
//! hub ([`VoiceUp`]): `hello`, `audio`, `played`, `call`; hub → device ([`VoiceDown`]): `play`,
//! `stop`, `state`. The mesh carries strings: `pcm` is only checked to be base64 within a limit.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};

/// Raw PCM bytes in one `audio`/`play` line (base64 is 4/3 of it). 1 s of 48 kHz 16-bit mono.
pub const VOICE_PCM_MAX: usize = 96_000;
/// The longest utterance id, in ASCII chars of `[A-Za-z0-9-]`.
const ID_MAX: usize = 64;

/// Device → hub.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum VoiceUp {
    /// The first line: what this device can do.
    Hello {
        mic: bool,
        speaker: bool,
        app_version: String,
    },
    /// 16 kHz mono i16 LE, base64, ~100 ms.
    Audio { pcm: String },
    /// The `play` with this id has finished (or was stopped) on this device.
    Played { id: String },
    /// The phone's Call screen opened (`on: true`) or closed (D-P6-15).
    Call { on: bool },
}

/// Hub → device.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum VoiceDown {
    /// Her speech for utterance `id`, `rate` Hz mono i16 LE base64, at `volume` 0.0..=1.0.
    Play {
        id: String,
        pcm: String,
        rate: u32,
        volume: f32,
    },
    /// Stop `id` (or everything) now.
    Stop {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    /// For the device's indicator.
    State { listening: bool, speaking: bool },
}

/// One line, without its `\n`.
pub fn encode<T: Serialize>(line: &T) -> String {
    serde_json::to_string(line).expect("the voice wire types always serialize")
}

/// A device's line. None: malformed, or `pcm` not base64 or decoding to more than
/// VOICE_PCM_MAX bytes, or an id outside `[A-Za-z0-9-]{1,64}`.
pub fn parse_up(line: &str) -> Option<VoiceUp> {
    let up: VoiceUp = serde_json::from_str(line).ok()?;
    let ok = match &up {
        VoiceUp::Audio { pcm } => pcm_ok(pcm),
        VoiceUp::Played { id } => id_ok(id),
        VoiceUp::Hello { .. } | VoiceUp::Call { .. } => true,
    };
    ok.then_some(up)
}

/// A hub's line, with the same checks as [`parse_up`].
pub fn parse_down(line: &str) -> Option<VoiceDown> {
    let down: VoiceDown = serde_json::from_str(line).ok()?;
    let ok = match &down {
        VoiceDown::Play { id, pcm, .. } => id_ok(id) && pcm_ok(pcm),
        VoiceDown::Stop { id } => id.as_deref().is_none_or(id_ok),
        VoiceDown::State { .. } => true,
    };
    ok.then_some(down)
}

fn id_ok(id: &str) -> bool {
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
    (1..=ID_MAX).contains(&id.len()) && id.bytes().all(allowed)
}

fn pcm_ok(pcm: &str) -> bool {
    // Too long to fit is refused before decoding anything.
    if pcm.len() > VOICE_PCM_MAX.div_ceil(3) * 4 {
        return false;
    }
    STANDARD.decode(pcm).is_ok_and(|b| b.len() <= VOICE_PCM_MAX)
}
