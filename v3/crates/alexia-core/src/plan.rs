// SPDX-License-Identifier: AGPL-3.0-only
//! (P7-04, RS-08, D-P7-7) Plan first: before a task-lane owner turn runs, one cheap step asks
//! for a short numbered plan. A big plan is shown and asked about; a small one goes on as
//! context. This module is the setting, the parse and the words; the agent does the asking.

use alexia_store::Store;
use serde::{Deserialize, Serialize};

/// When a task gets a plan first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlanFirst {
    /// Never (unless the owner types `/plan <task>`).
    Off,
    /// Always planned; asked only when the plan has three steps or more.
    Big,
    /// Always planned and always asked.
    Always,
}

/// kv `_core`/`plan_first`.
const KEY: &str = "plan_first";
/// The most steps a plan keeps.
const MOST_STEPS: usize = 12;
/// The most characters one step keeps.
const STEP_MAX: usize = 200;

/// The system prompt of the plan step.
pub const SYSTEM: &str =
    "Write a short numbered plan (at most 8 steps) for the task. No preamble.";

/// What is said when the owner says no to the plan.
pub const CHANGE: &str = "Tell me what to change, and I'll plan again.";

/// kv `_core`/`plan_first`: "off" | "big" | "always"; absent or unreadable = Big.
pub fn plan_first(store: &Store) -> PlanFirst {
    store
        .kv_get("_core", KEY)
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or(PlanFirst::Big)
}

pub fn set_plan_first(store: &Store, mode: PlanFirst) -> crate::Result<()> {
    store.kv_set("_core", KEY, &serde_json::json!(mode))?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// 1..=12 steps, each at most 200 characters.
    pub steps: Vec<String>,
}

impl Plan {
    /// "1. …\n2. …" numbered lines.
    pub fn numbered(&self) -> String {
        self.steps
            .iter()
            .enumerate()
            .map(|(i, s)| format!("{}. {s}", i + 1))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Parses a model's numbered (`1.`, `1)`) or bulleted (`-`, `*`, `•`) list; other lines
    /// (a preamble the model added anyway) are left out. None if it has no step.
    pub fn parse(text: &str) -> Option<Plan> {
        let steps: Vec<String> = text
            .lines()
            .filter_map(step_of)
            .map(|s| s.chars().take(STEP_MAX).collect::<String>())
            .take(MOST_STEPS)
            .collect();
        (!steps.is_empty()).then_some(Plan { steps })
    }
}

/// The step a list line holds, without its number or bullet and without markdown bold.
fn step_of(line: &str) -> Option<String> {
    let line = line.trim();
    let rest = if let Some(r) = line.strip_prefix(['-', '*', '•']) {
        r
    } else {
        let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits == 0 || digits > 2 {
            return None;
        }
        line[digits..].strip_prefix(['.', ')'])?
    };
    // "1.5 kg" or "-3" is not a list line: a marker is followed by a space.
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let step = rest.trim().trim_matches('*').trim();
    (!step.is_empty()).then(|| step.to_owned())
}

/// The question shown to the owner.
pub fn question(plan: &Plan) -> String {
    format!("Here's my plan:\n\n{}\n\nGo ahead?", plan.numbered())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_numbers_and_bullets() {
        let p = Plan::parse("Sure, here it is:\n1. Find the file\n2) Read it\n\nThat's all.")
            .unwrap();
        assert_eq!(p.steps, ["Find the file", "Read it"]);
        let p = Plan::parse("- one\n* **two**\n• three").unwrap();
        assert_eq!(p.numbered(), "1. one\n2. two\n3. three");
        assert_eq!(Plan::parse("I'll just do it."), None);
        assert_eq!(Plan::parse("1.5 kg of flour\n-3 degrees"), None);
        assert_eq!(Plan::parse(""), None);
    }

    #[test]
    fn caps_steps_and_length() {
        let many: String = (1..=20).map(|i| format!("{i}. step {i}\n")).collect();
        assert_eq!(Plan::parse(&many).unwrap().steps.len(), 12);
        let long = format!("1. {}", "x".repeat(500));
        assert_eq!(Plan::parse(&long).unwrap().steps[0].chars().count(), 200);
    }

    #[test]
    fn question_words() {
        let p = Plan {
            steps: vec!["a".into(), "b".into()],
        };
        assert_eq!(question(&p), "Here's my plan:\n\n1. a\n2. b\n\nGo ahead?");
    }
}
