// SPDX-License-Identifier: AGPL-3.0-only
//! Microphones and speakers on this computer (cpal), on Windows (the hub) and macOS (the limb).
//!
//! Every cpal stream lives on its own `std::thread`: cpal streams are not `Send` everywhere. The
//! thread owns the stream and stops it when told to (the `Mic`/`Speaker` dropped, or a device
//! error). Callbacks only convert, cut and copy; never audio in logs, only names and errors.

use std::collections::VecDeque;
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;
use tokio::sync::mpsc;

use crate::pcm;
use crate::{Error, Result};

/// Samples in one mic frame: 20 ms at [`pcm::RATE`] = 320.
const FRAME: usize = (pcm::RATE * pcm::FRAME_MS / 1000) as usize;
/// Mic frames buffered for a slow consumer: 1 s.
const MIC_FRAMES: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub input: bool,
    pub output: bool,
    pub default_input: bool,
    pub default_output: bool,
}

/// Every sound device of cpal's default host. A failure to list gives an empty list.
pub fn devices() -> Vec<DeviceInfo> {
    let host = cpal::default_host();
    let list = match host.devices() {
        Ok(list) => list,
        Err(e) => {
            tracing::warn!(error = %e, "can't list sound devices");
            return Vec::new();
        }
    };
    let default_in = host.default_input_device().and_then(|d| d.name().ok());
    let default_out = host.default_output_device().and_then(|d| d.name().ok());
    list.filter_map(|d| {
        let name = d.name().ok()?;
        Some(DeviceInfo {
            input: d.supports_input(),
            output: d.supports_output(),
            default_input: default_in.as_deref() == Some(name.as_str()),
            default_output: default_out.as_deref() == Some(name.as_str()),
            name,
        })
    })
    .collect()
}

pub struct Mic {
    _stream: StreamThread,
}

impl Mic {
    /// 20 ms frames at RATE, mono. `name` None = the default input.
    pub fn open(name: Option<&str>) -> Result<(Mic, mpsc::Receiver<Vec<i16>>)> {
        let name = name.map(str::to_owned);
        Self::start(move |tx| {
            let host = cpal::default_host();
            let device = find(&host, name.as_deref(), true)?;
            let config = device.default_input_config().map_err(audio)?;
            build_input(&device, &config, tx)
        })
    }

    /// What an output device plays (Windows WASAPI loopback). Err(Unsupported) elsewhere.
    pub fn loopback(output: Option<&str>) -> Result<(Mic, mpsc::Receiver<Vec<i16>>)> {
        #[cfg(windows)]
        {
            let name = output.map(str::to_owned);
            Self::start(move |tx| {
                let host = cpal::default_host();
                let device = find(&host, name.as_deref(), false)?;
                // WASAPI turns an input stream on a render device into loopback capture.
                let config = device.default_output_config().map_err(audio)?;
                build_input(&device, &config, tx)
            })
        }
        #[cfg(not(windows))]
        {
            let _ = output;
            Err(Error::Unsupported("loopback needs Windows".into()))
        }
    }

    fn start<B>(build: B) -> Result<(Mic, mpsc::Receiver<Vec<i16>>)>
    where
        B: FnOnce(std_mpsc::Sender<Msg>) -> Result<cpal::Stream> + Send + 'static,
    {
        let (tx, rx) = mpsc::channel(MIC_FRAMES);
        let mut outbox = Outbox::new(tx, MIC_FRAMES);
        let (stream, ()) = StreamThread::spawn(
            "alexia-mic",
            move |msgs| build(msgs).map(|s| (s, ())),
            move |frame| outbox.push(frame),
        )?;
        Ok((Mic { _stream: stream }, rx))
    }
}

pub struct Speaker {
    mixer: Arc<Mutex<Mixer>>,
    rate: u32,
    _stream: StreamThread,
}

