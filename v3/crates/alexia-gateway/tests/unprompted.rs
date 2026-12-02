// SPDX-License-Identifier: AGPL-3.0-only
//! P6-23 (VO-12): unprompted words (`Event::Say`) reach a channel through
//! `Channel::unprompted`, which carries the urgency. The default keeps the old path: `notify`
//! with buttons, `send` without. Fake channels in the form of `tests/follow.rs`'s.
//! Real time; every wait is bounded by `until` (30 s).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alexia_core::{
    Brain, BrainError, Budget, Bus, DraftSink, Event, Lane, Origin, Reply, Turn, Urgency, Verdict,
};
use alexia_gateway::{
    Channel, ChannelSet, ChatRef, Error, Gateway, GatewayConfig, InKind, Inbound, Media, MsgRef,
    Outbound, Result,
};
use alexia_store::{now_ms, Content, NewNotice, Store};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{sleep, Instant};
use tokio_util::sync::CancellationToken;

// ---- fake channels ----

/// Records `send` and `notify`; does not override `unprompted`.
struct Plain {
    name: &'static str,
    inbox: tokio::sync::Mutex<mpsc::UnboundedReceiver<Vec<Inbound>>>,
    /// (chat, text) of every `send`.
    sent: Mutex<Vec<(String, String)>>,
    /// (chat, text, buttons, message id) of every `notify`.
    notified: Mutex<Vec<(String, String, usize, String)>>,
    next_id: AtomicUsize,
}

