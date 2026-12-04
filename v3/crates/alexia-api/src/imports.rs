// SPDX-License-Identifier: AGPL-3.0-only
//! (P7-37, EX-09) One-click MCP import: the MCP servers the owner already set up for Claude
//! Desktop, Claude Code, Cursor or VS Code, listed, and the chosen ones added as unreviewed
//! servers (`McpHost::add_server_with_env`).
//!
//! The config files are only read, never written. An environment value goes from the file
//! straight to the keychain: no response, log line or database row carries one, only names.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use axum::{Extension, Router};
use serde_json::{json, Value};

use crate::gate::Sent;
use crate::util::persist_enabled;
use crate::{json, Api};

pub(crate) fn routes() -> Router<Arc<Api>> {
    Router::new().route("/api/imports/mcp", get(list).post(pick))
}

/// One server another app is set up with.
pub(crate) struct Found {
    /// "Claude Desktop", "Claude Code", "Cursor" or "VS Code".
    pub from: &'static str,
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    /// Names and values. The values are never serialised.
    pub env: Vec<(String, String)>,
    /// False for a server reached by URL (`url`, `sse`, `http`): not supported yet.
    pub stdio: bool,
}

impl Found {
    /// The id it is added under: its name, lowercased, every run of other characters one `-`.
    fn id(&self) -> String {
        let mut id = String::new();
        for c in self.name.chars() {
            if c.is_ascii_alphanumeric() {
                id.push(c.to_ascii_lowercase());
            } else if !id.is_empty() && !id.ends_with('-') {
                id.push('-');
            }
        }
        let id = id.trim_end_matches('-');
        // An id starts with a letter.
        if id.starts_with(|c: char| c.is_ascii_lowercase()) {
            id.to_owned()
        } else {
            format!("mcp-{id}").trim_end_matches('-').to_owned()
        }
    }
}

/// The home folder: `USERPROFILE` on Windows, `HOME` elsewhere.
fn home_dir() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Where apps keep their settings: `%APPDATA%` on Windows, `~/Library/Application Support` on
/// macOS, `~/.config` elsewhere.
// shortcut: `XDG_CONFIG_HOME` is not read on Linux; read it if someone keeps their configs there.
fn config_dir(home: Option<&Path>) -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home.map(|h| h.join("Library").join("Application Support"))
    } else {
        home.map(|h| h.join(".config"))
    }
}

/// A config file as JSON; a missing or unreadable file (VS Code allows comments, which this
/// does not read) is nothing.
fn read(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str(&text) {
        Ok(v) => Some(v),
        Err(e) => {
            tracing::info!(
                "{} is not plain JSON, so it is skipped: {e}",
                path.display()
            );
            None
        }
    }
}

/// One entry of an `mcpServers` / `servers` map.
fn entry(from: &'static str, name: &str, v: &Value) -> Option<Found> {
    let o = v.as_object()?;
    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
    if let Some(command) = o.get("command").and_then(Value::as_str) {
        return Some(Found {
            from,
            name: name.to_owned(),
            command: command.to_owned(),
            args: o
                .get("args")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(text).collect())
                .unwrap_or_default(),
            env: o
                .get("env")
                .and_then(Value::as_object)
                .map(|m| m.iter().map(|(k, v)| (k.clone(), text(v))).collect())
                .unwrap_or_default(),
            stdio: true,
        });
    }
    let remote = o.contains_key("url")
        || matches!(
            o.get("type").and_then(Value::as_str),
            Some("sse" | "http" | "streamable-http")
        );
    remote.then(|| Found {
        from,
        name: name.to_owned(),
        command: String::new(),
        args: vec![],
        env: vec![],
        stdio: false,
    })
}

fn servers_in(from: &'static str, map: Option<&Value>, out: &mut Vec<Found>) {
    for (name, v) in map.and_then(Value::as_object).into_iter().flatten() {
        // The first of a name from one app wins: Claude Code may list one per project.
        if out.iter().any(|f| f.from == from && f.name == *name) {
            continue;
        }
        if let Some(f) = entry(from, name, v) {
            out.push(f);
        }
    }
}

