// SPDX-License-Identifier: AGPL-3.0-only
//! (P5-07) The iPhone as a channel of the gateway (CH-17, PH-04): the `phone` channel, whose
//! chat is the device id. The phone dials the hub (`Node::accept_phones`) and speaks
//! `alexia_mesh::phone`'s lines; the hub never adds it as an MCP server (D-P5-1).
//!
//! Every field from the phone is untrusted. Message text, notice text and file names are never
//! logged.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use alexia_core::{Budget, Bus, Event};
use alexia_gateway::{
    notice_buttons, owner_session, Channel, ChatRef, Error, InFile, InKind, Inbound, MsgRef,
    Outbound, Result,
};
use alexia_mesh::link::Link;
use alexia_mesh::phone::{
    encode, parse_up, PhoneButton, PhoneDown, PhoneFile, PhoneMessage, PhoneNotice, PhoneUp,
    SAY_BYTES_MAX,
};
use alexia_mesh::DeviceId;
use alexia_store::{now_ms, Content, Ms, Role, Store};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::devices::{Phones, Presence, PHONE};
use crate::phone_feed::PhoneFeed;

/// A link whose first line is not Hello within this is closed.
const HELLO_WITHIN: Duration = Duration::from_secs(10);
/// A Say/Button id taken this recently is a duplicate.
const TOOK_FOR_MS: Ms = 24 * 60 * 60 * 1000;
/// The most ids remembered.
const TOOK_MAX: usize = 2000;
/// A presence report this fresh is a sign of the owner.
const ACTIVE_MS: u64 = 60_000;
/// History and notices sent after Hello.
const HISTORY_MAX: u32 = 100;
const NOTICES_MAX: u32 = 50;
/// The longest id or file name part kept in a file name.
const NAME_MAX: usize = 100;
/// Inbound turns waiting for the gateway; past this a phone's line is dropped (and logged).
const INBOX_MAX: usize = 256;
/// Sense batches a device may have waiting behind the one being kept; past this one is dropped
/// with no Took, so the phone sends it again.
const SENSE_WAITING_MAX: usize = 4;
/// A phone's files in `<cache>/phone/` older than this go in the daily prune: the turn that
/// read them is long over.
pub const FILES_KEEP: Duration = Duration::from_secs(7 * 24 * 60 * 60);

pub struct PhoneChannel {
    store: Arc<Store>,
    bus: Bus,
    cache: PathBuf,
    presence: Arc<Presence>,
    links: Mutex<HashMap<String, Live>>,
    inbox: (
        mpsc::Sender<Inbound>,
        tokio::sync::Mutex<mpsc::Receiver<Inbound>>,
    ),
    asks: Mutex<HashMap<String, oneshot::Sender<bool>>>,
    took: Arc<Mutex<HashMap<String, Ms>>>,
    /// One Sense batch at a time per device.
    sensing: Mutex<HashMap<String, Arc<SenseSlot>>>,
    seq: AtomicU64,
    /// P5-08: set once by `main` (the channel exists before the host is wired).
    feed: OnceLock<Arc<PhoneFeed>>,
}

/// A device's Sense batches: one is kept at a time, a few wait.
#[derive(Default)]
struct SenseSlot {
    one: tokio::sync::Mutex<()>,
    waiting: AtomicUsize,
}

#[derive(Clone)]
struct Live {
    tx: mpsc::Sender<String>,
    closed: CancellationToken,
}

impl Live {
    async fn put(&self, down: &PhoneDown) -> bool {
        !self.closed.is_cancelled() && self.tx.send(encode(down)).await.is_ok()
    }
}

impl PhoneChannel {
    /// `presence` is P4-37's (`Mesh::presence`): a phone's Presence line lands there.
    pub fn new(
        store: Arc<Store>,
        bus: Bus,
        cache: PathBuf,
        presence: Arc<Presence>,
    ) -> Arc<PhoneChannel> {
        let (tx, rx) = mpsc::channel(INBOX_MAX);
        Arc::new(PhoneChannel {
            store,
            bus,
            cache,
            presence,
            links: Mutex::default(),
            inbox: (tx, tokio::sync::Mutex::new(rx)),
            asks: Mutex::default(),
            took: Arc::default(),
            sensing: Mutex::default(),
            seq: AtomicU64::new(0),
            feed: OnceLock::new(),
        })
    }

