// SPDX-License-Identifier: AGPL-3.0-only
//! (P7-04, PE-04) Reads the room: one line for the system prompt on how the owner seems right
//! now, from cheap signals only. It describes; it never repeats the owner's words.

use alexia_store::{Ms, Store};
use serde_json::Value;

/// The signals one run is read from. The agent fills it; [`room`] is pure.
#[derive(Clone, Debug, Default)]
pub struct Room {
    pub local_hour: u8,
    /// Inside `_core`/`proactive`.quiet ([`quiet_now`]).
    pub quiet_now: bool,
    /// A game holds the GPU (`LocalJobs::paused`).
    pub gaming: bool,
    /// kv `_core`/`voice_settings`.inCall == true ([`in_call`]).
    pub in_call: bool,
    /// The turn came in on the `speech` channel.
    pub spoken: bool,
    /// The owner's last ≤ 3 messages in this session, newest last.
    pub recent: Vec<String>,
    /// Runs stopped in the last hour ([`stops_since`]).
    pub stops_last_hour: u32,
}

const GAME: &str = "They're in a game: keep it to a line or two.";
const CALL: &str = "They're in a call: answer in one short sentence.";
const SPOKEN: &str = "This will be spoken: no lists, no links, short sentences.";
const LATE: &str = "It's late for them: be brief and calm.";
const HURRY: &str = "They seem in a hurry: lead with the answer.";
const STOPPED: &str = "They stopped you twice this hour: shorter, and check before long work.";
/// A message this short, every time, reads as hurried.
const SHORT: usize = 25;
const HURRIED_WORDS: &[&str] = &["asap", "urgent", "hned", "!!"];
/// The most clauses the line joins.
const MOST: usize = 2;

/// One sentence for the system prompt, or None when nothing stands out. The first two rules
/// that hold, in order: game, call, spoken, late, hurry, stopped.
pub fn room(r: &Room) -> Option<String> {
    let hurried = !r.recent.is_empty()
        && (r.recent.iter().all(|m| m.trim().chars().count() <= SHORT)
            || r.recent.iter().any(|m| {
                let low = m.to_lowercase();
                HURRIED_WORDS.iter().any(|w| low.contains(w))
            }));
    let clauses: Vec<&str> = [
        (r.gaming, GAME),
        (r.in_call, CALL),
        (r.spoken, SPOKEN),
        (r.local_hour <= 5 || r.quiet_now, LATE),
        (hurried, HURRY),
        (r.stops_last_hour >= 2, STOPPED),
    ]
    .into_iter()
    .filter_map(|(holds, said)| holds.then_some(said))
    .take(MOST)
    .collect();
    (!clauses.is_empty()).then(|| clauses.join(" "))
}

/// Whether `(hour, minute)` is inside the owner's quiet hours: kv `_core`/`proactive`.quiet,
/// read as plain JSON `{from: [h, m], to: [h, m]}` (wrapping midnight when from > to; from ==
/// to is none). Absent or unreadable is not quiet.
pub fn quiet_now(store: &Store, now: (u8, u8)) -> bool {
    let Some(quiet) = store
        .kv_get("_core", "proactive")
        .ok()
        .flatten()
        .and_then(|v| v.get("quiet").cloned())
    else {
        return false;
    };
    let at = |k: &str| -> Option<(u8, u8)> { serde_json::from_value(quiet.get(k)?.clone()).ok() };
    let (Some(from), Some(to)) = (at("from"), at("to")) else {
        return false;
    };
    if from == to {
        false
    } else if from < to {
        from <= now && now < to
    } else {
        now >= from || now < to
    }
}

/// kv `_core`/`voice_settings`.inCall == true. Absent or unreadable is not in a call.
pub fn in_call(store: &Store) -> bool {
    store
        .kv_get("_core", "voice_settings")
        .ok()
        .flatten()
        .and_then(|v| v.get("inCall").and_then(Value::as_bool))
        .unwrap_or(false)
}

/// How many of the newest runs (trace rows) ended stopped at or after `since`.
pub fn stops_since(store: &Store, since: Ms) -> u32 {
    store
        .runs(50)
        .unwrap_or_default()
        .iter()
        .filter(|(_, at, body)| {
            body["ended"].as_str() == Some("stopped")
                && body["until"].as_i64().unwrap_or(*at) >= since
        })
        .count() as u32
}
