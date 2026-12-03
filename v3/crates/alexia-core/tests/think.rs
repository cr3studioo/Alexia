// SPDX-License-Identifier: AGPL-3.0-only
//! P7-03 (RS-07): deep thinking. `catalog::reasons`, the Deep shape of `Router::step`, the
//! `/think` command per conversation, `lane::think_prefix`, and `FastChat` handing a thinking
//! conversation's turns to the task lane. Fake providers answer at once; no network.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use alexia_core::agent::{Agent, AgentParts};
use alexia_core::catalog::{reasons, Catalog};
use alexia_core::chat::{Caps, FastChat};
use alexia_core::checker::Checker;
use alexia_core::commands::{run, THINK_OFF, THINK_ON};
use alexia_core::free::{Auth, FreeRow};
use alexia_core::lane::{lane, think_prefix};
use alexia_core::router::{set_thinking, thinking, Router, StepAsk};
use alexia_core::{
    Ask, Brain, BrainError, Budget, Bus, ChatChunk, ChatDone, ChatRequest, Job, Lane, Limits,
    ModelInfo, Origin, Provider, ProviderError, Question, Steer, ToolCtx, ToolOutcome, ToolSpec,
    Tooling, Turn,
};
use alexia_mcp::{HostConfig, McpHost, NoUpcalls, Timings};
use alexia_store::{now_ms, Content, Layout, MessageBody, Role, SessionId, Store};
use serde_json::{Map, Value};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const BUDGET: Budget = Budget {
    first_byte_ms: 20_000,
};

/// Answers "ok" at once, or fails every request when `fail`; remembers every model asked, in
/// the order asked.
struct Fake {
    id: String,
    models: Vec<ModelInfo>,
    fail: bool,
    asked: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl Provider for Fake {
    fn id(&self) -> &str {
        &self.id
    }
    async fn models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        Ok(self.models.clone())
    }
    async fn chat(
        &self,
        _: &ChatRequest,
        model: &str,
        out: mpsc::Sender<ChatChunk>,
        _: CancellationToken,
    ) -> Result<ChatDone, ProviderError> {
        self.asked
            .lock()
            .unwrap()
            .push(format!("{}/{model}", self.id));
        if self.fail {
            return Err(ProviderError::Unreachable);
        }
        let _ = out.send(ChatChunk::Text("ok".into())).await;
        Ok(ChatDone {
            model: model.into(),
            provider: self.id.clone(),
            tokens_in: 3,
            tokens_out: 1,
            cost: 0.0,
            first_byte_ms: None,
        })
    }
}

fn info(id: &str, free: bool) -> ModelInfo {
    ModelInfo {
        id: id.into(),
        context: 32_768,
        free,
        tools: true,
        vision: false,
    }
}

fn row(id: &str) -> FreeRow {
    FreeRow {
        id: id.into(),
        base_url: format!("http://{id}.invalid/v1"),
        models_path: Some("/models".into()),
        headers: Vec::new(),
        auth: Auth::Optional,
        all_free: true,
        rpm: None,
        rpd: None,
        router: false,
    }
}

fn temp(what: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "alexia-think-test-{what}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ))
}

struct World {
    router: Arc<Router>,
    store: Arc<Store>,
    asked: Arc<Mutex<Vec<String>>>,
    cache: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.cache);
    }
}