    /// From `accept_phones`: reads lines until the link closes. A first line that is not Hello
    /// within 10 s closes it. A second link from the same device replaces the first.
    pub fn attach(self: &Arc<Self>, device: DeviceId, link: Link) {
        let Link { mut rx, tx, closed } = link;
        let live = Live { tx, closed };
        let me = self.clone();
        tokio::spawn(async move {
            let id = device.0;
            me.serve(&id, &mut rx, &live).await;
            live.closed.cancel();
            let mut links = lock(&me.links);
            if links.get(&id).is_some_and(|l| l.tx.same_channel(&live.tx)) {
                links.remove(&id);
            }
        });
    }

    /// P5-08: the feed that fills a phone's Run, Status and Sense lines. Set once.
    pub fn set_feed(&self, feed: Arc<PhoneFeed>) {
        let _ = self.feed.set(feed);
    }

    /// For P5-08: send one line to a connected phone (false if none).
    pub fn push(&self, device: &str, down: &PhoneDown) -> bool {
        self.live(device)
            .is_some_and(|l| l.tx.try_send(encode(down)).is_ok())
    }

    /// For P5-08: the devices connected now.
    pub fn connected(&self) -> Vec<String> {
        let mut all: Vec<String> = lock(&self.links)
            .iter()
            .filter(|(_, l)| !l.closed.is_cancelled())
            .map(|(d, _)| d.clone())
            .collect();
        all.sort();
        all
    }

    fn live(&self, device: &str) -> Option<Live> {
        lock(&self.links)
            .get(device)
            .filter(|l| !l.closed.is_cancelled())
            .cloned()
    }

