// SPDX-License-Identifier: AGPL-3.0-only
//! P7-04 (RS-08): plan first. A task-lane owner turn gets one planning step; a big plan (or
//! `/plan <task>`, or `always`) is shown and asked about; a "no" ends the turn with one
//! sentence; the plan goes on as a standing line. Also `/think <task>`: the prefix is stripped,
//! every step thinks, and the ceiling doubles.
//!
//! A scripted provider behind a real Router and Catalog, an in-memory store, a fake Ask and
//! fake tools, as in `tests/agent.rs`. No network, no plugin process.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

mod scratch;
use scratch::Scratch;

use alexia_core::agent::{Agent, AgentParts};
use alexia_core::catalog::Catalog;
use alexia_core::chat::Caps;
use alexia_core::checker::Checker;
use alexia_core::free::{Auth, FreeRow};
use alexia_core::lane::{lane, plan_prefix};
use alexia_core::plan::{self, plan_first, set_plan_first, Plan, PlanFirst};
use alexia_core::router::{set_thinking, Router};
use alexia_core::{
    Ask, Brain, Bus, ChatChunk, ChatDone, ChatRequest, JobId, Lane, Limits, ModelInfo, Origin,
    Provider, ProviderError, Question, Reply, Steer, ToolCtx, ToolOutcome, ToolSpec, Tooling, Turn,
};
use alexia_mcp::{HostConfig, McpHost, NoUpcalls, Timings};
use alexia_store::{Content, Layout, Role, SessionId, Store, ToolCall};
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Generous: a slow, loaded Windows machine still gets there.
const GENEROUS: Duration = Duration::from_secs(60);
/// Larger, so a plain plan step and a plain first step go to it first.
const LARGE: &str = "llama-3.3-70b";
/// A reasoning model: a thinking step goes to it first.
const REASONS: &str = "qwq-32b";

// ---- the scripted model ----

/// What the model says to a request: chunks, or busy (`None`).
type Script = Arc<dyn Fn(&ChatRequest) -> Option<Vec<ChatChunk>> + Send + Sync>;
type Asked = Arc<Mutex<Vec<(String, ChatRequest)>>>;

struct FakeModel {
    script: Script,
    asked: Asked,
}

#[async_trait::async_trait]
impl Provider for FakeModel {
    fn id(&self) -> &str {
        "p"
    }
    async fn models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        Ok(vec![info(LARGE), info(REASONS)])
    }
    async fn chat(
        &self,
        req: &ChatRequest,
        model: &str,
        out: mpsc::Sender<ChatChunk>,
        _: CancellationToken,
    ) -> Result<ChatDone, ProviderError> {
        self.asked.lock().unwrap().push((model.into(), req.clone()));
        let Some(chunks) = (self.script)(req) else {
            return Err(ProviderError::Busy {
                retry_after_ms: None,
            });
        };
        for c in chunks {
            let _ = out.send(c).await;
        }
        Ok(ChatDone {
            model: model.into(),
            provider: "p".into(),
            tokens_in: 1,
            tokens_out: 1,
            cost: 0.0,
            first_byte_ms: None,
        })
    }
}

fn info(id: &str) -> ModelInfo {
    ModelInfo {
        id: id.into(),
        context: 32_768,
        free: true,
        tools: true,
        vision: false,
    }
}

fn is_plan(req: &ChatRequest) -> bool {
    req.system.as_deref() == Some(plan::SYSTEM)
}

/// The planning step writes `plan` (None: it fails); the run answers "Done.".
fn planning(plan: Option<&'static str>) -> Script {
    Arc::new(move |req| {
        if is_plan(req) {
            plan.map(|p| vec![ChatChunk::Text(p.into())])
        } else {
            Some(vec![ChatChunk::Text("Done.".into())])
        }
    })
}

fn call(n: usize) -> ChatChunk {
    ChatChunk::ToolCall(ToolCall {
        id: format!("c{n}"),
        name: "look".into(),
        arguments: json!({ "q": n }).to_string(),
    })
}

