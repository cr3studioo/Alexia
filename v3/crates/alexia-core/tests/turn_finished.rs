// SPDX-License-Identifier: AGPL-3.0-only
//! P7-04: after every answered owner turn, core fans the exchange out to `turn.finished`
//! (both lanes; never a scheduled turn, a guest's turn or a private conversation), and nothing
//! waits for it. Also PE-06: `wish.note` keeps the newest 100 wishes, `/wishes` lists them
//! newest first, and the "can't do that yet" line is always among the standing lines.
//!
//! A fake provider behind a real Router and Catalog, an in-memory store, a fake `Caps` that
//! records `call_all`, and fake tools. No network, no plugin process.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod scratch;
use scratch::Scratch;

use alexia_core::agent::{note_wish, wishes, Agent, AgentParts, MOST_WISHES, WISH};
use alexia_core::catalog::Catalog;
use alexia_core::chat::{Caps, FastChat, TURN_FINISHED};
use alexia_core::checker::Checker;
use alexia_core::free::{Auth, FreeRow};
use alexia_core::plan::{set_plan_first, PlanFirst};
use alexia_core::prompt::{system, About, CANT_YET};
use alexia_core::router::Router;
use alexia_core::{
    Ask, Brain, BrainError, Budget, Bus, ChatChunk, ChatDone, ChatRequest, JobId, Lane, Limits,
    ModelInfo, Origin, Provider, ProviderError, Question, Reply, Steer, ToolCtx, ToolOutcome,
    ToolSpec, Tooling, Turn,
};
use alexia_mcp::{HostConfig, McpHost, NoUpcalls};
use alexia_store::{Content, Layout, Role, SessionId, Store, ToolCall};
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Generous: a slow, loaded Windows machine still gets there.
const GENEROUS: Duration = Duration::from_secs(30);
const MODEL: &str = "fake-70b";
/// How long the slow provider takes.
const SLOW: Duration = Duration::from_secs(10);

// ---- the fake model ----

