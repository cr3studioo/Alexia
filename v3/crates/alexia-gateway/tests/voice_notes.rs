// SPDX-License-Identifier: AGPL-3.0-only
//! P6-16: a transcribed voice note is quoted back to its chat, before the answer (VO-16).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alexia_core::{Brain, BrainError, Budget, Bus, DraftSink, Lane, OutFile, Reply, Turn};
use alexia_gateway::{
    Channel, ChannelSet, ChatRef, Error, Gateway, GatewayConfig, InFile, InKind, Inbound, Media,
    MsgRef, Outbound, Result,
};
use alexia_store::{Content, Store};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{sleep, Instant};
use tokio_util::sync::CancellationToken;

struct FakeChannel {
    inbox: tokio::sync::Mutex<mpsc::UnboundedReceiver<Vec<Inbound>>>,
    sent: Mutex<Vec<(String, Outbound)>>,
}

#[async_trait::async_trait]
impl Channel for FakeChannel {
    fn name(&self) -> &'static str {
        "fake"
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
            .push((chat.chat.clone(), out.clone()));
        Ok(MsgRef { id: "sent".into() })
    }
    async fn draft(&self, _: &ChatRef, _: Option<&str>) -> Result<()> {
        Ok(())
    }
    async fn edit(&self, _: &ChatRef, _: &MsgRef, _: &str) -> Result<()> {
        Ok(())
    }
    async fn ask(&self, _: &ChatRef, _: &str, _: CancellationToken) -> Result<Option<bool>> {
        Ok(Some(true))
    }
}

/// Transcribes the note named "noteN.oga" to `heard[N]`; a `None` entry is a note nothing could
/// listen to.
struct FakeMedia {
    heard: Vec<Option<String>>,
}

#[async_trait::async_trait]
impl Media for FakeMedia {
    async fn transcribe(&self, file: &InFile, _: CancellationToken) -> Result<Option<String>> {
        let n: usize = file
            .name
            .trim_start_matches("note")
            .trim_end_matches(".oga")
            .parse()
            .unwrap();
        Ok(self.heard[n].clone())
    }
    async fn speak(&self, _: &str, _: CancellationToken) -> Result<Option<OutFile>> {
        Ok(None)
    }
}

struct FakeBrain;

#[async_trait::async_trait]
impl Brain for FakeBrain {
    async fn reply(
        &self,
        _: Turn,
        _: DraftSink,
        _: CancellationToken,
    ) -> std::result::Result<Reply, BrainError> {
        Ok(Reply {
            text: "the answer".into(),
            files: vec![],
            lane: Lane::Chat,
            model: None,
            spans: vec![],
        })
    }
}

struct H {
    ch: Arc<FakeChannel>,
    inbox: mpsc::UnboundedSender<Vec<Inbound>>,
    cancel: CancellationToken,
    run: JoinHandle<Result<()>>,
}

fn start(heard: Vec<Option<String>>, transcripts: Option<bool>) -> H {
    let store = Arc::new(Store::open_in_memory().unwrap());
    if let Some(on) = transcripts {
        store
            .kv_set("_core", "voice_transcripts", &serde_json::json!(on))
            .unwrap();
    }
    let (inbox, rx) = mpsc::unbounded_channel();
    let ch = Arc::new(FakeChannel {
        inbox: tokio::sync::Mutex::new(rx),
        sent: Mutex::new(Vec::new()),
    });
    let channels = ChannelSet::new();
    channels.add(ch.clone());
    let gw = Gateway::with_channels(
        GatewayConfig {
            merge_ms: 10,
            ..GatewayConfig::default()
        },
        store,
        Bus::new(64),
        Arc::new(FakeBrain),
        Arc::new(FakeMedia { heard }),
        channels,
    );
    let cancel = CancellationToken::new();
    let run = tokio::spawn(gw.run(cancel.clone()));
    H {
        ch,
        inbox,
        cancel,
        run,
    }
}

impl H {
    fn push(&self, m: Inbound) {
        self.inbox.send(vec![m]).unwrap();
    }
    /// Every text sent to the chat up to and including the answer (waits at most 30 s for it).
    async fn sent_after_answer(&self) -> Vec<String> {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            let texts: Vec<String> = self
                .ch
                .sent
                .lock()
                .unwrap()
                .iter()
                .map(|(_, o)| o.text.clone())
                .collect();
            if texts.iter().any(|t| t == "the answer") {
                return texts;
            }
            assert!(Instant::now() < end, "timed out waiting for the answer");
            sleep(Duration::from_millis(5)).await;
        }
    }
    async fn stop(self) {
        self.cancel.cancel();
        let r = tokio::time::timeout(Duration::from_secs(30), self.run).await;
        assert!(matches!(r, Ok(Ok(Ok(())))), "the gateway did not stop");
    }
}

fn typed(chat: &str, text: &str) -> Inbound {
    Inbound {
        chat: ChatRef { chat: chat.into() },
        msg: MsgRef { id: "1".into() },
        kind: InKind::Message,
        from_owner: true,
        content: Content::Text(text.into()),
        files: vec![],
        at: 0,
        button: None,
        reply_to: None,
    }
}

fn notes(chat: &str, count: usize) -> Inbound {
    Inbound {
        files: (0..count)
            .map(|n| InFile {
                name: format!("note{n}.oga"),
                mime: "audio/ogg".into(),
                path: PathBuf::from(format!("note{n}.oga")),
            })
            .collect(),
        ..typed(chat, "")
    }
}

fn some(s: &str) -> Vec<Option<String>> {
    vec![Some(s.to_string())]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn voice_note_gets_its_transcript_quoted() {
    let h = start(some("buy milk"), None);
    h.push(notes("v", 1));
    let sent = h.sent_after_answer().await;
    assert!(sent.contains(&"🗒 > buy milk".to_string()), "{sent:?}");
    let quote = h.ch.sent.lock().unwrap()[0].clone();
    assert_eq!(quote.0, "v");
    assert!(!quote.1.voice && quote.1.files.is_empty());
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quote_comes_before_the_answer() {
    let h = start(some("buy milk"), Some(true));
    h.push(notes("v", 1));
    let sent = h.sent_after_answer().await;
    assert_eq!(
        sent,
        vec!["🗒 > buy milk".to_string(), "the answer".to_string()]
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn off_sends_no_quote() {
    let h = start(some("buy milk"), Some(false));
    h.push(notes("v", 1));
    assert_eq!(h.sent_after_answer().await, vec!["the answer".to_string()]);
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deaf_sends_no_quote() {
    let h = start(vec![None], None);
    h.push(notes("v", 1));
    assert_eq!(h.sent_after_answer().await, vec!["the answer".to_string()]);
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_notes_one_quote() {
    let h = start(vec![Some("first".into()), Some("second".into())], None);
    h.push(notes("v", 2));
    let sent = h.sent_after_answer().await;
    assert_eq!(
        sent,
        vec![
            "🗒 > first\n> \n> second".to_string(),
            "the answer".to_string()
        ]
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn long_transcript_cut() {
    let h = start(some(&"word ".repeat(2_000)), None);
    h.push(notes("v", 1));
    let sent = h.sent_after_answer().await;
    assert_eq!(sent.len(), 2, "{} messages", sent.len());
    assert!(sent[0].chars().count() <= 3_500);
    assert!(sent[0].starts_with("🗒 > word word"));
    assert!(sent[0].ends_with("word…"));
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn typed_message_sends_no_quote() {
    let h = start(some("unused"), None);
    h.push(typed("t", "hello"));
    assert_eq!(h.sent_after_answer().await, vec!["the answer".to_string()]);
    h.stop().await;
}
