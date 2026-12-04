// SPDX-License-Identifier: AGPL-3.0-only
//! P7-05 (CH-10..CH-14, D217): a channel a plugin provides. A `FakePlugin` with queued inbound
//! and recorded calls; the gateway with a scripted brain, as `tests/one_conversation.rs` builds
//! it. Real time; every wait is bounded (30 s).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alexia_core::{Brain, BrainError, Budget, Bus, DraftSink, Lane, Reply, Turn};
use alexia_gateway::bridge::{valid_service, BridgeIn, BridgeOut, ChatPlugin, PluginChannel};
use alexia_gateway::{
    owner_session, Channel, ChannelSet, ChatRef, Error, Gateway, GatewayConfig, InKind, Inbound,
    Media, MsgRef, Outbound, Result,
};
use alexia_store::{now_ms, Content, SessionId, Store};
use serde_json::json;
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout, Instant};
use tokio_util::sync::CancellationToken;

const SERVICE: &str = "fake-chat";
const NOT_YOURS: &str = "I only write in your own chat there.";
const PAIRED: &str = "Paired. I'm listening here now.";
const WAIT: Duration = Duration::from_secs(30);

// ---- the fake plugin ----

/// Ends one `poll` in the count of polls running, however it ends (returned or dropped).
struct Polling<'a>(&'a AtomicUsize);

impl Drop for Polling<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct FakePlugin {
    service: String,
    can_edit: bool,
    inbox: tokio::sync::Mutex<mpsc::UnboundedReceiver<Vec<BridgeIn>>>,
    tx: mpsc::UnboundedSender<Vec<BridgeIn>>,
    /// Every call but `poll`, in order: "send:<chat>", "edit:<chat>:<id>", "react:<chat>:<id>",
    /// "typing:<chat>".
    calls: Mutex<Vec<String>>,
    /// (chat, what was sent) of every `send`.
    sent: Mutex<Vec<(String, BridgeOut)>>,
    /// (chat, id, text) of every `edit`.
    edits: Mutex<Vec<(String, String, String)>>,
    /// id → (chat, the text the message shows now).
    shown: Mutex<HashMap<String, (String, String)>>,
    ids: AtomicU64,
    polls: AtomicUsize,
    polling: AtomicUsize,
}

impl FakePlugin {
    fn new(service: &str, can_edit: bool) -> Arc<FakePlugin> {
        let (tx, rx) = mpsc::unbounded_channel();
        Arc::new(FakePlugin {
            service: service.into(),
            can_edit,
            inbox: tokio::sync::Mutex::new(rx),
            tx,
            calls: Mutex::default(),
            sent: Mutex::default(),
            edits: Mutex::default(),
            shown: Mutex::default(),
            ids: AtomicU64::new(0),
            polls: AtomicUsize::new(0),
            polling: AtomicUsize::new(0),
        })
    }

    fn push(&self, batch: Vec<BridgeIn>) {
        self.tx.send(batch).unwrap();
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    /// (chat, text) of every `send`.
    fn sent(&self) -> Vec<(String, String)> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .map(|(c, o)| (c.clone(), o.text.clone()))
            .collect()
    }

    fn edits(&self) -> Vec<(String, String, String)> {
        self.edits.lock().unwrap().clone()
    }

    /// Whether a message in `chat` shows `text` now (sent so, or edited to it).
    fn shows(&self, chat: &str, text: &str) -> bool {
        self.shown
            .lock()
            .unwrap()
            .values()
            .any(|(c, t)| c == chat && t == text)
    }

    fn polls(&self) -> usize {
        self.polls.load(Ordering::SeqCst)
    }

