// SPDX-License-Identifier: AGPL-3.0-only
//! (P7-05, CH-10..CH-14) Channels that plugins provide. One adapter turns any plugin with
//! `chat.poll` / `chat.send` into a gateway [`Channel`], so the gateway gives it what every
//! channel gets: the reaction, merging, drafts, Stop, steering, one conversation, approvals.
//!
//! D217 (D-P7-2a): only a chat the owner paired with the six-digit code is the owner's, and
//! nothing is ever sent to any other chat. Every outward method passes one gate (`guard`)
//! before the plugin hears of it. Message text and pairing codes are never logged.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use alexia_core::Budget;
use alexia_store::{now_ms, Content, Ms, Store};
use serde_json::json;
use tokio::sync::oneshot;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::{Channel, ChatRef, Error, InFile, InKind, Inbound, MsgRef, Outbound, Result};

/// Channel names a plugin may not take: built-in faces.
pub const RESERVED: [&str; 6] = [
    crate::CHAT_CHANNEL,
    "phone",
    "device",
    "speech",
    "window",
    "desktop",
];

/// `[a-z][a-z0-9-]{1,23}` and not RESERVED.
pub fn valid_service(name: &str) -> bool {
    let b = name.as_bytes();
    (2..=24).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && !RESERVED.contains(&name)
}

/// One message the plugin's service had.
#[derive(Clone, Debug, PartialEq)]
pub struct BridgeIn {
    pub chat: String,
    pub id: String,
    /// Written by the account the plugin signs in as (the owner's own, for a self service).
    pub from_self: bool,
    pub sender: String,
    pub text: String,
    /// (name, mime, bytes)
    pub files: Vec<(String, String, Vec<u8>)>,
    pub at: Ms,
    pub reply_to: Option<String>,
}

/// One message for the plugin to send.
#[derive(Clone, Debug, PartialEq)]
pub struct BridgeOut {
    pub text: String,
    /// (name, mime, bytes)
    pub files: Vec<(String, String, Vec<u8>)>,
    pub voice: bool,
    pub reply_to: Option<String>,
}

/// One service a plugin speaks for. The hub implements it over `McpHost::call_tool` (P7-06);
/// tests use a fake. Errors are `Error::Service(sentence)` or `Error::Unreachable`.
#[async_trait::async_trait]
pub trait ChatPlugin: Send + Sync {
    fn service(&self) -> &str;
    async fn poll(&self, wait_ms: u32, cancel: CancellationToken) -> Result<Vec<BridgeIn>>;
    /// The new message's id.
    async fn send(&self, chat: &str, out: &BridgeOut) -> Result<String>;
    /// Ok(false): the service cannot edit (no `chat.edit`).
    async fn edit(&self, chat: &str, id: &str, text: &str) -> Result<bool>;
    async fn react(&self, chat: &str, id: &str, emoji: &str) -> Result<bool>;
    async fn typing(&self, chat: &str) -> Result<()>;
}

const NS: &str = "_core";
const OWNERS: &str = "bridge_owners";
const CODE: &str = "bridge_code";
/// `true` once any message from the plugin had `from_self` (the owner's own account).
const SELF: &str = "bridge_self";
const POLL_MS: u32 = 25_000;
/// Wrong codes per chat per [`GUESS_WINDOW_MS`]; past them the chat is ignored for the hour.
const GUESSES: usize = 5;
const GUESS_WINDOW_MS: Ms = 60 * 60 * 1000;
/// kv `{"at": [ms, …]}`: the service's wrong codes from any chat in the last [`GUESS_WINDOW_MS`].
const MISSES: &str = "bridge_misses";
/// Wrong codes per service per [`GUESS_WINDOW_MS`], all chats together; past them every guess is
/// ignored, so more accounts do not buy more tries.
const SERVICE_GUESSES: usize = 20;
/// Numbered replies a notice offers ("Reply 1 for …").
const BUTTONS: usize = 5;
/// Ids of messages sent here that are remembered, so one coming back in a poll is not heard.
const SENT_KEEP: usize = 256;
const DOWN_FIRST: Duration = Duration::from_secs(1);
const DOWN_MAX: Duration = Duration::from_secs(30);
/// A poll that comes back empty sooner than this is not asked again before it has passed.
const POLL_FLOOR: Duration = Duration::from_secs(1);
const NOT_YOURS: &str = "I only write in your own chat there.";
const PAIRED: &str = "Paired. I'm listening here now.";
const UNREAD: &str = "[The attachment couldn't be read.]";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A six-digit code, `100000..=999999`, from the OS random source; rejection sampling keeps every
/// code equally likely. If the OS source fails there is no code and no pairing, never a clock one.
fn new_code() -> Result<String> {
    const SPAN: u32 = 900_000;
    // The largest multiple of SPAN that fits in a u32: draws at or past it would favour low codes.
    const LIMIT: u32 = u32::MAX - u32::MAX % SPAN;
    loop {
        let mut b = [0u8; 4];
        getrandom::getrandom(&mut b)
            .map_err(|_| Error::Service("The system could not make a pairing code.".into()))?;
        let r = u32::from_le_bytes(b);
        if r < LIMIT {
            return Ok((100_000 + r % SPAN).to_string());
        }
    }
}

