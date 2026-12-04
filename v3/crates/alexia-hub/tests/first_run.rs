// SPDX-License-Identifier: AGPL-3.0-only
//! P7-52: the desktop app's first start imports a v2 data folder without changing it.

// The binary's own module, compiled into this test (a bin crate has no library to import).
#[allow(dead_code)]
#[path = "../src/first_run.rs"]
mod first_run;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use alexia_store::{secrets, Layout, Store};
use first_run::Brought;

const V2_MIGRATIONS: &str = include_str!("../../alexia-store/tests/fixtures/v2_migrations.sql");

/// A hub data folder and a v2 data folder, fresh per test.
struct Env {
    hub: Layout,
    store: Store,
    v2: PathBuf,
}

fn env(name: &str) -> Env {
    std::env::set_var(secrets::MEMORY_BACKEND_ENV, "1");
    let root = std::env::temp_dir().join(format!("alexia-first-run-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let hub = Layout::new(root.join("hub"));
    std::fs::create_dir_all(&hub.root).unwrap();
    let store = Store::open(&hub.db()).unwrap();
    let v2 = root.join("v2");
    std::fs::create_dir_all(&v2).unwrap();
    Env { hub, store, v2 }
}

/// v2's database with one conversation, left in WAL mode with its writes still in
/// `alexia.db-wal` (the connection stays open, as a running v2's would), plus one plugin's
/// own file and one installed plugin.
fn v2_data(v2: &Path, plugin: &str) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(v2.join("alexia.db")).unwrap();
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;")
        .unwrap();
    conn.execute_batch(V2_MIGRATIONS).unwrap();
    conn.execute_batch(
        "INSERT INTO sessions (id, title, created_at, updated_at) VALUES (1, 't', 1, 2);
         INSERT INTO messages (id, session_id, role, model, body, at)
           VALUES (1, 1, 'user', NULL, '{\"content\":\"hi\"}', 1);",
    )
    .unwrap();
    let own = v2.join("plugins").join(plugin);
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("notes.txt"), "v2 notes").unwrap();
    let ext = v2.join("extensions").join(plugin);
    std::fs::create_dir_all(&ext).unwrap();
    std::fs::write(ext.join("plugin.json"), "{}").unwrap();
    conn
}

/// v2's Credential Manager blob: UTF-16LE JSON.
fn blob(secrets: &[(&str, &str)]) -> Vec<u8> {
    let map: serde_json::Map<String, serde_json::Value> = secrets
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).into()))
        .collect();
    let json = serde_json::json!({ "secrets": map }).to_string();
    json.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn imports(store: &Store) -> i64 {
    store
        .transaction(|tx| Ok(tx.query_row("SELECT COUNT(*) FROM imports", [], |r| r.get(0))?))
        .unwrap()
}

fn copy_dir(e: &Env) -> PathBuf {
    e.hub.cache().join("v2-import")
}

/// Every file under `dir`: its bytes and modified time.
fn snapshot(dir: &Path, out: &mut BTreeMap<PathBuf, (Vec<u8>, SystemTime)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            snapshot(&path, out);
        } else {
            let modified = entry.metadata().unwrap().modified().unwrap();
            out.insert(path.clone(), (std::fs::read(&path).unwrap(), modified));
        }
    }
}

#[test]
fn imports_once_into_an_empty_hub() {
    let e = env("once");
    let _v2 = v2_data(&e.v2, "fr-once");
    let vault = blob(&[("fr-once.token", "a-value"), ("fr-once.other", "b-value")]);

    let got = first_run::import(&e.store, &e.hub, &e.v2, || Ok(Some(vault)));
    let brought = got.expect("an import").expect("it succeeds");
    assert_eq!(
        brought,
        Brought {
            sessions: 1,
            keys: 2,
            missed: vec![]
        }
    );
    assert_eq!(
        brought.said(),
        "I brought over your conversations, memory and plugins from the earlier Alexia \
         (1 conversations, 2 keys). Its folder is left as it was."
    );
    assert_eq!(e.store.sessions().unwrap().len(), 1);
    assert_eq!(imports(&e.store), 1);
    assert_eq!(
        secrets::get("fr-once", "token").unwrap().as_deref(),
        Some("a-value")
    );
    assert_eq!(
        secrets::get("fr-once", "other").unwrap().as_deref(),
        Some("b-value")
    );
    assert_eq!(
        std::fs::read_to_string(e.hub.own_dir("fr-once").join("notes.txt")).unwrap(),
        "v2 notes"
    );
    assert!(e
        .hub
        .extensions()
        .join("fr-once")
        .join("plugin.json")
        .is_file());
    assert!(!copy_dir(&e).exists(), "the copy is removed");
    let record = e.store.kv_get("_core", first_run::KV_KEY).unwrap().unwrap();
    assert_eq!(record["ok"], true);
    assert_eq!(record["sessions"], 1);
    assert_eq!(record["keys"], 2);
    assert_eq!(record["said"], brought.said());
    assert!(record["at"].as_i64().unwrap() > 0);
    assert!(!record.to_string().contains("a-value"));

    // The next start has nothing to do.
    let again = first_run::import(&e.store, &e.hub, &e.v2, || {
        panic!("the vault is not read again")
    });
    assert!(again.is_none());
    assert_eq!(imports(&e.store), 1);
}