    fn polling(&self) -> usize {
        self.polling.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl ChatPlugin for FakePlugin {
    fn service(&self) -> &str {
        &self.service
    }

    async fn poll(&self, _wait_ms: u32, cancel: CancellationToken) -> Result<Vec<BridgeIn>> {
        self.polling.fetch_add(1, Ordering::SeqCst);
        let _ending = Polling(&self.polling);
        self.polls.fetch_add(1, Ordering::SeqCst);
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

    async fn send(&self, chat: &str, out: &BridgeOut) -> Result<String> {
        self.calls.lock().unwrap().push(format!("send:{chat}"));
        self.sent
            .lock()
            .unwrap()
            .push((chat.to_owned(), out.clone()));
        let id = format!("out-{}", self.ids.fetch_add(1, Ordering::SeqCst) + 1);
        self.shown
            .lock()
            .unwrap()
            .insert(id.clone(), (chat.to_owned(), out.text.clone()));
        Ok(id)
    }

    async fn edit(&self, chat: &str, id: &str, text: &str) -> Result<bool> {
        self.calls.lock().unwrap().push(format!("edit:{chat}:{id}"));
        if !self.can_edit {
            return Ok(false);
        }
        self.edits
            .lock()
            .unwrap()
            .push((chat.to_owned(), id.to_owned(), text.to_owned()));
        self.shown
            .lock()
            .unwrap()
            .insert(id.to_owned(), (chat.to_owned(), text.to_owned()));
        Ok(true)
    }

    async fn react(&self, chat: &str, id: &str, _emoji: &str) -> Result<bool> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("react:{chat}:{id}"));
        Ok(true)
    }

    async fn typing(&self, chat: &str) -> Result<()> {
        self.calls.lock().unwrap().push(format!("typing:{chat}"));
        Ok(())
    }
}

// ---- helpers ----

fn msg(chat: &str, id: &str, text: &str, from_self: bool) -> BridgeIn {
    BridgeIn {
        chat: chat.into(),
        id: id.into(),
        from_self,
        sender: if from_self {
            "me".into()
        } else {
            "them".into()
        },
        text: text.into(),
        files: vec![],
        at: now_ms(),
        reply_to: None,
    }
}

fn chat(c: &str) -> ChatRef {
    ChatRef { chat: c.into() }
}

fn out(text: &str) -> Outbound {
    Outbound {
        text: text.into(),
        files: vec![],
        voice: false,
    }
}

fn store() -> Arc<Store> {
    Arc::new(Store::open_in_memory().unwrap())
}

fn cache_dir(test: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "alexia-p7-05-{test}-{}-{nanos}",
        std::process::id()
    ))
}

fn channel(fake: &Arc<FakePlugin>, store: &Arc<Store>) -> Arc<PluginChannel> {
    PluginChannel::new(fake.clone(), store.clone(), cache_dir("x")).unwrap()
}

/// Marks `chats` as paired, as kv `_core`/`bridge_owners.<service>` holds them.
fn pair(store: &Store, chats: &[&str]) {
    store
        .kv_set("_core", &format!("bridge_owners.{SERVICE}"), &json!(chats))
        .unwrap();
}

/// A different six-digit code than `code`.
fn wrong(code: &str) -> String {
    if code == "111111" {
        "222222".into()
    } else {
        "111111".into()
    }
}

/// Feeds one batch and runs `next` until the channel has dealt with it: what it passed on, or
/// nothing once it asked the plugin again (so the batch was taken and dropped).
async fn feed(ch: &PluginChannel, fake: &FakePlugin, batch: Vec<BridgeIn>) -> Vec<Inbound> {
    let before = fake.polls();
    fake.push(batch);
    let cancel = CancellationToken::new();
    let next = ch.next(cancel.clone());
    tokio::pin!(next);
    let end = Instant::now() + WAIT;
    loop {
        tokio::select! {
            r = &mut next => return r.expect("next() failed"),
            _ = sleep(Duration::from_millis(10)) => {
                if fake.polls() >= before + 2 {
                    cancel.cancel();
                    return match next.await {
                        Ok(got) => got,
                        Err(Error::Cancelled) => vec![],
                        Err(e) => panic!("next() failed: {e}"),
                    };
                }
                assert!(Instant::now() < end, "the batch was never taken");
            }
        }
    }
}

async fn until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + WAIT;
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        sleep(Duration::from_millis(5)).await;
    }
}

fn refused<T: std::fmt::Debug>(r: Result<T>) {
    match r {
        Err(Error::Service(s)) => assert_eq!(s, NOT_YOURS),
        other => panic!("expected the D217 refusal, got {other:?}"),
    }
}

// ---- the gateway's side ----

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

/// The built-in chat channel, faked: queued inbound, recorded sends.
struct FakeChat {
    inbox: tokio::sync::Mutex<mpsc::UnboundedReceiver<Vec<Inbound>>>,
    sent: Mutex<Vec<(String, String)>>,
}