impl World {
    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

/// Provider "p" listing `models` behind a real catalog (refreshed once) and router.
async fn world(models: Vec<ModelInfo>, fail: bool) -> World {
    let cache = temp("catalog");
    let asked = Arc::new(Mutex::new(Vec::new()));
    let p: Arc<dyn Provider> = Arc::new(Fake {
        id: "p".into(),
        models,
        fail,
        asked: asked.clone(),
    });
    let catalog = Arc::new(Catalog::new(vec![p.clone()], vec![row("p")], cache.clone()));
    catalog.refresh().await;
    let store = Arc::new(Store::open_in_memory().unwrap());
    World {
        router: Arc::new(Router::new(vec![p], catalog, store.clone())),
        store,
        asked,
        cache,
    }
}

fn request(text: &str) -> ChatRequest {
    let body: MessageBody =
        serde_json::from_value(serde_json::json!({ "content": Content::Text(text.into()) }))
            .unwrap();
    ChatRequest {
        messages: vec![(Role::User, body)],
        system: None,
        tools: Vec::new(),
        max_tokens: None,
    }
}

async fn step(w: &World, ask: &StepAsk) -> Result<ChatDone, ProviderError> {
    let (tx, _rx) = mpsc::channel(64);
    w.router
        .step(
            &request("think it through"),
            ask,
            BUDGET,
            tx,
            CancellationToken::new(),
        )
        .await
}

fn thinking_step(job: Job) -> StepAsk {
    StepAsk {
        job,
        think: true,
        ..Default::default()
    }
}

/// Two reasoning and three plain models, none of them a router, all untried.
fn five() -> Vec<ModelInfo> {
    vec![
        info("llama-3.3-70b", true),
        info("qwq-32b", true),
        info("mistral-small-24b", true),
        info("deepseek-r1-671b", true),
        info("gemma-3-12b", true),
    ]
}

#[test]
fn reasons_matches_reasoning_ids() {
    for (id, want) in [
        ("deepseek-r1", true),
        ("deepseek/deepseek-r1:free", true),
        ("DeepSeek-R1-Distill-Llama-70B", true),
        ("qwq-32b", true),
        ("qwen3-235b", true),
        ("Qwen3.6-27B", true),
        ("gpt-oss-120b", true),
        ("openai/gpt-oss-20b:free", true),
        ("magistral-medium", true),
        ("deepseek-reasoner", true),
        ("phi-4-reasoning-plus", true),
        ("o4-mini", true),
        ("o3", true),
        ("kimi-k2-thinking", true),
        ("gpt-4o", false),
        ("llama-3.3-70b", false),
        ("or1on", false),
        ("qwen2.5-72b", false),
        ("mistral-small-24b", false),
        ("pro3", false),
        ("", false),
    ] {
        assert_eq!(reasons(id), want, "{id}");
    }
}

#[tokio::test]
async fn deep_shape_puts_reasoning_first() {
    // Every model fails, so the race asks them one after another in the queue's order.
    let w = world(five(), true).await;
    assert!(step(&w, &thinking_step(Job::Step)).await.is_err());
    assert_eq!(
        w.asked(),
        [
            "p/deepseek-r1-671b",
            "p/qwq-32b",
            "p/llama-3.3-70b",
            "p/mistral-small-24b",
            "p/gemma-3-12b",
        ],
        "reasoning models first, each group larger first"
    );

    // Without thinking a plan is larger first, reasoning or not.
    let plain = world(five(), true).await;
    let ask = StepAsk {
        job: Job::Plan,
        ..Default::default()
    };
    assert!(step(&plain, &ask).await.is_err());
    assert_eq!(
        plain.asked(),
        [
            "p/deepseek-r1-671b",
            "p/llama-3.3-70b",
            "p/qwq-32b",
            "p/mistral-small-24b",
            "p/gemma-3-12b",
        ]
    );

    // A chat step thinks too.
    let chat = world(five(), true).await;
    assert!(step(&chat, &thinking_step(Job::Chat)).await.is_err());
    assert_eq!(chat.asked()[..2], ["p/deepseek-r1-671b", "p/qwq-32b"]);

    // A check never thinks: the chat order, larger first among these untried models.
    let check = world(five(), true).await;
    assert!(step(&check, &thinking_step(Job::Check)).await.is_err());
    assert_eq!(
        check.asked()[..3],
        ["p/deepseek-r1-671b", "p/llama-3.3-70b", "p/qwq-32b"]
    );
}

#[tokio::test]
async fn pins_still_first_when_thinking() {
    let w = world(five(), false).await;
    w.router
        .set_pins(Job::Step, vec!["p/gemma-3-12b".into()])
        .unwrap();
    let done = step(&w, &thinking_step(Job::Step)).await.unwrap();
    assert_eq!(done.model, "gemma-3-12b");
    assert_eq!(w.asked(), ["p/gemma-3-12b"]);
    assert!(w.router.take_notes(None).is_empty());
}

#[tokio::test]
async fn never_asks_a_paid_model_when_thinking() {
    // The catalog lists two paid reasoning models and the owner pins one; a paid runtime
    // provider offers a reasoning model too.
    let w = world(
        vec![
            info("deepseek-r1-671b", false),
            info("qwq-32b", false),
            info("llama-3.3-70b", true),
        ],
        false,
    )
    .await;
    let pricey: Arc<dyn Provider> = Arc::new(Fake {
        id: "pricey".into(),
        models: vec![info("o3", false)],
        fail: false,
        asked: w.asked.clone(),
    });
    w.router.set_provider(pricey, false);
    w.router
        .set_pins(
            Job::Step,
            vec!["p/deepseek-r1-671b".into(), "subscription:pricey".into()],
        )
        .unwrap();
    let done = step(&w, &thinking_step(Job::Step)).await.unwrap();
    assert_eq!(done.model, "llama-3.3-70b");
    assert_eq!(w.asked(), ["p/llama-3.3-70b"]);
}

// ---- the command, the lane and the chat brain ----

struct NoTools;

#[async_trait::async_trait]
impl Tooling for NoTools {
    async fn list(&self) -> Vec<ToolSpec> {
        Vec::new()
    }
    async fn call(&self, name: &str, _: Map<String, Value>, _: ToolCtx) -> ToolOutcome {
        ToolOutcome {
            text: format!("{name} done"),
            ok: true,
            files: Vec::new(),
            final_text: None,
            undo: None,
            card: None,
        }
    }
}

struct Yes;

#[async_trait::async_trait]
impl Ask for Yes {
    async fn confirm(&self, _: &Origin, _: &Question, _: CancellationToken) -> bool {
        true
    }
}

struct NoCaps;

#[async_trait::async_trait]
impl Caps for NoCaps {
    fn answers(&self, _: &str) -> bool {
        false
    }
    async fn call(&self, _: &str, _: Map<String, Value>, _: CancellationToken) -> Option<String> {
        None
    }
}

fn turn(session: SessionId, text: &str) -> Turn {
    Turn {
        session,
        origin: Origin::Window,
        content: Content::Text(text.into()),
        files: Vec::new(),
        received_at: now_ms(),
        steer: Steer::none(),
    }
}

#[tokio::test]
async fn think_toggle_per_session() {
    let w = world(five(), false).await;
    let root = temp("agent");
    std::fs::create_dir_all(root.join("ext")).unwrap();
    let host = McpHost::new(
        HostConfig {
            layout: Layout::new(root.join("data")),
            plugin_dirs: vec![root.join("ext")],
            node: PathBuf::from("node"),
            timings: Timings::default(),
            dial: None,
        },
        w.store.clone(),
        Arc::new(NoUpcalls),
        Arc::new(|_| {}),
    );
    host.start(&[]).await.unwrap();
    let agent = Agent::new(AgentParts {
        router: w.router.clone(),
        tools: Arc::new(NoTools),
        store: w.store.clone(),
        bus: Bus::new(64),
        ask: Arc::new(Yes),
        checker: Arc::new(Checker::new(None)),
        caps: Arc::new(NoCaps),
        layout: Layout::new(root.join("data")),
        limits: Limits::default(),
        host: host.clone(),
    });
    let one = w.store.create_session(None).unwrap();
    let other = w.store.create_session(None).unwrap();
    let say = |session: SessionId, text: &'static str| {
        let agent = agent.clone();
        async move {
            run(&agent, &turn(session, text), CancellationToken::new())
                .await
                .unwrap()
                .text
        }
    };