    fn next_id(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::Relaxed)
    }

    /// The row is paired and not revoked (checked on every line).
    fn paired(&self, device: &str) -> bool {
        matches!(self.store.device(device), Ok(Some(r)) if r.revoked_at.is_none())
    }

    async fn serve(&self, device: &str, rx: &mut mpsc::Receiver<String>, live: &Live) {
        let first = tokio::select! {
            () = live.closed.cancelled() => return,
            l = tokio::time::timeout(HELLO_WITHIN, rx.recv()) => l,
        };
        let Ok(Some(line)) = first else {
            tracing::debug!(device, "a phone link closed before its hello");
            return;
        };
        let Some(PhoneUp::Hello {
            after,
            notices_since,
            ..
        }) = parse_up(&line)
        else {
            tracing::debug!(device, "a phone's first line was not a hello");
            return;
        };
        if !self.paired(device) {
            return;
        }
        if let Some(old) = lock(&self.links).insert(device.to_owned(), live.clone()) {
            old.closed.cancel();
        }
        if let Err(e) = self.hello(live, after, notices_since).await {
            tracing::warn!(device, "the phone's catch-up was not read: {e}");
        }
        if let Some(feed) = self.feed.get() {
            feed.after_hello(device);
        }
        loop {
            let line = tokio::select! {
                () = live.closed.cancelled() => return,
                l = rx.recv() => match l {
                    Some(l) => l,
                    None => return,
                },
            };
            if !self.paired(device) {
                return;
            }
            match parse_up(&line) {
                Some(up) => self.on_line(device, live, up).await,
                None => tracing::debug!(device, "a phone line was dropped: it did not parse"),
            }
        }
    }

    /// After Hello: the conversation's newer messages, then the notices said since.
    async fn hello(&self, live: &Live, after: i64, since: Ms) -> alexia_store::Result<()> {
        let session = owner_session(&self.store)?;
        let messages = self
            .store
            .history(session, Some(HISTORY_MAX))?
            .into_iter()
            .filter(|m| m.id.0 > after)
            .filter_map(|m| {
                let role = match m.role {
                    Role::User => "user",
                    Role::Assistant => "assistant",
                    _ => return None,
                };
                let text = m.body.content.text();
                (!text.is_empty()).then(|| PhoneMessage {
                    id: m.id.0,
                    role: role.into(),
                    text,
                    at: m.at,
                })
            })
            .collect();
        live.put(&PhoneDown::History {
            session: session.0,
            messages,
        })
        .await;
        let items = self
            .store
            .notices_since(since, NOTICES_MAX)?
            .into_iter()
            .filter(|n| n.said_at.is_some())
            .map(|n| PhoneNotice {
                id: Some(n.id),
                buttons: buttons(&notice_buttons(&self.store, n.id)),
                seen: n.seen_at.is_some(),
                text: n.text,
                urgency: n.urgency,
                at: n.updated_at,
            })
            .collect();
        live.put(&PhoneDown::Notices { items }).await;
        Ok(())
    }

    async fn on_line(&self, device: &str, live: &Live, up: PhoneUp) {
        match up {
            PhoneUp::Hello { .. } => {
                tracing::debug!(device, "a phone said hello twice; ignored")
            }
            PhoneUp::Say {
                id,
                text,
                files,
                reply_to,
            } => {
                if take(&self.took, &id) {
                    let files = self.write_files(&id, &files).await;
                    self.inbound(device, &id, Content::Text(text), files, None, reply_to);
                }
                live.put(&PhoneDown::Took { id }).await;
            }
            PhoneUp::Button { id, data } => {
                if take(&self.took, &id) {
                    let text = Content::Text(String::new());
                    self.inbound(device, &id, text, vec![], Some(data), None);
                }
                live.put(&PhoneDown::Took { id }).await;
            }
            PhoneUp::Answer { ask, yes } => {
                if let Some(tx) = lock(&self.asks).remove(&ask) {
                    let _ = tx.send(yes);
                }
            }
            PhoneUp::Stop => {
                self.queue(Inbound {
                    chat: ChatRef {
                        chat: device.to_owned(),
                    },
                    msg: MsgRef {
                        id: format!("stop-{}", self.next_id()),
                    },
                    kind: InKind::Stop,
                    from_owner: true,
                    content: Content::Text(String::new()),
                    files: vec![],
                    at: now_ms(),
                    button: None,
                    reply_to: None,
                });
            }
            PhoneUp::Presence { idle_ms, locked } => {
                let at = now_ms();
                self.presence.report(device, idle_ms, locked, at);
                if idle_ms < ACTIVE_MS {
                    self.bus.publish(Event::Active {
                        at,
                        via: PHONE.into(),
                    });
                }
            }
            PhoneUp::Sense { id, cap, items } => self.sense(device, live, id, cap, items),
        }
    }

    /// Spawned: a slow plugin never blocks the line reader. One batch per device at a time;
    /// an id already kept gets Took and no second write (the phone resends one whose Took it
    /// missed). No Took until a batch is kept, and one that was not kept may come again.
    fn sense(&self, device: &str, live: &Live, id: String, cap: String, items: Vec<Value>) {
        let Some(feed) = self.feed.get().cloned() else {
            return;
        };
        let slot = lock(&self.sensing)
            .entry(device.to_owned())
            .or_default()
            .clone();
        if slot.waiting.fetch_add(1, Ordering::SeqCst) > SENSE_WAITING_MAX {
            slot.waiting.fetch_sub(1, Ordering::SeqCst);
            tracing::warn!(
                device,
                "phone: a sense batch was dropped, too many are waiting"
            );
            return;
        }
        let (device, live, took) = (device.to_owned(), live.clone(), self.took.clone());
        tokio::spawn(async move {
            let one = slot.one.lock().await;
            if take(&took, &id) {
                if !feed.sense(&device, &id, &cap, items).await {
                    lock(&took).remove(&id);
                }
            } else {
                live.put(&PhoneDown::Took { id }).await;
            }
            drop(one);
            slot.waiting.fetch_sub(1, Ordering::SeqCst);
        });
    }

    /// Into the gateway's inbox; dropped (and logged) when it is full.
    fn queue(&self, m: Inbound) {
        match self.inbox.0.try_send(m) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(m)) => {
                tracing::warn!(device = %m.chat.chat, "phone: the inbox is full, a line was dropped")
            }
            // The receiver lives as long as `self`.
            Err(mpsc::error::TrySendError::Closed(_)) => {}
        }
    }

    /// A turn (or a button) from the owner on `device`.
    fn inbound(
        &self,
        device: &str,
        id: &str,
        content: Content,
        files: Vec<InFile>,
        button: Option<String>,
        reply_to: Option<String>,
    ) {
        self.queue(Inbound {
            chat: ChatRef {
                chat: device.to_owned(),
            },
            msg: MsgRef { id: id.to_owned() },
            kind: InKind::Message,
            from_owner: true,
            content,
            files,
            at: now_ms(),
            button,
            reply_to: reply_to.map(|id| MsgRef { id }),
        });
    }

    /// Each file at `<cache>/phone/<id>-<n>-<name>`, id and name reduced to `[A-Za-z0-9._-]`.
    /// A file that can't be written is left out.
    async fn write_files(&self, id: &str, files: &[PhoneFile]) -> Vec<InFile> {
        let dir = self.cache.join("phone");
        if files.is_empty() {
            return vec![];
        }
        if let Err(e) = tokio::fs::create_dir_all(&dir).await {
            tracing::warn!("the phone's files have nowhere to go: {e}");
            return vec![];
        }
        let mut out = vec![];
        for (n, f) in files.iter().enumerate() {
            let Ok(bytes) = STANDARD.decode(&f.data) else {
                tracing::debug!("a phone file was left out: not base64");
                continue;
            };
            let path = dir.join(format!("{}-{n}-{}", safe(id), safe(&f.name)));
            match tokio::fs::write(&path, bytes).await {
                Ok(()) => out.push(InFile {
                    name: f.name.clone(),
                    mime: f.mime.clone(),
                    path,
                }),
                Err(e) => tracing::warn!("a phone file was not written: {e}"),
            }
        }
        out
    }
}