#[async_trait::async_trait]
impl Channel for FakeChat {
    fn name(&self) -> &'static str {
        "telegram"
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

struct Running {
    set: ChannelSet,
    brain: Arc<Echo>,
    cancel: CancellationToken,
    run: tokio::task::JoinHandle<Result<()>>,
}

fn start(store: &Arc<Store>, set: ChannelSet) -> Running {
    let brain = Arc::new(Echo::default());
    let gw = Gateway::with_channels(
        GatewayConfig {
            merge_ms: 20,
            ..GatewayConfig::default()
        },
        store.clone(),
        Bus::new(256),
        brain.clone(),
        Arc::new(NoMedia),
        set.clone(),
    );
    let cancel = CancellationToken::new();
    let run = tokio::spawn(gw.run(cancel.clone()));
    Running {
        set,
        brain,
        cancel,
        run,
    }
}

impl Running {
    async fn stop(self) {
        self.cancel.cancel();
        let r = timeout(WAIT, self.run).await;
        assert!(matches!(r, Ok(Ok(Ok(())))), "the gateway did not stop");
    }

    fn session_of(&self, text: &str) -> SessionId {
        let turns = self.brain.turns.lock().unwrap();
        turns
            .iter()
            .find(|(_, t)| t == text)
            .unwrap_or_else(|| panic!("no turn for {text}"))
            .0
    }
}

// ---- pairing ----

#[tokio::test]
async fn unpaired_message_dropped_silently() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    let got = feed(&ch, &fake, vec![msg("c1", "1", "hello there", false)]).await;
    assert!(got.is_empty());
    let code = ch.pairing_code().unwrap();
    let got = feed(&ch, &fake, vec![msg("c1", "2", &wrong(&code), false)]).await;
    assert!(got.is_empty());
    assert!(fake.calls().is_empty(), "no word to a stranger");
    assert!(ch.owners().unwrap().is_empty());
}

#[tokio::test]
async fn code_pairs_chat_and_rotates_code() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    let code = ch.pairing_code().unwrap();
    assert_eq!(code.len(), 6);
    assert!(code.bytes().all(|b| b.is_ascii_digit()));
    assert_eq!(ch.pairing_code().unwrap(), code, "kept until used");
    let got = feed(
        &ch,
        &fake,
        vec![msg("c1", "1", &format!("  {code} \n"), false)],
    )
    .await;
    assert!(got.is_empty(), "the code is not a turn");
    assert_eq!(ch.owners().unwrap(), vec!["c1".to_string()]);
    assert_eq!(fake.sent(), vec![("c1".to_string(), PAIRED.to_string())]);
    assert_ne!(ch.pairing_code().unwrap(), code, "a used code is spent");
    assert_eq!(
        store.primary_chat(SERVICE).unwrap(),
        Some("c1".to_string()),
        "the paired chat is where Alexia speaks unprompted"
    );
    // The stored form is the one the interface names.
    assert_eq!(
        store
            .kv_get("_core", &format!("bridge_owners.{SERVICE}"))
            .unwrap(),
        Some(json!(["c1"]))
    );
    // The old code pairs nobody else.
    let got = feed(&ch, &fake, vec![msg("c2", "2", &code, false)]).await;
    assert!(got.is_empty());
    assert_eq!(ch.owners().unwrap(), vec!["c1".to_string()]);
}

#[tokio::test]
async fn self_service_pairs_only_from_self() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    // The owner's own account: a message they wrote somewhere.
    let got = feed(&ch, &fake, vec![msg("notes", "1", "hi", true)]).await;
    assert!(got.is_empty());
    // Someone else sends the code: not a pairing.
    let code = ch.pairing_code().unwrap();
    let got = feed(&ch, &fake, vec![msg("friend", "2", &code, false)]).await;
    assert!(got.is_empty());
    assert!(ch.owners().unwrap().is_empty());
    assert!(fake.calls().is_empty());
    // The owner sends it: paired.
    let got = feed(&ch, &fake, vec![msg("notes", "3", &code, true)]).await;
    assert!(got.is_empty());
    assert_eq!(ch.owners().unwrap(), vec!["notes".to_string()]);
    assert_eq!(fake.sent(), vec![("notes".to_string(), PAIRED.to_string())]);
    // It is remembered: a new channel on the same store still knows the service is the owner's.
    let again = channel(&fake, &store);
    let code = again.pairing_code().unwrap();
    let got = feed(&again, &fake, vec![msg("other", "4", &code, false)]).await;
    assert!(got.is_empty());
    assert_eq!(again.owners().unwrap(), vec!["notes".to_string()]);
}