/// Every model turn calls `look` with new arguments: only the ceiling ends the run.
fn looping() -> Script {
    Arc::new(|req| {
        let n = req
            .messages
            .iter()
            .filter(|(r, _)| *r == Role::Assistant)
            .count();
        Some(vec![call(n)])
    })
}

// ---- the fakes around it ----

struct FakeAsk {
    yes: bool,
    asked: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl Ask for FakeAsk {
    async fn confirm(&self, _: &Origin, q: &Question, _: CancellationToken) -> bool {
        self.asked.lock().unwrap().push(q.text.clone());
        self.yes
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

type Calls = Arc<Mutex<Vec<String>>>;

struct FakeTools {
    ran: Calls,
}

#[async_trait::async_trait]
impl Tooling for FakeTools {
    async fn list(&self) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "look".into(),
            description: "Look something up.".into(),
            params: json!({ "type": "object" }),
            annotations: Some(
                serde_json::from_value(json!({ "readOnlyHint": true, "destructiveHint": false }))
                    .unwrap(),
            ),
            reviewed: true,
            plugin: None,
            words: "look something up".into(),
        }]
    }
    async fn call(&self, name: &str, _: Map<String, Value>, _: ToolCtx) -> ToolOutcome {
        self.ran.lock().unwrap().push(name.into());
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

// ---- the world ----

struct World {
    agent: Arc<Agent>,
    store: Arc<Store>,
    asked: Asked,
    questions: Arc<Mutex<Vec<String>>>,
    ran: Calls,
    host: McpHost,
    _root: Scratch,
}

async fn world(script: Script, yes: bool, limits: Limits) -> World {
    let root = Scratch::new("plan-first");
    std::fs::create_dir_all(root.join("ext")).unwrap();
    std::fs::create_dir_all(root.join("data")).unwrap();
    let asked: Asked = Arc::default();
    let p: Arc<dyn Provider> = Arc::new(FakeModel {
        script,
        asked: asked.clone(),
    });
    let row = FreeRow {
        id: "p".into(),
        base_url: "http://p.invalid/v1".into(),
        models_path: Some("/models".into()),
        headers: Vec::new(),
        auth: Auth::Optional,
        all_free: true,
        rpm: None,
        rpd: None,
        router: false,
    };
    let catalog = Arc::new(Catalog::new(
        vec![p.clone()],
        vec![row],
        root.join("catalog.json"),
    ));
    catalog.refresh().await;
    let store = Arc::new(Store::open_in_memory().unwrap());
    let router = Arc::new(Router::new(vec![p], catalog, store.clone()));
    let host = McpHost::new(
        HostConfig {
            layout: Layout::new(root.join("data")),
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
    let questions: Arc<Mutex<Vec<String>>> = Arc::default();
    let ran: Calls = Arc::default();
    let agent = Agent::new(AgentParts {
        router,
        tools: Arc::new(FakeTools { ran: ran.clone() }),
        store: store.clone(),
        bus: Bus::new(64),
        ask: Arc::new(FakeAsk {
            yes,
            asked: questions.clone(),
        }),
        checker: Arc::new(Checker::new(None)),
        caps: Arc::new(NoCaps),
        layout: Layout::new(root.join("data")),
        limits,
        host: host.clone(),
    });
    World {
        agent,
        store,
        asked,
        questions,
        ran,
        host,
        _root: root,
    }
}

/// One task-lane turn, as the gateway hands it to the agent.
async fn turn(w: &World, origin: Origin, session: SessionId, said: &str) -> Reply {
    let (tx, mut rx) = mpsc::channel(256);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let t = Turn {
        session,
        origin,
        content: Content::Text(said.into()),
        files: Vec::new(),
        received_at: 0,
        steer: Steer::none(),
    };
    tokio::time::timeout(GENEROUS, w.agent.reply(t, tx, CancellationToken::new()))
        .await
        .expect("the turn finished")
        .expect("the turn answered")
}

async fn desk(w: &World, said: &str) -> (SessionId, Reply) {
    let session = w.store.create_session(None).unwrap();
    let r = turn(w, Origin::Desktop, session, said).await;
    (session, r)
}

fn plan_requests(w: &World) -> usize {
    w.asked
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, r)| is_plan(r))
        .count()
}

/// The system prompt of the run's first request (the first that is not the plan step's).
fn run_system(w: &World) -> String {
    w.asked
        .lock()
        .unwrap()
        .iter()
        .find(|(_, r)| !is_plan(r))
        .and_then(|(_, r)| r.system.clone())
        .expect("the run asked a model")
}

fn questions(w: &World) -> Vec<String> {
    w.questions.lock().unwrap().clone()
}

fn three() -> Plan {
    Plan {
        steps: vec![
            "Find the photos".into(),
            "Sort them".into(),
            "Report".into(),
        ],
    }
}

const THREE: &str = "1. Find the photos\n2. Sort them\n3. Report";

// ---- plan first ----

#[tokio::test]
async fn big_asks_for_three_steps() {
    let w = world(planning(Some(THREE)), true, Limits::default()).await;
    assert_eq!(plan_first(&w.store), PlanFirst::Big, "the default");
    let (_, r) = desk(&w, "organise my photos").await;
    assert_eq!(r.text, "Done.");
    assert_eq!(r.lane, Lane::Task);
    assert_eq!(questions(&w), [plan::question(&three())]);
    assert!(plan_requests(&w) >= 1);
    // The plan step asks for a plan, and offers no tools.
    {
        let asked = w.asked.lock().unwrap();
        let (_, first) = &asked[0];
        assert!(is_plan(first));
        assert!(first.tools.is_empty());
        assert!(first.messages[0]
            .1
            .content
            .text()
            .contains("organise my photos"));
    }
    let system = run_system(&w);
    assert!(
        system.contains(&format!("Your plan:\n{}", three().numbered())),
        "{system}"
    );
    w.host.shutdown().await;
}

#[tokio::test]
async fn big_goes_on_for_two_steps_with_plan_in_standing() {
    let w = world(
        planning(Some("Sure:\n- Open the file\n- Fix the typo")),
        true,
        Limits::default(),
    )
    .await;
    let (_, r) = desk(&w, "fix the typo in my notes").await;
    assert_eq!(r.text, "Done.");
    assert!(questions(&w).is_empty(), "two steps go on without asking");
    let system = run_system(&w);
    assert!(
        system.contains("Your plan:\n1. Open the file\n2. Fix the typo"),
        "{system}"
    );
    w.host.shutdown().await;
}

#[tokio::test]
async fn owner_no_stops_with_change_sentence() {
    let w = world(planning(Some(THREE)), false, Limits::default()).await;
    let (session, r) = desk(&w, "organise my photos").await;
    assert_eq!(r.text, plan::CHANGE);
    assert_eq!(r.lane, Lane::Task);
    assert_eq!(questions(&w).len(), 1);
    // Nothing else ran: every request was the plan step's (the race may ask two models),
    // and no tool was called.
    assert_eq!(plan_requests(&w), w.asked.lock().unwrap().len());
    assert!(w.ran.lock().unwrap().is_empty());
    let rows = w.store.history(session, None).unwrap();
    let roles: Vec<Role> = rows.iter().map(|m| m.role).collect();
    assert_eq!(roles, [Role::User, Role::Assistant]);
    assert_eq!(rows[1].body.content.text(), plan::CHANGE);
    w.host.shutdown().await;
}

#[tokio::test]
async fn off_never_plans() {
    let w = world(planning(Some(THREE)), true, Limits::default()).await;
    set_plan_first(&w.store, PlanFirst::Off).unwrap();
    assert_eq!(plan_first(&w.store), PlanFirst::Off);
    let (_, r) = desk(&w, "organise my photos").await;
    assert_eq!(r.text, "Done.");
    assert_eq!(plan_requests(&w), 0);
    assert!(questions(&w).is_empty());
    assert!(!run_system(&w).contains("Your plan:"));
    w.host.shutdown().await;
}

#[tokio::test]
async fn plan_prefix_always_asks() {
    assert_eq!(plan_prefix("/plan tidy the desk"), Some("tidy the desk"));
    for not in [
        "/plan",
        "/plan on",
        "/plan off",
        "/plan big",
        "/plan always",
        "/plan status",
    ] {
        assert_eq!(plan_prefix(not), None, "{not}");
        assert_eq!(lane(&Content::Text(not.into())), Lane::Command, "{not}");
    }
    assert_eq!(plan_prefix("/planet"), None);
    assert_eq!(
        lane(&Content::Text("/plan tidy the desk".into())),
        Lane::Task
    );

    // Off, and a one-step plan: `/plan` still shows it and asks.
    let w = world(planning(Some("1. Tidy the desk")), true, Limits::default()).await;
    set_plan_first(&w.store, PlanFirst::Off).unwrap();
    let (session, r) = desk(&w, "/plan tidy the desk").await;
    assert_eq!(r.text, "Done.");
    assert_eq!(
        questions(&w),
        [plan::question(&Plan {
            steps: vec!["Tidy the desk".into()]
        })]
    );
    // The task is stored without the prefix.
    let rows = w.store.history(session, None).unwrap();
    assert_eq!(rows[0].body.content.text(), "tidy the desk");

    // Always asks for one step too, without the prefix.
    let w2 = world(planning(Some("1. Tidy the desk")), true, Limits::default()).await;
    set_plan_first(&w2.store, PlanFirst::Always).unwrap();
    desk(&w2, "tidy the desk").await;
    assert_eq!(questions(&w2).len(), 1);
    w.host.shutdown().await;
    w2.host.shutdown().await;
}

#[tokio::test]
async fn scheduler_origin_never_asks() {
    let w = world(planning(Some(THREE)), true, Limits::default()).await;
    set_plan_first(&w.store, PlanFirst::Always).unwrap();
    let session = w.store.create_session(None).unwrap();
    let r = turn(
        &w,
        Origin::Scheduler { job: JobId(1) },
        session,
        "organise my photos",
    )
    .await;
    assert_eq!(r.text, "Done.");
    assert_eq!(plan_requests(&w), 0, "a scheduled run is not planned first");
    assert!(questions(&w).is_empty());
    w.host.shutdown().await;
}

#[tokio::test]
async fn plan_failure_goes_on() {
    // Every planning request fails.
    let w = world(planning(None), true, Limits::default()).await;
    let (_, r) = desk(&w, "organise my photos").await;
    assert_eq!(r.text, "Done.");
    assert!(plan_requests(&w) >= 1, "the plan step was tried");
    assert!(questions(&w).is_empty());
    assert!(!run_system(&w).contains("Your plan:"));

    // A plan step that writes no list goes on the same way.
    let w2 = world(
        planning(Some("I would just do it.")),
        true,
        Limits::default(),
    )
    .await;
    let (_, r) = desk(&w2, "organise my photos").await;
    assert_eq!(r.text, "Done.");
    assert!(questions(&w2).is_empty());
    assert!(!run_system(&w2).contains("Your plan:"));
    w.host.shutdown().await;
    w2.host.shutdown().await;
}

#[test]
fn plan_parse_numbered_and_bullets() {
    let p = Plan::parse("Here is the plan:\n1. Find it\n2) Read it\n3. Answer").unwrap();
    assert_eq!(p.steps, ["Find it", "Read it", "Answer"]);
    assert_eq!(p.numbered(), "1. Find it\n2. Read it\n3. Answer");
    let p = Plan::parse("- one\n* two\n• three").unwrap();
    assert_eq!(p.steps, ["one", "two", "three"]);
    assert_eq!(Plan::parse("No list here."), None);
    assert_eq!(Plan::parse(""), None);
    // At most 12 steps, each at most 200 characters.
    let many: String = (1..=15).map(|i| format!("{i}. step {i}\n")).collect();
    assert_eq!(Plan::parse(&many).unwrap().steps.len(), 12);
    let long = format!("- {}", "y".repeat(300));
    assert_eq!(Plan::parse(&long).unwrap().steps[0].chars().count(), 200);
    assert_eq!(
        plan::question(&p),
        "Here's my plan:\n\n1. one\n2. two\n3. three\n\nGo ahead?"
    );
    assert_eq!(plan::CHANGE, "Tell me what to change, and I'll plan again.");
}

// ---- thinking ----

#[tokio::test]
async fn think_prefix_stripped_and_step_asks_think() {
    let w = world(planning(Some("1. Look")), true, Limits::default()).await;
    let (session, r) = desk(&w, "/think organise my photos").await;
    assert_eq!(r.text, "Done.");
    let rows = w.store.history(session, None).unwrap();
    assert_eq!(rows[0].body.content.text(), "organise my photos");
    // The plan step and the run's step each went to the reasoning model first (the deep
    // shape), and it answered.
    assert_eq!(first_asked(&w), (REASONS.to_owned(), REASONS.to_owned()));
    assert_eq!(rows[1].model.as_deref(), Some(REASONS));
    assert!(w
        .asked
        .lock()
        .unwrap()
        .iter()
        .all(|(_, req)| !said_any(req, "/think")));

    // Without thinking, the same turn plans and starts on the larger model.
    let plain = world(planning(Some("1. Look")), true, Limits::default()).await;
    let (session, _) = desk(&plain, "organise my photos").await;
    assert_eq!(first_asked(&plain), (LARGE.to_owned(), LARGE.to_owned()));
    let rows = plain.store.history(session, None).unwrap();
    assert_eq!(rows[1].model.as_deref(), Some(LARGE));
    w.host.shutdown().await;
    plain.host.shutdown().await;
}

/// The model asked first for the plan step, and for the run's first step. The race starts
/// the queue's head first (a current-thread runtime runs spawned tasks in order).
fn first_asked(w: &World) -> (String, String) {
    let asked = w.asked.lock().unwrap();
    let first = |plan: bool| {
        asked
            .iter()
            .find(|(_, r)| is_plan(r) == plan)
            .map(|(m, _)| m.clone())
            .expect("asked")
    };
    (first(true), first(false))
}

fn said_any(req: &ChatRequest, needle: &str) -> bool {
    req.messages
        .iter()
        .any(|(_, b)| b.content.text().contains(needle))
}

#[tokio::test]
async fn thinking_doubles_ceiling() {
    let limits = || Limits {
        max_steps: 2,
        ..Limits::default()
    };
    let w = world(looping(), true, limits()).await;
    let session = w.store.create_session(None).unwrap();
    set_thinking(&w.store, session, true).unwrap();
    let r = turn(&w, Origin::Desktop, session, "keep looking").await;
    assert!(r.text.starts_with("I stopped after 4 steps"), "{}", r.text);
    assert_eq!(w.ran.lock().unwrap().len(), 4);

    // Not thinking: the ceiling it was given.
    let plain = world(looping(), true, limits()).await;
    let (_, r) = desk(&plain, "keep looking").await;
    assert!(r.text.starts_with("I stopped after 2 steps"), "{}", r.text);
    assert_eq!(plain.ran.lock().unwrap().len(), 2);

    // `/think <task>` doubles it for that one turn too.
    let once = world(looping(), true, limits()).await;
    let (_, r) = desk(&once, "/think keep looking").await;
    assert!(r.text.starts_with("I stopped after 4 steps"), "{}", r.text);
    w.host.shutdown().await;
    plain.host.shutdown().await;
    once.host.shutdown().await;
}
