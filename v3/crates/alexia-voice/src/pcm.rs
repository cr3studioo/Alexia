// SPDX-License-Identifier: AGPL-3.0-only
//! PCM: 16-bit mono everywhere on the wire, base64 of the little-endian samples (D-P6-3).

use base64::engine::general_purpose::STANDARD;
use base64::Engine;

/// The wire's sample rate.
pub const RATE: u32 = 16_000;
/// A mic frame: 320 samples at [`RATE`].
pub const FRAME_MS: u32 = 20;

/// base64 (standard alphabet) of the samples, little-endian.
pub fn encode(pcm: &[i16]) -> String {
    let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
    STANDARD.encode(bytes)
}

/// The samples of [`encode`]'s text. `None`: bad base64 or an odd byte count.
pub fn decode(b64: &str) -> Option<Vec<i16>> {
    let bytes = STANDARD.decode(b64).ok()?;
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    Some(
        bytes
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect(),
    )
}

/// Linear interpolation from `from` Hz to `to` Hz. `from == to` copies; a zero rate gives nothing.
pub fn resample(input: &[i16], from: u32, to: u32) -> Vec<i16> {
    if from == to {
        return input.to_vec();
    }
    if from == 0 || to == 0 || input.is_empty() {
        return Vec::new();
    }
    let len = (input.len() as u64 * u64::from(to) / u64::from(from)) as usize;
    let step = f64::from(from) / f64::from(to);
    let last = input.len() - 1;
    (0..len)
        .map(|i| {
            let pos = i as f64 * step;
            let at = (pos as usize).min(last);
            let frac = pos - at as f64;
            let a = f64::from(input[at]);
            let b = f64::from(input[(at + 1).min(last)]);
            (a + (b - a) * frac).round() as i16
        })
        .collect()
}

/// Interleaved float frames (−1.0..=1.0) to mono i16: each frame's channels averaged, clamped,
/// scaled. A trailing partial frame is dropped.
pub fn to_mono_i16(interleaved: &[f32], channels: u16) -> Vec<i16> {
    let ch = usize::from(channels.max(1));
    interleaved
        .chunks_exact(ch)
        .map(|frame| {
            let avg = frame.iter().sum::<f32>() / ch as f32;
            let avg = if avg.is_nan() {
                0.0
            } else {
                avg.clamp(-1.0, 1.0)
            };
            (avg * 32767.0).round() as i16
        })
        .collect()
}

/// i16 samples as floats in −1.0..1.0.
pub fn to_f32(pcm: &[i16]) -> Vec<f32> {
    pcm.iter().map(|&s| f32::from(s) / 32768.0).collect()
}

/// Adds `add` into `acc`, saturating, over the shorter of the two.
pub fn mix_into(acc: &mut [i16], add: &[i16]) {
    for (a, b) in acc.iter_mut().zip(add) {
        *a = a.saturating_add(*b);
    }
}

/// Scales every sample by `volume`, clamped to 0.0..=2.0 (NaN is silence), saturating.
pub fn gain(pcm: &mut [i16], volume: f32) {
    let v = if volume.is_nan() {
        0.0
    } else {
        volume.clamp(0.0, 2.0)
    };
    for s in pcm.iter_mut() {
        *s = (f32::from(*s) * v).round().clamp(-32768.0, 32767.0) as i16;
    }
}

/// The RMS level in dBFS; −100.0 for nothing or digital silence (and the floor below that).
pub fn dbfs(pcm: &[i16]) -> f32 {
    if pcm.is_empty() {
        return -100.0;
    }
    let sum: f64 = pcm.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    let rms = (sum / pcm.len() as f64).sqrt() / 32768.0;
    if rms == 0.0 {
        return -100.0;
    }
    ((20.0 * rms.log10()) as f32).max(-100.0)
}