#[tokio::test]
async fn bot_service_pairs_from_any_sender() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    let code = ch.pairing_code().unwrap();
    let got = feed(&ch, &fake, vec![msg("c7", "1", &code, false)]).await;
    assert!(got.is_empty());
    assert_eq!(ch.owners().unwrap(), vec!["c7".to_string()]);
    assert_eq!(fake.sent(), vec![("c7".to_string(), PAIRED.to_string())]);
}

#[tokio::test]
async fn five_wrong_codes_then_ignored() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    let code = ch.pairing_code().unwrap();
    for i in 0..5 {
        let got = feed(
            &ch,
            &fake,
            vec![msg("c1", &format!("w{i}"), &wrong(&code), false)],
        )
        .await;
        assert!(got.is_empty());
    }
    // The fifth miss made a new code (P7-43); the right one now is not even looked at in that chat.
    let code = ch.pairing_code().unwrap();
    let got = feed(&ch, &fake, vec![msg("c1", "right", &code, false)]).await;
    assert!(got.is_empty());
    assert!(ch.owners().unwrap().is_empty());
    assert!(fake.calls().is_empty());
    assert_eq!(ch.pairing_code().unwrap(), code, "nothing was spent");
    // Another chat is counted on its own.
    let got = feed(&ch, &fake, vec![msg("c2", "ok", &code, false)]).await;
    assert!(got.is_empty());
    assert_eq!(ch.owners().unwrap(), vec!["c2".to_string()]);
}

/// One wrong code from chat `c`, made against the code as it is now (it moves every fifth miss).
async fn miss(ch: &PluginChannel, fake: &FakePlugin, c: &str) {
    let code = ch.pairing_code().unwrap();
    let got = feed(
        ch,
        fake,
        vec![msg(c, &format!("{c}-w"), &wrong(&code), false)],
    )
    .await;
    assert!(got.is_empty());
}

fn service_misses(store: &Store) -> Option<serde_json::Value> {
    store
        .kv_get("_core", &format!("bridge_misses.{SERVICE}"))
        .unwrap()
}

#[tokio::test]
async fn misses_from_many_chats_share_one_limit() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    for i in 0..20 {
        miss(&ch, &fake, &format!("m{i}")).await;
    }
    assert_eq!(
        service_misses(&store).unwrap()["at"]
            .as_array()
            .unwrap()
            .len(),
        20
    );
    // A chat that never guessed still gets nowhere with the right code.
    let code = ch.pairing_code().unwrap();
    let got = feed(&ch, &fake, vec![msg("fresh", "1", &code, false)]).await;
    assert!(got.is_empty());
    assert!(ch.owners().unwrap().is_empty());
    assert!(fake.calls().is_empty(), "no word to a stranger");
    assert_eq!(
        ch.pairing_code().unwrap(),
        code,
        "an ignored guess spends nothing"
    );
}

#[tokio::test]
async fn fifth_miss_rotates_code() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    let code = ch.pairing_code().unwrap();
    for i in 0..4 {
        miss(&ch, &fake, &format!("r{i}")).await;
        assert_eq!(ch.pairing_code().unwrap(), code, "miss {} keeps it", i + 1);
    }
    miss(&ch, &fake, "r4").await;
    let next = ch.pairing_code().unwrap();
    assert_ne!(next, code, "the fifth miss makes a new code");
    assert_eq!(next.len(), 6);
    assert!(fake.calls().is_empty(), "no word to a stranger");
    // The old code is dead; the new one pairs.
    let got = feed(&ch, &fake, vec![msg("r9", "old", &code, false)]).await;
    assert!(got.is_empty());
    assert!(ch.owners().unwrap().is_empty());
    let got = feed(&ch, &fake, vec![msg("r9", "new", &next, false)]).await;
    assert!(got.is_empty());
    assert_eq!(ch.owners().unwrap(), vec!["r9".to_string()]);
}

