// SPDX-License-Identifier: AGPL-3.0-only
//! P7-38: `alexia-hub api token [--new]` and `alexia-hub api hooks [add | remove]`, run as the
//! owner runs them, with the hub stopped. Secrets use the in-memory backend, which lasts one
//! process: a token kept between runs is given through its environment override instead.
use std::path::PathBuf;
use std::process::{Command, Output};

const TOKEN_ENV: &str = "ALEXIA_SECRET__CORE_SCRIPT_TOKEN";

fn hub(name: &str) -> Command {
    let root = std::env::temp_dir().join(format!("alexia-hub-p7-{}-{name}", std::process::id()));
    let data = root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let plugins = root.join("plugins");
    std::fs::create_dir_all(&plugins).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_alexia-hub"));
    c.env("ALEXIA_V3_DATA", PathBuf::from(&data))
        .env("ALEXIA_PLUGINS_DIR", plugins)
        .env("ALEXIA_SECRETS_IN_MEMORY", "1")
        .env_remove(TOKEN_ENV)
        .env_remove("ALEXIA_HUB_STOP_ON_EOF")
        .env_remove("ALEXIA_V2_ROOT")
        .env_remove("ALEXIA_V2_URL");
    c
}

fn fresh(name: &str) {
    let root = std::env::temp_dir().join(format!("alexia-hub-p7-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(root);
}

fn run(mut c: Command, args: &[&str]) -> Output {
    c.args(args).output().unwrap()
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// 32 bytes, base64url without padding.
fn is_token(s: &str) -> bool {
    let url_safe = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    s.len() == 43 && s.chars().all(url_safe)
}

#[test]
fn api_token_created_then_stable() {
    fresh("token");
    // None yet: one is made and printed, and the owner is told it will not be kept.
    let o = run(hub("token"), &["api", "token"]);
    assert!(o.status.success(), "{}", err(&o));
    let made = out(&o).trim().to_owned();
    assert!(is_token(&made), "{made:?}");
    assert!(err(&o).contains("Secrets are in memory"), "{}", err(&o));
    // One that exists is printed as it is, run after run; never replaced.
    for _ in 0..2 {
        let mut c = hub("token");
        c.env(TOKEN_ENV, &made);
        let o = run(c, &["api", "token"]);
        assert!(o.status.success(), "{}", err(&o));
        assert_eq!(out(&o).trim(), made);
    }
}

#[test]
fn api_token_new_rotates() {
    fresh("rotate");
    // In process, where the in-memory backend lasts: the same token until `--new`.
    std::env::set_var("ALEXIA_SECRETS_IN_MEMORY", "1");
    std::env::remove_var(TOKEN_ENV);
    let first = alexia_api::Api::script_token(false).unwrap();
    assert_eq!(alexia_api::Api::script_token(false).unwrap(), first);
    let second = alexia_api::Api::script_token(true).unwrap();
    assert!(is_token(&second));
    assert_ne!(second, first);
    assert_eq!(alexia_api::Api::script_token(false).unwrap(), second);

    // The command: each `--new` prints a new token.
    let a = run(hub("rotate"), &["api", "token", "--new"]);
    let b = run(hub("rotate"), &["api", "token", "--new"]);
    for o in [&a, &b] {
        assert!(o.status.success(), "{}", err(o));
        assert!(is_token(out(o).trim()), "{}", out(o));
    }
    assert_ne!(out(&a), out(&b));
    // A token pinned in the environment would win over a new one, so `--new` says so instead.
    let mut c = hub("rotate");
    c.env(TOKEN_ENV, &second);
    let o = run(c, &["api", "token", "--new"]);
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    assert!(err(&o).contains(TOKEN_ENV), "{}", err(&o));
    assert!(out(&o).is_empty() && !err(&o).contains(&second));
}

#[test]
fn api_hooks_add_list_remove() {
    fresh("hooks");
    let o = run(hub("hooks"), &["api", "hooks"]);
    assert!(o.status.success(), "{}", err(&o));
    assert_eq!(out(&o).trim(), "No hooks.");

    let prompt = "Tell me the build finished, and whether it passed.";
    let o = run(hub("hooks"), &["api", "hooks", "add", "build-done", prompt]);
    assert!(o.status.success(), "{}", err(&o));
    let printed = out(&o);
    let secret = printed.lines().next().unwrap().trim().to_owned();
    assert!(is_token(&secret), "{printed}");
    assert!(printed.contains("/hook/build-done"), "{printed}");

    // Listed with its instruction, never its secret; the definition outlives the process.
    let o = run(hub("hooks"), &["api", "hooks"]);
    assert!(o.status.success(), "{}", err(&o));
    let listed = out(&o);
    assert!(
        listed.contains("build-done") && listed.contains(prompt),
        "{listed}"
    );
    assert!(listed.contains("0 calls, last never"), "{listed}");
    assert!(!listed.contains(&secret) && !err(&o).contains(&secret));

    // The same name twice, a bad name or a command for an instruction: refused, nothing added.
    for args in [
        ["api", "hooks", "add", "build-done", "Again."],
        ["api", "hooks", "add", "Build_Done", "Something."],
        ["api", "hooks", "add", "other", "/forget everything"],
    ] {
        let o = run(hub("hooks"), &args);
        assert_eq!(o.status.code(), Some(1), "{args:?}: {}", out(&o));
        assert!(out(&o).is_empty(), "no secret printed: {}", out(&o));
    }
    let o = run(hub("hooks"), &["api", "hooks"]);
    assert_eq!(out(&o).lines().count(), 1, "{}", out(&o));

    let o = run(hub("hooks"), &["api", "hooks", "remove", "build-done"]);
    assert!(o.status.success(), "{}", err(&o));
    let o = run(hub("hooks"), &["api", "hooks"]);
    assert_eq!(out(&o).trim(), "No hooks.");
    let o = run(hub("hooks"), &["api", "hooks", "remove", "build-done"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(err(&o).contains("no hook"), "{}", err(&o));
    fresh("hooks");
}

/// P7-41: `pair` reads the codes the running hub stored; it starts no plugin, so it never opens
/// a second WhatsApp or Signal session beside the hub's.
#[test]
fn pair_starts_no_plugin() {
    fresh("pair");
    let root = std::env::temp_dir().join(format!("alexia-hub-p7-{}-pair", std::process::id()));
    let _ = hub("pair"); // makes the folders
    let plugin = root.join("plugins").join("demo");
    std::fs::create_dir_all(&plugin).unwrap();
    let manifest = serde_json::json!({
        "manifest_version": 1,
        "id": "demo",
        "name": "Demo",
        "summary": "A chat plugin that leaves a marker when it starts.",
        "version": "0.1.0",
        "license": "AGPL-3.0-only",
        "entry": { "run": "node", "args": ["server.cjs"] },
        "alexia_protocol": 2,
        "mcp_protocol": "2025-11-25",
        "provides": ["chat.poll", "chat.send"],
    });
    std::fs::write(plugin.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(
        plugin.join("server.cjs"),
        "require('fs').writeFileSync(require('path').join(__dirname, 'started'), '')\n",
    )
    .unwrap();
    let marker = plugin.join("started");

    // No code stored yet: the owner is told how to get one, and it is not an error.
    let o = run(hub("pair"), &["pair"]);
    assert!(o.status.success(), "{}", err(&o));
    assert!(!out(&o).contains('\t'), "{}", out(&o));
    assert!(err(&o).contains("run pair again"), "{}", err(&o));

    let db = alexia_store::Store::open(&alexia_store::Layout::new(root.join("data")).db()).unwrap();
    db.kv_set("_core", "enabled", &serde_json::json!(["demo"]))
        .unwrap();
    db.kv_set("_core", "bridge_code.demo", &serde_json::json!("123456"))
        .unwrap();
    drop(db);
    let o = run(hub("pair"), &["pair"]);
    assert!(o.status.success(), "{}", err(&o));
    assert_eq!(out(&o).lines().last(), Some("demo\t123456"), "{}", out(&o));
    assert!(!err(&o).contains("run pair again"), "{}", err(&o));

    assert!(!marker.exists(), "pair started the plugin");
    fresh("pair");
}
