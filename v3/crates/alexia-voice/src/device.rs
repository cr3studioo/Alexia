// SPDX-License-Identifier: AGPL-3.0-only
//! Microphones and speakers on this computer (cpal). Stub: P6-04 replaces this file.

use tokio::sync::mpsc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub input: bool,
    pub output: bool,
    pub default_input: bool,
    pub default_output: bool,
}

pub fn devices() -> Vec<DeviceInfo> {
    unimplemented!("P6-04")
}

pub struct Mic {
    _private: (),
}

impl Mic {
    /// 20 ms frames at RATE, mono. `name` None = the default input.
    pub fn open(_name: Option<&str>) -> crate::Result<(Mic, mpsc::Receiver<Vec<i16>>)> {
        unimplemented!("P6-04")
    }

    /// What an output device plays (Windows WASAPI loopback). Err(Unsupported) elsewhere.
    pub fn loopback(_output: Option<&str>) -> crate::Result<(Mic, mpsc::Receiver<Vec<i16>>)> {
        unimplemented!("P6-04")
    }
}

pub struct Speaker {
    _private: (),
}

impl Speaker {
    /// The receiver yields each id once its queued sound has finished playing (or was stopped).
    pub fn open(_name: Option<&str>) -> crate::Result<(Speaker, mpsc::UnboundedReceiver<String>)> {
        unimplemented!("P6-04")
    }

    /// Queue `pcm` (at `rate`) under `id`; ids play mixed together. Never blocks.
    pub fn play(&self, _id: &str, _pcm: &[i16], _rate: u32, _volume: f32) {
        unimplemented!("P6-04")
    }

    /// Drop the queue of `id`, or of every id, within one 20 ms period.
    pub fn stop(&self, _id: Option<&str>) {
        unimplemented!("P6-04")
    }

    pub fn playing(&self) -> bool {
        unimplemented!("P6-04")
    }
}