impl Speaker {
    /// The receiver yields each id once its queued sound has finished playing (or was stopped).
    pub fn open(name: Option<&str>) -> Result<(Speaker, mpsc::UnboundedReceiver<String>)> {
        let (finished_tx, finished_rx) = mpsc::unbounded_channel();
        let mixer = Arc::new(Mutex::new(Mixer::new(finished_tx)));
        let name = name.map(str::to_owned);
        let m = Arc::clone(&mixer);
        let (stream, rate) = StreamThread::spawn(
            "alexia-speaker",
            move |_msgs| {
                let host = cpal::default_host();
                let device = find(&host, name.as_deref(), false)?;
                let config = device.default_output_config().map_err(audio)?;
                build_output(&device, &config, m)
            },
            |_| true,
        )?;
        Ok((
            Speaker {
                mixer,
                rate,
                _stream: stream,
            },
            finished_rx,
        ))
    }

    /// Queue `pcm` (at `rate`) under `id`; ids play mixed together. Never blocks.
    pub fn play(&self, id: &str, pcm: &[i16], rate: u32, volume: f32) {
        let pcm = pcm::resample(pcm, rate, self.rate);
        lock(&self.mixer).queue(id, pcm, volume);
    }

    /// Drop the queue of `id`, or of every id, within one 20 ms period.
    pub fn stop(&self, id: Option<&str>) {
        lock(&self.mixer).stop(id);
    }

    pub fn playing(&self) -> bool {
        lock(&self.mixer).playing()
    }
}

// ---- the stream thread ----

/// What a stream's callbacks tell its thread.
enum Msg {
    Frame(Vec<i16>),
    Stop,
}

/// A thread that owns one cpal stream until it is dropped or the device fails.
struct StreamThread {
    msgs: std_mpsc::Sender<Msg>,
    join: Option<JoinHandle<()>>,
}

impl StreamThread {
    /// Runs `build` on a new thread, plays the stream, then hands every `Msg::Frame` to
    /// `on_frame` (false = stop) until a `Msg::Stop`. Returns once the stream plays, or its error.
    fn spawn<B, T, F>(name: &str, build: B, mut on_frame: F) -> Result<(StreamThread, T)>
    where
        B: FnOnce(std_mpsc::Sender<Msg>) -> Result<(cpal::Stream, T)> + Send + 'static,
        T: Send + 'static,
        F: FnMut(Vec<i16>) -> bool + Send + 'static,
    {
        let (msgs, rx) = std_mpsc::channel();
        let (ready_tx, ready_rx) = std_mpsc::sync_channel(1);
        let for_callbacks = msgs.clone();
        let join = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                let built = build(for_callbacks)
                    .and_then(|(s, t)| s.play().map(|()| (s, t)).map_err(audio));
                let stream = match built {
                    Ok((stream, t)) => {
                        let _ = ready_tx.send(Ok(t));
                        stream
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                while let Ok(Msg::Frame(frame)) = rx.recv() {
                    if !on_frame(frame) {
                        break;
                    }
                }
                drop(stream);
            })?;
        match ready_rx.recv() {
            Ok(Ok(t)) => Ok((
                StreamThread {
                    msgs,
                    join: Some(join),
                },
                t,
            )),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                let _ = join.join();
                Err(Error::Audio("the sound thread stopped".into()))
            }
        }
    }
}