/// true the first time `id` is seen in 24 h. At most `TOOK_MAX` ids are kept, oldest out.
fn take(took: &Mutex<HashMap<String, Ms>>, id: &str) -> bool {
    let now = now_ms();
    let mut took = lock(took);
    took.retain(|_, at| now.saturating_sub(*at) < TOOK_FOR_MS);
    if took.contains_key(id) {
        return false;
    }
    while took.len() >= TOOK_MAX {
        let Some(oldest) = took
            .iter()
            .min_by_key(|(_, at)| **at)
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        took.remove(&oldest);
    }
    took.insert(id.to_owned(), now);
    true
}

/// The daily prune: the phone's files in `<cache>/phone/` last changed more than `keep` ago
/// are deleted. The number deleted.
pub fn prune_files(cache: &Path, keep: Duration) -> usize {
    let Ok(dir) = std::fs::read_dir(cache.join("phone")) else {
        return 0;
    };
    let mut gone = 0;
    for entry in dir.flatten() {
        let old = entry
            .metadata()
            .ok()
            .filter(std::fs::Metadata::is_file)
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > keep);
        if old {
            match std::fs::remove_file(entry.path()) {
                Ok(()) => gone += 1,
                Err(e) => tracing::warn!("an old phone file was not deleted: {e}"),
            }
        }
    }
    gone
}

