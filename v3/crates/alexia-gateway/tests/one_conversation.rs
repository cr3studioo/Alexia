// SPDX-License-Identifier: AGPL-3.0-only
//! P5-03 (CH-17, D-P5-10): one conversation on every owner face. Fake "telegram" and "device"
//! channels and a scripted brain, as `tests/follow.rs` builds them. Real time; every wait is
//! bounded by `until` (30 s).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use alexia_core::{Brain, BrainError, Budget, Bus, DraftSink, Lane, Reply, Turn};
use alexia_gateway::{
    owner_session, Channel, ChannelSet, ChatRef, Error, Gateway, GatewayConfig, InKind, Inbound,
    Media, MsgRef, Outbound, Result,
};
use alexia_store::{now_ms, Content, SessionId, Store};
use serde_json::json;
use tokio::sync::mpsc;
use tokio::time::{sleep, Instant};
use tokio_util::sync::CancellationToken;

const HOUR: i64 = 60 * 60 * 1000;

// ---- fakes ----

struct Fake {
    name: &'static str,
    inbox: tokio::sync::Mutex<mpsc::UnboundedReceiver<Vec<Inbound>>>,
    /// (chat, text) of every `send`.
    sent: Mutex<Vec<(String, String)>>,
}

impl Fake {
    fn sent(&self) -> Vec<(String, String)> {
        self.sent.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl Channel for Fake {
    fn name(&self) -> &'static str {
        self.name
    }
    fn budget(&self) -> Budget {
        Budget::CHAT
    }
    async fn next(&self, cancel: CancellationToken) -> Result<Vec<Inbound>> {
        let mut inbox = self.inbox.lock().await;
        tokio::select! {
            _ = cancel.cancelled() => Err(Error::Cancelled),
            b = inbox.recv() => match b {
                Some(b) => Ok(b),
                None => {
                    cancel.cancelled().await;
                    Err(Error::Cancelled)
                }
            },
        }
    }
    async fn react(&self, _: &ChatRef, _: &MsgRef, _: &str) -> Result<()> {
        Ok(())
    }
    async fn typing(&self, _: &ChatRef) -> Result<()> {
        Ok(())
    }
    async fn send(&self, chat: &ChatRef, out: &Outbound) -> Result<MsgRef> {
        self.sent
            .lock()
            .unwrap()
            .push((chat.chat.clone(), out.text.clone()));
        Ok(MsgRef { id: "m".into() })
    }
    async fn draft(&self, _: &ChatRef, _: Option<&str>) -> Result<()> {
        Ok(())
    }
    async fn edit(&self, _: &ChatRef, _: &MsgRef, _: &str) -> Result<()> {
        Ok(())
    }
    async fn ask(&self, _: &ChatRef, _: &str, _: CancellationToken) -> Result<Option<bool>> {
        Ok(None)
    }
}

struct NoMedia;

#[async_trait::async_trait]
impl Media for NoMedia {
    async fn transcribe(
        &self,
        _: &alexia_gateway::InFile,
        _: CancellationToken,
    ) -> Result<Option<String>> {
        Ok(None)
    }
    async fn speak(&self, _: &str, _: CancellationToken) -> Result<Option<alexia_core::OutFile>> {
        Ok(None)
    }
}

/// Answers "re:<text>" and remembers the session of every turn.
#[derive(Default)]
struct Echo {
    turns: Mutex<Vec<(SessionId, String)>>,
}

#[async_trait::async_trait]
impl Brain for Echo {
    async fn reply(
        &self,
        turn: Turn,
        _: DraftSink,
        _: CancellationToken,
    ) -> std::result::Result<Reply, BrainError> {
        let text = match &turn.content {
            Content::Text(t) => t.clone(),
            Content::Parts(_) => "<parts>".into(),
        };
        self.turns
            .lock()
            .unwrap()
            .push((turn.session, text.clone()));
        Ok(Reply {
            text: format!("re:{text}"),
            files: vec![],
            lane: Lane::Chat,
            model: None,
            spans: vec![],
        })
    }
}

// ---- harness ----

struct H {
    tg: Arc<Fake>,
    dev: Arc<Fake>,
    tg_in: mpsc::UnboundedSender<Vec<Inbound>>,
    dev_in: mpsc::UnboundedSender<Vec<Inbound>>,
    brain: Arc<Echo>,
    store: Arc<Store>,
    cancel: CancellationToken,
    run: tokio::task::JoinHandle<Result<()>>,
}

fn fake(name: &'static str) -> (Arc<Fake>, mpsc::UnboundedSender<Vec<Inbound>>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let f = Arc::new(Fake {
        name,
        inbox: tokio::sync::Mutex::new(rx),
        sent: Mutex::new(Vec::new()),
    });
    (f, tx)
}

