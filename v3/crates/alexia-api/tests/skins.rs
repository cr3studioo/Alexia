// SPDX-License-Identifier: AGPL-3.0-only
//! P7-36: skins install, switch, CSS and refusals, over a real `Api::serve` on `127.0.0.1:0`. Requests
//! are written by hand over TCP, as `tests/chat.rs` does.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use alexia_api::{Api, ApiParts};
use alexia_core::agent::{Agent, AgentParts};
use alexia_core::catalog::Catalog;
use alexia_core::checker::Checker;
use alexia_core::local::{LocalJobs, Runtime};
use alexia_core::prompt::Skills;
use alexia_core::router::Router;
use alexia_core::tools::McpTooling;
use alexia_core::{Brain, BrainError, Bus, DraftSink, Limits, Reply, Turn};
use alexia_gateway::{Asker, ChannelSet, WindowQuestions};
use alexia_mcp::{HostConfig, McpHost, NoUpcalls, Timings};
use alexia_scheduler::Scheduler;
use alexia_store::{Layout, Store};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

/// Generous: a loaded Windows machine is slow.
const WAIT: Duration = Duration::from_secs(60);

/// Never asked to answer: these tests only use the window's server.
struct NoBrain;

#[async_trait::async_trait]
impl Brain for NoBrain {
    async fn reply(
        &self,
        _turn: Turn,
        _draft: DraftSink,
        _cancel: CancellationToken,
    ) -> Result<Reply, BrainError> {
        Err(BrainError::Cancelled)
    }
}

struct World {
    api: Arc<Api>,
    port: u16,
    root: PathBuf,
    cancel: CancellationToken,
}