#[test]
fn v2_folder_is_unchanged() {
    let e = env("unchanged");
    let _v2 = v2_data(&e.v2, "fr-unchanged");
    let mut before = BTreeMap::new();
    snapshot(&e.v2, &mut before);
    let wal = e.v2.join("alexia.db-wal");
    assert!(
        before.get(&wal).is_some_and(|(bytes, _)| !bytes.is_empty()),
        "the fixture keeps its writes in the WAL"
    );
    // Modified times must be able to move between the snapshots.
    std::thread::sleep(std::time::Duration::from_millis(50));

    let vault = blob(&[("fr-unchanged.token", "v")]);
    let got = first_run::import(&e.store, &e.hub, &e.v2, || Ok(Some(vault)));
    assert!(matches!(got, Some(Ok(_))), "{got:?}");
    assert_eq!(
        e.store.sessions().unwrap().len(),
        1,
        "the WAL's rows came over"
    );

    let mut after = BTreeMap::new();
    snapshot(&e.v2, &mut after);
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        after.keys().collect::<Vec<_>>()
    );
    for (path, (bytes, modified)) in &before {
        let (b, m) = &after[path];
        assert!(b == bytes, "{} changed", path.display());
        assert_eq!(m, modified, "{} was written", path.display());
    }
}

#[test]
fn hub_with_data_is_left_alone() {
    let e = env("taken");
    let _v2 = v2_data(&e.v2, "fr-taken");
    e.store.create_session(Some("the hub's own")).unwrap();

    let got = first_run::import(&e.store, &e.hub, &e.v2, || panic!("the vault is not read"));
    assert!(got.is_none());
    assert_eq!(e.store.sessions().unwrap().len(), 1);
    assert_eq!(imports(&e.store), 0);
    assert!(e
        .store
        .kv_get("_core", first_run::KV_KEY)
        .unwrap()
        .is_none());
    assert!(!e.hub.own_dir("fr-taken").exists());
    assert!(!copy_dir(&e).exists());
}

#[test]
fn no_v2_folder_is_nothing() {
    let e = env("none");
    let missing = e.v2.join("not-there");
    let got = first_run::import(&e.store, &e.hub, &missing, || {
        panic!("the vault is not read")
    });
    assert!(got.is_none());
    // A folder without a database is nothing too.
    let got = first_run::import(&e.store, &e.hub, &e.v2, || panic!("the vault is not read"));
    assert!(got.is_none());
    assert!(e
        .store
        .kv_get("_core", first_run::KV_KEY)
        .unwrap()
        .is_none());
}

#[test]
fn broken_v2_fails_and_says_why() {
    let e = env("broken");
    std::fs::write(e.v2.join("alexia.db"), vec![0x5a; 8192]).unwrap();

    let got = first_run::import(&e.store, &e.hub, &e.v2, || {
        panic!("no keys without the data")
    });
    let said = got.expect("an attempt").expect_err("it fails");
    assert!(
        said.starts_with("I couldn't bring over your earlier Alexia's data: "),
        "{said}"
    );
    assert!(
        said.ends_with(&format!(". It is still in {}, untouched.", e.v2.display())),
        "{said}"
    );
    assert!(!said.contains(".."), "{said}");
    assert!(e.store.sessions().unwrap().is_empty());
    assert_eq!(imports(&e.store), 0);
    assert!(!copy_dir(&e).exists(), "the copy is removed");
    let record = e.store.kv_get("_core", first_run::KV_KEY).unwrap().unwrap();
    assert_eq!(record["ok"], false);
    assert_eq!(record["said"], said);
    assert_eq!(
        std::fs::read(e.v2.join("alexia.db")).unwrap(),
        vec![0x5a; 8192]
    );
}