/// yes/y/ano/jo/ok/👍 → true; no/n/ne/👎 → false; case- and space-insensitive.
fn yes_no(text: &str) -> Option<bool> {
    let t: String = text.split_whitespace().collect::<String>().to_lowercase();
    match t.as_str() {
        "yes" | "y" | "ano" | "jo" | "ok" | "👍" => Some(true),
        "no" | "n" | "ne" | "👎" => Some(false),
        _ => None,
    }
}

/// Only `[A-Za-z0-9._-]`, no leading dot, at most 100, never empty. The name comes from the
/// sender, so it must not climb out of the cache folder.
fn safe_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean: String = clean.trim_start_matches('.').chars().take(100).collect();
    if clean.is_empty() {
        "file".into()
    } else {
        clean
    }
}

fn plain(text: &str) -> Outbound {
    Outbound {
        text: text.to_string(),
        files: Vec::new(),
        voice: false,
    }
}

/// An `ask` waiting for its yes or no: its number and who to tell.
type Pending = (u64, oneshot::Sender<bool>);

pub struct PluginChannel {
    plugin: Arc<dyn ChatPlugin>,
    store: Arc<Store>,
    /// `cache/bridge/<service>`: where files that came with a message are written.
    cache: PathBuf,
    name: &'static str,
    /// The service is the owner's own account: only `from_self` can pair or speak as the owner.
    self_service: AtomicBool,
    /// chat → its open asks, oldest first; a yes or no answers the oldest.
    asks: Mutex<HashMap<String, VecDeque<Pending>>>,
    ask_seq: AtomicU64,
    /// chat → the button data of the last notice there, numbered from 1.
    buttons: Mutex<HashMap<String, Vec<String>>>,
    /// chat → the message showing the reply being written.
    drafts: Mutex<HashMap<String, String>>,
    /// The service said it cannot edit: drafts are skipped from then on.
    no_edit: AtomicBool,
    /// chat → when its wrong codes of the last hour came.
    misses: Mutex<HashMap<String, Vec<Ms>>>,
    /// (chat, id) of the newest messages sent, so their echo in a poll is dropped.
    sent: Mutex<VecDeque<(String, String)>>,
}

impl PluginChannel {
    /// `name` is leaked once (`Box::leak`) for `Channel::name`; refuses an invalid service
    /// with `Error::Service("A plugin asked for the channel name <x>, which is not allowed.")`.
    pub fn new(
        plugin: Arc<dyn ChatPlugin>,
        store: Arc<Store>,
        cache: PathBuf,
    ) -> Result<Arc<PluginChannel>> {
        let service = plugin.service().to_owned();
        if !valid_service(&service) {
            return Err(Error::Service(format!(
                "A plugin asked for the channel name {service}, which is not allowed."
            )));
        }
        let self_service = store
            .kv_get(NS, &format!("{SELF}.{service}"))?
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        // One short string per plugin channel, kept for the life of the process: `Channel::name`
        // is `&'static str`.
        let name: &'static str = Box::leak(service.into_boxed_str());
        Ok(Arc::new(PluginChannel {
            plugin,
            store,
            cache: cache.join("bridge").join(name),
            name,
            self_service: AtomicBool::new(self_service),
            asks: Mutex::default(),
            ask_seq: AtomicU64::new(0),
            buttons: Mutex::default(),
            drafts: Mutex::default(),
            no_edit: AtomicBool::new(false),
            misses: Mutex::default(),
            sent: Mutex::default(),
        }))
    }

