// SPDX-License-Identifier: AGPL-3.0-only
//! Automations (EX-07): everything that runs on its own, in one list, behind the window gate.
//! Jobs and watches are the scheduler's rows; hooks are P7-38's (`scripts.rs`). There is no
//! per-item pause: the scheduler has one global pause, which the list reports.

use std::sync::Arc;

use alexia_core::JobId;
use alexia_scheduler::follow::Follow;
use alexia_scheduler::{Job, Trigger};
use alexia_store::{now_ms, Store};
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router};
use chrono::{Local, TimeZone};
use serde_json::{json, Value};

use crate::gate::Sent;
use crate::{json as answer, Api};

/// A row's title, in characters.
const TITLE: usize = 120;

pub(crate) fn routes() -> Router<Arc<Api>> {
    Router::new()
        .route("/api/automations", get(list))
        .route("/api/automations/{kind}/{id}", post(act))
}

/// The first line only: a hook's job carries its payload further down.
fn title_of(prompt: &str) -> String {
    let words = match Follow::of(prompt) {
        Some(f) => format!("{}: {}", f.kind.as_str().replace('_', "-"), f.what),
        None => prompt.to_owned(),
    };
    let line = words.trim().lines().next().unwrap_or("");
    line.chars().take(TITLE).collect()
}

fn when_of(trigger: &Trigger) -> String {
    const DAYS: [&str; 7] = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    match trigger {
        Trigger::At { at } => match Local.timestamp_millis_opt(*at).single() {
            Some(t) => t.format("once, %-d %b at %H:%M").to_string(),
            None => "once".into(),
        },
        Trigger::Every { period_ms, .. } => format!("every {} min", (period_ms / 60_000).max(1)),
        Trigger::Daily { hour, minute } => format!("every day at {hour:02}:{minute:02}"),
        Trigger::Weekly {
            weekday,
            hour,
            minute,
        } => {
            let day = DAYS.get(usize::from(*weekday).wrapping_sub(1));
            format!("every {} at {hour:02}:{minute:02}", day.unwrap_or(&"week"))
        }
        Trigger::Watch { cap, every_ms, .. } => format!(
            "when {cap} changes, checked every {} min",
            (every_ms / 60_000).max(1)
        ),
    }
}

fn kind_of(job: &Job) -> &'static str {
    match job.trigger {
        Trigger::Watch { .. } => "watch",
        _ => "job",
    }
}

/// The job's newest recorded run.
fn last_run(store: &Store, id: i64) -> alexia_store::Result<Value> {
    store.transaction(|tx| {
        let mut st = tx.prepare(
            "SELECT at, outcome FROM job_runs WHERE job_id = ?1 ORDER BY id DESC LIMIT 1",
        )?;
        let mut rows = st.query_map([id], |r| {
            Ok(json!({ "at": r.get::<_, i64>(0)?, "outcome": r.get::<_, String>(1)? }))
        })?;
        Ok(rows.next().transpose()?.unwrap_or(Value::Null))
    })
}

fn items(api: &Api) -> Result<Vec<Value>, String> {
    let store = &api.parts.store;
    let mut out = Vec::new();
    for job in api.parts.scheduler.jobs().map_err(|e| e.to_string())? {
        out.push(json!({
            "kind": kind_of(&job),
            "id": job.id.0.to_string(),
            "title": title_of(&job.prompt),
            "when": when_of(&job.trigger),
            "next": job.next_at,
            "last": last_run(store, job.id.0).map_err(|e| e.to_string())?,
        }));
    }
    for hook in Api::hooks(store)? {
        let name = hook["name"].as_str().unwrap_or("");
        let last = match hook["lastAt"].as_i64() {
            Some(at) => json!({ "at": at, "outcome": "called" }),
            None => Value::Null,
        };
        out.push(json!({
            "kind": "hook",
            "id": name,
            "title": format!("{name}: {}", title_of(hook["prompt"].as_str().unwrap_or(""))),
            "when": "when it is called",
            "next": null,
            "last": last,
        }));
    }
    Ok(out)
}

async fn list(State(api): State<Arc<Api>>) -> Response {
    match items(&api) {
        Ok(items) => answer::ok(json!({ "items": items, "paused": api.parts.scheduler.paused() })),
        Err(e) => answer::said(500, &e),
    }
}

/// `{"action":"run_now"|"delete"}`; the gate asks for `confirm` on a delete.
async fn act(
    State(api): State<Arc<Api>>,
    Path((kind, id)): Path<(String, String)>,
    Extension(Sent(sent)): Extension<Sent>,
) -> Response {
    let action = sent.get("action").and_then(Value::as_str).unwrap_or("");
    if kind == "hook" {
        if action != "delete" {
            return answer::said(400, "A hook can only be deleted here.");
        }
        return match Api::remove_hook(&api.parts.store, &id) {
            Ok(()) => answer::ok(json!({ "ok": true })),
            Err(e) => answer::said(404, &e),
        };
    }
    let scheduler = &api.parts.scheduler;
    let jobs = match scheduler.jobs() {
        Ok(j) => j,
        Err(e) => return answer::said(500, &e.to_string()),
    };
    let found = id.parse().ok().and_then(|n| {
        jobs.into_iter()
            .find(|j| j.id == JobId(n) && kind_of(j) == kind)
    });
    let Some(job) = found else {
        return answer::said(404, "There is nothing like that to act on.");
    };
    match action {
        "run_now" => {
            let at = now_ms() + 1_000;
            match scheduler.add(Trigger::At { at }, &job.prompt, job.urgency, job.origin) {
                Ok(new) => answer::ok(json!({ "ok": true, "job": new.0 })),
                Err(e) => answer::said(500, &e.to_string()),
            }
        }
        "delete" => match scheduler.cancel(job.id) {
            Ok(_) => answer::ok(json!({ "ok": true })),
            Err(e) => answer::said(500, &e.to_string()),
        },
        _ => answer::said(400, "action is run_now or delete."),
    }
}
