// SPDX-License-Identifier: AGPL-3.0-only
//! Voice notes in and out (CH-05).

use alexia_core::OutFile;
use alexia_store::{Content, Part, Store};

use tokio_util::sync::CancellationToken;

use crate::{Inbound, Media};

const DEAF: &str =
    "[a voice note I couldn't listen to: nothing installed here turns speech into text]";
/// Longer replies go as text: a three-minute voice note is not a reply.
const SPEAK_MAX_CHARS: usize = 1_000;

/// The quoted transcript stays under a message's length limit.
const TRANSCRIPT_MAX_CHARS: usize = 3_500;

fn is_audio(mime: &str) -> bool {
    mime.starts_with("audio/")
}

fn append(content: &mut Content, text: &str) {
    match content {
        Content::Text(t) if t.is_empty() => *t = text.to_string(),
        Content::Text(t) => {
            t.push('\n');
            t.push_str(text);
        }
        Content::Parts(parts) => parts.push(Part::Text {
            text: text.to_string(),
        }),
    }
}

/// Turns voice notes in `inbound.files` into text appended to `content`, as if typed. The audio
/// files stay in `files` so `wants_voice` can see them. Also returns, in order, the text of each
/// note that was transcribed (not the DEAF placeholder).
pub(crate) async fn hear(
    media: &dyn Media,
    mut inbound: Inbound,
    cancel: &CancellationToken,
) -> (Inbound, Vec<String>) {
    let mut heard = Vec::new();
    for file in inbound.files.iter().filter(|f| is_audio(&f.mime)) {
        let text = match media.transcribe(file, cancel.child_token()).await {
            Ok(Some(t)) => {
                heard.push(t.clone());
                t
            }
            Ok(None) => DEAF.to_string(),
            Err(e) => {
                tracing::warn!(file = %file.name, "voice: transcribe failed: {e}");
                DEAF.to_string()
            }
        };
        append(&mut inbound.content, &text);
    }
    (inbound, heard)
}

/// kv `_core`/`voice_transcripts`: absent or anything but `false` = on. A read error is on.
pub(crate) fn transcripts_on(store: &Store) -> bool {
    match store.kv_get("_core", "voice_transcripts") {
        Ok(v) => v.and_then(|v| v.as_bool()) != Some(false),
        Err(e) => {
            tracing::error!("voice: voice_transcripts: {e}");
            true
        }
    }
}

/// "🗒 " then each line of `transcript` as a Markdown quote ("> …"); at most 3500 chars, cut at
/// a word with "…".
pub(crate) fn transcript_text(transcript: &str) -> String {
    let mut body = transcript.trim().to_string();
    // The prefix and the "> " of the first line take 4 chars; later lines add 2 each, so cut the
    // source a little short and re-check the built text.
    let mut keep = TRANSCRIPT_MAX_CHARS;
    loop {
        let text = quote(&body);
        if text.chars().count() <= TRANSCRIPT_MAX_CHARS {
            return text;
        }
        let overhead = text.chars().count() - body.chars().count();
        keep = keep
            .min(TRANSCRIPT_MAX_CHARS.saturating_sub(overhead))
            .saturating_sub(1);
        body = cut_at_word(&body, keep);
    }
}

fn quote(body: &str) -> String {
    let mut out = String::from("🗒 ");
    for (i, line) in body.lines().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str("> ");
        out.push_str(line);
    }
    out
}

/// At most `max` chars of `s` including the final "…", cut at a word when there is one.
fn cut_at_word(s: &str, max: usize) -> String {
    let head: String = s.chars().take(max.saturating_sub(1)).collect();
    let head = match head.rfind(char::is_whitespace) {
        Some(i) if i > 0 => &head[..i],
        _ => &head,
    };
    format!("{}…", head.trim_end())
}

/// Whether to answer `inbound` with a voice note: kv `_core/voice_replies`, default "mirror".
pub(crate) fn wants_voice(store: &Store, inbound: &Inbound) -> bool {
    let setting = match store.kv_get("_core", "voice_replies") {
        Ok(v) => v,
        Err(e) => {
            tracing::error!("voice: voice_replies: {e}");
            None
        }
    };
    match setting
        .as_ref()
        .and_then(|v| v.as_str())
        .unwrap_or("mirror")
    {
        "always" => true,
        "never" => false,
        _ => inbound.files.iter().any(|f| is_audio(&f.mime)),
    }
}

/// The reply as an `audio/ogg` voice note, or `None` (then text is sent).
pub(crate) async fn speak(
    media: &dyn Media,
    text: &str,
    cancel: &CancellationToken,
) -> Option<OutFile> {
    if text.chars().count() > SPEAK_MAX_CHARS {
        return None;
    }
    match media.speak(text, cancel.child_token()).await {
        Ok(Some(f)) if f.mime == "audio/ogg" => Some(f),
        Ok(Some(f)) => {
            tracing::warn!(mime = %f.mime, "voice: speech is not audio/ogg; sending text");
            None
        }
        Ok(None) => None,
        Err(e) => {
            tracing::warn!("voice: speak failed: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_transcript_is_one_quote() {
        assert_eq!(transcript_text("buy milk"), "🗒 > buy milk");
    }

    #[test]
    fn every_line_is_quoted() {
        assert_eq!(transcript_text("one\ntwo"), "🗒 > one\n> two");
    }

    #[test]
    fn long_transcript_is_cut_at_a_word() {
        let long = "word ".repeat(2_000);
        let t = transcript_text(&long);
        assert!(t.chars().count() <= 3_500, "{}", t.chars().count());
        assert!(t.ends_with("word…"), "{}", &t[t.len() - 20..]);
    }

    #[test]
    fn transcripts_default_on_and_false_turns_off() {
        let store = Store::open_in_memory().unwrap();
        assert!(transcripts_on(&store));
        store
            .kv_set("_core", "voice_transcripts", &serde_json::json!(false))
            .unwrap();
        assert!(!transcripts_on(&store));
        store
            .kv_set("_core", "voice_transcripts", &serde_json::json!("nope"))
            .unwrap();
        assert!(transcripts_on(&store));
    }
}