    /// The six-digit code for this service, made on first use: kv `_core`/`bridge_code.<service>`.
    pub fn pairing_code(&self) -> Result<String> {
        let key = format!("{CODE}.{}", self.name);
        if let Some(code) = self
            .store
            .kv_get(NS, &key)?
            .and_then(|v| v.as_str().map(str::to_owned))
        {
            return Ok(code);
        }
        let code = new_code()?;
        self.store.kv_set(NS, &key, &json!(code))?;
        Ok(code)
    }

    /// The service's wrong codes still inside the window, oldest first: kv
    /// `_core`/`bridge_misses.<service>`.
    fn service_misses(&self, now: Ms) -> Result<Vec<Ms>> {
        let mut at: Vec<Ms> = self
            .store
            .kv_get(NS, &format!("{MISSES}.{}", self.name))?
            .and_then(|v| serde_json::from_value(v.get("at")?.clone()).ok())
            .unwrap_or_default();
        at.retain(|t| now - t < GUESS_WINDOW_MS);
        Ok(at)
    }

    /// The paired chats: kv `_core`/`bridge_owners.<service>` (a JSON array of chat ids).
    pub fn owners(&self) -> Result<Vec<String>> {
        Ok(self
            .store
            .kv_get(NS, &format!("{OWNERS}.{}", self.name))?
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default())
    }

    /// D217: the one gate before the plugin hears of anything outward. Only a paired chat
    /// passes; a store error refuses too.
    fn guard(&self, chat: &ChatRef) -> Result<()> {
        if self.owners()?.contains(&chat.chat) {
            Ok(())
        } else {
            Err(Error::Service(NOT_YOURS.into()))
        }
    }

    fn remember_sent(&self, chat: &str, id: &str) {
        let mut sent = lock(&self.sent);
        sent.push_back((chat.to_owned(), id.to_owned()));
        while sent.len() > SENT_KEEP {
            sent.pop_front();
        }
    }

    fn was_sent(&self, chat: &str, id: &str) -> bool {
        lock(&self.sent).iter().any(|(c, i)| c == chat && i == id)
    }

    /// The oldest open ask in `chat`, taken off the list.
    fn take_ask(&self, chat: &str) -> Option<oneshot::Sender<bool>> {
        let mut asks = lock(&self.asks);
        let open = asks.get_mut(chat)?;
        let tx = open.pop_front().map(|(_, tx)| tx);
        if open.is_empty() {
            asks.remove(chat);
        }
        tx
    }

    fn drop_ask(&self, chat: &str, n: u64) {
        let mut asks = lock(&self.asks);
        if let Some(open) = asks.get_mut(chat) {
            open.retain(|(m, _)| *m != n);
            if open.is_empty() {
                asks.remove(chat);
            }
        }
    }

    /// Sends through the plugin and remembers the id. Callers have passed `guard`.
    async fn send_out(&self, chat: &str, out: &BridgeOut) -> Result<String> {
        let id = self.plugin.send(chat, out).await?;
        self.remember_sent(chat, &id);
        Ok(id)
    }

    /// Turns one batch into inbounds.
    async fn take_all(&self, batch: Vec<BridgeIn>) -> Vec<Inbound> {
        // Before any message is weighed, so a stranger in the same batch is not heard as owner.
        if batch.iter().any(|m| m.from_self) && !self.self_service.swap(true, Ordering::Relaxed) {
            let key = format!("{SELF}.{}", self.name);
            if let Err(e) = self.store.kv_set(NS, &key, &json!(true)) {
                tracing::warn!(
                    channel = self.name,
                    "bridge: couldn't note the service: {e}"
                );
            }
        }
        let mut out = Vec::new();
        for m in batch {
            match self.take(m).await {
                Ok(Some(inbound)) => out.push(inbound),
                Ok(None) => {}
                Err(e) => tracing::warn!(channel = self.name, "bridge: a message was dropped: {e}"),
            }
        }
        out
    }

