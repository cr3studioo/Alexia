// SPDX-License-Identifier: AGPL-3.0-only
//! P7-37 (EX-09): one-click MCP import. Other apps' config files are written into a temporary
//! home and app-data folder (the variables pointed at them), read through `GET
//! /api/imports/mcp`, and added through `POST`. Secrets live in the store's in-memory test
//! keychain; the database holds names only.
//!
//! The variables are the process's own, so the tests take turns (`TURN`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use alexia_api::{Api, ApiParts};
use alexia_core::agent::{Agent, AgentParts};
use alexia_core::catalog::Catalog;
use alexia_core::checker::Checker;
use alexia_core::local::{LocalJobs, Runtime};
use alexia_core::prompt::Skills;
use alexia_core::router::Router;
use alexia_core::tools::McpTooling;
use alexia_core::{Brain, BrainError, Bus, DraftSink, Lane, Limits, Reply, Turn};
use alexia_gateway::{Asker, ChannelSet, WindowQuestions};
use alexia_mcp::{HostConfig, McpHost, NoUpcalls, PluginId, Timings};
use alexia_scheduler::Scheduler;
use alexia_store::{secrets, Layout, Store};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

/// Generous: a loaded Windows machine is slow.
const WAIT: Duration = Duration::from_secs(60);

/// One test at a time: they point the process's own HOME / APPDATA somewhere else.
fn turn() -> &'static tokio::sync::Mutex<()> {
    static TURN: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    TURN.get_or_init(|| tokio::sync::Mutex::new(()))
}

struct Silent;

#[async_trait::async_trait]
impl Brain for Silent {
    async fn reply(
        &self,
        _turn: Turn,
        _draft: DraftSink,
        _cancel: CancellationToken,
    ) -> Result<Reply, BrainError> {
        Ok(Reply {
            text: String::new(),
            files: vec![],
            lane: Lane::Task,
            model: None,
            spans: vec![],
        })
    }
}

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("alexia-imports-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct World {
    api: Arc<Api>,
    host: McpHost,
    store: Arc<Store>,
    port: u16,
    root: PathBuf,
    /// The pretend home folder.
    home: PathBuf,
    /// Where the pretend apps keep their settings (`APPDATA` on Windows).
    config: PathBuf,
    cancel: CancellationToken,
}

impl Drop for World {
    fn drop(&mut self) {
        self.cancel.cancel();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A hub whose home and app-data folders are fresh and empty. Hold `turn()` while it lives.
async fn world(name: &str) -> World {
    std::env::set_var(secrets::MEMORY_BACKEND_ENV, "1");
    let root = scratch(name);
    let data = root.join("data");
    let home = root.join("home");
    let appdata = root.join("appdata");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&appdata).unwrap();
    std::env::set_var("HOME", &home);
    std::env::set_var("USERPROFILE", &home);
    std::env::set_var("APPDATA", &appdata);
    let config = if cfg!(windows) {
        appdata
    } else if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support")
    } else {
        home.join(".config")
    };
    let store = Arc::new(Store::open_in_memory().unwrap());
    let bus = Bus::new(256);
    let host = McpHost::new(
        HostConfig {
            layout: Layout::new(data.clone()),
            plugin_dirs: vec![root.join("ext")],
            node: PathBuf::from("node"),
            timings: Timings::default(),
            dial: None,
        },
        store.clone(),
        Arc::new(NoUpcalls),
        Arc::new(|_| {}),
    );
    host.start(&[]).await.unwrap();
    let catalog = Arc::new(Catalog::new(vec![], vec![], root.join("catalog.json")));
    let router = Arc::new(Router::new(vec![], catalog.clone(), store.clone()));
    let channels = ChannelSet::new();
    let asker = Asker::with_window(
        channels.clone(),
        store.clone(),
        bus.clone(),
        WindowQuestions::default(),
    );
    let tooling = Arc::new(McpTooling::new(host.clone(), vec![]));
    let agent = Agent::new(AgentParts {
        router: router.clone(),
        tools: tooling.clone(),
        store: store.clone(),
        bus: bus.clone(),
        ask: asker.clone(),
        checker: Arc::new(Checker::new(None)),
        caps: Arc::new(host.clone()),
        layout: Layout::new(data.clone()),
        limits: Limits::default(),
        host: host.clone(),
    });
    let brain: Arc<dyn Brain> = Arc::new(Silent);
    let scheduler = Scheduler::new(store.clone(), bus.clone(), brain.clone());
    let (skills, _) = Skills::load(&[]);
    let runtime = Runtime::new(Layout::new(data.clone()), reqwest::Client::new());
    let jobs = LocalJobs::new(runtime.clone(), store.clone(), router.clone());
    let api = Api::new(ApiParts {
        layout: Layout::new(data),
        store: store.clone(),
        bus,
        host: host.clone(),
        tooling,
        agent,
        brain,
        router,
        catalog,
        scheduler,
        asker,
        channels,
        skills: Arc::new(skills),
        runtime,
        jobs,
        ui_dir: None,
        app_version: "3.0.0".into(),
    })
    .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let cancel = CancellationToken::new();
    tokio::spawn(api.clone().serve(listener, cancel.clone()));
    World {
        api,
        host,
        store,
        port,
        root,
        home,
        config,
        cancel,
    }
}

