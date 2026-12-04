// SPDX-License-Identifier: AGPL-3.0-only
//! (V3-6, D-P6-1) Moving sound: microphones and speakers on this computer, PCM on the wire, the
//! engine socket, and the pure rules for when and how loud she speaks. No module interprets audio.

pub mod device;
pub mod engine;
pub mod pcm;
pub mod policy;
pub mod speak;
pub mod turns;

pub use alexia_store::Ms;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("There's no microphone or speaker called {0}.")]
    NoDevice(String),
    #[error("This computer can't do that with sound: {0}")]
    Unsupported(String),
    #[error("The sound system failed: {0}")]
    Audio(String),
    #[error("The speech engine isn't answering.")]
    Engine,
    #[error("The speech engine refused the connection.")]
    Refused,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Store(#[from] alexia_store::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
