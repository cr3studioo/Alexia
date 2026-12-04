// SPDX-License-Identifier: AGPL-3.0-only
//! P7-52: the desktop app's first start brings a v2 user's data into the hub (INTERFACES §6,
//! "first start"). v2's folder is only read: its database is imported from a copy in
//! `<hub>/cache/v2-import/`, so the importer's WAL checkpoint touches the copy alone.

use std::path::{Path, PathBuf};

use alexia_gateway::channels;
use alexia_store::import::{import_v2, import_v2_files, ImportReport};
use alexia_store::{now_ms, secrets, Layout, Store};

/// The env var the desktop shell sets to v2's absolute data folder.
pub const V2_DATA_ENV: &str = "ALEXIA_V2_DATA";
/// kv `_core`/`v2_import`: the last attempt's outcome.
pub const KV_KEY: &str = "v2_import";
/// v2's database files, copied in this order; the last two only when present.
const DB_FILES: [&str; 3] = ["alexia.db", "alexia.db-wal", "alexia.db-shm"];

/// What a successful import brought over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brought {
    pub sessions: u64,
    pub keys: usize,
    /// One plain sentence per part that was not brought over (keys, files).
    pub missed: Vec<String>,
}

impl Brought {
    /// What the owner is told.
    pub fn said(&self) -> String {
        let mut s = format!(
            "I brought over your conversations, memory and plugins from the earlier Alexia ({} conversations, {} keys).",
            self.sessions, self.keys
        );
        for m in &self.missed {
            s.push(' ');
            s.push_str(m);
        }
        s.push_str(" Its folder is left as it was.");
        s
    }
}

/// `ALEXIA_V2_DATA` when it is an absolute path; a relative one is ignored with a warning.
pub fn v2_folder() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os(V2_DATA_ENV)?);
    if p.is_absolute() {
        Some(p)
    } else {
        tracing::warn!("{V2_DATA_ENV} is not an absolute path; nothing is imported");
        None
    }
}

/// v2's vault blob into v3's store, no names but v3's: `secret import-v2`'s work, also the
/// first start's. `expected` only fills `not_in_v2`.
pub fn import_secrets(
    blob: &[u8],
    expected: &[(String, String)],
    overwrite: bool,
) -> alexia_store::Result<secrets::V2Report> {
    let vault = secrets::V2Vault::parse(blob)?;
    Ok(secrets::import_v2(
        &vault,
        channels::v2_secret_names(),
        expected,
        overwrite,
    ))
}

/// The error text as a clause: no trailing full stop, so it fits inside a sentence.
fn clause(e: impl std::fmt::Display) -> String {
    e.to_string().trim_end().trim_end_matches('.').to_owned()
}

/// `None` when there is nothing to do: no `alexia.db` in `v2`, a conversation and no import,
/// or an import kv `_core`/`v2_import` already records. An `imports` row with no record is an
/// attempt that stopped after the database half: its files and keys are done again.
/// Otherwise imports, records kv `_core`/`v2_import`, and returns what to tell the owner.
/// `Err` is that sentence; the store is then left as it was. A file-copy error is not
/// recorded, so the next start copies the files again.
pub fn import(
    store: &Store,
    layout: &Layout,
    v2: &Path,
    vault: impl FnOnce() -> alexia_store::Result<Option<Vec<u8>>>,
) -> Option<Result<Brought, String>> {
    if !v2.join("alexia.db").is_file() {
        return None;
    }
    let state = store.transaction(|tx| {
        Ok(tx.query_row(
            "SELECT (SELECT report FROM imports ORDER BY id DESC LIMIT 1), \
             EXISTS (SELECT 1 FROM sessions)",
            [],
            |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, bool>(1)?)),
        )?)
    });
    let half_done = match state {
        Ok((None, false)) => None,
        Ok((None, true)) => return None,
        Ok((Some(report), _)) => match store.kv_get("_core", KV_KEY) {
            Ok(None) => Some(report),
            Ok(Some(_)) => return None,
            Err(e) => {
                tracing::warn!("could not read the v2 import's record: {e}");
                return None;
            }
        },
        Err(e) => {
            tracing::warn!("could not tell whether the hub already has data: {e}");
            return None;
        }
    };

    let out = match half_done {
        Some(report) => serde_json::from_str::<ImportReport>(&report)
            .map(|r| sessions(&r))
            .map_err(alexia_store::Error::from),
        None => {
            let copy = layout.cache().join("v2-import");
            let out = import_db(store, layout, v2, &copy);
            // The copy is ours alone; a failure to remove it only leaves a cache folder behind.
            if let Err(e) = std::fs::remove_dir_all(&copy) {
                tracing::warn!("the copy of v2's database was not removed: {e}");
            }
            out
        }
    };
    let mut files_ok = true;
    let out = out.map(|sessions| {
        let mut missed = Vec::new();
        if let Err(e) = import_v2_files(v2, layout) {
            files_ok = false;
            missed.push(format!(
                "Some of its plugins' files were not copied: {}.",
                clause(e)
            ));
        }
        let keys = match vault().and_then(|b| b.map(|b| import_secrets(&b, &[], false)).transpose())
        {
            Ok(None) => 0,
            Ok(Some(r)) => {
                if !r.failed.is_empty() {
                    missed.push(format!("{} keys could not be saved.", r.failed.len()));
                }
                r.copied.len()
            }
            Err(e) => {
                missed.push(format!("Your keys were not brought over: {}.", clause(e)));
                0
            }
        };
        Brought {
            sessions,
            keys,
            missed,
        }
    });
    let out = out.map_err(|e| {
        format!(
            "I couldn't bring over your earlier Alexia's data: {}. It is still in {}, untouched.",
            clause(e),
            v2.display()
        )
    });
    let (ok, sessions, keys, said) = match &out {
        Ok(b) => (true, b.sessions, b.keys, b.said()),
        Err(s) => (false, 0, 0, s.clone()),
    };
    let record = serde_json::json!({
        "at": now_ms(), "ok": ok, "sessions": sessions, "keys": keys, "said": said,
    });
    if !files_ok {
        tracing::warn!("v2's plugin files were not all copied; the next start tries again");
    } else if let Err(e) = store.kv_set("_core", KV_KEY, &record) {
        tracing::warn!("the v2 import was not recorded: {e}");
    }
    if ok {
        tracing::info!(sessions, keys, "v2's data was imported");
    } else {
        tracing::warn!("v2's data was not imported");
    }
    Some(out)
}

/// v2's database files into `copy`, then the importer on the copy. Returns the sessions count.
fn import_db(store: &Store, layout: &Layout, v2: &Path, copy: &Path) -> alexia_store::Result<u64> {
    // A copy left by an attempt that died half way is stale.
    let _ = std::fs::remove_dir_all(copy);
    std::fs::create_dir_all(copy)?;
    for name in DB_FILES {
        let from = v2.join(name);
        if from.is_file() {
            std::fs::copy(&from, copy.join(name))?;
        }
    }
    // Empty plugin folders with v2's names: the importer reads plugin ids from them.
    for dir in ["plugins", "extensions"] {
        let Ok(entries) = std::fs::read_dir(v2.join(dir)) else {
            continue;
        };
        for e in entries.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                std::fs::create_dir_all(copy.join(dir).join(e.file_name()))?;
            }
        }
    }
    Ok(sessions(&import_v2(store, copy, layout)?))
}

/// The sessions count in an import's report.
fn sessions(report: &ImportReport) -> u64 {
    report
        .rows
        .iter()
        .find(|(t, _)| t == "sessions")
        .map_or(0, |(_, n)| *n)
}