fn write(path: &Path, v: &Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, v.to_string()).unwrap();
}

async fn send(port: u16, token: &str, method: &str, path: &str, body: Option<&Value>) -> Value {
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nx-alexia-token: {token}\r\n"
    );
    let body = body.map(Value::to_string).unwrap_or_default();
    if method != "GET" {
        req.push_str(&format!(
            "content-type: application/json\r\ncontent-length: {}\r\n",
            body.len()
        ));
    }
    req.push_str("\r\n");
    req.push_str(&body);
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(WAIT, s.read_to_end(&mut raw))
        .await
        .expect("the server answered in time")
        .unwrap();
    let split = raw
        .windows(4)
        .position(|x| x == b"\r\n\r\n")
        .expect("a full head");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    assert!(head.starts_with("HTTP/1.1 200"), "{path}: {head}");
    serde_json::from_slice(&raw[split + 4..])
        .unwrap_or_else(|_| panic!("not JSON: {}", String::from_utf8_lossy(&raw[split + 4..])))
}

impl World {
    async fn found(&self) -> Vec<Value> {
        let got = send(self.port, self.api.token(), "GET", "/api/imports/mcp", None).await;
        got["found"].as_array().expect("a found list").clone()
    }

    async fn pick(&self, picks: Value) -> Value {
        send(
            self.port,
            self.api.token(),
            "POST",
            "/api/imports/mcp",
            Some(&json!({ "pick": picks })),
        )
        .await
    }

    fn desktop_config(&self) -> PathBuf {
        self.config
            .join("Claude")
            .join("claude_desktop_config.json")
    }
}

fn row<'a>(found: &'a [Value], from: &str, name: &str) -> &'a Value {
    found
        .iter()
        .find(|r| r["from"] == from && r["name"] == name)
        .unwrap_or_else(|| panic!("{from} {name} not in {found:?}"))
}

/// Built at runtime, so no file holds anything that looks like a credential.
fn secret() -> String {
    format!("{}-{}", "a-test-value", "not-a-real-token")
}

#[tokio::test]
async fn claude_desktop_config_found() {
    let _turn = turn().lock().await;
    let w = world("desktop").await;
    assert!(w.found().await.is_empty(), "no config files, nothing found");
    write(
        &w.desktop_config(),
        &json!({ "mcpServers": {
            "files": {
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem", "notes"],
                "env": { "FILES_TOKEN": secret() }
            }
        }}),
    );
    let found = w.found().await;
    assert_eq!(found.len(), 1, "{found:?}");
    let r = row(&found, "Claude Desktop", "files");
    assert_eq!(r["command"], "npx");
    assert_eq!(
        r["args"],
        json!(["-y", "@modelcontextprotocol/server-filesystem", "notes"])
    );
    assert_eq!(r["envNames"], json!(["FILES_TOKEN"]));
    assert_eq!(r["already"], false);
    assert_eq!(r["supported"], true);
    // Names only: the value never leaves the file through this route.
    assert!(!Value::Array(found.clone()).to_string().contains(&secret()));
}

#[tokio::test]
async fn claude_code_project_servers_found() {
    let _turn = turn().lock().await;
    let w = world("code").await;
    write(
        &w.home.join(".claude.json"),
        &json!({
            "mcpServers": { "everywhere": { "command": "uvx", "args": ["server-everywhere"] } },
            "projects": {
                "one": { "mcpServers": { "only-here": { "command": "node", "args": ["server.js"] } } },
                "two": { "mcpServers": {} }
            }
        }),
    );
    write(
        &w.home.join(".cursor").join("mcp.json"),
        &json!({ "mcpServers": { "cursor-one": { "command": "cursor-server" } } }),
    );
    write(
        &w.config.join("Code").join("User").join("mcp.json"),
        &json!({ "servers": { "vs-one": { "type": "stdio", "command": "vs-server", "args": ["--stdio"] } } }),
    );
    let found = w.found().await;
    assert_eq!(found.len(), 4, "{found:?}");
    assert_eq!(row(&found, "Claude Code", "everywhere")["command"], "uvx");
    assert_eq!(
        row(&found, "Claude Code", "only-here")["args"],
        json!(["server.js"])
    );
    assert_eq!(row(&found, "Cursor", "cursor-one")["args"], json!([]));
    assert_eq!(row(&found, "VS Code", "vs-one")["command"], "vs-server");
}

