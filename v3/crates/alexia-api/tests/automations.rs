// SPDX-License-Identifier: AGPL-3.0-only
//! P7-39: the Automations list and its actions, over a real `Api::serve` on `127.0.0.1:0` with
//! a temp store and a real `Scheduler` (not running, so nothing fires). Secrets live in the
//! in-memory backend.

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
use alexia_core::{Brain, BrainError, Bus, DraftSink, JobId, Limits, Origin, Reply, Turn, Urgency};
use alexia_gateway::{Asker, ChannelSet, WindowQuestions};
use alexia_mcp::{HostConfig, McpHost, NoUpcalls, Timings};
use alexia_scheduler::{Scheduler, Trigger};
use alexia_store::{now_ms, secrets, Layout, Store};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

/// Generous: a loaded Windows machine is slow.
const WAIT: Duration = Duration::from_secs(60);

/// No turn is run here: the scheduler is never started.
struct Idle;

#[async_trait::async_trait]
impl Brain for Idle {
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
    std::env::set_var("ALEXIA_SECRETS_IN_MEMORY", "1");
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("alexia-automations-{}-{n}", std::process::id()));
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
    let brain: Arc<dyn Brain> = Arc::new(Idle);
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

struct Answer {
    status: u16,
    body: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("JSON: {}", self.body))
    }
}

