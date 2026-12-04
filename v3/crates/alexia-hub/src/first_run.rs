// SPDX-License-Identifier: AGPL-3.0-only
//! P7-52: the desktop app's first start brings a v2 user's data into the hub (INTERFACES §6,
//! "first start"). v2's folder is only read: its database is imported from a copy in
//! `<hub>/cache/v2-import/`, so the importer's WAL checkpoint touches the copy alone.

use std::path::{Path, PathBuf};

use alexia_gateway::channels;
use alexia_store::import::{import_v2, import_v2_files};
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

/// `None` when there is nothing to do: no `alexia.db` in `v2`, or the hub already has an
/// import or a conversation. Otherwise imports, records kv `_core`/`v2_import`, and returns
/// what to tell the owner. `Err` is that sentence; the store is then left as it was.
pub fn import(
    store: &Store,
    layout: &Layout,
    v2: &Path,
    vault: impl FnOnce() -> alexia_store::Result<Option<Vec<u8>>>,
) -> Option<Result<Brought, String>> {
    if !v2.join("alexia.db").is_file() {
        return None;
    }
    let taken = store.transaction(|tx| {
        Ok(tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM imports) OR EXISTS (SELECT 1 FROM sessions)",
            [],
            |r| r.get::<_, bool>(0),
        )?)
    });
    match taken {
        Ok(false) => {}
        Ok(true) => return None,
        Err(e) => {
            tracing::warn!("could not tell whether the hub already has data: {e}");
            return None;
        }
    }

    let copy = layout.cache().join("v2-import");
    let out = import_db(store, layout, v2, &copy);
    // The copy is ours alone; a failure to remove it only leaves a cache folder behind.
    if let Err(e) = std::fs::remove_dir_all(&copy) {
        tracing::warn!("the copy of v2's database was not removed: {e}");
    }
    let out = out.map(|sessions| {
        let mut missed = Vec::new();
        if let Err(e) = import_v2_files(v2, layout) {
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
    if let Err(e) = store.kv_set("_core", KV_KEY, &record) {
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
    let report = import_v2(store, copy, layout)?;
    Ok(report
        .rows
        .iter()
        .find(|(t, _)| t == "sessions")
        .map_or(0, |(_, n)| *n))
}
