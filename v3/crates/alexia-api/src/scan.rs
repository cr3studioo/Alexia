// SPDX-License-Identifier: AGPL-3.0-only
//! (P7-37, EX-06) Scanned submissions: what a plugin folder that arrived from outside seems to
//! do, read before it can be enabled.
//!
//! A hint, not a sandbox (capabilities.md *Declared, not enforced*): the scan reads text and
//! looks for patterns, so it misses what is well hidden and flags what only looks alike.
//! Every sentence says "seems to"; none says a plugin is safe. Nothing is run and nothing is
//! fetched: `scan` is pure over the folder.

use std::collections::{BTreeSet, HashSet};
use std::io::Read;
use std::path::Path;

use serde_json::{json, Map, Value};

use crate::util::CORE;
use crate::Api;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Note,
    Warn,
    Block,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Finding {
    pub level: Level,
    /// Relative to the folder, `/`-separated.
    pub file: String,
    /// 1-based.
    pub line: Option<u32>,
    pub said: String,
}

/// The most files read; a folder holding more says so in a finding.
const MOST_FILES: usize = 5_000;
/// A bigger file is not read as text (its first bytes are still checked for a program).
const MOST_TEXT: u64 = 2 * 1024 * 1024;
/// A line with more letters and digits than this was not written to be read.
const LONGEST_LINE: usize = 2_000;

const SPAWN_CAP: &str = "proc.spawn";
const NET_CAPS: [&str; 2] = ["net.request", "net.download"];
/// The one variable a plugin is given on purpose.
const OWN_VAR: &str = "ALEXIA_PLUGIN_DIR";

/// Native programs by name; `MAGIC` finds them by their first bytes.
const NATIVE: [&str; 5] = ["exe", "dll", "node", "so", "dylib"];
/// PE, ELF, and Mach-O (both byte orders, 32 and 64 bit, and fat).
const MAGIC: [&[u8]; 7] = [
    b"MZ",
    b"\x7fELF",
    b"\xfe\xed\xfa\xce",
    b"\xfe\xed\xfa\xcf",
    b"\xce\xfa\xed\xfe",
    b"\xcf\xfa\xed\xfe",
    b"\xca\xfe\xba\xbe",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lang {
    Js,
    Py,
    Rs,
    Shell,
}

fn lang_of(ext: &str) -> Option<Lang> {
    Some(match ext {
        "js" | "mjs" | "cjs" | "ts" | "mts" | "cts" | "jsx" | "tsx" => Lang::Js,
        "py" => Lang::Py,
        "rs" => Lang::Rs,
        "sh" | "bash" | "zsh" | "ps1" | "bat" | "cmd" => Lang::Shell,
        _ => return None,
    })
}

/// How a pattern must sit in its line.
#[derive(Clone, Copy)]
enum At {
    /// Anywhere.
    Any,
    /// Not straight after a letter, digit or `_`.
    Word,
    /// As `Word`, and not after `.` either: a function of its own, not a method.
    Bare,
    /// Not after `::` (Rust's `thread::spawn(` starts no program).
    NotPath,
}

const SPAWNS: &[(&str, At)] = &[
    ("child_process", At::Any),
    ("spawn(", At::NotPath),
    ("spawnSync(", At::Word),
    ("execSync(", At::Word),
    ("execFile(", At::Word),
    ("execFileSync(", At::Word),
    ("subprocess", At::Word),
    ("os.system(", At::Word),
    ("os.popen(", At::Word),
    ("Command::new(", At::Any),
];
/// In Python `exec(` runs code, so it is in `EVALS_PY` instead.
const SPAWNS_NOT_PY: &[(&str, At)] = &[("exec(", At::Bare)];
const EVALS: &[(&str, At)] = &[
    ("eval(", At::Word),
    ("new Function(", At::Word),
    ("vm.runIn", At::Word),
];
const EVALS_PY: &[(&str, At)] = &[("exec(", At::Bare)];
const NETS: &[(&str, At)] = &[
    ("fetch(", At::Word),
    ("XMLHttpRequest", At::Word),
    ("WebSocket(", At::Word),
    ("axios", At::Word),
    ("'http'", At::Any),
    ("\"http\"", At::Any),
    ("'https'", At::Any),
    ("\"https\"", At::Any),
    ("node:http", At::Any),
    ("node:net", At::Any),
    ("'net'", At::Any),
    ("\"net\"", At::Any),
    ("http.", At::Bare),
    ("https.", At::Bare),
    ("net.", At::Bare),
    ("requests.", At::Bare),
    ("urllib", At::Word),
    ("reqwest", At::Word),
    ("socket.socket(", At::Word),
];
/// Reading the environment; `OWN_VAR` straight after is fine.
const ENVS: &[(&str, At)] = &[
    ("process.env", At::Word),
    ("os.environ", At::Word),
    ("os.getenv(", At::Word),
    ("env::var(", At::Any),
    ("env::vars(", At::Any),
    ("$env:", At::Any),
];
/// Something a write goes through; the line is then checked for a path outside the folder.
const WRITES: &[&str] = &[
    "writeFile",
    "appendFile",
    "createWriteStream",
    "copyFile",
    "fs::write(",
    "fs::copy(",
    "File::create(",
    "write_text(",
    "write_bytes(",
    "shutil.copy",
    "shutil.move",
];

/// Where `pat` first sits in `line` as `at` allows, as a char-safe byte offset.
fn seen(line: &str, pat: &str, at: At) -> Option<usize> {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    line.match_indices(pat).map(|(i, _)| i).find(|&i| {
        let before = &line[..i];
        let prev = before.chars().next_back();
        match at {
            At::Any => true,
            At::Word => prev.is_none_or(|c| !ident(c)),
            At::Bare => prev.is_none_or(|c| !ident(c) && c != '.'),
            At::NotPath => !before.ends_with(':') || !before[..before.len() - 1].ends_with(':'),
        }
    })
}

/// The first pattern of `list` in `line`.
fn first<'a>(line: &str, list: &[(&'a str, At)]) -> Option<&'a str> {
    list.iter()
        .find(|(p, at)| seen(line, p, *at).is_some())
        .map(|(p, _)| *p)
}