type Script = Arc<dyn Fn(&ChatRequest) -> Vec<ChatChunk> + Send + Sync>;
type Asked = Arc<Mutex<Vec<ChatRequest>>>;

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
        Ok(vec![ModelInfo {
            id: MODEL.into(),
            context: 32_768,
            free: true,
            tools: true,
            vision: false,
        }])
    }
    async fn chat(
        &self,
        req: &ChatRequest,
        model: &str,
        out: mpsc::Sender<ChatChunk>,
        _: CancellationToken,
    ) -> Result<ChatDone, ProviderError> {
        self.asked.lock().unwrap().push(req.clone());
        for c in (self.script)(req) {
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

fn says(t: &'static str) -> Script {
    Arc::new(move |_| vec![ChatChunk::Text(t.into())])
}

// ---- the fake capabilities ----

/// Records every `call_all`; `slow` makes each one take [`SLOW`].
#[derive(Default)]
struct FakeCaps {
    all: Mutex<Vec<(String, Map<String, Value>)>>,
    slow: bool,
    /// Set once a slow `call_all` has finished.
    done: AtomicBool,
}

impl FakeCaps {
    fn fanned(&self) -> Vec<Map<String, Value>> {
        self.all
            .lock()
            .unwrap()
            .iter()
            .filter(|(c, _)| c == TURN_FINISHED)
            .map(|(_, a)| a.clone())
            .collect()
    }
}

#[async_trait::async_trait]
impl Caps for FakeCaps {
    fn answers(&self, _: &str) -> bool {
        false
    }
    async fn call(&self, _: &str, _: Map<String, Value>, _: CancellationToken) -> Option<String> {
        None
    }
    async fn call_all(&self, cap: &str, args: Map<String, Value>, per_call: Duration) {
        assert_eq!(per_call, Duration::from_secs(5), "5 s for each provider");
        self.all.lock().unwrap().push((cap.into(), args));
        if self.slow {
            tokio::time::sleep(SLOW).await;
            self.done.store(true, Ordering::SeqCst);
        }
    }
}

// ---- the fake tools ----

struct OneTool;

#[async_trait::async_trait]
impl Tooling for OneTool {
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

struct FakeAsk {
    asked: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl Ask for FakeAsk {
    async fn confirm(&self, _: &Origin, q: &Question, _: CancellationToken) -> bool {
        self.asked.lock().unwrap().push(q.text.clone());
        true
    }
}

// ---- the world ----

struct World {
    agent: Arc<Agent>,
    chat: FastChat,
    caps: Arc<FakeCaps>,
    store: Arc<Store>,
    asked: Asked,
    questions: Arc<Mutex<Vec<String>>>,
    host: McpHost,
    _root: Scratch,
}

async fn world(script: Script, slow: bool) -> World {
    let root = Scratch::new("turn-finished");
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
    // One request per task turn: no plan step in front of it.
    set_plan_first(&store, PlanFirst::Off).unwrap();
    let router = Arc::new(Router::new(vec![p], catalog, store.clone()));
    let host = McpHost::new(
        HostConfig {
            layout: Layout::new(root.join("data")),
            plugin_dirs: vec![root.join("ext")],
            node: PathBuf::from("node"),
            timings: alexia_mcp::Timings::default(),
            dial: None,
        },
        store.clone(),
        Arc::new(NoUpcalls),
        Arc::new(|_| {}),
    );
    host.start(&[]).await.unwrap();
    let caps = Arc::new(FakeCaps {
        slow,
        ..FakeCaps::default()
    });
    let questions: Arc<Mutex<Vec<String>>> = Arc::default();
    let agent = Agent::new(AgentParts {
        router: router.clone(),
        tools: Arc::new(OneTool),
        store: store.clone(),
        bus: Bus::new(64),
        ask: Arc::new(FakeAsk {
            asked: questions.clone(),
        }),
        checker: Arc::new(Checker::new(None)),
        caps: caps.clone(),
        layout: Layout::new(root.join("data")),
        limits: Limits::default(),
        host: host.clone(),
    });
    let chat = FastChat::new(router, caps.clone(), store.clone(), Budget::CHAT);
    World {
        agent,
        chat,
        caps,
        store,
        asked,
        questions,
        host,
        _root: root,
    }
}

fn telegram(chat: &str) -> Origin {
    Origin::Channel {
        channel: "telegram".into(),
        chat: chat.into(),
    }
}

#[derive(Clone, Copy)]
enum Via {
    Chat,
    Task,
}

async fn turn(
    w: &World,
    via: Via,
    origin: Origin,
    session: SessionId,
    said: &str,
) -> Result<Reply, BrainError> {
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
    let brain: &dyn Brain = match via {
        Via::Chat => &w.chat,
        Via::Task => &*w.agent,
    };
    tokio::time::timeout(GENEROUS, brain.reply(t, tx, CancellationToken::new()))
        .await
        .expect("the turn finished")
}

async fn eventually(what: impl Fn() -> bool) -> bool {
    let until = Instant::now() + GENEROUS;
    while Instant::now() < until {
        if what() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    what()
}

/// Waits for the `n`th fan-out and returns them all.
async fn fanned(w: &World, n: usize) -> Vec<Map<String, Value>> {
    assert!(
        eventually(|| w.caps.fanned().len() >= n).await,
        "{n} fan-out(s) arrived"
    );
    w.caps.fanned()
}

/// A turn that is never fanned out leaves nothing behind: a turn after it from the owner's
/// desktop, in a fresh session, is the only fan-out, so none of the first was spawned ahead.
async fn only_the_control_fans_out(w: &World, via: Via) {
    let control = w.store.create_session(None).unwrap();
    turn(w, via, Origin::Desktop, control, "the control")
        .await
        .unwrap();
    fanned(w, 1).await;
    // A moment more, so a late spawn would have shown.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let all = w.caps.fanned();
    assert_eq!(all.len(), 1, "only the control: {all:?}");
    assert_eq!(all[0]["said"], "the control");
    assert_eq!(all[0]["channel"], "desktop");
}

// ---- turn.finished ----

#[tokio::test]
async fn chat_lane_turn_fans_out() {
    let w = world(says("Well done!"), false).await;
    let session = w.store.channel_session("telegram", "9").unwrap();
    let r = turn(&w, Via::Chat, telegram("9"), session, "I passed the exam")
        .await
        .unwrap();
    assert_eq!(r.lane, Lane::Chat);
    let got = fanned(&w, 1).await;
    assert_eq!(got.len(), 1);
    let args = &got[0];
    assert_eq!(args["said"], "I passed the exam");
    assert_eq!(args["answered"], "Well done!");
    assert_eq!(args["channel"], "telegram");
    assert!(args["at"].as_i64().unwrap() > 0);
    // Exactly what the contract names.
    let mut keys: Vec<&str> = args.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["answered", "at", "channel", "said"]);
    w.host.shutdown().await;
}

#[tokio::test]
async fn task_lane_turn_fans_out() {
    let w = world(says("Done."), false).await;
    let session = w.store.channel_session("telegram", "9").unwrap();
    // Built from halves so no credential-shaped literal sits in the source.
    let key = format!("{}{}", "sk-", "abcdefghijklmnopqrstuvwx");
    let said = format!("store my key {key} and book the table");
    let r = turn(&w, Via::Task, telegram("9"), session, &said)
        .await
        .unwrap();
    assert_eq!(r.lane, Lane::Task);
    let got = fanned(&w, 1).await;
    assert_eq!(got[0]["answered"], "Done.");
    assert_eq!(got[0]["channel"], "telegram");
    let sent = got[0]["said"].as_str().unwrap();
    assert!(sent.contains("book the table"), "{sent}");
    assert!(
        !sent.contains(&key),
        "credentials never make the trip: {sent}"
    );

    // The window's task-lane turns fan out too, as "window".
    let window = w.store.create_session(None).unwrap();
    turn(&w, Via::Task, Origin::Window, window, "from the window")
        .await
        .unwrap();
    let got = fanned(&w, 2).await;
    let second = got.iter().find(|a| a["said"] == "from the window").unwrap();
    assert_eq!(second["channel"], "window");
    w.host.shutdown().await;
}

#[tokio::test]
async fn scheduler_turn_does_not() {
    for via in [Via::Task, Via::Chat] {
        let w = world(says("Here is your brief."), false).await;
        let session = w.store.create_session(None).unwrap();
        turn(
            &w,
            via,
            Origin::Scheduler { job: JobId(1) },
            session,
            "the morning brief",
        )
        .await
        .unwrap();
        only_the_control_fans_out(&w, via).await;
        w.host.shutdown().await;
    }
}

#[tokio::test]
async fn guest_turn_does_not() {
    for via in [Via::Task, Via::Chat] {
        let w = world(says("Hello there."), false).await;
        // The owner's chat is the first the channel sees; a chat nobody knows is a guest's.
        w.store.channel_session("telegram", "9").unwrap();
        let guest = w.store.channel_session("telegram", "7").unwrap();
        let r = turn(&w, via, telegram("7"), guest, "hi, who are you?").await;
        assert!(r.is_ok(), "{r:?}");
        only_the_control_fans_out(&w, via).await;
        w.host.shutdown().await;
    }
    // A private conversation does not either.
    let w = world(says("Noted."), false).await;
    let session = w.store.channel_session("telegram", "9").unwrap();
    w.store
        .kv_set("_core", "private_sessions", &json!([session.0]))
        .unwrap();
    turn(&w, Via::Task, telegram("9"), session, "a private picture")
        .await
        .unwrap();
    only_the_control_fans_out(&w, Via::Task).await;
    w.host.shutdown().await;
}

#[tokio::test]
async fn reply_not_delayed_by_slow_provider() {
    for via in [Via::Chat, Via::Task] {
        let w = world(says("Nice."), true).await;
        let session = w.store.create_session(None).unwrap();
        let began = Instant::now();
        let r = turn(&w, via, Origin::Desktop, session, "I finished the marathon")
            .await
            .unwrap();
        assert_eq!(r.text, "Nice.");
        // The reply came back while the provider was still busy with it.
        assert!(
            !w.caps.done.load(Ordering::SeqCst),
            "the reply waited for turn.finished ({:?})",
            began.elapsed()
        );
        // And the fan-out did start.
        fanned(&w, 1).await;
        w.host.shutdown().await;
    }
}

// ---- (PE-06) what she can't do yet ----

#[tokio::test]
async fn wish_note_keeps_100_newest() {
    let store = Store::open_in_memory().unwrap();
    assert!(wishes(&store).is_empty());
    for i in 0..105 {
        note_wish(&store, &format!("wish {i}")).unwrap();
    }
    let all = wishes(&store);
    assert_eq!(all.len(), MOST_WISHES);
    assert_eq!(MOST_WISHES, 100);
    assert_eq!(all[0].0, "wish 5", "the oldest dropped");
    assert_eq!(all[99].0, "wish 104", "newest last");
    assert!(all.iter().all(|(_, at)| *at > 0));
    // One wish keeps at most 300 characters.
    note_wish(&store, &"z".repeat(400)).unwrap();
    assert_eq!(wishes(&store).last().unwrap().0.chars().count(), 300);

    // From a run: the model calls wish.note, which runs without asking, even when every call
    // is asked about.
    let script: Script = Arc::new(|req: &ChatRequest| {
        if req.messages.iter().any(|(r, _)| *r == Role::Tool) {
            vec![ChatChunk::Text(
                "I can't do that yet: a calendar plugin would make it possible.".into(),
            )]
        } else {
            vec![ChatChunk::ToolCall(ToolCall {
                id: "w1".into(),
                name: WISH.into(),
                arguments: json!({ "what": "book a table: needs a booking plugin" }).to_string(),
            })]
        }
    });
    let w = world(script, false).await;
    w.store
        .kv_set("_core", "scope", &json!({ "mode": "every-time" }))
        .unwrap();
    let session = w.store.create_session(None).unwrap();
    let r = turn(
        &w,
        Via::Task,
        Origin::Desktop,
        session,
        "book a table for two",
    )
    .await
    .unwrap();
    assert!(r.text.starts_with("I can't do that yet"), "{}", r.text);
    assert!(
        w.questions.lock().unwrap().is_empty(),
        "wish.note never asks"
    );
    assert_eq!(
        wishes(&w.store)
            .iter()
            .map(|(what, _)| what.as_str())
            .collect::<Vec<_>>(),
        ["book a table: needs a booking plugin"]
    );
    // It was offered beside the owner's tools, and its result came back as "Noted.".
    let asked = w.asked.lock().unwrap().clone();
    assert!(asked[0].tools.iter().any(|t| t.name == WISH));
    let tool_row = w
        .store
        .history(session, None)
        .unwrap()
        .into_iter()
        .find(|m| m.role == Role::Tool)
        .unwrap();
    assert!(tool_row.body.content.text().contains("Noted."));
    w.host.shutdown().await;
}

#[tokio::test]
async fn wishes_command_lists_newest_first() {
    let w = world(says("unused"), false).await;
    let session = w.store.create_session(None).unwrap();
    let say = |text: &'static str| turn(&w, Via::Task, Origin::Window, session, text);
    assert_eq!(say("/wishes").await.unwrap().text, "Nothing yet.");
    for i in 0..25 {
        note_wish(&w.store, &format!("w{i}")).unwrap();
    }
    let r = say("/wishes").await.unwrap();
    assert_eq!(r.lane, Lane::Command);
    let lines: Vec<&str> = r.text.lines().collect();
    assert_eq!(lines.len(), 20, "{}", r.text);
    assert_eq!(lines[0], "w24", "newest first");
    assert_eq!(lines[19], "w5");
    say("/wishes clear").await.unwrap();
    assert!(wishes(&w.store).is_empty());
    assert_eq!(say("/wishes").await.unwrap().text, "Nothing yet.");
    assert!(
        w.asked.lock().unwrap().is_empty(),
        "no model answers a command"
    );

    // `/plan` says the setting and changes it.
    assert!(say("/plan")
        .await
        .unwrap()
        .text
        .starts_with("Plan first is off"));
    assert!(say("/plan always")
        .await
        .unwrap()
        .text
        .starts_with("Plan first is always on"));
    assert_eq!(alexia_core::plan::plan_first(&w.store), PlanFirst::Always);
    assert!(say("/plan big")
        .await
        .unwrap()
        .text
        .starts_with("Plan first is on for big tasks"));
    assert_eq!(alexia_core::plan::plan_first(&w.store), PlanFirst::Big);
    w.host.shutdown().await;
}

#[tokio::test]
async fn cant_yet_in_standing() {
    let about = About {
        name: None,
        profile: String::new(),
        current_context: None,
        remembers: false,
        today: String::new(),
        personality: None,
        room: None,
    };
    // With tools and without, and whatever the standing lines are.
    assert!(system(&[], &about, &[]).contains(CANT_YET));
    assert!(system(&[], &about, &["MINE".into()]).contains(CANT_YET));
    assert!(CANT_YET.contains("I can't do that yet"));
    assert!(CANT_YET.contains("wish.note"));
    assert!(CANT_YET.contains("Never pretend to have done it."));

    // In a real run's system prompt.
    let w = world(says("I can't do that yet."), false).await;
    let session = w.store.create_session(None).unwrap();
    turn(
        &w,
        Via::Task,
        Origin::Desktop,
        session,
        "fly me to the moon",
    )
    .await
    .unwrap();
    let system = w.asked.lock().unwrap()[0]
        .system
        .clone()
        .unwrap_or_default();
    assert!(system.contains(CANT_YET), "{system}");
    w.host.shutdown().await;
}