/// The config files read (each optional, read-only): Claude Desktop
/// `%APPDATA%\Claude\claude_desktop_config.json` (macOS `~/Library/Application Support/Claude/…`);
/// Claude Code `~/.claude.json` (`mcpServers`, top-level and per-project); Cursor
/// `~/.cursor/mcp.json`; VS Code `%APPDATA%\Code\User\mcp.json` (`servers`). Paths from env
/// vars and `home_dir`, joined with `Path::join` (§0 rule 4). Only stdio servers
/// (`command` + `args`); `url`/`sse` servers are listed as "not supported yet".
pub(crate) fn found() -> Vec<Found> {
    let home = home_dir();
    let config = config_dir(home.as_deref());
    let mut out = vec![];
    if let Some(v) = config
        .as_ref()
        .and_then(|c| read(&c.join("Claude").join("claude_desktop_config.json")))
    {
        servers_in("Claude Desktop", v.get("mcpServers"), &mut out);
    }
    if let Some(v) = home.as_ref().and_then(|h| read(&h.join(".claude.json"))) {
        servers_in("Claude Code", v.get("mcpServers"), &mut out);
        for project in v
            .get("projects")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|m| m.values())
        {
            servers_in("Claude Code", project.get("mcpServers"), &mut out);
        }
    }
    if let Some(v) = home
        .as_ref()
        .and_then(|h| read(&h.join(".cursor").join("mcp.json")))
    {
        servers_in("Cursor", v.get("mcpServers"), &mut out);
    }
    if let Some(v) = config
        .as_ref()
        .and_then(|c| read(&c.join("Code").join("User").join("mcp.json")))
    {
        servers_in("VS Code", v.get("servers"), &mut out);
    }
    out
}

/// Whether Alexia already hosts it: the same command and arguments, or its id taken.
fn already(api: &Api, f: &Found) -> bool {
    let id = f.id();
    let host = &api.parts.host;
    host.servers()
        .iter()
        .any(|s| s.id == id || (f.stdio && s.run == f.command && s.args == f.args))
        || host
            .plugins()
            .iter()
            .any(|p| p.id == alexia_mcp::PluginId(id.clone()))
}

// ---- GET /api/imports/mcp ----

async fn list(State(api): State<Arc<Api>>) -> Response {
    let rows: Vec<Value> = found()
        .iter()
        .map(|f| {
            let mut row = json!({
                "from": f.from,
                "name": f.name,
                "command": f.command,
                "args": f.args,
                "envNames": f.env.iter().map(|(k, _)| k).collect::<Vec<_>>(),
                "already": already(&api, f),
                "supported": f.stdio,
            });
            if !f.stdio {
                row["said"] = json!("Servers reached over the network are not supported yet.");
            }
            row
        })
        .collect();
    json::ok(json!({ "found": rows }))
}

// ---- POST /api/imports/mcp {"pick":[{"from","name"}]} ----

async fn pick(State(api): State<Arc<Api>>, Extension(Sent(sent)): Extension<Sent>) -> Response {
    let picks: Vec<(String, String)> = sent
        .get("pick")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            Some((
                p.get("from")?.as_str()?.to_owned(),
                p.get("name")?.as_str()?.to_owned(),
            ))
        })
        .collect();
    if picks.is_empty() {
        return json::ok(
            json!({ "ok": false, "added": [], "said": "Choose a server to add first." }),
        );
    }
    let all = found();
    let host = &api.parts.host;
    let mut added = vec![];
    let mut refused = vec![];
    for (from, name) in &picks {
        let Some(f) = all
            .iter()
            .find(|f| f.from == from.as_str() && f.name == *name)
        else {
            refused.push(format!("{name} is no longer set up in {from}."));
            continue;
        };
        if !f.stdio {
            refused.push(format!(
                "{name} is reached over the network, and that is not supported yet."
            ));
            continue;
        }
        match host
            .add_server_with_env(&f.id(), &f.name, &f.command, &f.args, &f.env)
            .await
        {
            Ok(id) => added.push(id.0),
            Err(e) => refused.push(format!("{name}: {e}")),
        }
    }
    if !added.is_empty() {
        if let Err(e) = persist_enabled(&api) {
            tracing::warn!("the enabled list could not be written: {e}");
        }
    }
    let mut said = vec![];
    if !added.is_empty() {
        said.push(format!(
            "Added {}. Nobody has reviewed them, so every one of their tools will be asked about until you say otherwise.",
            added.join(", ")
        ));
    }
    said.extend(refused.iter().cloned());
    json::ok(json!({
        "ok": refused.is_empty(),
        "added": added,
        "said": said.join(" "),
    }))
}
