// SPDX-License-Identifier: AGPL-3.0-only
//! A reply as it is written, cut into sentences to speak. Stub: P6-05 replaces this file.

/// The longest sentence sent to the engine, in chars.
pub const SENTENCE_MAX: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    /// New sentences to speak.
    Say(Vec<String>),
    /// The text changed under what was spoken: stop, then speak these.
    Restarted(Vec<String>),
}

#[derive(Default)]
pub struct Sentences {
    _private: (),
}

impl Sentences {
    pub fn new() -> Sentences {
        unimplemented!("P6-05")
    }

    pub fn draft(&mut self, _text: &str) -> Next {
        unimplemented!("P6-05")
    }

    pub fn finish(&mut self, _text: &str) -> Next {
        unimplemented!("P6-05")
    }
}

/// Markdown as words to say.
pub fn speakable(_markdown: &str) -> String {
    unimplemented!("P6-05")
}