#[tokio::test]
async fn misses_survive_restart() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    for i in 0..20 {
        miss(&ch, &fake, &format!("s{i}")).await;
    }
    drop(ch);
    // The hub started again: a new channel on the same store.
    let again = channel(&fake, &store);
    let code = again.pairing_code().unwrap();
    let got = feed(&again, &fake, vec![msg("fresh", "1", &code, false)]).await;
    assert!(got.is_empty());
    assert!(again.owners().unwrap().is_empty());
    assert!(fake.calls().is_empty());
}

#[tokio::test]
async fn right_guess_clears_misses() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    for i in 0..19 {
        miss(&ch, &fake, &format!("a{i}")).await;
    }
    let code = ch.pairing_code().unwrap();
    let got = feed(&ch, &fake, vec![msg("p1", "1", &code, false)]).await;
    assert!(got.is_empty());
    assert_eq!(ch.owners().unwrap(), vec!["p1".to_string()]);
    assert_eq!(service_misses(&store), None, "the misses are gone");
    // A whole new limit: 19 more misses (38 in the hour) and the code still pairs.
    for i in 0..19 {
        miss(&ch, &fake, &format!("b{i}")).await;
    }
    let code = ch.pairing_code().unwrap();
    let got = feed(&ch, &fake, vec![msg("p2", "2", &code, false)]).await;
    assert!(got.is_empty());
    assert_eq!(
        ch.owners().unwrap(),
        vec!["p1".to_string(), "p2".to_string()]
    );
}

#[tokio::test]
async fn code_is_six_digits() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    let key = format!("bridge_code.{SERVICE}");
    let mut seen = std::collections::HashSet::new();
    for _ in 0..1_000 {
        // No stored code: `pairing_code` draws a new one.
        store.kv_delete("_core", &key).unwrap();
        let code = ch.pairing_code().unwrap();
        assert_eq!(code.len(), 6, "{code:?}");
        assert!(code.bytes().all(|b| b.is_ascii_digit()), "{code:?}");
        let n: u32 = code.parse().unwrap();
        assert!((100_000..=999_999).contains(&n), "{n}");
        seen.insert(code);
    }
    // 1 000 draws from 900 000 codes: a few repeats at most, never a stuck source.
    assert!(seen.len() > 950, "only {} different codes", seen.len());
}

#[tokio::test]
async fn reserved_name_refused() {
    let store = store();
    for name in ["telegram", "window", "device", "Bad_Name", "x"] {
        let fake = FakePlugin::new(name, true);
        match PluginChannel::new(fake, store.clone(), cache_dir("reserved")) {
            Err(Error::Service(s)) => assert_eq!(
                s,
                format!("A plugin asked for the channel name {name}, which is not allowed.")
            ),
            Err(e) => panic!("{name}: wrong error {e}"),
            Ok(_) => panic!("{name} was allowed"),
        }
    }
    assert!(valid_service(SERVICE));
    assert!(valid_service("ab"));
    assert!(valid_service(&format!("a{}", "b".repeat(23))));
    assert!(!valid_service(&format!("a{}", "b".repeat(24))));
    assert!(!valid_service("1chat"));
    assert!(!valid_service("-chat"));
    assert!(!valid_service("chat.x"));
    assert!(!valid_service(""));
    for name in ["telegram", "phone", "device", "speech", "window", "desktop"] {
        assert!(!valid_service(name), "{name} is a built-in face");
    }
    let ch = channel(&FakePlugin::new(SERVICE, true), &store);
    assert_eq!(ch.name(), SERVICE);
    assert_eq!(ch.budget().first_byte_ms, 4_000);
}

// ---- D217 ----

#[tokio::test]
async fn send_to_unpaired_chat_refused() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    // Nobody paired yet: nothing goes anywhere.
    refused(ch.send(&chat("c1"), &out("hi")).await);
    pair(&store, &["c1"]);
    let other = chat("c2");
    refused(ch.send(&other, &out("hi")).await);
    refused(ch.draft(&other, Some("hi")).await);
    refused(ch.edit(&other, &MsgRef { id: "x".into() }, "hi").await);
    refused(ch.react(&other, &MsgRef { id: "x".into() }, "👀").await);
    refused(ch.typing(&other).await);
    refused(ch.ask(&other, "May I?", CancellationToken::new()).await);
    assert!(fake.calls().is_empty(), "no call reached the plugin");
    // The paired chat is written to.
    let sent = ch.send(&chat("c1"), &out("hi")).await.unwrap();
    assert_eq!(fake.calls(), vec!["send:c1".to_string()]);
    assert_eq!(sent.id, "out-1");
}