/// One request written by hand: `headers` as given, then `body` with its length.
async fn call(
    w: &World,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Answer {
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n",
        w.port
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if method != "GET" {
        req.push_str(&format!("content-length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    let mut bytes = req.into_bytes();
    bytes.extend_from_slice(body);
    let mut s = TcpStream::connect(("127.0.0.1", w.port)).await.unwrap();
    s.write_all(&bytes).await.unwrap();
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
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    Answer {
        status,
        body: String::from_utf8_lossy(&raw[split + 4..]).into_owned(),
    }
}

/// A window-gated request carrying the window token.
async fn window(w: &World, method: &str, path: &str, body: Option<Value>) -> Answer {
    let token = w.api.token().to_owned();
    let headers = [
        ("x-alexia-token", token.as_str()),
        ("content-type", "application/json"),
    ];
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    call(w, method, path, &headers, body.as_bytes()).await
}

fn add_job(w: &World, trigger: Trigger, prompt: &str) -> i64 {
    w.api
        .parts
        .scheduler
        .add(trigger, prompt, Urgency::High, Origin::Desktop)
        .unwrap()
        .0
}

fn jobs(w: &World) -> Vec<alexia_scheduler::Job> {
    w.api.parts.scheduler.jobs().unwrap()
}

async fn list(w: &World) -> Value {
    let a = window(w, "GET", "/api/automations", None).await;
    assert_eq!(a.status, 200, "{}", a.body);
    a.json()
}

async fn act(w: &World, path: &str, body: Value) -> Answer {
    window(w, "POST", &format!("/api/automations/{path}"), Some(body)).await
}

fn daily() -> Trigger {
    Trigger::Daily { hour: 8, minute: 0 }
}

#[tokio::test]
async fn lists_jobs_watches_and_hooks() {
    let w = world().await;
    let job = add_job(&w, daily(), "Check the portal\nsecond line");
    let watch = Trigger::Watch {
        cap: "page.text".into(),
        args: Default::default(),
        every_ms: 600_000,
    };
    let watch = add_job(&w, watch, "Tell me what changed");
    Api::add_hook(&w.api.parts.store, "list-hook", "Say the build is done").unwrap();
    let ran = now_ms();
    w.api.parts.store.job_ran(job, ran, None, "ok").unwrap();

    let got = list(&w).await;
    assert_eq!(got["paused"], false);
    let items = got["items"].as_array().unwrap();
    assert_eq!(items.len(), 3, "{got}");
    assert_eq!(items[0]["kind"], "job");
    assert_eq!(items[0]["id"], job.to_string());
    assert_eq!(items[0]["title"], "Check the portal");
    assert_eq!(items[0]["when"], "every day at 08:00");
    assert!(items[0]["next"].as_i64().unwrap() > ran);
    assert_eq!(items[0]["last"], json!({ "at": ran, "outcome": "ok" }));
    assert_eq!(items[1]["kind"], "watch");
    assert_eq!(items[1]["id"], watch.to_string());
    assert_eq!(
        items[1]["when"],
        "when page.text changes, checked every 10 min"
    );
    assert_eq!(items[1]["last"], Value::Null);
    assert_eq!(items[2]["kind"], "hook");
    assert_eq!(items[2]["id"], "list-hook");
    assert_eq!(items[2]["next"], Value::Null);

    w.api.parts.scheduler.pause();
    assert_eq!(list(&w).await["paused"], true);
}

#[tokio::test]
async fn run_now_adds_at_job() {
    let w = world().await;
    let id = add_job(&w, daily(), "Check the portal");
    let before = now_ms();
    let a = act(&w, &format!("job/{id}"), json!({ "action": "run_now" })).await;
    assert_eq!(a.status, 200, "{}", a.body);
    let new = JobId(a.json()["job"].as_i64().unwrap());
    let all = jobs(&w);
    assert_eq!(all.len(), 2, "the original stays");
    let made = all.iter().find(|j| j.id == new).unwrap();
    assert!(
        matches!(made.trigger, Trigger::At { at } if at >= before + 1_000 && at <= now_ms() + 1_000)
    );
    assert_eq!(made.prompt, "Check the portal");
    assert_eq!(made.urgency, Urgency::High);
    assert_eq!(made.origin, Origin::Desktop);
    // A job is not a watch, and an unknown id is nothing.
    for path in [
        format!("watch/{id}"),
        "job/999".into(),
        "job/x".into(),
        "nope/1".into(),
    ] {
        let a = act(&w, &path, json!({ "action": "run_now" })).await;
        assert_eq!(a.status, 404, "{path}: {}", a.body);
    }
    assert_eq!(jobs(&w).len(), 2);
}

#[tokio::test]
async fn delete_cancels_job() {
    let w = world().await;
    let id = add_job(&w, daily(), "Check the portal");
    let path = format!("job/{id}");
    let a = act(&w, &path, json!({ "action": "delete" })).await;
    assert_eq!(a.status, 409, "{}", a.body);
    assert_eq!(jobs(&w).len(), 1, "not without a yes");
    let a = act(&w, &path, json!({ "action": "delete", "confirm": true })).await;
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(jobs(&w).is_empty());
}

#[tokio::test]
async fn delete_removes_hook_and_secret() {
    let w = world().await;
    Api::add_hook(&w.api.parts.store, "gone-hook", "Say so").unwrap();
    assert!(secrets::get("_core", "hook_gone_hook").unwrap().is_some());
    let yes = json!({ "action": "delete", "confirm": true });
    let a = act(&w, "hook/gone-hook", yes.clone()).await;
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(Api::hooks(&w.api.parts.store).unwrap().is_empty());
    assert!(secrets::get("_core", "hook_gone_hook").unwrap().is_none());
    assert_eq!(act(&w, "hook/gone-hook", yes).await.status, 404);
}

#[tokio::test]
async fn needs_window_token() {
    let w = world().await;
    let id = add_job(&w, daily(), "Check the portal");
    let a = call(&w, "GET", "/api/automations", &[], b"").await;
    assert_eq!(a.status, 403);
    let wrong = [("x-alexia-token", "not-the-token")];
    let body = json!({ "action": "delete", "confirm": true }).to_string();
    let path = format!("/api/automations/job/{id}");
    let a = call(&w, "POST", &path, &wrong, body.as_bytes()).await;
    assert_eq!(a.status, 403);
    assert_eq!(jobs(&w).len(), 1);
}
