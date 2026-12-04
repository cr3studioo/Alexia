// SPDX-License-Identifier: AGPL-3.0-only
//! P7-32: the orb feed, quiet switch and page, over a real `Api::serve` on `127.0.0.1:0`. Requests
//! are written by hand over TCP, as `tests/chat.rs` does.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use alexia_api::{Api, ApiParts, Mood, OrbState};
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
use alexia_store::{now_ms, Layout, Store};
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
    let root = std::env::temp_dir().join(format!("alexia-orb-{}-{n}", std::process::id()));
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

/// A GET written by hand; `token` is sent when given. The whole answer, until the server closes.
async fn get(w: &World, path: &str, token: Option<&str>) -> String {
    let mut s = open(w, path, token).await;
    let mut raw = Vec::new();
    tokio::time::timeout(WAIT, s.read_to_end(&mut raw))
        .await
        .expect("the answer came")
        .unwrap();
    String::from_utf8_lossy(&raw).into_owned()
}

async fn open(w: &World, path: &str, token: Option<&str>) -> TcpStream {
    let mut req = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n",
        w.port
    );
    if let Some(t) = token {
        req.push_str(&format!("x-alexia-token: {t}\r\n"));
    }
    req.push_str("\r\n");
    let mut s = TcpStream::connect(("127.0.0.1", w.port)).await.unwrap();
    s.write_all(req.as_bytes()).await.unwrap();
    s
}

/// Reads from the stream until what came so far holds `needle`.
async fn read_until(s: &mut TcpStream, needle: &str) -> String {
    let mut seen = Vec::new();
    let began = Instant::now();
    loop {
        let text = String::from_utf8_lossy(&seen).into_owned();
        if text.contains(needle) {
            return text;
        }
        assert!(began.elapsed() < WAIT, "never saw {needle:?} in {text:?}");
        let mut buf = [0u8; 4096];
        let n = tokio::time::timeout(WAIT, s.read(&mut buf))
            .await
            .expect("the stream stayed quiet")
            .unwrap();
        assert!(n > 0, "the stream closed before {needle:?}: {text:?}");
        seen.extend_from_slice(&buf[..n]);
    }
}

/// A request written by hand with any `Host`; the whole answer, until the server closes.
async fn raw(w: &World, request: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", w.port)).await.unwrap();
    s.write_all(request.as_bytes()).await.unwrap();
    let mut got = Vec::new();
    tokio::time::timeout(WAIT, s.read_to_end(&mut got))
        .await
        .expect("the answer came")
        .unwrap();
    String::from_utf8_lossy(&got).into_owned()
}

fn state(mood: Mood) -> OrbState {
    OrbState {
        mood,
        blink: None,
        music: None,
        quiet: false,
        at: now_ms(),
    }
}

#[tokio::test]
async fn stream_needs_token() {
    let w = world().await;
    let none = get(&w, "/api/orb", None).await;
    assert!(none.starts_with("HTTP/1.1 403"), "{none}");
    let wrong = get(&w, "/api/orb", Some("not-the-token")).await;
    assert!(wrong.starts_with("HTTP/1.1 403"), "{wrong}");
    assert_eq!(w.api.orb().watching(), 0);
}

#[tokio::test]
async fn new_watcher_gets_current_state() {
    let w = world().await;
    // Set before anyone watches: it is kept.
    w.api.orb().set(state(Mood::Sleepy));
    let mut s = open(&w, "/api/orb", Some(w.api.token())).await;
    let got = read_until(&mut s, r#""mood":"sleepy""#).await;
    assert!(got.starts_with("HTTP/1.1 200"), "{got}");
    assert!(got.to_ascii_lowercase().contains("text/event-stream"));
    assert!(got.contains("event: orb"));
}

#[tokio::test]
async fn change_reaches_watcher() {
    let w = world().await;
    let mut s = open(&w, "/api/orb", Some(w.api.token())).await;
    read_until(&mut s, r#""mood":"calm""#).await;
    let mut next = state(Mood::Playful);
    next.music = Some(("A Song".into(), "A Band".into()));
    w.api.orb().set(next);
    let got = read_until(&mut s, r#""mood":"playful""#).await;
    assert!(got.contains(r#""music":["A Song","A Band"]"#), "{got}");
}

#[tokio::test]
async fn quiet_post_sets_kv_and_state() {
    let w = world().await;
    let body = r#"{"on":true}"#;
    let answer = raw(
        &w,
        &format!(
            "POST /api/orb/quiet HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nx-alexia-token: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            w.port,
            w.api.token(),
            body.len()
        ),
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    let kept = w.api.parts.store.kv_get("_core", "orb").unwrap().unwrap();
    assert_eq!(kept["quiet"], true);
    assert!(w.api.orb().current().quiet);
}

#[tokio::test]
async fn page_served_outside_gate_with_host_check() {
    let w = world().await;
    let page = get(&w, "/orb", None).await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(page.to_ascii_lowercase().contains("text/html"));
    assert!(page.contains("/api/orb"));
    assert!(page.contains("prefers-reduced-motion"));
    assert!(!page.contains("localhost"));
    let refused = raw(
        &w,
        "GET /orb HTTP/1.1\r\nHost: 127.0.0.1.attacker.example\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(refused.starts_with("HTTP/1.1 403"), "{refused}");
    assert!(!refused.contains(w.api.token()));
}

#[tokio::test]
async fn page_loads_skin_css() {
    let w = world().await;
    let page = get(&w, "/orb", Some(w.api.token())).await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    // After the built-in style, so the skin's rules win at equal specificity.
    let built_in = page.find("</style>").expect("the built-in style");
    let skin = page
        .find(r#"<style id="skin"></style>"#)
        .expect("the skin style");
    assert!(built_in < skin, "{page}");
    assert!(
        page.contains("fetch('/api/skins/active.css', { headers: { 'x-alexia-token': token } })")
    );
    assert!(page.contains("getElementById('skin').textContent = css"));
    assert!(!page.contains("innerHTML"));
    assert!(page.contains("setInterval(skin, 60000)"));
}

#[tokio::test]
async fn stub_routes_answer_404() {
    let w = world().await;
    for path in ["/api/imports", "/api/scripts"] {
        let got = get(&w, path, Some(w.api.token())).await;
        assert!(got.starts_with("HTTP/1.1 404"), "{path}: {got}");
    }
}