/// Only `[A-Za-z0-9._-]` survive, each other char becomes `_`; at most `NAME_MAX` chars.
fn safe(name: &str) -> String {
    name.chars()
        .take(NAME_MAX)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn buttons(b: &[(String, String)]) -> Vec<PhoneButton> {
    b.iter()
        .map(|(label, data)| PhoneButton {
            label: label.clone(),
            data: data.clone(),
        })
        .collect()
}

impl Phones for PhoneChannel {
    fn connected(&self) -> Vec<String> {
        PhoneChannel::connected(self)
    }

    fn close(&self, device: &str) {
        if let Some(l) = lock(&self.links).remove(device) {
            l.closed.cancel();
        }
    }
}

#[async_trait::async_trait]
impl Channel for PhoneChannel {
    fn name(&self) -> &'static str {
        PHONE
    }

    fn budget(&self) -> Budget {
        Budget::CHAT
    }

    async fn next(&self, cancel: CancellationToken) -> Result<Vec<Inbound>> {
        let mut rx = self.inbox.1.lock().await;
        let first = tokio::select! {
            () = cancel.cancelled() => return Err(Error::Cancelled),
            m = rx.recv() => m,
        };
        let Some(first) = first else {
            return Err(Error::Cancelled);
        };
        let mut batch = vec![first];
        while let Ok(m) = rx.try_recv() {
            batch.push(m);
        }
        Ok(batch)
    }

    async fn react(&self, _: &ChatRef, _: &MsgRef, _: &str) -> Result<()> {
        Ok(())
    }

    async fn typing(&self, _: &ChatRef) -> Result<()> {
        Ok(())
    }

    /// Ok whether or not the phone is connected: the reply is in the session and comes with
    /// the next History.
    async fn send(&self, chat: &ChatRef, out: &Outbound) -> Result<MsgRef> {
        let id = format!("r{}-{}", now_ms(), self.next_id());
        let Some(live) = self.live(&chat.chat) else {
            return Ok(MsgRef { id });
        };
        let (mut text, mut files, mut total) = (out.text.clone(), vec![], 0usize);
        for f in &out.files {
            // The size first: a file too big to send is never read into memory.
            let size = match tokio::fs::metadata(&f.path).await {
                Ok(m) => usize::try_from(m.len()).unwrap_or(usize::MAX),
                Err(e) => {
                    tracing::warn!("a reply's file was not read: {e}");
                    text.push_str(&format!("\n(file: {})", f.name));
                    continue;
                }
            };
            let read = if total.saturating_add(size) <= SAY_BYTES_MAX {
                tokio::fs::read(&f.path).await.map(Some)
            } else {
                Ok(None)
            };
            let fits = match read {
                Ok(Some(bytes)) if total + bytes.len() <= SAY_BYTES_MAX => {
                    total += bytes.len();
                    files.push(PhoneFile {
                        name: f.name.clone(),
                        mime: f.mime.clone(),
                        data: STANDARD.encode(bytes),
                    });
                    true
                }
                Ok(_) => false,
                Err(e) => {
                    tracing::warn!("a reply's file was not read: {e}");
                    false
                }
            };
            if !fits {
                text.push_str(&format!("\n(file: {})", f.name));
            }
        }
        live.put(&PhoneDown::Reply {
            id: id.clone(),
            text,
            files,
        })
        .await;
        Ok(MsgRef { id })
    }

    /// Unreachable when the phone is away, so the gateway delivers it the old way; the phone
    /// still gets it with the next Notices (it is in the store).
    async fn notify(
        &self,
        chat: &ChatRef,
        text: &str,
        buttons: &[(String, String)],
    ) -> Result<MsgRef> {
        let live = self.live(&chat.chat).ok_or(Error::Unreachable)?;
        let notice = PhoneNotice {
            id: None,
            text: text.to_owned(),
            urgency: "normal".into(),
            at: now_ms(),
            buttons: self::buttons(buttons),
            seen: false,
        };
        if !live.put(&PhoneDown::Notice { notice }).await {
            return Err(Error::Unreachable);
        }
        Ok(MsgRef {
            id: format!("n{}", self.next_id()),
        })
    }

    async fn draft(&self, chat: &ChatRef, text: Option<&str>) -> Result<()> {
        if let Some(live) = self.live(&chat.chat) {
            live.put(&PhoneDown::Draft {
                text: text.map(str::to_owned),
            })
            .await;
        }
        Ok(())
    }

    async fn edit(&self, chat: &ChatRef, msg: &MsgRef, text: &str) -> Result<()> {
        if let Some(live) = self.live(&chat.chat) {
            live.put(&PhoneDown::Reply {
                id: msg.id.clone(),
                text: text.to_owned(),
                files: vec![],
            })
            .await;
        }
        Ok(())
    }

    async fn ask(
        &self,
        chat: &ChatRef,
        text: &str,
        cancel: CancellationToken,
    ) -> Result<Option<bool>> {
        let Some(live) = self.live(&chat.chat) else {
            return Ok(None);
        };
        let ask = format!("a{}", self.next_id());
        let (tx, rx) = oneshot::channel();
        lock(&self.asks).insert(ask.clone(), tx);
        let sent = live
            .put(&PhoneDown::Ask {
                ask: ask.clone(),
                text: text.to_owned(),
            })
            .await;
        let answer = if sent {
            tokio::select! {
                () = cancel.cancelled() => None,
                () = live.closed.cancelled() => None,
                a = rx => a.ok(),
            }
        } else {
            None
        };
        lock(&self.asks).remove(&ask);
        Ok(answer)
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use alexia_mesh::phone::parse_down;
    use alexia_store::{DeviceRow, MessageBody, NewNotice};
    use serde_json::json;

    /// Generous: a loaded Windows machine.
    const WAIT: Duration = Duration::from_secs(30);
    const DEVICE: &str = "iphone-1";

    /// The phone's ends of a `Link`.
    struct Phone {
        up: mpsc::Sender<String>,
        down: mpsc::Receiver<String>,
        closed: CancellationToken,
    }

    impl Phone {
        async fn say(&self, up: &PhoneUp) {
            self.up.send(encode(up)).await.expect("the hub reads");
        }

        async fn read(&mut self) -> PhoneDown {
            let line = tokio::time::timeout(WAIT, self.down.recv())
                .await
                .expect("a line in time")
                .expect("the link is open");
            parse_down(&line).expect("a hub line parses")
        }
    }

    fn link() -> (Link, Phone) {
        let (up_tx, up_rx) = mpsc::channel(64);
        let (down_tx, down_rx) = mpsc::channel(64);
        let closed = CancellationToken::new();
        (
            Link {
                rx: up_rx,
                tx: down_tx,
                closed: closed.clone(),
            },
            Phone {
                up: up_tx,
                down: down_rx,
                closed,
            },
        )
    }

    fn cache_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "alexia-p5-07-{name}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        dir
    }

    struct Env {
        store: Arc<Store>,
        bus: Bus,
        phone: Arc<PhoneChannel>,
        cache: PathBuf,
    }

    fn env(name: &str) -> Env {
        let store = Arc::new(Store::open_in_memory().expect("a store"));
        store
            .device_put(&DeviceRow {
                id: DEVICE.into(),
                name: "Phone".into(),
                endpoint: "endpoint-1".into(),
                role: "limb".into(),
                platform: alexia_mesh::PLATFORM_IOS.into(),
                hello: json!({}),
                hints: json!({}),
                paired_at: 1,
                last_seen: None,
                revoked_at: None,
            })
            .expect("a device row");
        let bus = Bus::new(64);
        let cache = cache_dir(name);
        let phone = PhoneChannel::new(store.clone(), bus.clone(), cache.clone(), Arc::default());
        Env {
            store,
            bus,
            phone,
            cache,
        }
    }

    fn hello(after: i64) -> PhoneUp {
        PhoneUp::Hello {
            after,
            notices_since: 0,
            app_version: "1".into(),
        }
    }

    fn chat() -> ChatRef {
        ChatRef {
            chat: DEVICE.into(),
        }
    }

    fn body(text: &str) -> MessageBody {
        serde_json::from_value(json!({ "content": text })).expect("a message body")
    }

    /// Attached, said hello and read History and Notices.
    async fn connected(env: &Env) -> Phone {
        let (l, mut p) = link();
        env.phone.attach(DeviceId(DEVICE.into()), l);
        p.say(&hello(0)).await;
        assert!(matches!(p.read().await, PhoneDown::History { .. }));
        assert!(matches!(p.read().await, PhoneDown::Notices { .. }));
        p
    }

    async fn next(phone: &PhoneChannel) -> Vec<Inbound> {
        tokio::time::timeout(WAIT, phone.next(CancellationToken::new()))
            .await
            .expect("an inbound in time")
            .expect("next")
    }

    #[tokio::test]
    async fn hello_gets_history_and_notices() {
        let env = env("hello");
        let s = env.store.create_session(None).unwrap();
        env.store
            .kv_set("_core", "conversation", &json!(s.0))
            .unwrap();
        let first = env.store.append(s, Role::User, None, &body("one")).unwrap();
        env.store
            .append(s, Role::Assistant, None, &body("two"))
            .unwrap();
        env.store
            .append(s, Role::User, None, &body("three"))
            .unwrap();
        let mut said = vec![];
        for key in ["a", "b"] {
            let (id, _) = env
                .store
                .notice_upsert(
                    &NewNotice {
                        key,
                        source: "watch",
                        text: "a notice",
                        why: "a test",
                        urgency: "normal",
                        due_at: None,
                        not_before: None,
                    },
                    now_ms(),
                )
                .unwrap();
            env.store.notice_said(id, "telegram", now_ms()).unwrap();
            said.push(id);
        }

        let (l, mut p) = link();
        env.phone.attach(DeviceId(DEVICE.into()), l);
        p.say(&hello(first.0)).await;
        match p.read().await {
            PhoneDown::History { session, messages } => {
                assert_eq!(session, s.0);
                let texts: Vec<&str> = messages.iter().map(|m| m.text.as_str()).collect();
                assert_eq!(texts, ["two", "three"]);
                assert_eq!(messages[0].role, "assistant");
            }
            other => panic!("History first, got {other:?}"),
        }
        match p.read().await {
            PhoneDown::Notices { items } => {
                assert_eq!(items.len(), 2);
                for n in &items {
                    let id = n.id.expect("a stored notice has its id");
                    assert!(said.contains(&id));
                    assert_eq!(n.buttons, buttons(&notice_buttons(&env.store, id)));
                    assert!(n.buttons.iter().any(|b| b.data == format!("n:{id}:useful")));
                    assert!(!n.seen);
                }
            }
            other => panic!("Notices second, got {other:?}"),
        }
        assert_eq!(env.phone.connected(), [DEVICE]);
    }

    #[tokio::test]
    async fn say_is_a_turn_once() {
        let env = env("say");
        let mut p = connected(&env).await;
        let say = PhoneUp::Say {
            id: "u-1".into(),
            text: "hello there".into(),
            files: vec![],
            reply_to: Some("r1".into()),
        };
        p.say(&say).await;
        assert_eq!(p.read().await, PhoneDown::Took { id: "u-1".into() });
        let got = next(&env.phone).await;
        assert_eq!(got.len(), 1);
        let i = &got[0];
        assert_eq!(i.chat, chat());
        assert_eq!(i.msg.id, "u-1");
        assert_eq!(i.kind, InKind::Message);
        assert!(i.from_owner);
        assert_eq!(i.content.text(), "hello there");
        assert_eq!(i.reply_to, Some(MsgRef { id: "r1".into() }));

        p.say(&say).await;
        assert_eq!(p.read().await, PhoneDown::Took { id: "u-1".into() });
        let none = tokio::time::timeout(
            Duration::from_millis(300),
            env.phone.next(CancellationToken::new()),
        )
        .await;
        assert!(none.is_err(), "a repeated id is not a second turn");
    }

    #[tokio::test]
    async fn file_is_written_safely() {
        let env = env("file");
        let mut p = connected(&env).await;
        p.say(&PhoneUp::Say {
            id: "f1".into(),
            text: "see this".into(),
            files: vec![PhoneFile {
                name: "../../evil.txt".into(),
                mime: "text/plain".into(),
                data: STANDARD.encode(b"hi"),
            }],
            reply_to: None,
        })
        .await;
        assert_eq!(p.read().await, PhoneDown::Took { id: "f1".into() });
        let got = next(&env.phone).await;
        let file = &got[0].files[0];
        let dir = env.cache.join("phone");
        assert_eq!(file.path, dir.join("f1-0-.._.._evil.txt"));
        assert_eq!(file.path.parent(), Some(dir.as_path()));
        assert_eq!(std::fs::read(&file.path).unwrap(), b"hi");
        let _ = std::fs::remove_dir_all(&env.cache);
    }

    /// G-04: the daily prune deletes the phone's files older than `keep`, and only those.
    #[test]
    fn old_phone_files_are_pruned() {
        let cache = cache_dir("prune");
        let dir = cache.join("phone");
        std::fs::create_dir_all(&dir).unwrap();
        let (old, new) = (dir.join("old-0-a.jpg"), dir.join("new-0-b.jpg"));
        std::fs::write(&old, b"old").unwrap();
        std::fs::write(&new, b"new").unwrap();
        let eight_days = Duration::from_secs(8 * 24 * 60 * 60);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - eight_days)
            .unwrap();
        assert_eq!(prune_files(&cache, FILES_KEEP), 1);
        assert!(!old.exists(), "the old file went");
        assert!(new.exists(), "today's file stayed");
        // No folder yet is nothing to do.
        assert_eq!(prune_files(&cache.join("nowhere"), FILES_KEEP), 0);
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// G-04: the gateway's inbox is bounded: past `INBOX_MAX` waiting turns a line is dropped,
    /// and the phone's link keeps being read.
    #[tokio::test]
    async fn inbox_is_bounded() {
        let env = env("bounded");
        let mut p = connected(&env).await;
        for n in 0..INBOX_MAX + 5 {
            let id = format!("s{n}");
            p.say(&PhoneUp::Say {
                id: id.clone(),
                text: "hi".into(),
                files: vec![],
                reply_to: None,
            })
            .await;
            assert_eq!(p.read().await, PhoneDown::Took { id });
        }
        assert_eq!(next(&env.phone).await.len(), INBOX_MAX);
        let _ = std::fs::remove_dir_all(&env.cache);
    }

    /// G-04: a reply's file too big for the phone is named in the text, never sent.
    #[tokio::test]
    async fn big_reply_file_is_named_not_sent() {
        let env = env("bigfile");
        let mut p = connected(&env).await;
        let path = env.cache.join("big.bin");
        std::fs::write(&path, vec![0u8; SAY_BYTES_MAX + 1]).unwrap();
        let out = Outbound {
            text: "here".into(),
            files: vec![alexia_core::OutFile {
                name: "big.bin".into(),
                mime: "application/octet-stream".into(),
                path,
            }],
            voice: false,
        };
        env.phone.send(&chat(), &out).await.unwrap();
        match p.read().await {
            PhoneDown::Reply { text, files, .. } => {
                assert!(files.is_empty());
                assert_eq!(text, "here\n(file: big.bin)");
            }
            other => panic!("a Reply, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&env.cache);
    }

    #[tokio::test]
    async fn ask_round_trip() {
        let env = env("ask");
        let mut p = connected(&env).await;
        let phone = env.phone.clone();
        let asking =
            tokio::spawn(
                async move { phone.ask(&chat(), "May I?", CancellationToken::new()).await },
            );
        let ask = match p.read().await {
            PhoneDown::Ask { ask, text } => {
                assert_eq!(text, "May I?");
                ask
            }
            other => panic!("an Ask, got {other:?}"),
        };
        p.say(&PhoneUp::Answer { ask, yes: true }).await;
        let answer = tokio::time::timeout(WAIT, asking)
            .await
            .expect("answered in time")
            .unwrap()
            .unwrap();
        assert_eq!(answer, Some(true));

        let away = PhoneChannel::new(
            env.store.clone(),
            env.bus.clone(),
            env.cache.clone(),
            Arc::default(),
        );
        let none =
            tokio::time::timeout(WAIT, away.ask(&chat(), "May I?", CancellationToken::new()))
                .await
                .expect("at once")
                .unwrap();
        assert_eq!(none, None);
    }

    #[tokio::test]
    async fn send_while_away_is_ok() {
        let env = env("send");
        let out = Outbound {
            text: "done".into(),
            files: vec![],
            voice: false,
        };
        let r = env.phone.send(&chat(), &out).await.expect("Ok while away");
        assert!(r.id.starts_with('r'));
    }

    #[tokio::test]
    async fn not_hello_first_closes() {
        let env = env("not-hello");
        let (l, p) = link();
        env.phone.attach(DeviceId(DEVICE.into()), l);
        p.say(&PhoneUp::Say {
            id: "x".into(),
            text: "hi".into(),
            files: vec![],
            reply_to: None,
        })
        .await;
        tokio::time::timeout(WAIT, p.closed.cancelled())
            .await
            .expect("the link is closed");
        assert!(env.phone.connected().is_empty());
    }

    #[tokio::test]
    async fn presence_publishes_active() {
        let env = env("presence");
        let mut events = env.bus.subscribe();
        let p = connected(&env).await;
        p.say(&PhoneUp::Presence {
            idle_ms: 0,
            locked: false,
        })
        .await;
        let found = tokio::time::timeout(WAIT, async {
            loop {
                let e = events.recv().await.expect("the bus is open");
                if let Event::Active { via, .. } = &*e {
                    return via.clone();
                }
            }
        })
        .await
        .expect("Active in time");
        assert_eq!(found, "phone");
    }

    #[tokio::test]
    async fn notify_while_away_is_unreachable() {
        let env = env("notify");
        let r = env.phone.notify(&chat(), "hey", &[]).await;
        assert!(matches!(r, Err(Error::Unreachable)), "got {r:?}");
    }
}