fn start(store: Arc<Store>) -> H {
    let (tg, tg_in) = fake("telegram");
    let (dev, dev_in) = fake("device");
    let brain = Arc::new(Echo::default());
    let channels = ChannelSet::new();
    channels.add(tg.clone());
    channels.add(dev.clone());
    let gw = Gateway::with_channels(
        GatewayConfig {
            merge_ms: 20,
            ..GatewayConfig::default()
        },
        store.clone(),
        Bus::new(256),
        brain.clone(),
        Arc::new(NoMedia),
        channels,
    );
    let cancel = CancellationToken::new();
    let run = tokio::spawn(gw.run(cancel.clone()));
    H {
        tg,
        dev,
        tg_in,
        dev_in,
        brain,
        store,
        cancel,
        run,
    }
}

impl H {
    async fn stop(self) {
        self.cancel.cancel();
        let r = tokio::time::timeout(Duration::from_secs(30), self.run).await;
        assert!(matches!(r, Ok(Ok(Ok(())))), "the gateway did not stop");
    }

    /// Sends one owner message stamped `at`, waits for its answer; the session it was answered in.
    async fn say(&self, face: &str, chat: &str, text: &str, at: i64) -> SessionId {
        self.say_as(face, chat, text, at, true).await
    }

    async fn say_as(&self, face: &str, chat: &str, text: &str, at: i64, owner: bool) -> SessionId {
        let (tx, fake) = match face {
            "telegram" => (&self.tg_in, &self.tg),
            _ => (&self.dev_in, &self.dev),
        };
        let mut msg = inbound(chat, text, text, at);
        msg.from_owner = owner;
        tx.send(vec![msg]).unwrap();
        let want = (chat.to_string(), format!("re:{text}"));
        until(&want.1, || fake.sent().contains(&want)).await;
        self.session_of(text)
    }

    /// The session the brain was asked in for `text`.
    fn session_of(&self, text: &str) -> SessionId {
        let turns = self.brain.turns.lock().unwrap();
        turns
            .iter()
            .find(|(_, t)| t == text)
            .unwrap_or_else(|| panic!("no turn for {text}"))
            .0
    }
}

fn inbound(chat: &str, id: &str, text: &str, at: i64) -> Inbound {
    Inbound {
        chat: ChatRef { chat: chat.into() },
        msg: MsgRef { id: id.into() },
        kind: InKind::Message,
        from_owner: true,
        content: Content::Text(text.into()),
        files: vec![],
        at,
        button: None,
        reply_to: None,
    }
}

async fn until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        sleep(Duration::from_millis(5)).await;
    }
}

fn conversation(store: &Store) -> SessionId {
    SessionId(
        store
            .kv_get("_core", "conversation")
            .unwrap()
            .expect("kv _core/conversation is set")
            .as_i64()
            .expect("it is a session id"),
    )
}

