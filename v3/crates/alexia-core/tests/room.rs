// SPDX-License-Identifier: AGPL-3.0-only
//! P7-04 (PE-04): reads the room. `room::room` is pure: the first two signals that hold, in
//! order, as one line that describes and never repeats the owner's words. The agent puts that
//! line in the system prompt, after the day line.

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
use alexia_core::plan::{set_plan_first, PlanFirst};
use alexia_core::prompt::{system, About};
use alexia_core::room::{in_call, quiet_now, room, stops_since, Room};
use alexia_core::router::Router;
use alexia_core::{
    Ask, Brain, Bus, ChatChunk, ChatDone, ChatRequest, Limits, ModelInfo, Origin, Provider,
    ProviderError, Question, Steer, ToolCtx, ToolOutcome, ToolSpec, Tooling, Turn,
};
use alexia_mcp::{HostConfig, McpHost, NoUpcalls, Timings};
use alexia_store::{now_ms, Content, Layout, Store};
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const GAME: &str = "They're in a game: keep it to a line or two.";
const CALL: &str = "They're in a call: answer in one short sentence.";
const SPOKEN: &str = "This will be spoken: no lists, no links, short sentences.";
const LATE: &str = "It's late for them: be brief and calm.";
const HURRY: &str = "They seem in a hurry: lead with the answer.";
const STOPPED: &str = "They stopped you twice this hour: shorter, and check before long work.";

/// Midday, nothing going on, one long relaxed message.
fn calm() -> Room {
    Room {
        local_hour: 14,
        recent: vec!["Could you have a look at the garden plan when you get a moment?".into()],
        ..Room::default()
    }
}

#[test]
fn nothing_stands_out_is_none() {
    assert_eq!(room(&calm()), None);
    // No messages at all is not a hurry either.
    let empty = Room {
        local_hour: 10,
        ..Room::default()
    };
    assert_eq!(room(&empty), None);
    // One stop this hour is not a pattern.
    let once = Room {
        stops_last_hour: 1,
        ..calm()
    };
    assert_eq!(room(&once), None);
}

#[test]
fn game_beats_everything() {
    let all = Room {
        local_hour: 2,
        quiet_now: true,
        gaming: true,
        in_call: true,
        spoken: true,
        recent: vec!["asap".into()],
        stops_last_hour: 5,
    };
    // At most two clauses: the game first, then the call.
    assert_eq!(room(&all).unwrap(), format!("{GAME} {CALL}"));
    let game = Room {
        gaming: true,
        ..calm()
    };
    assert_eq!(room(&game).unwrap(), GAME);
}

#[test]
fn late_and_hurried_two_clauses() {
    let r = Room {
        local_hour: 1,
        recent: vec!["ok".into(), "and the bill?".into(), "now".into()],
        ..Room::default()
    };
    assert_eq!(room(&r).unwrap(), format!("{LATE} {HURRY}"));
    // Quiet hours count as late at any hour.
    let quiet = Room {
        quiet_now: true,
        stops_last_hour: 2,
        ..calm()
    };
    assert_eq!(room(&quiet).unwrap(), format!("{LATE} {STOPPED}"));
    // One long message among short ones is not a hurry, unless it says so.
    let mixed = Room {
        local_hour: 1,
        recent: vec![
            "ok".into(),
            "Please write the long report about the trip to Vienna for me".into(),
        ],
        ..Room::default()
    };
    assert_eq!(room(&mixed).unwrap(), LATE);
    let urgent = Room {
        recent: vec!["This is URGENT, the server went down an hour ago and nobody noticed".into()],
        ..calm()
    };
    let line = room(&urgent).unwrap();
    assert_eq!(line, HURRY);
    // It describes; it never repeats their words.
    assert!(!line.contains("server"), "{line}");
}

#[test]
fn spoken_says_no_lists() {
    let r = Room {
        spoken: true,
        ..calm()
    };
    let line = room(&r).unwrap();
    assert_eq!(line, SPOKEN);
    assert!(line.contains("no lists"));
}

#[test]
fn czech_hned_counts_as_hurry() {
    let r = Room {
        recent: vec!["Potřebuju tu fakturu poslat hned, prosím tě, je to důležité".into()],
        ..calm()
    };
    assert_eq!(room(&r).unwrap(), HURRY);
    let bang = Room {
        recent: vec!["Where is the meeting room for the planning session today!!".into()],
        ..calm()
    };
    assert_eq!(room(&bang).unwrap(), HURRY);
}