#[tokio::test]
async fn notify_to_unpaired_refused() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    pair(&store, &["c1"]);
    let buttons = vec![("Thanks".to_string(), "n:1:useful".to_string())];
    refused(ch.notify(&chat("c2"), "Rain at 3", &buttons).await);
    assert!(fake.calls().is_empty());
    // A numbered reply from that chat is nothing either.
    let got = feed(&ch, &fake, vec![msg("c2", "1", "1", false)]).await;
    assert!(got.is_empty());
}

// ---- the owner's chat ----

#[tokio::test]
async fn ask_yes_no_consumed_not_a_turn() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    pair(&store, &["c1"]);
    let asking = {
        let ch = ch.clone();
        tokio::spawn(async move {
            ch.ask(&chat("c1"), "May I?", CancellationToken::new())
                .await
        })
    };
    let want = ("c1".to_string(), "May I?\n\nReply yes or no.".to_string());
    until("the question", || fake.sent().contains(&want)).await;
    let got = feed(&ch, &fake, vec![msg("c1", "a1", " Y E S ", false)]).await;
    assert!(got.is_empty(), "the answer is not a turn");
    let answer = timeout(WAIT, asking).await.unwrap().unwrap().unwrap();
    assert_eq!(answer, Some(true));

    let asking = {
        let ch = ch.clone();
        tokio::spawn(async move {
            ch.ask(&chat("c1"), "And this?", CancellationToken::new())
                .await
        })
    };
    let want = (
        "c1".to_string(),
        "And this?\n\nReply yes or no.".to_string(),
    );
    until("the second question", || fake.sent().contains(&want)).await;
    let got = feed(&ch, &fake, vec![msg("c1", "a2", "Ne", false)]).await;
    assert!(got.is_empty());
    let answer = timeout(WAIT, asking).await.unwrap().unwrap().unwrap();
    assert_eq!(answer, Some(false));

    // With no question open, "yes" is a message like any other.
    let got = feed(&ch, &fake, vec![msg("c1", "a3", "yes", false)]).await;
    assert_eq!(got.len(), 1);
    assert!(matches!(&got[0].content, Content::Text(t) if t == "yes"));

    // A cancelled ask is None and leaves nothing open.
    let cancel = CancellationToken::new();
    let asking = {
        let (ch, cancel) = (ch.clone(), cancel.clone());
        tokio::spawn(async move { ch.ask(&chat("c1"), "Third?", cancel).await })
    };
    let want = ("c1".to_string(), "Third?\n\nReply yes or no.".to_string());
    until("the third question", || fake.sent().contains(&want)).await;
    cancel.cancel();
    let answer = timeout(WAIT, asking).await.unwrap().unwrap().unwrap();
    assert_eq!(answer, None);
    let got = feed(&ch, &fake, vec![msg("c1", "a4", "no", false)]).await;
    assert_eq!(got.len(), 1, "nothing was left open to take it");
}

#[tokio::test]
async fn numbered_button_reply_is_button() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    pair(&store, &["c1"]);
    let buttons: Vec<(String, String)> = [
        ("Thanks", "useful"),
        ("Not useful", "not"),
        ("Later", "later"),
        ("Why?", "why"),
        ("Done", "done"),
        ("Sixth", "sixth"),
    ]
    .iter()
    .map(|(l, v)| (l.to_string(), format!("n:7:{v}")))
    .collect();
    ch.notify(&chat("c1"), "Rain at 3", &buttons).await.unwrap();
    assert_eq!(
        fake.sent(),
        vec![(
            "c1".to_string(),
            "Rain at 3\n\nReply 1 for Thanks, 2 for Not useful, 3 for Later, 4 for Why?, 5 for Done."
                .to_string()
        )]
    );
    let got = feed(&ch, &fake, vec![msg("c1", "r1", " 2 ", false)]).await;
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].button.as_deref(), Some("n:7:not"));
    assert!(got[0].from_owner);
    let got = feed(&ch, &fake, vec![msg("c1", "r2", "6", false)]).await;
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].button, None, "only five are offered");
    assert!(matches!(&got[0].content, Content::Text(t) if t == "6"));
    // After a word that was not a number, the numbers are words again.
    let got = feed(&ch, &fake, vec![msg("c1", "r3", "1", false)]).await;
    assert_eq!(got[0].button, None);
}