impl Drop for StreamThread {
    fn drop(&mut self) {
        let _ = self.msgs.send(Msg::Stop);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

// ---- cpal plumbing ----

fn audio(e: impl std::fmt::Display) -> Error {
    Error::Audio(e.to_string())
}

fn lock(m: &Mutex<Mixer>) -> MutexGuard<'_, Mixer> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The index of `want` in `names`: the exact name, then a case-insensitive prefix.
fn pick(names: &[String], want: &str) -> Option<usize> {
    names.iter().position(|n| n == want).or_else(|| {
        let want = want.to_lowercase();
        names
            .iter()
            .position(|n| n.to_lowercase().starts_with(&want))
    })
}

/// The named input (or output) device, or the default one.
fn find(host: &cpal::Host, name: Option<&str>, input: bool) -> Result<cpal::Device> {
    let Some(want) = name else {
        let device = if input {
            host.default_input_device()
        } else {
            host.default_output_device()
        };
        let what = if input {
            "default microphone"
        } else {
            "default speaker"
        };
        return device.ok_or_else(|| Error::NoDevice(what.into()));
    };
    let list: Vec<cpal::Device> = if input {
        host.input_devices().map_err(audio)?.collect()
    } else {
        host.output_devices().map_err(audio)?.collect()
    };
    let names: Vec<String> = list.iter().map(|d| d.name().unwrap_or_default()).collect();
    pick(&names, want)
        .and_then(|i| list.into_iter().nth(i))
        .ok_or_else(|| Error::NoDevice(want.into()))
}

/// An input stream that cuts 20 ms frames and sends each to the stream thread.
fn build_input(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    msgs: std_mpsc::Sender<Msg>,
) -> Result<cpal::Stream> {
    let format = config.sample_format();
    let config = config.config();
    let mut framer = Framer::new(config.sample_rate.0, config.channels);
    let errors = msgs.clone();
    let on_error = move |e: cpal::StreamError| {
        tracing::warn!(error = %e, "the microphone stream failed");
        let _ = errors.send(Msg::Stop);
    };
    let mut emit = move |frame: Vec<i16>| {
        let _ = msgs.send(Msg::Frame(frame));
    };
    let mut floats: Vec<f32> = Vec::new();
    let stream = match format {
        SampleFormat::F32 => device.build_input_stream(
            &config,
            move |data: &[f32], _: &cpal::InputCallbackInfo| framer.push(data, &mut emit),
            on_error,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            &config,
            move |data: &[i16], _: &cpal::InputCallbackInfo| {
                floats.clear();
                floats.extend(data.iter().map(|&s| f32::from(s) / 32768.0));
                framer.push(&floats, &mut emit);
            },
            on_error,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            &config,
            move |data: &[u16], _: &cpal::InputCallbackInfo| {
                floats.clear();
                floats.extend(data.iter().map(|&s| (f32::from(s) - 32768.0) / 32768.0));
                framer.push(&floats, &mut emit);
            },
            on_error,
            None,
        ),
        other => {
            return Err(Error::Unsupported(format!(
                "the microphone gives {other} samples"
            )))
        }
    };
    stream.map_err(audio)
}

/// An output stream fed by the mixer, at the device's own rate and channel count.
fn build_output(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    mixer: Arc<Mutex<Mixer>>,
) -> Result<(cpal::Stream, u32)> {
    let format = config.sample_format();
    let config = config.config();
    let rate = config.sample_rate.0;
    let ch = usize::from(config.channels.max(1));
    let on_error = |e: cpal::StreamError| {
        tracing::warn!(error = %e, "the speaker stream failed");
    };
    let mut mono: Vec<i16> = Vec::new();
    let stream = match format {
        SampleFormat::F32 => device.build_output_stream(
            &config,
            move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                out.fill(0.0);
                mono.clear();
                mono.resize(out.len() / ch, 0);
                lock(&mixer).step(&mut mono);
                for (frame, &s) in out.chunks_mut(ch).zip(&mono) {
                    frame.fill(f32::from(s) / 32768.0);
                }
            },
            on_error,
            None,
        ),
        SampleFormat::I16 => device.build_output_stream(
            &config,
            move |out: &mut [i16], _: &cpal::OutputCallbackInfo| {
                out.fill(0);
                mono.clear();
                mono.resize(out.len() / ch, 0);
                lock(&mixer).step(&mut mono);
                for (frame, &s) in out.chunks_mut(ch).zip(&mono) {
                    frame.fill(s);
                }
            },
            on_error,
            None,
        ),
        other => {
            return Err(Error::Unsupported(format!(
                "the speaker wants {other} samples"
            )))
        }
    };
    Ok((stream.map_err(audio)?, rate))
}

// ---- the pure parts ----

/// Interleaved device samples in, 320-sample mono frames at RATE out.
struct Framer {
    rate: u32,
    channels: u16,
    pending: Vec<i16>,
}

impl Framer {
    fn new(rate: u32, channels: u16) -> Self {
        Framer {
            rate,
            channels,
            pending: Vec::with_capacity(FRAME * 2),
        }
    }

