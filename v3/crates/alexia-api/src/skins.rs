// SPDX-License-Identifier: AGPL-3.0-only
//! Skins (P7-36, EX-05): a small JSON file of colours, fonts, corner radii and orb colours.
//! Skins are data, never code: only the custom properties in `ALLOWED`, each with a value
//! checked against its kind, ever reach the CSS. Kept as `<data>/skins/<id>.json`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::gate::Sent;
use crate::util::{self, CORE};
use crate::{json as answer, Api};

const LIMIT: usize = 32 * 1024;

#[derive(Clone, Copy)]
enum Kind {
    Colour,
    Length,
    Font,
}

/// The custom properties of `packages/ui/app.css` a skin may set. `--ground` (a `url`) and
/// the shadows are left out on purpose.
const ALLOWED: &[(&str, Kind)] = &[
    ("--surface", Kind::Colour),
    ("--surface-raised", Kind::Colour),
    ("--surface-sunken", Kind::Colour),
    ("--ink", Kind::Colour),
    ("--ink-quiet", Kind::Colour),
    ("--ink-faint", Kind::Colour),
    ("--line", Kind::Colour),
    ("--line-strong", Kind::Colour),
    ("--accent", Kind::Colour),
    ("--on-accent", Kind::Colour),
    ("--focus", Kind::Colour),
    ("--caution", Kind::Colour),
    ("--danger", Kind::Colour),
    ("--chosen", Kind::Colour),
    ("--chosen-wash", Kind::Colour),
    ("--wash", Kind::Colour),
    ("--accent-wash", Kind::Colour),
    ("--glass-edge", Kind::Colour),
    ("--glass-fill", Kind::Colour),
    ("--glass-shine", Kind::Colour),
    ("--track-sunk", Kind::Colour),
    ("--serif", Kind::Font),
    ("--mono", Kind::Font),
    ("--radius-sm", Kind::Length),
    ("--radius-md", Kind::Length),
    ("--radius-lg", Kind::Length),
    ("--radius-full", Kind::Length),
];

/// `Mood`'s names as it serialises them.
const MOODS: &[&str] = &[
    "calm",
    "thinking",
    "listening",
    "speaking",
    "happy",
    "concerned",
    "sleepy",
    "playful",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skin {
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub vars: BTreeMap<String, String>,
    #[serde(default)]
    pub orb: BTreeMap<String, String>,
}

/// The skin in `text`, or one sentence saying why it is refused.
pub fn validate(text: &str) -> Result<Skin, String> {
    if text.len() > LIMIT {
        return Err("That skin is larger than 32 KiB.".into());
    }
    let skin: Skin =
        serde_json::from_str(text).map_err(|e| format!("That is not a skin file: {e}."))?;
    let short = |s: &str| !s.trim().is_empty() && s.chars().count() <= 80;
    if !short(&skin.name) || slug(&skin.name).is_empty() {
        return Err(
            "A skin needs a \"name\" of up to 80 characters, with a letter or digit.".into(),
        );
    }
    if !short(&skin.version) {
        return Err("A skin needs a \"version\" of up to 80 characters.".into());
    }
    if skin
        .author
        .as_deref()
        .is_some_and(|a| a.chars().count() > 80)
    {
        return Err("The \"author\" is longer than 80 characters.".into());
    }
    for (key, value) in &skin.vars {
        let Some((_, kind)) = ALLOWED.iter().find(|(k, _)| k == key) else {
            return Err(format!("A skin may not set \"{key}\"."));
        };
        let good = match kind {
            Kind::Colour => colour(value),
            Kind::Length => length(value),
            Kind::Font => font(value),
        };
        if !good {
            return Err(format!("The value of \"{key}\" is not allowed."));
        }
    }
    for (mood, value) in &skin.orb {
        if !MOODS.contains(&mood.as_str()) {
            return Err(format!("The orb has no mood \"{mood}\"."));
        }
        if !colour(value) {
            return Err(format!("The orb colour for \"{mood}\" is not allowed."));
        }
    }
    Ok(skin)
}

/// Digits with at most one dot, optionally signed: no `inf`, `nan` or exponents.
fn number(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    s.chars().any(|c| c.is_ascii_digit())
        && s.chars().all(|c| c.is_ascii_digit() || c == '.')
        && s.matches('.').count() <= 1
}

fn colour(v: &str) -> bool {
    if let Some(hex) = v.strip_prefix('#') {
        return matches!(hex.len(), 3 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    let Some(inner) = ["rgba(", "rgb(", "hsla(", "hsl("]
        .iter()
        .find_map(|f| v.strip_prefix(f))
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return false;
    };
    let parts: Vec<&str> = inner
        .split([' ', ',', '/'])
        .filter(|p| !p.is_empty())
        .collect();
    matches!(parts.len(), 3 | 4)
        && parts
            .iter()
            .all(|p| number(p.strip_suffix('%').unwrap_or(p)))
}

/// `0`, up to `48px`, or up to `3rem` (the same size).
fn length(v: &str) -> bool {
    let within =
        |n: &str, most: f64| number(n) && n.parse::<f64>().is_ok_and(|x| (0.0..=most).contains(&x));
    if v == "0" {
        true
    } else if let Some(n) = v.strip_suffix("rem") {
        within(n, 3.0)
    } else {
        v.strip_suffix("px").is_some_and(|n| within(n, 48.0))
    }
}

/// A font stack. Quotes must pair up, or an open string would swallow the rules after it.
fn font(v: &str) -> bool {
    let mut open = None;
    for c in v.chars() {
        match c {
            '"' | '\'' if open == Some(c) => open = None,
            '"' | '\'' if open.is_none() => open = Some(c),
            '"' | '\'' | ' ' | ',' | '-' => {}
            c if c.is_ascii_alphanumeric() => {}
            _ => return false,
        }
    }
    open.is_none() && !v.trim().is_empty() && v.len() <= 200
}

/// The id a skin's name gives: `a-z`, `0-9` and single hyphens, so it cannot leave the folder.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(64);
    out.trim_end_matches('-').to_owned()
}

fn css(skin: &Skin) -> String {
    let mut out = String::new();
    if !skin.vars.is_empty() {
        // Twice `:root`: as specific as app.css's dark-theme blocks, and later, so it wins.
        out.push_str(":root:root{");
        for (k, v) in &skin.vars {
            out.push_str(&format!("{k}:{v};"));
        }
        out.push_str("}\n");
    }
    for (mood, v) in &skin.orb {
        out.push_str(&format!(".orb[data-mood={mood}]{{--orb:{v}}}\n"));
    }
    out
}

fn folder(api: &Api) -> PathBuf {
    api.parts.layout.root.join("skins")
}

/// The file for `id`, only when `id` is a slug.
fn file(api: &Api, id: &str) -> Option<PathBuf> {
    (!id.is_empty() && slug(id) == id).then(|| folder(api).join(format!("{id}.json")))
}

/// Read and checked again: the file may have been edited by hand since it was installed.
fn load(api: &Api, id: &str) -> Option<Skin> {
    let text = std::fs::read_to_string(file(api, id)?).ok()?;
    validate(&text).ok()
}

fn active(api: &Api) -> Option<String> {
    util::kv(api, "skin")?.as_str().map(str::to_owned)
}

/// Writes kv `_core`/`skin` and answers.
fn keep_active(api: &Api, id: Option<&str>) -> Response {
    if let Err(e) = api.parts.store.kv_set(CORE, "skin", &json!(id)) {
        tracing::warn!("_core.skin could not be written: {e}");
        return answer::said(500, "That could not be saved.");
    }
    answer::ok(json!({ "ok": true }))
}

pub(crate) fn routes() -> Router<Arc<Api>> {
    Router::new()
        .route("/api/skins", get(list))
        .route("/api/skins/install", post(install))
        .route("/api/skins/use", post(choose))
        .route("/api/skins/remove", post(remove))
        .route("/api/skins/active.css", get(stylesheet))
}

async fn list(State(api): State<Arc<Api>>) -> Response {
    let mut ids: Vec<String> = std::fs::read_dir(folder(&api))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_suffix(".json")
                .map(str::to_owned)
        })
        .collect();
    ids.sort();
    let skins: Vec<Value> = ids
        .iter()
        .filter_map(|id| {
            load(&api, id).map(
                |s| json!({ "id": id, "name": s.name, "version": s.version, "author": s.author }),
            )
        })
        .collect();
    answer::ok(json!({ "skins": skins, "active": active(&api) }))
}

