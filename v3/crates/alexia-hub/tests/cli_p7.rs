// SPDX-License-Identifier: AGPL-3.0-only
//! P7-38: `alexia-hub api token [--new]` and `alexia-hub api hooks [add | remove]`, run as the
//! owner runs them, with the hub stopped. Secrets use the in-memory backend, which lasts one
//! process: a token kept between runs is given through its environment override instead.
use std::path::{Path, PathBuf};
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

/// A plugin `id` under the test's plugin folder that leaves `<its folder>/started` when it starts.
/// Resident, so `start` spawns it when it is enabled. Returns the marker's path.
fn marker_plugin(root: &Path, id: &str, provides: &[&str]) -> PathBuf {
    let plugin = root.join("plugins").join(id);
    std::fs::create_dir_all(&plugin).unwrap();
    let manifest = serde_json::json!({
        "manifest_version": 1,
        "id": id,
        "name": id,
        "summary": "A plugin that leaves a marker when it starts.",
        "version": "0.1.0",
        "license": "AGPL-3.0-only",
        "entry": { "run": "node", "args": ["server.cjs"] },
        "alexia_protocol": 2,
        "mcp_protocol": "2025-11-25",
        "provides": provides,
        "lifetime": "resident",
    });
    std::fs::write(plugin.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(
        plugin.join("server.cjs"),
        "require('fs').writeFileSync(require('path').join(__dirname, 'started'), '')\n",
    )
    .unwrap();
    plugin.join("started")
}

fn root_of(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("alexia-hub-p7-{}-{name}", std::process::id()))
}

/// A chat plugin (`chat.poll`) and a plain one, both enabled. Returns their markers.
fn two_plugins(name: &str) -> (PathBuf, PathBuf) {
    fresh(name);
    let root = root_of(name);
    let _ = hub(name); // makes the folders
    let chat = marker_plugin(&root, "chatty", &["chat.poll", "chat.send"]);
    let plain = marker_plugin(&root, "plain", &[]);
    kv(name, "enabled", serde_json::json!(["chatty", "plain"]));
    (chat, plain)
}

fn kv(name: &str, key: &str, value: serde_json::Value) {
    let layout = alexia_store::Layout::new(root_of(name).join("data"));
    let db = alexia_store::Store::open(&layout.db()).unwrap();
    db.kv_set("_core", key, &value).unwrap();
}

/// `<data>/hub.lock`, held as a running hub holds it (`hub_lock`: no sharing on Windows).
fn hold_hub_lock(name: &str) -> std::fs::File {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    options
        .open(root_of(name).join("data").join("hub.lock"))
        .unwrap()
}

const NOT_LISTED: &str =
    "The hub is running and has not listed its tools yet. Try again in a minute.";