    // ponytail: resamples each callback's chunk on its own; a chunk whose length isn't a whole
    // multiple of rate/RATE loses a fraction of a sample. A stateful resampler if it's audible.
    fn push(&mut self, interleaved: &[f32], emit: &mut impl FnMut(Vec<i16>)) {
        let mono = pcm::to_mono_i16(interleaved, self.channels);
        self.pending
            .extend(pcm::resample(&mono, self.rate, pcm::RATE));
        while self.pending.len() >= FRAME {
            emit(self.pending.drain(..FRAME).collect());
        }
    }
}

/// The mic's frames on their way to the consumer: when its channel is full, frames wait here,
/// and past `cap` the oldest is dropped, so a slow consumer never stalls the callback.
// ponytail: tokio's mpsc can't drop its own oldest, so up to 2 × cap frames can be in flight.
struct Outbox {
    tx: mpsc::Sender<Vec<i16>>,
    waiting: VecDeque<Vec<i16>>,
    cap: usize,
}

impl Outbox {
    fn new(tx: mpsc::Sender<Vec<i16>>, cap: usize) -> Self {
        Outbox {
            tx,
            waiting: VecDeque::with_capacity(cap),
            cap,
        }
    }

    /// False once the receiver is gone.
    fn push(&mut self, frame: Vec<i16>) -> bool {
        if self.waiting.len() >= self.cap {
            self.waiting.pop_front();
        }
        self.waiting.push_back(frame);
        while let Some(frame) = self.waiting.pop_front() {
            match self.tx.try_send(frame) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(frame)) => {
                    self.waiting.push_front(frame);
                    return true;
                }
                Err(mpsc::error::TrySendError::Closed(_)) => return false,
            }
        }
        true
    }
}

struct Voice {
    id: String,
    queue: VecDeque<i16>,
    volume: f32,
}

/// The speaker's queues, one per id, mixed in the callback.
// ponytail: a Mutex held only to step or swap queues; a lock-free ring if glitches show.
struct Mixer {
    voices: Vec<Voice>,
    scratch: Vec<i16>,
    finished: mpsc::UnboundedSender<String>,
}

impl Mixer {
    fn new(finished: mpsc::UnboundedSender<String>) -> Self {
        Mixer {
            voices: Vec::new(),
            scratch: Vec::new(),
            finished,
        }
    }

    /// Appends `pcm` (already at the device rate) to `id`'s queue. Nothing to play for an id
    /// that isn't playing: it is finished at once.
    fn queue(&mut self, id: &str, pcm: Vec<i16>, volume: f32) {
        if let Some(v) = self.voices.iter_mut().find(|v| v.id == id) {
            v.queue.extend(pcm);
            v.volume = volume;
        } else if pcm.is_empty() {
            let _ = self.finished.send(id.to_owned());
        } else {
            self.voices.push(Voice {
                id: id.to_owned(),
                queue: pcm.into(),
                volume,
            });
        }
    }

    /// Fills `out` (mono, device rate) with every queue summed, each scaled by its volume. An
    /// id whose queue ran dry is reported finished, once, and forgotten.
    fn step(&mut self, out: &mut [i16]) {
        out.fill(0);
        for v in &mut self.voices {
            let n = v.queue.len().min(out.len());
            self.scratch.clear();
            self.scratch.extend(v.queue.drain(..n));
            pcm::gain(&mut self.scratch, v.volume);
            pcm::mix_into(out, &self.scratch);
        }
        let finished = &self.finished;
        self.voices.retain(|v| {
            let done = v.queue.is_empty();
            if done {
                let _ = finished.send(v.id.clone());
            }
            !done
        });
    }

    /// Drops `id`'s queue, or every queue, reporting each finished.
    fn stop(&mut self, id: Option<&str>) {
        let finished = &self.finished;
        self.voices.retain(|v| {
            let hit = id.is_none_or(|id| v.id == id);
            if hit {
                let _ = finished.send(v.id.clone());
            }
            !hit
        });
    }

