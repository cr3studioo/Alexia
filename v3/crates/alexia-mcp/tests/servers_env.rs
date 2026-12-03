// SPDX-License-Identifier: AGPL-3.0-only
//! P7-37: a hand-added MCP server's own environment variables. kv holds the names, the
//! keychain (the store's in-memory test backend here) holds the values, and the child gets
//! them at spawn. The child is a shell one-liner that echoes the variable between markers: it
//! does not speak MCP, so its stdout lands in the server's log, redacted. A value that
//! arrived shows there as `•••`, which only happens when the exact value is in the line.

mod scratch;
use scratch::Scratch;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use alexia_mcp::{Error, HostConfig, McpHost, NoUpcalls, PluginId, Timings};
use alexia_store::{secrets, Layout, Store};
use serde_json::json;

/// Generous: a loaded Windows machine is slow to start a shell.
const WAIT: Duration = Duration::from_secs(60);

fn host(root: &Path, store: Arc<Store>) -> McpHost {
    std::env::set_var(secrets::MEMORY_BACKEND_ENV, "1");
    let cfg = HostConfig {
        layout: Layout::new(root.join("data")),
        plugin_dirs: vec![root.join("ext")],
        node: PathBuf::from("node"),
        timings: Timings::default(),
        dial: None,
    };
    McpHost::new(cfg, store, Arc::new(NoUpcalls), Arc::new(|_| {}))
}

/// A shell that prints `got-<$var>-end` and exits.
fn echo(var: &str) -> (String, Vec<String>) {
    if cfg!(windows) {
        (
            "cmd".into(),
            vec!["/C".into(), format!("echo got-%{var}%-end")],
        )
    } else {
        (
            "sh".into(),
            vec!["-c".into(), format!("echo got-${{{var}}}-end")],
        )
    }
}

/// The value built at runtime, so no file holds anything that looks like a credential.
fn value() -> String {
    format!("{}-{}", "kept-in-the", "keychain-7f3a")
}

/// Starts the server (it fails its handshake, which is expected) and waits for the line it
/// printed to reach its log.
async fn printed(h: &McpHost, id: &PluginId) -> String {
    h.set_enabled(id, true).await.unwrap();
    // Spawns it; the handshake fails because the shell does not speak MCP.
    let _ = h.tools().await;
    let start = Instant::now();
    loop {
        if let Some(line) = h.log(id).into_iter().find(|l| l.contains("got-")) {
            return line;
        }
        assert!(
            start.elapsed() < WAIT,
            "the server's line never reached its log: {:?}",
            h.log(id)
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn env_names_persist_in_kv() {
    let root = Scratch::new("env-persist");
    let store = Arc::new(Store::open_in_memory().unwrap());
    let secret = value();
    {
        let h = host(&root, store.clone());
        h.start(&[]).await.unwrap();
        let (run, args) = echo("TOKEN_X");
        h.add_server_with_env(
            "env-keep",
            "Env keep",
            &run,
            &args,
            &[("TOKEN_X".into(), secret.clone())],
        )
        .await
        .unwrap();
        assert_eq!(h.servers()[0].env, vec!["TOKEN_X".to_owned()]);
        h.shutdown().await;
    }
    // kv holds the name and never the value.
    let kept = store.kv_get("_core", "servers").unwrap().unwrap();
    assert_eq!(kept[0]["env"], json!(["TOKEN_X"]));
    assert!(!kept.to_string().contains(&secret), "{kept}");
    // The keychain holds the value.
    assert_eq!(
        secrets::get("env-keep", "env_token_x").unwrap().as_deref(),
        Some(secret.as_str())
    );
    // A new host on the same store reads the names back.
    let h = host(&root, store.clone());
    h.start(&[]).await.unwrap();
    assert_eq!(h.servers()[0].env, vec!["TOKEN_X".to_owned()]);

    // Removing the server takes its value out of the keychain too.
    h.remove(&PluginId("env-keep".into())).await.unwrap();
    assert_eq!(secrets::get("env-keep", "env_token_x").unwrap(), None);
    h.shutdown().await;
}

#[tokio::test]
async fn spawn_gets_value_from_keychain() {
    let root = Scratch::new("env-spawn");
    let store = Arc::new(Store::open_in_memory().unwrap());
    let h = host(&root, store);
    h.start(&[]).await.unwrap();
    let (run, args) = echo("SPAWN_TOKEN");
    let id = h
        .add_server_with_env(
            "env-spawn",
            "",
            &run,
            &args,
            &[("SPAWN_TOKEN".into(), value())],
        )
        .await
        .unwrap();

    let line = printed(&h, &id).await;
    // The exact value was in the line, so it was redacted away.
    assert!(line.contains("got-•••-end"), "{line}");
    assert!(!line.contains(&value()), "{line}");
    h.shutdown().await;
}

#[tokio::test]
async fn missing_secret_not_set() {
    let root = Scratch::new("env-missing");
    let store = Arc::new(Store::open_in_memory().unwrap());
    let h = host(&root, store);
    h.start(&[]).await.unwrap();
    let (run, args) = echo("GONE_TOKEN");
    let id = h
        .add_server_with_env(
            "env-missing",
            "",
            &run,
            &args,
            &[("GONE_TOKEN".into(), value())],
        )
        .await
        .unwrap();
    // The value leaves the keychain behind the host's back.
    secrets::delete("env-missing", "env_gone_token").unwrap();

    let line = printed(&h, &id).await;
    assert!(!line.contains("•••"), "{line}");
    // Unset: cmd leaves the reference as typed, sh expands it to nothing.
    let unset = if cfg!(windows) {
        "got-%GONE_TOKEN%-end"
    } else {
        "got--end"
    };
    assert!(line.contains(unset), "{line}");
    h.shutdown().await;
}

#[tokio::test]
async fn bad_names_refused_and_nothing_kept() {
    let root = Scratch::new("env-bad");
    let store = Arc::new(Store::open_in_memory().unwrap());
    let h = host(&root, store.clone());
    h.start(&[]).await.unwrap();
    let (run, args) = echo("X");
    for name in ["lower", "1ST", "HAS-DASH", "PATH", "ALEXIA_PLUGIN_DIR", ""] {
        let r = h
            .add_server_with_env("env-bad", "", &run, &args, &[(name.into(), value())])
            .await;
        assert!(matches!(r, Err(Error::Refused(_))), "{name}: {r:?}");
    }
    let long = "A".repeat(65);
    let r = h
        .add_server_with_env("env-bad", "", &run, &args, &[(long, value())])
        .await;
    assert!(matches!(r, Err(Error::Refused(_))), "{r:?}");
    let twice = [("DUP".to_owned(), value()), ("DUP".to_owned(), value())];
    let r = h
        .add_server_with_env("env-bad", "", &run, &args, &twice)
        .await;
    assert!(matches!(r, Err(Error::Refused(_))), "{r:?}");
    assert!(h.servers().is_empty());
    assert!(store.kv_get("_core", "servers").unwrap().is_none());
    // The longest allowed name is fine.
    let max = format!("_{}", "A".repeat(63));
    h.add_server_with_env("env-bad", "", &run, &args, &[(max, value())])
        .await
        .unwrap();
    h.shutdown().await;
}