async fn install(State(api): State<Arc<Api>>, Extension(Sent(sent)): Extension<Sent>) -> Response {
    let Some(text) = sent.get("text").and_then(Value::as_str) else {
        return answer::said(400, "Send the skin file's contents as \"text\".");
    };
    let skin = match validate(text) {
        Ok(s) => s,
        Err(why) => return answer::said(400, &why),
    };
    let id = slug(&skin.name);
    let Some(path) = file(&api, &id) else {
        return answer::said(400, "That skin's name cannot be used.");
    };
    let written = std::fs::create_dir_all(folder(&api)).and_then(|()| std::fs::write(path, text));
    if let Err(e) = written {
        tracing::warn!("skin {id} could not be written: {e}");
        return answer::said(500, "That skin could not be saved.");
    }
    answer::ok(json!({ "ok": true, "id": id }))
}

async fn choose(State(api): State<Arc<Api>>, Extension(Sent(sent)): Extension<Sent>) -> Response {
    let id = match sent.get("id") {
        Some(Value::Null) => None,
        Some(Value::String(id)) if load(&api, id).is_some() => Some(id.as_str()),
        _ => return answer::said(404, "There is no such skin."),
    };
    keep_active(&api, id)
}

async fn remove(State(api): State<Arc<Api>>, Extension(Sent(sent)): Extension<Sent>) -> Response {
    let id = sent.get("id").and_then(Value::as_str).unwrap_or("");
    let Some(path) = file(&api, id).filter(|p| p.is_file()) else {
        return answer::said(404, "There is no such skin.");
    };
    if let Err(e) = std::fs::remove_file(path) {
        tracing::warn!("skin {id} could not be removed: {e}");
        return answer::said(500, "That skin could not be removed.");
    }
    if active(&api).as_deref() == Some(id) {
        return keep_active(&api, None);
    }
    answer::ok(json!({ "ok": true }))
}

async fn stylesheet(State(api): State<Arc<Api>>) -> Response {
    let body = active(&api)
        .and_then(|id| load(&api, &id))
        .map(|s| css(&s))
        .unwrap_or_default();
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}