    fn playing(&self) -> bool {
        !self.voices.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(rx: &mut mpsc::UnboundedReceiver<String>) -> Vec<String> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    #[test]
    fn frames_are_320_samples() {
        // 48 kHz stereo f32, fed in uneven callbacks: 0.25 s = 12 000 stereo frames.
        let mut framer = Framer::new(48_000, 2);
        let mut frames = Vec::new();
        let tone: Vec<f32> = (0..24_000)
            .map(|i| ((i / 2) as f32 * 0.01).sin() * 0.5)
            .collect();
        for chunk in tone.chunks(960 * 3) {
            framer.push(chunk, &mut |f| frames.push(f));
        }
        // 12 000 frames at 48 kHz = 4 000 samples at 16 kHz = 12 whole frames, 160 left over.
        assert_eq!(frames.len(), 12);
        assert!(frames.iter().all(|f| f.len() == 320));
        assert_eq!(framer.pending.len(), 160);
        assert!(frames.iter().flatten().any(|&s| s != 0));
    }

    #[test]
    fn mixer_sums_and_scales() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut m = Mixer::new(tx);
        m.queue("a", vec![1000; 4], 1.0);
        m.queue("b", vec![2000; 4], 0.5);
        let mut out = vec![7; 4];
        m.step(&mut out);
        assert_eq!(out, vec![2000; 4]);
        // Saturates rather than wraps.
        m.queue("c", vec![30_000; 2], 1.0);
        m.queue("d", vec![30_000; 2], 1.0);
        let mut out = vec![0; 2];
        m.step(&mut out);
        assert_eq!(out, vec![i16::MAX; 2]);
        let mut done = drain(&mut rx);
        done.sort();
        assert_eq!(done, ["a", "b", "c", "d"]);
    }

    #[test]
    fn mixer_reports_finished_once() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut m = Mixer::new(tx);
        m.queue("a", vec![100; 6], 1.0);
        let mut out = vec![0; 4];
        m.step(&mut out);
        assert!(m.playing());
        assert!(drain(&mut rx).is_empty());
        m.step(&mut out);
        assert_eq!(out, [100, 100, 0, 0]);
        assert_eq!(drain(&mut rx), ["a"]);
        assert!(!m.playing());
        m.step(&mut out);
        m.stop(None);
        assert_eq!(out, [0; 4]);
        assert!(drain(&mut rx).is_empty());
        // Nothing to play is finished at once.
        m.queue("e", Vec::new(), 1.0);
        assert_eq!(drain(&mut rx), ["e"]);
    }

    #[test]
    fn stop_one_keeps_others() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut m = Mixer::new(tx);
        m.queue("a", vec![100; 8], 1.0);
        m.queue("b", vec![10; 8], 1.0);
        m.stop(Some("a"));
        assert_eq!(drain(&mut rx), ["a"]);
        assert!(m.playing());
        let mut out = vec![0; 4];
        m.step(&mut out);
        assert_eq!(out, [10; 4]);
        m.stop(Some("a"));
        assert!(drain(&mut rx).is_empty());
    }

    #[test]
    fn stop_all_clears() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut m = Mixer::new(tx);
        m.queue("a", vec![100; 8], 1.0);
        m.queue("b", vec![10; 8], 1.0);
        m.stop(None);
        let mut done = drain(&mut rx);
        done.sort();
        assert_eq!(done, ["a", "b"]);
        assert!(!m.playing());
        let mut out = vec![5; 4];
        m.step(&mut out);
        assert_eq!(out, [0; 4]);
        assert!(drain(&mut rx).is_empty());
    }

    #[test]
    fn full_channel_drops_oldest() {
        let (tx, mut rx) = mpsc::channel(2);
        let mut outbox = Outbox::new(tx, 2);
        for i in 0..6 {
            assert!(outbox.push(vec![i]));
        }
        // The channel holds 0 and 1; of 2..=5 only the newest two wait.
        let got: Vec<i16> = std::iter::from_fn(|| rx.try_recv().ok())
            .flatten()
            .collect();
        assert_eq!(got, [0, 1]);
        // 6 arrives with 4 and 5 waiting: 4, the oldest, goes; 5 and 6 fit the channel now.
        assert!(outbox.push(vec![6]));
        let got: Vec<i16> = std::iter::from_fn(|| rx.try_recv().ok())
            .flatten()
            .collect();
        assert_eq!(got, [5, 6]);
        drop(rx);
        assert!(!outbox.push(vec![7]));
    }

    #[test]
    fn picks_exact_then_prefix() {
        let names = vec![
            "Microphone Array".to_owned(),
            "Mic".to_owned(),
            "USB Headset".to_owned(),
        ];
        assert_eq!(pick(&names, "Mic"), Some(1));
        assert_eq!(pick(&names, "usb"), Some(2));
        assert_eq!(pick(&names, "micro"), Some(0));
        assert_eq!(pick(&names, "Speakers"), None);
    }
}