// ---- tests ----

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn telegram_then_device_two_hours_later_is_one_session() {
    let h = start(Arc::new(Store::open_in_memory().unwrap()));
    let t0 = now_ms() - 4 * HOUR;
    let a = h.say("telegram", "42", "from the phone", t0).await;
    let b = h.say("device", "mac", "from the mac", t0 + 2 * HOUR).await;
    assert_eq!(a, b);
    assert_eq!(a, conversation(&h.store));
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn new_on_one_face_is_new_everywhere() {
    let h = start(Arc::new(Store::open_in_memory().unwrap()));
    let t0 = now_ms();
    let before = h.say("telegram", "42", "first", t0).await;
    h.say("device", "mac", "second", t0 + 1_000).await;
    h.dev_in
        .send(vec![inbound("mac", "new", "/new", t0 + 2_000)])
        .unwrap();
    until("New conversation.", || {
        h.dev
            .sent()
            .contains(&("mac".to_string(), "New conversation.".to_string()))
    })
    .await;
    let fresh = conversation(&h.store);
    assert_ne!(fresh, before);
    let after = h.say("telegram", "42", "third", t0 + 3_000).await;
    assert_eq!(after, fresh);
    let on_device = h.say("device", "mac", "fourth", t0 + 4_000).await;
    assert_eq!(on_device, fresh);
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn survives_a_restart() {
    let store = Arc::new(Store::open_in_memory().unwrap());
    let first = start(store.clone());
    let t0 = now_ms() - 4 * HOUR;
    let before = first.say("telegram", "42", "before", t0).await;
    first.stop().await;

    let second = start(store.clone());
    let after = second.say("device", "mac", "after", t0 + 3 * HOUR).await;
    assert_eq!(after, before);
    assert_eq!(after, conversation(&store));
    second.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn guests_keep_their_own() {
    let store = Arc::new(Store::open_in_memory().unwrap());
    store.channel_session("telegram", "42").unwrap();
    store.set_primary_chat("telegram", "42").unwrap();
    // A guest code is stored as its sha256 (64 hex). Built at runtime: no code-shaped
    // secret as one literal.
    let hash = "ab12cd34".repeat(8);
    store
        .guest_add("Jana", "telegram", &hash, now_ms())
        .unwrap();
    store
        .guest_claim("telegram", &hash, "9")
        .unwrap()
        .expect("the guest claims their chat");
    let h = start(store.clone());
    let t0 = now_ms();
    let owner = h.say("telegram", "42", "owner", t0).await;
    let guest = h.say_as("telegram", "9", "guest", t0 + 1_000, false).await;
    assert_ne!(owner, guest);
    assert_eq!(guest, store.channel_session("telegram", "9").unwrap());
    assert_eq!(conversation(&store), owner, "the guest never names it");
    // The owner on another face still lands in theirs, not the guest's.
    let on_device = h.say("device", "mac", "again", t0 + 2_000).await;
    assert_eq!(on_device, owner);
    assert_eq!(conversation(&store), owner);
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn off_is_p4() {
    let store = Arc::new(Store::open_in_memory().unwrap());
    store
        .kv_set("_core", "one_conversation", &json!(false))
        .unwrap();
    let h = start(store);
    let t0 = now_ms() - 4 * HOUR;
    let a = h.say("telegram", "42", "from the phone", t0).await;
    let b = h.say("device", "mac", "from the mac", t0 + 2 * HOUR).await;
    assert_ne!(
        a, b,
        "two hours apart is two conversations with the flag off"
    );
    h.stop().await;
}

#[test]
fn owner_session_skips_a_deleted_one() {
    let store = Store::open_in_memory().unwrap();
    let old = store.create_session(None).unwrap();
    let gone = store.create_session(None).unwrap();
    let newest = store.create_session(None).unwrap();
    store
        .kv_set("_core", "conversation", &json!(gone.0))
        .unwrap();
    store.delete_session(gone).unwrap();
    let got = owner_session(&store).unwrap();
    assert_ne!(got, gone);
    assert_ne!(got, old);
    assert_eq!(got, newest);
    assert_eq!(conversation(&store), newest, "written back to the kv");
}
