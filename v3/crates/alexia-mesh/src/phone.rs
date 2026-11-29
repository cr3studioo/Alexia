// SPDX-License-Identifier: AGPL-3.0-only
//! The phone's wire: what the iPhone and its hub say on the phone link (PHONE_PATH, D-P5-2).
//!
//! One JSON object per line, tagged by `"t"`, field names in camelCase. The tags are, phone →
//! hub ([`PhoneUp`]): `hello`, `say`, `button`, `answer`, `stop`, `presence`, `sense`; hub →
//! phone ([`PhoneDown`]): `history`, `notices`, `draft`, `reply`, `notice`, `ask`, `took`, `run`,
//! `status`. `apps/ios/AlexiaKit/Sources/AlexiaKit/Wire.swift` copies them exactly.

use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::Ms;

/// Limits both ends enforce.
pub const SAY_FILES_MAX: usize = 4;
/// Raw bytes, all files of one Say together (base64 is 4/3 of it, under the link's 16 MiB line).
pub const SAY_BYTES_MAX: usize = 8 * 1024 * 1024;
pub const SENSE_ITEMS_MAX: usize = 500;
/// The longest `Say.text`, in chars.
const TEXT_MAX: usize = 16_384;

/// Phone → hub. One JSON object per line, tagged by "t".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum PhoneUp {
    /// The first line. `after`: the newest message id the phone holds (0 = none). `noticesSince`: Unix ms.
    Hello {
        after: i64,
        notices_since: Ms,
        app_version: String,
    },
    /// The owner wrote: in the app, the share sheet, a Shortcut, a notification's reply. `id` is the
    /// phone's own UUID; the hub takes each id once.
    Say {
        id: String,
        text: String,
        #[serde(default)]
        files: Vec<PhoneFile>,
        #[serde(default)]
        reply_to: Option<String>,
    },
    /// A notice's button (`n:<notice id>:<verb>`, the gateway's own data), pressed in the app or on a notification.
    Button { id: String, data: String },
    /// The answer to a `PhoneDown::Ask`.
    Answer { ask: String, yes: bool },
    /// Stop the answer being written.
    Stop,
    /// The app came to the front (`idleMs: 0`) or left it (`idleMs` large); `locked` from protected-data state.
    Presence { idle_ms: u64, locked: bool },
    /// A batch for one capability (only `location.record`, `photos.index` are taken, P5-08).
    /// `id` is the phone's UUID for the batch; the hub answers `Took { id }` once the batch is
    /// kept (or can never be), so the phone drops it only then.
    Sense {
        id: String,
        cap: String,
        items: Vec<serde_json::Value>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneFile {
    pub name: String,
    pub mime: String,
    /// base64
    pub data: String,
}

/// Hub → phone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum PhoneDown {
    /// After Hello: the owner's conversation's messages newer than `after`, oldest first, at most 100.
    History {
        session: i64,
        messages: Vec<PhoneMessage>,
    },
    /// After Hello: notices touched since `noticesSince`, newest first, at most 50.
    Notices { items: Vec<PhoneNotice> },
    /// The answer as it is written; `None` clears it.
    Draft { text: Option<String> },
    /// A finished reply, or (same `id`) its replacement.
    Reply {
        id: String,
        text: String,
        #[serde(default)]
        files: Vec<PhoneFile>,
    },
    /// Something said unprompted, while the phone is connected.
    Notice { notice: PhoneNotice },
    /// A yes/no question (an approval). Answer with `PhoneUp::Answer`.
    Ask { ask: String, text: String },
    /// The hub took the `Say`, `Button` or `Sense` with this id (a turn now, kept, or a duplicate).
    Took { id: String },
    /// A run in the owner's conversation (Live Activity, P5-19).
    Run {
        run: String,
        state: RunState,
        step: u32,
        summary: String,
    },
    /// For the widget (P5-19).
    Status { status: PhoneStatus },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneMessage {
    pub id: i64,
    /// "user" | "assistant"
    pub role: String,
    pub text: String,
    pub at: Ms,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneNotice {
    pub id: Option<i64>,
    pub text: String,
    /// low|normal|high|urgent
    pub urgency: String,
    pub at: Ms,
    #[serde(default)]
    pub buttons: Vec<PhoneButton>,
    #[serde(default)]
    pub seen: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneButton {
    pub label: String,
    pub data: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunState {
    Started,
    Step,
    Done,
    Stopped,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneStatus {
    pub running: u32,
    pub next: Option<String>,
    pub unread: u32,
    pub last_reply: Option<String>,
    pub at: Ms,
}

/// One line, without its `\n`.
pub fn encode<T: Serialize>(line: &T) -> String {
    serde_json::to_string(line).expect("the phone's wire types always serialize")
}

/// A phone's line, or `None` for anything malformed or over a limit above.
pub fn parse_up(line: &str) -> Option<PhoneUp> {
    let up: PhoneUp = serde_json::from_str(line).ok()?;
    match &up {
        PhoneUp::Say { text, files, .. } => {
            if text.chars().count() > TEXT_MAX || files.len() > SAY_FILES_MAX {
                return None;
            }
            let mut bytes = 0;
            for file in files {
                bytes += base64::engine::general_purpose::STANDARD
                    .decode(&file.data)
                    .ok()?
                    .len();
                if bytes > SAY_BYTES_MAX {
                    return None;
                }
            }
        }
        PhoneUp::Sense { items, .. } if items.len() > SENSE_ITEMS_MAX => return None,
        _ => {}
    }
    Some(up)
}

/// A hub's line, or `None` for anything malformed.
pub fn parse_down(line: &str) -> Option<PhoneDown> {
    serde_json::from_str(line).ok()
}