/// `importlib.import_module(` or `__import__(` with something other than a string literal.
fn computed_import(line: &str) -> Option<&'static str> {
    ["importlib.import_module(", "__import__("]
        .into_iter()
        .find(|pat| {
            line.match_indices(pat).any(|(i, _)| {
                let rest = line[i + pat.len()..].trim_start();
                !rest.starts_with(['"', '\'']) && !rest.is_empty()
            })
        })
}

/// An environment read that is not of `OWN_VAR`.
fn env_read<'a>(line: &str, list: &[(&'a str, At)]) -> Option<&'a str> {
    list.iter().map(|(p, at)| (*p, *at)).find_map(|(pat, at)| {
        let mut from = 0;
        while let Some(i) = seen(&line[from..], pat, at) {
            let end = from + i + pat.len();
            let rest = line[end..].trim_start_matches(|c: char| {
                matches!(c, '.' | '[' | '(' | '"' | '\'' | '`' | ' ' | '{')
            });
            let rest = rest
                .strip_prefix("get(")
                .map(|r| r.trim_start_matches(['"', '\'', '`', ' ']))
                .unwrap_or(rest);
            if !rest.starts_with(OWN_VAR) {
                return Some(pat);
            }
            from = end;
        }
        None
    })
}

/// A path outside the folder in a line that writes: `../`, `..\`, or a drive path such as
/// `D:\` (a letter, `:`, a slash, not straight after a letter or digit, so `https://` is not one).
fn outside_path(line: &str) -> Option<&'static str> {
    if line.contains("../") {
        return Some("../");
    }
    if line.contains("..\\") {
        return Some("..\\");
    }
    let b = line.as_bytes();
    (1..b.len().saturating_sub(1))
        .any(|i| {
            b[i] == b':'
                && b[i - 1].is_ascii_alphabetic()
                && matches!(b[i + 1], b'\\' | b'/')
                && (i < 2 || !b[i - 2].is_ascii_alphanumeric())
        })
        .then_some("a drive path")
}

fn is_python_write_open(line: &str) -> bool {
    line.contains("open(")
        && [", 'w", ", \"w", ", 'a", ", \"a", "mode="]
            .iter()
            .any(|m| line.contains(m))
}