#[tokio::test]
async fn url_server_listed_unsupported() {
    let _turn = turn().lock().await;
    let w = world("url").await;
    write(
        &w.desktop_config(),
        &json!({ "mcpServers": {
            "remote": { "url": "https://mcp.example.invalid/sse" },
            "local": { "command": "local-server" }
        }}),
    );
    let found = w.found().await;
    let r = row(&found, "Claude Desktop", "remote");
    assert_eq!(r["supported"], false);
    assert!(
        r["said"].as_str().unwrap().contains("not supported yet"),
        "{r}"
    );
    assert_eq!(row(&found, "Claude Desktop", "local")["supported"], true);
    let got = w
        .pick(json!([{ "from": "Claude Desktop", "name": "remote" }]))
        .await;
    assert_eq!(got["ok"], false, "{got}");
    assert_eq!(got["added"], json!([]));
    assert!(got["said"].as_str().unwrap().contains("not supported yet"));
    assert!(w.host.servers().is_empty());
}

#[tokio::test]
async fn already_added_marked() {
    let _turn = turn().lock().await;
    let w = world("already").await;
    write(
        &w.desktop_config(),
        &json!({ "mcpServers": { "Notes Server": { "command": "notes-server", "args": ["--quiet"] } } }),
    );
    let got = w
        .pick(json!([{ "from": "Claude Desktop", "name": "Notes Server" }]))
        .await;
    assert_eq!(got["ok"], true, "{got}");
    assert_eq!(got["added"], json!(["notes-server"]));
    let found = w.found().await;
    assert_eq!(
        row(&found, "Claude Desktop", "Notes Server")["already"],
        true
    );
    // Twice is refused, not added again.
    let got = w
        .pick(json!([{ "from": "Claude Desktop", "name": "Notes Server" }]))
        .await;
    assert_eq!(got["ok"], false, "{got}");
    assert_eq!(w.host.servers().len(), 1);
}

#[tokio::test]
async fn pick_adds_unreviewed_with_env_in_keychain() {
    let _turn = turn().lock().await;
    let w = world("pick").await;
    write(
        &w.desktop_config(),
        &json!({ "mcpServers": {
            "github": {
                "command": "github-server",
                "args": ["stdio"],
                "env": { "GITHUB_TOKEN": secret() }
            }
        }}),
    );
    let got = w
        .pick(json!([{ "from": "Claude Desktop", "name": "github" }]))
        .await;
    assert_eq!(got["ok"], true, "{got}");
    assert_eq!(got["added"], json!(["github"]));
    assert!(!got.to_string().contains(&secret()), "{got}");

    // Hosted, not enabled, unreviewed.
    let id = PluginId("github".into());
    let status = w
        .host
        .plugins()
        .into_iter()
        .find(|p| p.id == id)
        .expect("added");
    assert!(!status.enabled);
    let unreviewed = w.store.kv_get("_core", "unreviewed").unwrap().unwrap();
    assert!(unreviewed.as_array().unwrap().contains(&json!("github")));

    // The database holds the name, the keychain the value.
    let servers = w.store.kv_get("_core", "servers").unwrap().unwrap();
    assert_eq!(servers[0]["env"], json!(["GITHUB_TOKEN"]));
    assert!(!servers.to_string().contains(&secret()), "{servers}");
    assert_eq!(
        secrets::get("github", "env_github_token").unwrap(),
        Some(secret())
    );
    let server = &w.host.servers()[0];
    assert_eq!(
        (server.run.as_str(), server.args.clone()),
        ("github-server", vec!["stdio".to_owned()])
    );
}

#[tokio::test]
async fn bad_env_name_refused() {
    let _turn = turn().lock().await;
    let w = world("bad-env").await;
    write(
        &w.desktop_config(),
        &json!({ "mcpServers": {
            "odd": { "command": "odd-server", "env": { "not-a-name": secret() } },
            "plain": { "command": "plain-server", "env": { "PATH": "elsewhere" } }
        }}),
    );
    let got = w
        .pick(json!([
            { "from": "Claude Desktop", "name": "odd" },
            { "from": "Claude Desktop", "name": "plain" }
        ]))
        .await;
    assert_eq!(got["ok"], false, "{got}");
    assert_eq!(got["added"], json!([]));
    let said = got["said"].as_str().unwrap();
    assert!(said.contains("not-a-name"), "{said}");
    assert!(said.contains("PATH"), "{said}");
    assert!(!said.contains(&secret()), "{said}");
    assert!(w.host.servers().is_empty());
    assert_eq!(secrets::get("odd", "env_not_a_name").ok().flatten(), None);
}