    async fn take(&self, m: BridgeIn) -> Result<Option<Inbound>> {
        if self.was_sent(&m.chat, &m.id) {
            // Our own message, back from the service.
            return Ok(None);
        }
        // On the owner's own account only what they wrote is theirs; on a bot or mailbox
        // service, anyone in a paired chat.
        let owner_side = m.from_self || !self.self_service.load(Ordering::Relaxed);
        if !owner_side {
            return Ok(None);
        }
        if self.owners()?.contains(&m.chat) {
            if let Some(answer) = yes_no(&m.text) {
                if let Some(tx) = self.take_ask(&m.chat) {
                    let _ = tx.send(answer);
                    return Ok(None);
                }
            }
            return Ok(self.inbound(m));
        }
        self.stranger(&m).await?;
        Ok(None)
    }

    /// An owner's message as the gateway hears it.
    fn inbound(&self, m: BridgeIn) -> Option<Inbound> {
        let text = m.text.trim();
        let mut inbound = Inbound {
            chat: ChatRef {
                chat: m.chat.clone(),
            },
            msg: MsgRef { id: m.id.clone() },
            kind: InKind::Message,
            from_owner: true,
            content: Content::Text(String::new()),
            files: Vec::new(),
            at: if m.at > 0 { m.at } else { now_ms() },
            button: None,
            reply_to: m.reply_to.clone().map(|id| MsgRef { id }),
        };
        if m.files.is_empty() {
            let word = text.to_lowercase();
            if word == "/stop" || word == "stop" {
                inbound.kind = InKind::Stop;
                return Some(inbound);
            }
            let pressed = {
                let mut buttons = lock(&self.buttons);
                let data = text.parse::<usize>().ok().and_then(|n| {
                    let row = buttons.get(&m.chat)?;
                    row.get(n.checked_sub(1)?).cloned()
                });
                if data.is_none() {
                    // A numbered reply counts only as the next word after the notice.
                    buttons.remove(&m.chat);
                }
                data
            };
            if pressed.is_some() {
                inbound.button = pressed;
                return Some(inbound);
            }
            if text.is_empty() {
                return None;
            }
            inbound.content = Content::Text(m.text);
            return Some(inbound);
        }
        let mut text = m.text.clone();
        match self.save_files(&m) {
            Ok(files) => inbound.files = files,
            // Passed on anyway, so the owner hears back instead of losing the message.
            Err(e) => {
                tracing::warn!(
                    channel = self.name,
                    "bridge: an attachment was not saved: {e}"
                );
                text = if text.trim().is_empty() {
                    UNREAD.to_owned()
                } else {
                    format!("{text}\n\n{UNREAD}")
                };
            }
        }
        inbound.content = Content::Text(text);
        Some(inbound)
    }

    /// Writes the message's files under `cache/bridge/<service>/`, with names the sender cannot
    /// steer out of it.
    fn save_files(&self, m: &BridgeIn) -> Result<Vec<InFile>> {
        std::fs::create_dir_all(&self.cache)
            .map_err(|e| Error::Service(format!("couldn't make the cache folder: {e}")))?;
        let mut files = Vec::new();
        for (i, (name, mime, bytes)) in m.files.iter().enumerate() {
            let base = name.rsplit(['/', '\\']).next().unwrap_or("");
            let name = safe_name(base);
            let path = self.cache.join(safe_name(&format!("{}-{i}-{name}", m.id)));
            std::fs::write(&path, bytes)
                .map_err(|e| Error::Service(format!("couldn't save the file: {e}")))?;
            files.push(InFile {
                name,
                mime: mime.clone(),
                path,
            });
        }
        Ok(files)
    }

