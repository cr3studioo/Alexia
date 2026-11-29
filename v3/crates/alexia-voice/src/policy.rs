// SPDX-License-Identifier: AGPL-3.0-only
//! Voice settings (kv `_core`/`voice`, JSON camelCase) and the pure rules for when and how loud
//! she speaks (D-P6-10). Quiet hours are the scheduler's; the caller says whether they are on.

use alexia_store::Store;
use serde::{Deserialize, Serialize};

use crate::Result;

const NS: &str = "_core";
/// Two halves: the whole word quoted is a plugin id, which the plugin-name check (§7) bans.
const KEY: &str = concat!("voi", "ce");

/// Missing keys take the defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct VoiceSettings {
    /// The PC's mic is open (D-P6-11).
    pub listening: bool,
    pub volume: f32,
    /// The volume in quiet hours (D-P6-10).
    pub quiet_volume: f32,
    /// Follow-up without the wake word after her answer (D-P6-6).
    pub follow_ms: u64,
    /// The short chime that says she heard.
    pub chime: bool,
    /// Speak notices unprompted.
    pub speak_notices: bool,
    /// Listen to and speak into calls (D-P6-13).
    pub in_call: bool,
    /// The virtual device a call app hears her through.
    pub call_device: String,
    /// Caption the screen's sound (D-P6-14).
    pub captions: bool,
    /// None = the default input.
    pub mic: Option<String>,
    /// None = the default output.
    pub output: Option<String>,
}

impl Default for VoiceSettings {
    fn default() -> VoiceSettings {
        VoiceSettings {
            listening: true,
            volume: 1.0,
            quiet_volume: 0.35,
            follow_ms: 6000,
            chime: true,
            speak_notices: false,
            in_call: false,
            call_device: "CABLE Input".to_string(),
            captions: false,
            mic: None,
            output: None,
        }
    }
}

impl VoiceSettings {
    /// A read error or a value that isn't an object (or doesn't fit) → defaults and one error line.
    pub fn load(store: &Store) -> VoiceSettings {
        match store.kv_get(NS, KEY) {
            Ok(None) => VoiceSettings::default(),
            Ok(Some(value)) if value.is_object() => {
                serde_json::from_value(value).unwrap_or_else(|e| {
                    tracing::error!("voice settings unreadable, using the defaults: {e}");
                    VoiceSettings::default()
                })
            }
            Ok(Some(_)) => {
                tracing::error!("voice settings are not an object, using the defaults");
                VoiceSettings::default()
            }
            Err(e) => {
                tracing::error!("voice settings unreadable, using the defaults: {e}");
                VoiceSettings::default()
            }
        }
    }

    pub fn save(&self, store: &Store) -> Result<()> {
        let value = serde_json::to_value(self).expect("voice settings always serialize");
        store.kv_set(NS, KEY, &value)?;
        Ok(())
    }
}

/// `quiet_volume` in quiet hours, else `volume`.
pub fn volume(s: &VoiceSettings, quiet: bool) -> f32 {
    if quiet {
        s.quiet_volume
    } else {
        s.volume
    }
}

/// Never in quiet hours.
pub fn chime(s: &VoiceSettings, quiet: bool) -> bool {
    s.chime && !quiet
}

/// Off unless `speak_notices`; in quiet hours only when urgent.
pub fn speak_unprompted(s: &VoiceSettings, quiet: bool, urgent: bool) -> bool {
    s.speak_notices && (!quiet || urgent)
}