#[test]
fn secrets_failure_does_not_undo_data() {
    let e = env("vault-fails");
    let _v2 = v2_data(&e.v2, "fr-vault");

    let got = first_run::import(&e.store, &e.hub, &e.v2, || {
        Err(alexia_store::Error::Keychain(
            "The v2 keychain entry could not be read.".into(),
        ))
    });
    let brought = got.expect("an import").expect("the data is in");
    assert_eq!(brought.sessions, 1);
    assert_eq!(brought.keys, 0);
    assert_eq!(
        brought.said(),
        "I brought over your conversations, memory and plugins from the earlier Alexia \
         (1 conversations, 0 keys). Your keys were not brought over: The v2 keychain entry \
         could not be read. Its folder is left as it was."
    );
    assert_eq!(e.store.sessions().unwrap().len(), 1);
    assert_eq!(imports(&e.store), 1);
    let record = e.store.kv_get("_core", first_run::KV_KEY).unwrap().unwrap();
    assert_eq!(record["ok"], true);
    assert_eq!(record["keys"], 0);
}

#[test]
fn half_done_import_is_finished_on_the_next_start() {
    let e = env("half");
    let _v2 = v2_data(&e.v2, "fr-half");
    // The database half committed from a copy, then the hub stopped: no files, keys or record.
    let half = e.v2.parent().unwrap().join("half");
    std::fs::create_dir_all(&half).unwrap();
    for name in ["alexia.db", "alexia.db-wal", "alexia.db-shm"] {
        if e.v2.join(name).is_file() {
            std::fs::copy(e.v2.join(name), half.join(name)).unwrap();
        }
    }
    alexia_store::import::import_v2(&e.store, &half, &e.hub).unwrap();
    assert_eq!(imports(&e.store), 1);
    assert!(!e.hub.own_dir("fr-half").exists());

    let vault = blob(&[("fr-half.token", "h-value")]);
    let got = first_run::import(&e.store, &e.hub, &e.v2, || Ok(Some(vault)));
    let brought = got.expect("the rest is done").expect("it succeeds");
    assert_eq!(
        brought,
        Brought {
            sessions: 1,
            keys: 1,
            missed: vec![]
        }
    );
    assert_eq!(imports(&e.store), 1, "the database half is not done twice");
    assert_eq!(e.store.sessions().unwrap().len(), 1);
    assert_eq!(
        secrets::get("fr-half", "token").unwrap().as_deref(),
        Some("h-value")
    );
    assert!(e.hub.own_dir("fr-half").join("notes.txt").is_file());
    let record = e.store.kv_get("_core", first_run::KV_KEY).unwrap().unwrap();
    assert_eq!(record["ok"], true);
    assert_eq!(record["said"], brought.said());

    let again = first_run::import(&e.store, &e.hub, &e.v2, || {
        panic!("the vault is not read again")
    });
    assert!(again.is_none());
}

#[test]
fn file_copy_error_is_tried_again() {
    let e = env("files");
    let _v2 = v2_data(&e.v2, "fr-files");
    // A file where the plugin's folder must go: the copy fails.
    let own = e.hub.own_dir("fr-files");
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::write(&own, "in the way").unwrap();

    let got = first_run::import(&e.store, &e.hub, &e.v2, || Ok(None));
    let brought = got.expect("an import").expect("the data is in");
    assert_eq!(brought.missed.len(), 1, "{:?}", brought.missed);
    assert!(
        brought.missed[0].starts_with("Some of its plugins' files were not copied: "),
        "{:?}",
        brought.missed
    );
    assert!(e
        .store
        .kv_get("_core", first_run::KV_KEY)
        .unwrap()
        .is_none());

    std::fs::remove_file(&own).unwrap();
    let got = first_run::import(&e.store, &e.hub, &e.v2, || Ok(None));
    let brought = got.expect("tried again").expect("it succeeds");
    assert!(brought.missed.is_empty(), "{:?}", brought.missed);
    assert_eq!(imports(&e.store), 1);
    assert_eq!(
        std::fs::read_to_string(own.join("notes.txt")).unwrap(),
        "v2 notes"
    );
    assert_eq!(
        e.store.kv_get("_core", first_run::KV_KEY).unwrap().unwrap()["ok"],
        true
    );
    assert!(first_run::import(&e.store, &e.hub, &e.v2, || Ok(None)).is_none());
}

#[test]
fn plugin_table_without_kv_rows_is_attributed() {
    let e = env("tables");
    let v2 = v2_data(&e.v2, "fr-tables");
    // No kv or settings row names the plugin; only its folders do.
    v2.execute_batch(
        "CREATE TABLE p_fr_tables_notes (id INTEGER PRIMARY KEY, body TEXT);
         INSERT INTO p_fr_tables_notes (id, body) VALUES (1, 'n');",
    )
    .unwrap();

    let got = first_run::import(&e.store, &e.hub, &e.v2, || Ok(None));
    assert!(matches!(got, Some(Ok(_))), "{got:?}");
    assert_eq!(
        e.store.kv_get("_core", "tables:fr-tables").unwrap(),
        Some(serde_json::json!(["notes"]))
    );
}