    /// A chat that is not paired: its code pairs it; anything else gets no answer at all.
    async fn stranger(&self, m: &BridgeIn) -> Result<()> {
        let guess = m.text.trim();
        // The code is six digits: nothing else can be a try.
        if guess.len() != 6 || !guess.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(());
        }
        {
            let now = now_ms();
            let mut misses = lock(&self.misses);
            // Per chat, in memory; the service-wide limit below is the one kept in kv.
            misses.retain(|_, at| {
                at.retain(|t| now - t < GUESS_WINDOW_MS);
                !at.is_empty()
            });
            if misses.get(&m.chat).is_some_and(|at| at.len() >= GUESSES) {
                return Ok(());
            }
        }
        let now = now_ms();
        let mut service = self.service_misses(now)?;
        if service.len() >= SERVICE_GUESSES {
            return Ok(());
        }
        if guess != self.pairing_code()? {
            lock(&self.misses)
                .entry(m.chat.clone())
                .or_default()
                .push(now);
            service.push(now);
            self.store.kv_set(
                NS,
                &format!("{MISSES}.{}", self.name),
                &json!({ "at": service }),
            )?;
            // Every fifth wrong code gets a new code, so the guesses so far tell nothing.
            if service.len() % GUESSES == 0 {
                self.store
                    .kv_set(NS, &format!("{CODE}.{}", self.name), &json!(new_code()?))?;
            }
            return Ok(());
        }
        lock(&self.misses).remove(&m.chat);
        self.store
            .kv_delete(NS, &format!("{MISSES}.{}", self.name))?;
        let mut who = self.owners()?;
        if !who.contains(&m.chat) {
            who.push(m.chat.clone());
        }
        self.store
            .kv_set(NS, &format!("{OWNERS}.{}", self.name), &json!(who))?;
        // A used code is spent: one screenshot must not be a permanent way in.
        self.store
            .kv_set(NS, &format!("{CODE}.{}", self.name), &json!(new_code()?))?;
        // The chat that paired is where Alexia speaks when nothing asked her.
        self.store.channel_session(self.name, &m.chat)?;
        self.store.set_primary_chat(self.name, &m.chat)?;
        tracing::info!(channel = self.name, "bridge: paired a chat");
        let chat = ChatRef {
            chat: m.chat.clone(),
        };
        self.send(&chat, &plain(PAIRED)).await?;
        Ok(())
    }
}