/// What one walk learned.
#[derive(Default)]
struct Walk {
    found: Vec<Finding>,
    /// (rule, file) already reported: one finding per rule per file.
    told: HashSet<(&'static str, String)>,
    spawns: bool,
    nets: bool,
}

impl Walk {
    fn tell(
        &mut self,
        rule: &'static str,
        level: Level,
        file: &str,
        line: Option<u32>,
        said: String,
    ) {
        if self.told.insert((rule, file.to_owned())) {
            self.found.push(Finding {
                level,
                file: file.to_owned(),
                line,
                said,
            });
        }
    }
}

/// The manifest's declared capabilities and asset paths; nothing when it can't be read.
fn manifest(dir: &Path) -> (BTreeSet<String>, Vec<String>) {
    let m: Value = std::fs::read_to_string(dir.join("plugin.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    let caps = m["requires"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["cap"].as_str())
        .map(str::to_owned)
        .collect();
    let assets = m["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|a| a.replace('\\', "/").trim_end_matches('/').to_owned())
        .collect();
    (caps, assets)
}

/// Every regular file under `dir` (links are not followed), sorted, as (path, `/`-relative
/// name); at most `MOST_FILES`, and whether there were more.
fn files(dir: &Path) -> (Vec<(std::path::PathBuf, String)>, bool) {
    let mut out = vec![];
    let mut todo = vec![(dir.to_path_buf(), String::new())];
    while let Some((at, rel)) = todo.pop() {
        let Ok(read) = std::fs::read_dir(&at) else {
            continue;
        };
        let mut entries: Vec<_> = read.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let Ok(kind) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            if kind.is_dir() {
                todo.push((e.path(), rel));
            } else if kind.is_file() {
                if out.len() == MOST_FILES {
                    return (out, true);
                }
                out.push((e.path(), rel));
            }
        }
    }
    (out, false)
}

/// Reads the manifest and every text file ≤ 2 MiB under `dir`, at most 5 000 files, and says
/// what they seem to do (P7-37's rules). Nothing under `dir` is skipped: the manifest has no
/// way to mark a bundled `node_modules` as the registry's own, so it is read like the rest.
/// Block findings first.
pub fn scan(dir: &Path) -> Vec<Finding> {
    let (caps, assets) = manifest(dir);
    let spawn_ok = caps.contains(SPAWN_CAP);
    let net_ok = NET_CAPS.iter().any(|c| caps.contains(*c));
    let mut w = Walk::default();
    let (list, more) = files(dir);
    if more {
        w.tell(
            "many",
            Level::Warn,
            ".",
            None,
            "It holds more than 5 000 files; only the first 5 000 were read.".into(),
        );
    }
    for (path, rel) in &list {
        file(&mut w, path, rel, &assets, spawn_ok, net_ok);
    }
    for cap in &caps {
        let used = match cap.as_str() {
            SPAWN_CAP => w.spawns,
            c if NET_CAPS.contains(&c) => w.nets,
            // The others are asked of Alexia, not done in its own code: nothing to look for.
            _ => continue,
        };
        if !used {
            w.found.push(Finding {
                level: Level::Note,
                file: "plugin.json".into(),
                line: None,
                said: format!("It asks for {cap}, and nothing in its code seems to use it."),
            });
        }
    }
    let mut found = w.found;
    found.sort_by(|a, b| {
        b.level
            .cmp(&a.level)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });
    found
}

/// One file: is it a program, is it an install script, and what do its lines seem to do.
fn file(w: &mut Walk, path: &Path, rel: &str, assets: &[String], spawn_ok: bool, net_ok: bool) {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    let bytes = if meta.len() <= MOST_TEXT {
        std::fs::read(path).unwrap_or_default()
    } else {
        let mut head = [0u8; 4];
        let n = std::fs::File::open(path)
            .and_then(|mut f| f.read(&mut head))
            .unwrap_or(0);
        head[..n].to_vec()
    };
    if NATIVE.contains(&ext.as_str()) || MAGIC.iter().any(|m| bytes.starts_with(m)) {
        w.tell(
            "native",
            Level::Warn,
            rel,
            None,
            "It ships a native program; what that does can't be read here.".into(),
        );
        return;
    }
    if meta.len() > MOST_TEXT || bytes.contains(&0) {
        return;
    }
    let text = String::from_utf8_lossy(&bytes);
    if rel == "package.json" {
        install_scripts(w, &text);
    }
    let Some(lang) = lang_of(&ext) else { return };
    let minified_counts = matches!(ext.as_str(), "js" | "mjs" | "cjs" | "py")
        && !assets
            .iter()
            .any(|a| rel == a || rel.starts_with(&format!("{a}/")));
    for (i, line) in text.lines().enumerate() {
        let n = Some(u32::try_from(i + 1).unwrap_or(u32::MAX));
        if minified_counts
            && line.chars().filter(char::is_ascii_alphanumeric).count() > LONGEST_LINE
        {
            w.tell(
                "minified",
                Level::Block,
                rel,
                n,
                "A line here is over 2 000 characters of letters and digits: the code seems minified or obfuscated, so it can't be read.".into(),
            );
        }
        let spawn = first(line, SPAWNS).or_else(|| {
            (lang != Lang::Py)
                .then(|| first(line, SPAWNS_NOT_PY))
                .flatten()
        });
        if let Some(p) = spawn {
            w.spawns = true;
            if !spawn_ok {
                w.tell(
                    "spawn",
                    Level::Block,
                    rel,
                    n,
                    format!(
                        "It seems to start other programs (`{p}`) without asking for proc.spawn."
                    ),
                );
            }
        }
        let eval = first(line, EVALS)
            .or_else(|| (lang == Lang::Py).then(|| first(line, EVALS_PY)).flatten())
            .or_else(|| (lang == Lang::Py).then(|| computed_import(line)).flatten());
        if let Some(p) = eval {
            w.tell(
                "eval",
                Level::Block,
                rel,
                n,
                format!("It seems to run code it puts together while running (`{p}`); what that code does can't be read here."),
            );
        }
        let writes = WRITES.iter().any(|t| line.contains(t))
            || (lang == Lang::Py && is_python_write_open(line));
        if let Some(p) = writes.then(|| outside_path(line)).flatten() {
            w.tell(
                "outside",
                Level::Block,
                rel,
                n,
                format!("It seems to write outside its own folder ({p})."),
            );
        }
        if let Some(p) = first(line, NETS) {
            w.nets = true;
            if !net_ok {
                w.tell(
                    "net",
                    Level::Warn,
                    rel,
                    n,
                    format!("It seems to use the network (`{p}`) without asking for net.request or net.download."),
                );
            }
        }
        if let Some(p) = env_read(line, ENVS) {
            w.tell(
                "env",
                Level::Warn,
                rel,
                n,
                format!("It seems to read your environment variables (`{p}`), beyond the folder Alexia gives it."),
            );
        }
        let lower = line.to_ascii_lowercase();
        if let Some(p) = ["keytar", "keychain"]
            .into_iter()
            .find(|k| lower.contains(k))
        {
            w.tell(
                "keychain",
                Level::Warn,
                rel,
                n,
                format!(
                    "It seems to reach into the keychain (`{p}`), where your passwords are kept."
                ),
            );
        }
    }
}

/// `preinstall`, `install` or `postinstall` in the top `package.json`'s scripts.
fn install_scripts(w: &mut Walk, text: &str) {
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return;
    };
    for key in ["preinstall", "install", "postinstall"] {
        if v["scripts"].get(key).is_some() {
            w.tell(
                "install",
                Level::Block,
                "package.json",
                None,
                format!("It runs an install script (`{key}`) when its packages are installed."),
            );
        }
    }
}

// ---- for the routes ----

/// kv `_core` key: each installed plugin's findings from when it arrived, `{id: [Finding]}`.
const KEPT: &str = "scan_findings";

pub(crate) fn blocks(found: &[Finding]) -> usize {
    found.iter().filter(|f| f.level == Level::Block).count()
}

/// The answer to an install the scan stopped: pressing "Install anyway" sends `anyway: true`.
pub(crate) fn held(found: &[Finding]) -> Value {
    json!({
        "ok": false,
        "said": format!("{} problems; read them before installing.", found.len()),
        "findings": found,
        "confirm": true,
    })
}

/// Keeps `found` as `id`'s findings (none: forgets them). Logged, not returned: the plugin is
/// installed either way.
pub(crate) fn remember(api: &Api, id: &str, found: &[Finding]) {
    let store = &api.parts.store;
    let mut all = match store.kv_get(CORE, KEPT) {
        Ok(Some(Value::Object(m))) => m,
        Ok(_) => Map::new(),
        Err(e) => {
            tracing::warn!("the scan findings could not be read: {e}");
            return;
        }
    };
    if found.is_empty() {
        all.remove(id);
    } else {
        all.insert(id.to_owned(), json!(found));
    }
    if let Err(e) = store.kv_set(CORE, KEPT, &Value::Object(all)) {
        tracing::warn!("the scan findings could not be written: {e}");
    }
}

/// Each installed plugin's kept findings as rows of the plugins screen's `problems` list
/// (`{dir, reason}`, plus `plugin`, `level`, `file`, `line`).
pub(crate) fn problems(api: &Api) -> Vec<Value> {
    let Ok(Some(Value::Object(all))) = api.parts.store.kv_get(CORE, KEPT) else {
        return vec![];
    };
    let host = &api.parts.host;
    let mut out = vec![];
    for (id, found) in &all {
        let Some(dir) = host.plugin_dir(&alexia_mcp::PluginId(id.clone())) else {
            continue;
        };
        for f in found.as_array().into_iter().flatten() {
            let file = f["file"].as_str().unwrap_or_default();
            let at = f["line"]
                .as_u64()
                .map_or_else(|| file.to_owned(), |l| format!("{file}:{l}"));
            out.push(json!({
                "dir": dir.path.to_string_lossy(),
                "reason": format!("{id}: {at}: {}", f["said"].as_str().unwrap_or_default()),
                "plugin": id,
                "level": f["level"],
                "file": file,
                "line": f["line"],
            }));
        }
    }
    out
}
