// SPDX-License-Identifier: AGPL-3.0-only
//! P6-13: the live captions feed and page, over a real `Api::serve` on `127.0.0.1:0`. Requests
//! are written by hand over TCP, as `tests/chat.rs` does.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use alexia_api::{Api, ApiParts, Caption};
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
    let root = std::env::temp_dir().join(format!("alexia-captions-{}-{n}", std::process::id()));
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

fn caption(who: &str, text: &str, done: bool) -> Caption {
    Caption {
        who: who.into(),
        text: text.into(),
        done,
        at: now_ms(),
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

/// Opens the stream and waits until the feed counts it, so a push cannot slip past it.
async fn watch(w: &World) -> TcpStream {
    let before = w.api.captions().watching();
    let s = open(w, "/api/captions", Some(w.api.token())).await;
    until_watching(w, before + 1).await;
    s
}

async fn until_watching(w: &World, n: usize) {
    let began = Instant::now();
    while w.api.captions().watching() != n {
        assert!(
            began.elapsed() < WAIT,
            "watching stayed at {}, wanted {n}",
            w.api.captions().watching()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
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
        assert!(
            began.elapsed() < WAIT,
            "never saw {needle:?} in {text:?}"
        );
        let mut buf = [0u8; 4096];
        let n = tokio::time::timeout(WAIT, s.read(&mut buf))
            .await
            .expect("the stream stayed quiet")
            .unwrap();
        assert!(n > 0, "the stream closed before {needle:?}: {text:?}");
        seen.extend_from_slice(&buf[..n]);
    }
}

#[tokio::test]
async fn stream_needs_the_token() {
    let w = world().await;
    let none = get(&w, "/api/captions", None).await;
    assert!(none.starts_with("HTTP/1.1 403"), "{none}");
    let wrong = get(&w, "/api/captions", Some("not-the-token")).await;
    assert!(wrong.starts_with("HTTP/1.1 403"), "{wrong}");
    assert_eq!(w.api.captions().watching(), 0);
}

#[tokio::test]
async fn pushed_caption_reaches_a_watcher() {
    let w = world().await;
    let mut s = watch(&w).await;
    w.api.captions().push(caption("you", "hello there", false));
    let got = read_until(&mut s, "hello there").await;
    assert!(got.starts_with("HTTP/1.1 200"), "{got}");
    assert!(got.to_ascii_lowercase().contains("text/event-stream"));
    assert!(got.contains("event: caption"));
    assert!(got.contains(r#""who":"you""#));
    assert!(got.contains(r#""done":false"#));
}

#[tokio::test]
async fn two_watchers_both_get_it() {
    let w = world().await;
    let mut a = watch(&w).await;
    let mut b = watch(&w).await;
    w.api.captions().push(caption("alexia", "both of you", true));
    for s in [&mut a, &mut b] {
        let got = read_until(s, "both of you").await;
        assert!(got.contains(r#""who":"alexia""#));
        assert!(got.contains(r#""done":true"#));
    }
}

#[tokio::test]
async fn nobody_watching_is_fine() {
    let w = world().await;
    let feed = w.api.captions();
    assert_eq!(feed.watching(), 0);
    feed.push(caption("you", "said to no one", true));
    assert_eq!(feed.watching(), 0);
    // Nothing was kept: a watcher that comes later sees only what is said after.
    let mut s = watch(&w).await;
    feed.push(caption("you", "said to someone", true));
    let got = read_until(&mut s, "said to someone").await;
    assert!(!got.contains("said to no one"), "{got}");
}

#[tokio::test]
async fn page_served_without_token_text_mentions_window() {
    let w = world().await;
    let page = get(&w, "/captions", None).await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(page.to_ascii_lowercase().contains("text/html"));
    assert!(page.contains("Open this from Alexia's window."));
    assert!(page.contains("/api/captions"));
    assert!(!page.contains("localhost"));
    // The page carries the token as the window's others do, so a rebound Host is refused.
    let mut s = TcpStream::connect(("127.0.0.1", w.port)).await.unwrap();
    s.write_all(b"GET /captions HTTP/1.1\r\nHost: 127.0.0.1.attacker.example\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(WAIT, s.read_to_end(&mut raw))
        .await
        .unwrap()
        .unwrap();
    let refused = String::from_utf8_lossy(&raw);
    assert!(refused.starts_with("HTTP/1.1 403"), "{refused}");
    assert!(!refused.contains(w.api.token()));
}

#[tokio::test]
async fn watching_counts() {
    let w = world().await;
    let feed = w.api.captions();
    assert_eq!(feed.watching(), 0);
    let a = watch(&w).await;
    assert_eq!(feed.watching(), 1);
    let b = watch(&w).await;
    assert_eq!(feed.watching(), 2);
    // A watcher that goes away stops counting once the server finds the socket closed, which
    // it does when it next writes; so keep saying something until it does.
    drop(a);
    let began = Instant::now();
    while feed.watching() != 1 {
        assert!(began.elapsed() < WAIT, "a closed watcher still counts");
        feed.push(caption("you", "still here", false));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    drop(b);
}