impl Plain {
    fn new(name: &'static str) -> (Arc<Plain>, mpsc::UnboundedSender<Vec<Inbound>>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let p = Arc::new(Plain {
            name,
            inbox: tokio::sync::Mutex::new(rx),
            sent: Mutex::new(Vec::new()),
            notified: Mutex::new(Vec::new()),
            next_id: AtomicUsize::new(0),
        });
        (p, tx)
    }
    fn fresh(&self) -> String {
        format!("s{}", self.next_id.fetch_add(1, Ordering::SeqCst))
    }
    fn sent(&self) -> Vec<(String, String)> {
        self.sent.lock().unwrap().clone()
    }
    fn notified(&self) -> Vec<(String, String, usize, String)> {
        self.notified.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl Channel for Plain {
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
        Ok(MsgRef { id: self.fresh() })
    }
    async fn notify(
        &self,
        chat: &ChatRef,
        text: &str,
        buttons: &[(String, String)],
    ) -> Result<MsgRef> {
        let id = self.fresh();
        self.notified.lock().unwrap().push((
            chat.chat.clone(),
            text.to_string(),
            buttons.len(),
            id.clone(),
        ));
        Ok(MsgRef { id })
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

/// Overrides `unprompted` and records (chat, text, has buttons, urgency); everything else is
/// `Plain`'s.
struct Spoken {
    plain: Arc<Plain>,
    got: Mutex<Vec<(String, String, bool, Urgency)>>,
}

impl Spoken {
    fn got(&self) -> Vec<(String, String, bool, Urgency)> {
        self.got.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl Channel for Spoken {
    fn name(&self) -> &'static str {
        self.plain.name
    }
    fn budget(&self) -> Budget {
        self.plain.budget()
    }
    async fn next(&self, cancel: CancellationToken) -> Result<Vec<Inbound>> {
        self.plain.next(cancel).await
    }
    async fn react(&self, c: &ChatRef, m: &MsgRef, e: &str) -> Result<()> {
        self.plain.react(c, m, e).await
    }
    async fn typing(&self, c: &ChatRef) -> Result<()> {
        self.plain.typing(c).await
    }
    async fn send(&self, c: &ChatRef, out: &Outbound) -> Result<MsgRef> {
        self.plain.send(c, out).await
    }
    async fn unprompted(
        &self,
        chat: &ChatRef,
        text: &str,
        buttons: Option<&[(String, String)]>,
        urgency: Urgency,
    ) -> Result<MsgRef> {
        self.got.lock().unwrap().push((
            chat.chat.clone(),
            text.to_string(),
            buttons.is_some(),
            urgency,
        ));
        Ok(MsgRef { id: "u".into() })
    }
    async fn draft(&self, c: &ChatRef, t: Option<&str>) -> Result<()> {
        self.plain.draft(c, t).await
    }
    async fn edit(&self, c: &ChatRef, m: &MsgRef, t: &str) -> Result<()> {
        self.plain.edit(c, m, t).await
    }
    async fn ask(&self, c: &ChatRef, t: &str, x: CancellationToken) -> Result<Option<bool>> {
        self.plain.ask(c, t, x).await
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

/// Answers "ok" and counts its turns.
#[derive(Default)]
struct Brainy {
    turns: AtomicUsize,
}

#[async_trait::async_trait]
impl Brain for Brainy {
    async fn reply(
        &self,
        _: Turn,
        _: DraftSink,
        _: CancellationToken,
    ) -> std::result::Result<Reply, BrainError> {
        self.turns.fetch_add(1, Ordering::SeqCst);
        Ok(Reply {
            text: "ok".into(),
            files: vec![],
            lane: Lane::Chat,
            model: None,
            spans: vec![],
        })
    }
}

// ---- harness ----

struct H {
    store: Arc<Store>,
    bus: Bus,
    brain: Arc<Brainy>,
    cancel: CancellationToken,
    run: JoinHandle<Result<()>>,
}

/// A gateway over `ch` alone, whose primary chat is "home".
async fn start(ch: Arc<dyn Channel>) -> H {
    let store = Arc::new(Store::open_in_memory().unwrap());
    store.channel_session(ch.name(), "home").unwrap();
    store.set_primary_chat(ch.name(), "home").unwrap();
    let bus = Bus::new(256);
    let brain = Arc::new(Brainy::default());
    let channels = ChannelSet::new();
    channels.add(ch);
    let gw = Gateway::with_channels(
        GatewayConfig {
            merge_ms: 20,
            ..GatewayConfig::default()
        },
        store.clone(),
        bus.clone(),
        brain.clone(),
        Arc::new(NoMedia),
        channels,
    );
    let cancel = CancellationToken::new();
    let run = tokio::spawn(gw.run(cancel.clone()));
    // Let the gateway subscribe to the bus.
    sleep(Duration::from_millis(200)).await;
    H {
        store,
        bus,
        brain,
        cancel,
        run,
    }
}

impl H {
    fn say(&self, text: &str, urgency: Urgency, notice: Option<i64>, to: Option<Origin>) {
        self.bus.publish(Event::Say {
            at: now_ms(),
            text: text.into(),
            urgency,
            job: None,
            notice,
            to,
        });
    }
    async fn stop(self) {
        self.cancel.cancel();
        let r = tokio::time::timeout(Duration::from_secs(30), self.run).await;
        assert!(matches!(r, Ok(Ok(Ok(())))), "the gateway did not stop");
    }
}

async fn until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        sleep(Duration::from_millis(5)).await;
    }
}

// ---- tests ----

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn say_hands_urgency_to_the_channel() {
    let (plain, _inbox) = Plain::new("speechy");
    let spoken = Arc::new(Spoken {
        plain: plain.clone(),
        got: Mutex::new(Vec::new()),
    });
    let h = start(spoken.clone()).await;
    let to = Origin::Channel {
        channel: "speechy".into(),
        chat: "hub".into(),
    };
    h.say("The pipe burst.", Urgency::Urgent, None, Some(to));
    until("the say", || !spoken.got().is_empty()).await;
    assert_eq!(
        spoken.got(),
        [(
            "hub".to_string(),
            "‼️ The pipe burst.".to_string(),
            false,
            Urgency::Urgent
        )]
    );
    // Nothing reached `send` directly (it is a reply path).
    sleep(Duration::from_millis(300)).await;
    assert!(plain.sent().is_empty(), "{:?}", plain.sent());
    assert!(plain.notified().is_empty());
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn default_unprompted_sends_without_buttons() {
    let (plain, _inbox) = Plain::new("plain");
    let h = start(plain.clone()).await;
    h.say("Mail came.", Urgency::Normal, None, None);
    until("the send", || !plain.sent().is_empty()).await;
    assert_eq!(
        plain.sent(),
        [("home".to_string(), "Mail came.".to_string())]
    );
    assert!(plain.notified().is_empty());
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn default_unprompted_notifies_with_buttons() {
    let (plain, inbox) = Plain::new("plain");
    let h = start(plain.clone()).await;
    let notice = h
        .store
        .notice_upsert(
            &NewNotice {
                key: "k:1",
                source: "watch",
                text: "The bin goes out tonight.",
                why: "You put it in your notes on Monday.",
                urgency: "normal",
                due_at: None,
                not_before: None,
            },
            now_ms(),
        )
        .unwrap()
        .0;
    let mut rx = h.bus.subscribe();
    h.say(
        "The bin goes out tonight.",
        Urgency::Normal,
        Some(notice),
        None,
    );
    until("the notice", || !plain.notified().is_empty()).await;
    let (chat, text, buttons, id) = plain.notified()[0].clone();
    assert_eq!(chat, "home");
    assert_eq!(text, "The bin goes out tonight.");
    assert!(buttons > 0, "it carried its buttons");
    assert!(plain.sent().is_empty(), "{:?}", plain.sent());

    // A reply on its message still maps back to the notice: feedback, not a turn.
    inbox
        .send(vec![Inbound {
            chat: ChatRef {
                chat: "home".into(),
            },
            msg: MsgRef { id: "u1".into() },
            kind: InKind::Message,
            from_owner: true,
            content: Content::Text("Done".into()),
            files: vec![],
            at: now_ms(),
            button: None,
            reply_to: Some(MsgRef { id }),
        }])
        .unwrap();
    let end = Instant::now() + Duration::from_secs(30);
    let verdict = loop {
        let left = end.saturating_duration_since(Instant::now());
        let ev = tokio::time::timeout(left, rx.recv())
            .await
            .expect("timed out waiting for feedback")
            .expect("the bus closed");
        if let Event::Feedback {
            notice: n, verdict, ..
        } = &*ev
        {
            break (*n, *verdict);
        }
    };
    assert_eq!(verdict, (notice, Verdict::Done));
    sleep(Duration::from_millis(300)).await;
    assert_eq!(h.brain.turns.load(Ordering::SeqCst), 0);
    h.stop().await;
}