#[async_trait::async_trait]
impl Channel for PluginChannel {
    fn name(&self) -> &'static str {
        self.name
    }

    fn budget(&self) -> Budget {
        Budget {
            first_byte_ms: 4_000,
        }
    }

    async fn next(&self, cancel: CancellationToken) -> Result<Vec<Inbound>> {
        let mut down = DOWN_FIRST;
        loop {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let asked = Instant::now();
            let wait = match self.plugin.poll(POLL_MS, cancel.clone()).await {
                Ok(batch) => {
                    down = DOWN_FIRST;
                    // A plugin that answers at once with nothing must not be asked in a tight
                    // loop.
                    let idle = batch.is_empty();
                    let out = self.take_all(batch).await;
                    if !out.is_empty() {
                        return Ok(out);
                    }
                    if idle {
                        POLL_FLOOR.saturating_sub(asked.elapsed())
                    } else {
                        Duration::ZERO
                    }
                }
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(Error::RateLimited { retry_after_ms }) => Duration::from_millis(retry_after_ms),
                Err(e) => {
                    tracing::debug!(channel = self.name, "bridge: polling failed: {e}");
                    let w = down;
                    down = (down * 2).min(DOWN_MAX);
                    w
                }
            };
            if wait.is_zero() {
                continue;
            }
            tokio::select! {
                () = cancel.cancelled() => return Err(Error::Cancelled),
                () = tokio::time::sleep(wait) => {}
            }
        }
    }

    async fn react(&self, chat: &ChatRef, msg: &MsgRef, emoji: &str) -> Result<()> {
        self.guard(chat)?;
        // Ok(false): the service has no reactions; nothing more to do.
        self.plugin.react(&chat.chat, &msg.id, emoji).await?;
        Ok(())
    }

    async fn typing(&self, chat: &ChatRef) -> Result<()> {
        self.guard(chat)?;
        self.plugin.typing(&chat.chat).await
    }

    async fn send(&self, chat: &ChatRef, out: &Outbound) -> Result<MsgRef> {
        self.guard(chat)?;
        let mut files = Vec::new();
        for f in &out.files {
            let bytes = std::fs::read(&f.path)
                .map_err(|e| Error::Service(format!("couldn't read the file: {e}")))?;
            files.push((f.name.clone(), f.mime.clone(), bytes));
        }
        let draft = lock(&self.drafts).remove(&chat.chat);
        if let Some(id) = draft.filter(|_| !self.no_edit.load(Ordering::Relaxed)) {
            // The message showing the draft becomes the reply.
            let edited = if out.text.is_empty() {
                false
            } else {
                match self.plugin.edit(&chat.chat, &id, &out.text).await {
                    Ok(done) => done,
                    Err(e) => {
                        tracing::debug!(channel = self.name, "bridge: editing the draft: {e}");
                        false
                    }
                }
            };
            if edited {
                if files.is_empty() {
                    return Ok(MsgRef { id });
                }
                let rest = BridgeOut {
                    text: String::new(),
                    files,
                    voice: out.voice,
                    reply_to: None,
                };
                let id = self.send_out(&chat.chat, &rest).await?;
                return Ok(MsgRef { id });
            }
        }
        let whole = BridgeOut {
            text: out.text.clone(),
            files,
            voice: out.voice,
            reply_to: None,
        };
        let id = self.send_out(&chat.chat, &whole).await?;
        Ok(MsgRef { id })
    }

    /// The buttons become numbered lines; a reply "1".."5" comes back as `Inbound.button`.
    async fn notify(
        &self,
        chat: &ChatRef,
        text: &str,
        buttons: &[(String, String)],
    ) -> Result<MsgRef> {
        self.guard(chat)?;
        let shown = &buttons[..buttons.len().min(BUTTONS)];
        let text = if shown.is_empty() {
            text.to_owned()
        } else {
            let choices: Vec<String> = shown
                .iter()
                .enumerate()
                .map(|(i, (label, _))| format!("{} for {label}", i + 1))
                .collect();
            format!("{text}\n\nReply {}.", choices.join(", "))
        };
        let out = BridgeOut {
            text,
            files: Vec::new(),
            voice: false,
            reply_to: None,
        };
        let id = self.send_out(&chat.chat, &out).await?;
        if !shown.is_empty() {
            let data = shown.iter().map(|(_, d)| d.clone()).collect();
            lock(&self.buttons).insert(chat.chat.clone(), data);
        }
        Ok(MsgRef { id })
    }

    /// The first draft is sent, later ones edit it. A service that cannot edit gets no drafts:
    /// the final `send` carries everything.
    async fn draft(&self, chat: &ChatRef, text: Option<&str>) -> Result<()> {
        self.guard(chat)?;
        let Some(text) = text else {
            lock(&self.drafts).remove(&chat.chat);
            return Ok(());
        };
        if self.no_edit.load(Ordering::Relaxed) {
            return Ok(());
        }
        let shown = lock(&self.drafts).get(&chat.chat).cloned();
        match shown {
            None => {
                let out = BridgeOut {
                    text: text.to_owned(),
                    files: Vec::new(),
                    voice: false,
                    reply_to: None,
                };
                let id = self.send_out(&chat.chat, &out).await?;
                lock(&self.drafts).insert(chat.chat.clone(), id);
            }
            Some(id) => {
                if !self.plugin.edit(&chat.chat, &id, text).await? {
                    self.no_edit.store(true, Ordering::Relaxed);
                    lock(&self.drafts).remove(&chat.chat);
                }
            }
        }
        Ok(())
    }

    async fn edit(&self, chat: &ChatRef, msg: &MsgRef, text: &str) -> Result<()> {
        self.guard(chat)?;
        if self.plugin.edit(&chat.chat, &msg.id, text).await? {
            Ok(())
        } else {
            Err(Error::Service(
                "That service can't change a message once it is sent.".into(),
            ))
        }
    }

    /// "<text>\n\nReply yes or no.", then the next yes or no in that chat; `None` on cancel.
    async fn ask(
        &self,
        chat: &ChatRef,
        text: &str,
        cancel: CancellationToken,
    ) -> Result<Option<bool>> {
        self.guard(chat)?;
        let n = self.ask_seq.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        // Open before it is sent, so the quickest answer still finds it.
        lock(&self.asks)
            .entry(chat.chat.clone())
            .or_default()
            .push_back((n, tx));
        let out = BridgeOut {
            text: format!("{text}\n\nReply yes or no."),
            files: Vec::new(),
            voice: false,
            reply_to: None,
        };
        if let Err(e) = self.send_out(&chat.chat, &out).await {
            self.drop_ask(&chat.chat, n);
            return Err(e);
        }
        tokio::select! {
            got = rx => Ok(got.ok()),
            () = cancel.cancelled() => {
                self.drop_ask(&chat.chat, n);
                Ok(None)
            }
        }
    }
}