impl Drop for World {
    fn drop(&mut self) {
        self.cancel.cancel();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn world() -> World {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("alexia-skins-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data = root.join("data");
    let ext = root.join("ext");
    std::fs::create_dir_all(&ext).unwrap();
    let store = Arc::new(Store::open_in_memory().unwrap());
    let bus = Bus::new(256);
    let host = McpHost::new(
        HostConfig {
            layout: Layout::new(data.clone()),
            plugin_dirs: vec![ext],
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
    let brain: Arc<dyn Brain> = Arc::new(NoBrain);
    let scheduler = Scheduler::new(store.clone(), bus.clone(), brain.clone());
    let (skills, _) = Skills::load(&[]);
    let runtime = Runtime::new(Layout::new(data.clone()), reqwest::Client::new());
    let jobs = LocalJobs::new(runtime.clone(), store.clone(), router.clone());
    let api = Api::new(ApiParts {
        layout: Layout::new(data),
        store,
        bus,
        host,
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
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let cancel = CancellationToken::new();
    tokio::spawn(api.clone().serve(listener, cancel.clone()));
    World {
        api,
        port,
        root,
        cancel,
    }
}

/// A request written by hand; the whole answer, until the server closes.
async fn send(w: &World, method: &str, path: &str, token: Option<&str>, body: &str) -> String {
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        w.port,
        body.len()
    );
    if let Some(t) = token {
        req.push_str(&format!("x-alexia-token: {t}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    let mut s = TcpStream::connect(("127.0.0.1", w.port)).await.unwrap();
    s.write_all(req.as_bytes()).await.unwrap();
    let mut got = Vec::new();
    tokio::time::timeout(WAIT, s.read_to_end(&mut got))
        .await
        .expect("the answer came")
        .unwrap();
    String::from_utf8_lossy(&got).into_owned()
}

async fn get(w: &World, path: &str) -> String {
    send(w, "GET", path, Some(w.api.token()), "").await
}

async fn post(w: &World, path: &str, body: Value) -> String {
    send(w, "POST", path, Some(w.api.token()), &body.to_string()).await
}

async fn install(w: &World, skin: &Value) -> String {
    post(w, "/api/skins/install", json!({ "text": skin.to_string() })).await
}

fn night() -> Value {
    json!({
        "name": "Champagne night",
        "version": "1.0.0",
        "vars": {
            "--surface": "#101014",
            "--ink": "rgb(237, 231, 218)",
            "--radius-md": "12px",
            "--serif": "'Iowan Old Style', Georgia, serif"
        },
        "orb": { "calm": "#7fb2ff" }
    })
}

/// Refused with a sentence naming `needle`, and nothing installed.
async fn refused(w: &World, skin: Value, needle: &str) {
    let got = install(w, &skin).await;
    assert!(got.starts_with("HTTP/1.1 400"), "{got}");
    assert!(got.contains(r#""ok":false"#), "{got}");
    assert!(got.contains(needle), "{got}");
    let list = get(w, "/api/skins").await;
    assert!(list.contains(r#""skins":[]"#), "{list}");
}

fn with_var(key: &str, value: &str) -> Value {
    let mut vars = serde_json::Map::new();
    vars.insert(key.into(), value.into());
    json!({ "name": "Bad", "version": "1", "vars": vars })
}

#[tokio::test]
async fn valid_skin_installs_and_lists() {
    let w = world().await;
    let got = install(&w, &night()).await;
    assert!(got.starts_with("HTTP/1.1 200"), "{got}");
    assert!(got.contains(r#""id":"champagne-night""#), "{got}");
    assert!(w.root.join("data/skins/champagne-night.json").is_file());
    let list = get(&w, "/api/skins").await;
    assert!(list.contains(r#""name":"Champagne night""#), "{list}");
    assert!(list.contains(r#""active":null"#), "{list}");
}

#[tokio::test]
async fn url_value_rejected() {
    let w = world().await;
    for (key, value) in [
        ("--surface", "url(https://example.com/x.png)"),
        ("--serif", "url(x)"),
        ("--ink", "rgb(var(--x),0,0)"),
        ("--radius-md", "49px"),
    ] {
        refused(&w, with_var(key, value), key).await;
    }
}

#[tokio::test]
async fn semicolon_injection_rejected() {
    let w = world().await;
    for (key, value) in [
        ("--surface", "#000;display:none"),
        ("--serif", "serif;} body{display:none"),
        ("--mono", "'unclosed"),
        ("--serif", "a\\b"),
    ] {
        refused(&w, with_var(key, value), key).await;
    }
    let orb = json!({ "name": "Bad", "version": "1", "orb": { "calm}body{": "#000" } });
    refused(&w, orb, "mood").await;
}

#[tokio::test]
async fn unknown_var_rejected() {
    let w = world().await;
    refused(&w, with_var("--ground", "#000"), "--ground").await;
}

#[tokio::test]
async fn oversize_rejected() {
    let w = world().await;
    let mut skin = night();
    skin["author"] = Value::String("a".repeat(33 * 1024));
    refused(&w, skin, "32 KiB").await;
}

#[tokio::test]
async fn use_sets_kv_and_css() {
    let w = world().await;
    install(&w, &night()).await;
    let got = post(&w, "/api/skins/use", json!({ "id": "champagne-night" })).await;
    assert!(got.starts_with("HTTP/1.1 200"), "{got}");
    let kept = w.api.parts.store.kv_get("_core", "skin").unwrap().unwrap();
    assert_eq!(kept, "champagne-night");
    let css = get(&w, "/api/skins/active.css").await;
    assert!(css.to_ascii_lowercase().contains("text/css"), "{css}");
    assert!(css.contains(":root:root{"), "{css}");
    assert!(css.contains("--surface:#101014;"), "{css}");
    assert!(css.contains(".orb[data-mood=calm]{--orb:#7fb2ff}"), "{css}");
    let missing = post(&w, "/api/skins/use", json!({ "id": "../alexia" })).await;
    assert!(missing.starts_with("HTTP/1.1 404"), "{missing}");
    post(&w, "/api/skins/use", json!({ "id": null })).await;
    let css = get(&w, "/api/skins/active.css").await;
    assert!(!css.contains("--surface"), "{css}");
}

#[tokio::test]
async fn remove_clears_active() {
    let w = world().await;
    install(&w, &night()).await;
    post(&w, "/api/skins/use", json!({ "id": "champagne-night" })).await;
    let got = post(&w, "/api/skins/remove", json!({ "id": "champagne-night" })).await;
    assert!(got.starts_with("HTTP/1.1 200"), "{got}");
    let list = get(&w, "/api/skins").await;
    assert!(list.contains(r#""skins":[]"#), "{list}");
    assert!(list.contains(r#""active":null"#), "{list}");
}

#[tokio::test]
async fn css_needs_token() {
    let w = world().await;
    let none = send(&w, "GET", "/api/skins/active.css", None, "").await;
    assert!(none.starts_with("HTTP/1.1 403"), "{none}");
}