#[tokio::test]
async fn drafts_edit_when_possible() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    pair(&store, &["c1"]);
    let c1 = chat("c1");
    ch.draft(&c1, Some("Thinking…")).await.unwrap();
    ch.draft(&c1, Some("The answer")).await.unwrap();
    let sent = ch.send(&c1, &out("The answer is 42.")).await.unwrap();
    ch.draft(&c1, None).await.unwrap();
    assert_eq!(
        fake.sent(),
        vec![("c1".to_string(), "Thinking…".to_string())]
    );
    assert_eq!(sent.id, "out-1", "the draft became the reply");
    assert_eq!(
        fake.edits(),
        vec![
            ("c1".into(), "out-1".into(), "The answer".into()),
            ("c1".into(), "out-1".into(), "The answer is 42.".into()),
        ]
    );
    // The next reply starts a new message.
    ch.draft(&c1, Some("Next")).await.unwrap();
    assert_eq!(fake.sent().len(), 2);
    assert!(fake.shows("c1", "Next"));
}

#[tokio::test]
async fn drafts_skipped_without_edit() {
    let (fake, store) = (FakePlugin::new(SERVICE, false), store());
    let ch = channel(&fake, &store);
    pair(&store, &["c1"]);
    let c1 = chat("c1");
    ch.draft(&c1, Some("Thinking…")).await.unwrap();
    ch.draft(&c1, Some("The answer")).await.unwrap();
    ch.draft(&c1, Some("The answer is")).await.unwrap();
    ch.send(&c1, &out("The answer is 42.")).await.unwrap();
    ch.draft(&c1, None).await.unwrap();
    assert_eq!(
        fake.calls(),
        vec![
            "send:c1".to_string(),
            "edit:c1:out-1".to_string(),
            "send:c1".to_string()
        ],
        "one edit tried; then no drafts, and the final send carries everything"
    );
    assert_eq!(fake.sent()[1].1, "The answer is 42.");
    // Known now: the next reply gets no drafts at all.
    ch.draft(&c1, Some("Thinking…")).await.unwrap();
    assert_eq!(fake.calls().len(), 3);
}

#[tokio::test]
async fn stop_word_is_stop() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let ch = channel(&fake, &store);
    pair(&store, &["c1"]);
    for (i, word) in [" Stop ", "/stop", "STOP"].iter().enumerate() {
        let got = feed(&ch, &fake, vec![msg("c1", &format!("s{i}"), word, false)]).await;
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].kind, InKind::Stop, "{word:?}");
        assert!(got[0].from_owner);
    }
    let got = feed(&ch, &fake, vec![msg("c1", "s9", "stop it", false)]).await;
    assert_eq!(got[0].kind, InKind::Message);
}

#[tokio::test]
async fn files_land_in_cache_with_safe_names() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    let root = cache_dir("files");
    let ch = PluginChannel::new(fake.clone(), store.clone(), root.clone()).unwrap();
    pair(&store, &["c1"]);
    let long = format!("{}.bin", "x".repeat(300));
    let mut m = msg("c1", "../m1", "look", false);
    m.files = vec![
        (
            "../../etc/pass wd?.txt".into(),
            "text/plain".into(),
            b"one".to_vec(),
        ),
        (long, "application/octet-stream".into(), b"two".to_vec()),
        ("..".into(), "text/plain".into(), b"three".to_vec()),
    ];
    let got = feed(&ch, &fake, vec![m]).await;
    assert_eq!(got.len(), 1);
    assert!(matches!(&got[0].content, Content::Text(t) if t == "look"));
    let files = &got[0].files;
    assert_eq!(files.len(), 3);
    let dir = root.join("bridge").join(SERVICE);
    let want: [&[u8]; 3] = [b"one", b"two", b"three"];
    for (f, bytes) in files.iter().zip(want) {
        assert_eq!(f.path.parent(), Some(dir.as_path()), "{:?}", f.path);
        let name = f.path.file_name().unwrap().to_str().unwrap();
        assert!(name.len() <= 100, "{name}");
        assert!(!name.starts_with('.'), "{name}");
        assert!(
            name.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')),
            "{name}"
        );
        assert_eq!(std::fs::read(&f.path).unwrap(), bytes);
    }
    assert_eq!(files[0].name, "pass_wd_.txt");
    assert_eq!(files[0].mime, "text/plain");
    let _ = std::fs::remove_dir_all(&root);
}