/// P7-51: beside a running hub, `tools`, `plugins` and `silent allow` read the hub's own listing
/// (kv `_core`/`tools.live`) and start no plugin, so no second chat session opens.
#[test]
fn tools_beside_running_hub_starts_no_plugin() {
    let (chat, plain) = two_plugins("live");
    kv(
        "live",
        "tools.live",
        serde_json::json!({
            "at": 1,
            "tools": [
                { "plugin": "plain", "tool": "fetch", "description": "Reads a page.\nMore.",
                  "hidden": false, "openWorld": false },
                { "plugin": "plain", "tool": "post", "description": "Posts a page.",
                  "hidden": false, "openWorld": true },
                { "plugin": "chatty", "tool": "poll", "description": "",
                  "hidden": true, "openWorld": null },
            ],
            "plugins": [
                { "id": "chatty", "state": "running", "version": "0.1.0", "enabled": true,
                  "sentence": null },
                { "id": "plain", "state": "unhealthy", "version": "0.2.0", "enabled": true,
                  "sentence": "It stopped answering." },
            ],
        }),
    );
    let lock = hold_hub_lock("live");

    let o = run(hub("live"), &["tools"]);
    assert!(o.status.success(), "{}", err(&o));
    assert_eq!(
        out(&o).lines().collect::<Vec<_>>(),
        [
            "plain\tfetch\tReads a page.",
            "plain\tpost\tPosts a page.",
            "chatty\tpoll\t\t(hidden)"
        ],
        "{}",
        out(&o)
    );
    assert!(
        err(&o).contains("! plain\tIt stopped answering."),
        "{}",
        err(&o)
    );

    let o = run(hub("live"), &["plugins"]);
    assert!(o.status.success(), "{}", err(&o));
    assert_eq!(
        out(&o).lines().collect::<Vec<_>>(),
        [
            "chatty\trunning\t0.1.0\tenabled",
            "plain\tunhealthy\t0.2.0\tenabled\tIt stopped answering."
        ],
        "{}",
        out(&o)
    );

    // `openWorld` false: saved. True: refused, as the tool's annotation says. Hidden: unknown.
    let o = run(hub("live"), &["silent", "allow", "plain__fetch"]);
    assert!(o.status.success(), "{}", err(&o));
    let o = run(hub("live"), &["silent", "allow", "plain__post"]);
    assert!(!o.status.success(), "{}", out(&o));
    let o = run(hub("live"), &["silent", "allow", "chatty__poll"]);
    assert!(!o.status.success(), "{}", out(&o));
    assert!(
        err(&o).contains("No plugin has a tool called"),
        "{}",
        err(&o)
    );
    let o = run(hub("live"), &["silent", "list"]);
    assert!(out(&o).contains("plain__fetch"), "{}", out(&o));
    assert!(!out(&o).contains("plain__post"), "{}", out(&o));

    assert!(
        !chat.exists(),
        "a verb started the chat plugin beside the hub"
    );
    assert!(!plain.exists(), "a verb started a plugin beside the hub");
    drop(lock);
    fresh("live");
}

/// A hub that has not listed yet (its `{}` from start): the owner is told to wait; nothing starts.
#[test]
fn running_hub_without_cache_says_so() {
    let (chat, plain) = two_plugins("nocache");
    let lock = hold_hub_lock("nocache");
    for args in [
        &["tools"][..],
        &["plugins"],
        &["silent", "allow", "plain__fetch"],
    ] {
        let o = run(hub("nocache"), args);
        assert!(!o.status.success(), "{args:?}: {}", out(&o));
        assert!(err(&o).contains(NOT_LISTED), "{args:?}: {}", err(&o));
    }
    kv("nocache", "tools.live", serde_json::json!({}));
    let o = run(hub("nocache"), &["tools"]);
    assert!(!o.status.success(), "{}", out(&o));
    assert!(err(&o).contains(NOT_LISTED), "{}", err(&o));
    assert!(!chat.exists() && !plain.exists(), "a plugin started");
    drop(lock);
    fresh("nocache");
}

/// No hub: the plain plugin starts to list its tools; the chat channel does not, and is named.
/// Windows only: off Windows `hub.lock` tells nothing, so a hub is always assumed to run.
#[cfg(windows)]
#[test]
fn tools_without_hub_skips_chat_plugins() {
    let (chat, plain) = two_plugins("nohub");
    let o = run(hub("nohub"), &["tools"]);
    assert!(o.status.success(), "{}", err(&o));
    assert!(
        err(&o).contains("chat channel") && err(&o).contains("chatty"),
        "{}",
        err(&o)
    );
    // Generous: node on a loaded machine; the marker is written as node starts.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !plain.exists() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(plain.exists(), "the plain plugin did not start");
    assert!(!chat.exists(), "the chat plugin started outside the hub");

    let o = run(hub("nohub"), &["plugins"]);
    assert!(o.status.success(), "{}", err(&o));
    let line = out(&o)
        .lines()
        .find(|l| l.starts_with("chatty\t"))
        .map(str::to_owned);
    assert_eq!(
        line.as_deref(),
        Some("chatty\tnot started (a chat channel; it runs only inside the hub)\t0.1.0\tenabled"),
        "{}",
        out(&o)
    );
    assert!(!chat.exists(), "the chat plugin started outside the hub");
    fresh("nohub");
}