#[test]
fn signals_read_from_the_store() {
    let store = Store::open_in_memory().unwrap();
    assert!(!in_call(&store));
    assert!(!quiet_now(&store, (23, 30)));
    store
        .kv_set(
            "_core",
            "voice_settings",
            &json!({ "inCall": true, "volume": 0.5 }),
        )
        .unwrap();
    assert!(in_call(&store));
    // Quiet hours that wrap midnight.
    store
        .kv_set(
            "_core",
            "proactive",
            &json!({ "quiet": { "from": [23, 0], "to": [7, 0], "lets_through": "urgent" } }),
        )
        .unwrap();
    assert!(quiet_now(&store, (23, 30)));
    assert!(quiet_now(&store, (6, 59)));
    assert!(!quiet_now(&store, (7, 0)));
    assert!(!quiet_now(&store, (12, 0)));
    // The same day.
    store
        .kv_set(
            "_core",
            "proactive",
            &json!({ "quiet": { "from": [13, 0], "to": [14, 0] } }),
        )
        .unwrap();
    assert!(quiet_now(&store, (13, 15)));
    assert!(!quiet_now(&store, (14, 0)));
    // Unreadable is not quiet.
    store.kv_set("_core", "proactive", &json!("loud")).unwrap();
    assert!(!quiet_now(&store, (13, 15)));

    // Stopped runs in the last hour, from the trace rows.
    let now = now_ms();
    store
        .save_run(
            "a",
            now - 60_000,
            &json!({ "ended": "stopped", "until": now - 50_000 }),
        )
        .unwrap();
    store
        .save_run(
            "b",
            now - 30_000,
            &json!({ "ended": "stopped", "until": now - 20_000 }),
        )
        .unwrap();
    store
        .save_run(
            "c",
            now - 10_000,
            &json!({ "ended": "answered", "until": now }),
        )
        .unwrap();
    store
        .save_run(
            "d",
            now - 7_200_000,
            &json!({ "ended": "stopped", "until": now - 7_100_000 }),
        )
        .unwrap();
    assert_eq!(stops_since(&store, now - 3_600_000), 2);
}

// ---- in the prompt ----

/// Answers "Fine." and keeps every request.
struct FakeModel {
    asked: Arc<Mutex<Vec<ChatRequest>>>,
}

#[async_trait::async_trait]
impl Provider for FakeModel {
    fn id(&self) -> &str {
        "p"
    }
    async fn models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        Ok(vec![ModelInfo {
            id: "fake-70b".into(),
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
        let _ = out.send(ChatChunk::Text("Fine.".into())).await;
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

struct NoTools;

#[async_trait::async_trait]
impl Tooling for NoTools {
    async fn list(&self) -> Vec<ToolSpec> {
        Vec::new()
    }
    async fn call(&self, name: &str, _: Map<String, Value>, _: ToolCtx) -> ToolOutcome {
        ToolOutcome {
            text: format!("{name} is not here"),
            ok: false,
            files: Vec::new(),
            final_text: None,
            undo: None,
            card: None,
        }
    }
}

#[tokio::test]
async fn about_room_in_system_prompt() {
    // The prompt alone: the room line comes right after the day line.
    let about = About {
        name: None,
        profile: String::new(),
        current_context: None,
        remembers: false,
        today: "Friday 20 November 2026".into(),
        personality: None,
        room: room(&Room {
            in_call: true,
            ..calm()
        }),
    };
    let s = system(&[], &about, &[]);
    let day = s.find("Today is Friday 20 November 2026.").unwrap();
    let call = s.find(CALL).unwrap_or_else(|| panic!("{s}"));
    assert!(day < call, "{s}");
    let none = About {
        room: None,
        ..about
    };
    assert!(!system(&[], &none, &[]).contains("They're"));

    // A real turn: the owner is in a call, so the run's system prompt says so.
    let root = Scratch::new("room");
    std::fs::create_dir_all(root.join("ext")).unwrap();
    std::fs::create_dir_all(root.join("data")).unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let p: Arc<dyn Provider> = Arc::new(FakeModel {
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
    let agent = Agent::new(AgentParts {
        router,
        tools: Arc::new(NoTools),
        store: store.clone(),
        bus: Bus::new(64),
        ask: Arc::new(Yes),
        checker: Arc::new(Checker::new(None)),
        caps: Arc::new(NoCaps),
        layout: Layout::new(root.join("data")),
        limits: Limits::default(),
        host: host.clone(),
    });
    // Only the run's request, so the first one asked is the one to read.
    set_plan_first(&store, PlanFirst::Off).unwrap();
    store
        .kv_set("_core", "voice_settings", &json!({ "inCall": true }))
        .unwrap();
    let said = "Could you tell me what the capital of Australia is, please?";
    let session = store.create_session(None).unwrap();
    let (tx, mut rx) = mpsc::channel(256);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let turn = Turn {
        session,
        origin: Origin::Desktop,
        content: Content::Text(said.into()),
        files: Vec::new(),
        received_at: 0,
        steer: Steer::none(),
    };
    let reply = tokio::time::timeout(
        Duration::from_secs(60),
        agent.reply(turn, tx, CancellationToken::new()),
    )
    .await
    .expect("the turn finished")
    .expect("the turn answered");
    assert_eq!(reply.text, "Fine.");
    let system = asked.lock().unwrap()[0].system.clone().unwrap_or_default();
    assert!(system.contains(CALL), "{system}");
    // The room line describes; the owner's words are only where they were said.
    assert_eq!(
        system.matches("capital of Australia").count(),
        0,
        "{system}"
    );
    host.shutdown().await;
}