// ---- with the gateway ----

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn owner_message_becomes_turn_and_reply_sent() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    pair(&store, &["c1"]);
    let set = ChannelSet::new();
    set.add(channel(&fake, &store));
    let gw = start(&store, set);
    fake.push(vec![msg("c1", "in-1", "hello", false)]);
    until("the reply", || fake.shows("c1", "re:hello")).await;
    until("the instant reaction", || {
        fake.calls().contains(&"react:c1:in-1".to_string())
    })
    .await;
    assert!(
        fake.calls().iter().all(|c| c.contains(":c1")),
        "nothing went anywhere but the owner's chat: {:?}",
        fake.calls()
    );
    gw.session_of("hello");
    gw.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn added_channel_gets_polled_without_restart() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    pair(&store, &["c1"]);
    let gw = start(&store, ChannelSet::new());
    // The gateway is running with nothing to poll; give it a moment to settle there.
    sleep(Duration::from_millis(200)).await;
    assert_eq!(fake.polls(), 0);
    gw.set.add(channel(&fake, &store));
    until("the first poll", || fake.polls() >= 1).await;
    fake.push(vec![msg("c1", "in-1", "late hello", false)]);
    until("the reply", || fake.shows("c1", "re:late hello")).await;
    gw.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removed_channel_stops_polling() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    pair(&store, &["c1"]);
    let set = ChannelSet::new();
    set.add(channel(&fake, &store));
    let gw = start(&store, set);
    until("the first poll", || fake.polling() == 1).await;
    assert!(gw.set.remove(SERVICE));
    assert!(!gw.set.remove(SERVICE), "nothing left to remove");
    until("the poll to end", || fake.polling() == 0).await;
    let polls = fake.polls();
    fake.push(vec![msg("c1", "in-1", "anyone?", false)]);
    sleep(Duration::from_millis(500)).await;
    assert_eq!(fake.polls(), polls, "nobody polls a removed channel");
    assert!(fake.sent().is_empty());
    assert!(gw.brain.turns.lock().unwrap().is_empty());
    gw.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_conversation_spans_bridge_and_telegram() {
    let (fake, store) = (FakePlugin::new(SERVICE, true), store());
    pair(&store, &["c1"]);
    let (tg_in, rx) = mpsc::unbounded_channel();
    let tg = Arc::new(FakeChat {
        inbox: tokio::sync::Mutex::new(rx),
        sent: Mutex::default(),
    });
    let set = ChannelSet::new();
    set.add(tg.clone());
    set.add(channel(&fake, &store));
    let gw = start(&store, set);

    fake.push(vec![msg("c1", "in-1", "from the plugin", false)]);
    until("the plugin's reply", || {
        fake.shows("c1", "re:from the plugin")
    })
    .await;
    let a = gw.session_of("from the plugin");
    assert_eq!(
        a,
        owner_session(&store).unwrap(),
        "a bridge turn is the owner's"
    );

    tg_in
        .send(vec![Inbound {
            chat: chat("42"),
            msg: MsgRef { id: "t1".into() },
            kind: InKind::Message,
            from_owner: true,
            content: Content::Text("from the chat app".into()),
            files: vec![],
            at: now_ms(),
            button: None,
            reply_to: None,
        }])
        .unwrap();
    let want = ("42".to_string(), "re:from the chat app".to_string());
    until("the chat app's reply", || {
        tg.sent.lock().unwrap().contains(&want)
    })
    .await;
    let b = gw.session_of("from the chat app");
    assert_eq!(a, b, "one conversation on both");
    gw.stop().await;
}