    assert!(!thinking(&w.store, one));
    assert_eq!(say(one, "/think status").await, THINK_OFF);
    assert_eq!(say(one, "/think").await, THINK_ON);
    assert!(thinking(&w.store, one));
    assert!(
        !thinking(&w.store, other),
        "the other conversation is unaffected"
    );
    assert_eq!(say(other, "/think status").await, THINK_OFF);
    assert_eq!(say(one, "/think status").await, THINK_ON);
    assert_eq!(say(one, "/think").await, THINK_OFF);
    assert!(!thinking(&w.store, one));

    assert_eq!(say(one, "/think on").await, THINK_ON);
    assert_eq!(say(one, "/think on").await, THINK_ON, "on stays on");
    assert_eq!(say(other, "/think off").await, THINK_OFF);
    assert!(thinking(&w.store, one));
    assert!(!thinking(&w.store, other));
    assert_eq!(say(one, "/think off").await, THINK_OFF);
    assert!(!thinking(&w.store, one));
    assert!(w.asked().is_empty(), "no model answers a command");

    // An unreadable value is off.
    w.store
        .kv_set("_core", "think", &Value::String("garbage".into()))
        .unwrap();
    assert!(!thinking(&w.store, one));
    set_thinking(&w.store, one, true).unwrap();
    assert!(thinking(&w.store, one));
    host.shutdown().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn think_prefix_parses() {
    assert_eq!(think_prefix("/think plan my week"), Some("plan my week"));
    assert_eq!(
        think_prefix("  /think   compare these two offers  "),
        Some("compare these two offers")
    );
    assert_eq!(think_prefix("/think on"), None);
    assert_eq!(think_prefix("/think off"), None);
    assert_eq!(think_prefix("/think status"), None);
    assert_eq!(think_prefix("/think"), None);
    assert_eq!(think_prefix("/think   "), None);
    assert_eq!(think_prefix("/thinking about it"), None);
    assert_eq!(think_prefix("think plan my week"), None);
}

#[test]
fn lane_think_task_is_task() {
    let of = |text: &str| lane(&Content::Text(text.into()));
    assert_eq!(of("/think plan my week"), Lane::Task);
    assert_eq!(of("/think why is the sky blue"), Lane::Task);
    assert_eq!(of("/think"), Lane::Command);
    assert_eq!(of("/think on"), Lane::Command);
    assert_eq!(of("/think status"), Lane::Command);
    assert_eq!(of("/help"), Lane::Command);
    assert_eq!(of("hi there"), Lane::Chat);
}

#[tokio::test]
async fn fast_chat_escalates_when_thinking() {
    let w = world(vec![info("llama-3.3-70b", true)], false).await;
    let chat = FastChat::new(
        w.router.clone(),
        Arc::new(NoCaps),
        w.store.clone(),
        Budget::CHAT,
    );
    let session = w.store.create_session(None).unwrap();
    set_thinking(&w.store, session, true).unwrap();

    let (tx, mut rx) = mpsc::channel(256);
    let got = chat
        .reply(turn(session, "hi"), tx, CancellationToken::new())
        .await;
    assert!(matches!(got, Err(BrainError::NeedsTask)), "{got:?}");
    assert!(rx.try_recv().is_err(), "nothing was drafted");
    assert!(w.asked().is_empty(), "no model was asked");
    assert!(
        w.store.history(session, None).unwrap().is_empty(),
        "nothing was stored"
    );

    // Off again: the chat lane answers.
    set_thinking(&w.store, session, false).unwrap();
    let (tx, _rx) = mpsc::channel(256);
    let reply = chat
        .reply(turn(session, "hi"), tx, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(reply.text, "ok");
    assert_eq!(w.asked(), ["p/llama-3.3-70b"]);
}
