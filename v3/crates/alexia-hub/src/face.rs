// SPDX-License-Identifier: AGPL-3.0-only
//! (P4-37) A paired device as a face: the gateway channel `device`, whose chat is the device id
//! (HB-05). Out: the device's `notify.show` tool. In: the face messages its limb sends the hub,
//! and the answer a `notify.show` call comes back with (a reply typed, a button pressed).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use alexia_core::Budget;
use alexia_gateway::{Channel, ChatRef, Error, InKind, Inbound, MsgRef, Outbound, Result};
use alexia_mcp::types::CallToolResult;
use alexia_mcp::{CallCtx, McpHost, PluginId, PluginState};
use alexia_store::{now_ms, Content};
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// The channel's name: a channel name, like `telegram`, never a plugin id.
pub const DEVICE: &str = "device";
/// The capability a device shows a notice with (P4-18).
pub const NOTIFY: &str = "notify.show";
/// `notify.show` takes at most this many buttons.
const BUTTONS_MAX: usize = 3;
const TITLE: &str = "Alexia";

pub struct DeviceChannel {
    host: McpHost,
    tx: mpsc::UnboundedSender<Inbound>,
    rx: tokio::sync::Mutex<mpsc::UnboundedReceiver<Inbound>>,
    seq: AtomicU64,
}

impl DeviceChannel {
    pub fn new(host: McpHost) -> Arc<DeviceChannel> {
        let (tx, rx) = mpsc::unbounded_channel();
        Arc::new(DeviceChannel {
            host,
            tx,
            rx: tokio::sync::Mutex::new(rx),
            seq: AtomicU64::new(0),
        })
    }

    fn next_id(&self, kind: &str) -> String {
        format!("{kind}-{}", self.seq.fetch_add(1, Ordering::Relaxed))
    }

    /// A face message from `device`: text the owner typed there, or a button's `data`.
    pub fn face(&self, device: &str, text: String, reply_to: Option<String>, data: Option<String>) {
        let inbound = Inbound {
            chat: ChatRef {
                chat: device.to_owned(),
            },
            msg: MsgRef {
                id: self.next_id("in"),
            },
            kind: InKind::Message,
            from_owner: true,
            content: Content::Text(text),
            files: vec![],
            at: now_ms(),
            button: data,
            reply_to: reply_to.map(|id| MsgRef { id }),
        };
        // The receiver lives as long as `self`.
        let _ = self.tx.send(inbound);
    }

    /// Shows `text` on the device in `chat`. The device's `notify.show` tool is found first, so
    /// a device that is off or has no such tool is an error at once (the gateway then delivers
    /// elsewhere); the call itself runs on its own, because it waits for the owner's answer.
    ///
    /// The tool is called by name, not through `call_capability_on`: a device's server has a
    /// manifest `add_server` wrote, with no `provides`, so only its tools say what they offer.
    async fn show(
        &self,
        chat: &ChatRef,
        text: &str,
        buttons: &[(String, String)],
    ) -> Result<MsgRef> {
        let device = PluginId(chat.chat.clone());
        // Not running is offline: listing its tools would dial it.
        let running = self
            .host
            .plugins()
            .iter()
            .any(|p| p.id == device && p.state == PluginState::Running);
        if !running {
            return Err(Error::Unreachable);
        }
        let tool = self
            .host
            .tools()
            .await
            .into_iter()
            .find(|t| t.plugin == device && t.provides.iter().any(|p| p == NOTIFY))
            .map(|t| t.tool.name)
            .ok_or(Error::Unreachable)?;
        let id = self.next_id("out");
        let args = notify_args(text, buttons, &id);
        let (host, tx, chat, reply_to) = (
            self.host.clone(),
            self.tx.clone(),
            chat.chat.clone(),
            id.clone(),
        );
        tokio::spawn(async move {
            match host
                .call_tool(&device, &tool, args, CallCtx::default())
                .await
            {
                Ok(r) => {
                    if let Some((text, data)) = answer(&r) {
                        let inbound = Inbound {
                            chat: ChatRef { chat },
                            msg: MsgRef {
                                id: format!("answer-{reply_to}"),
                            },
                            kind: InKind::Message,
                            from_owner: true,
                            content: Content::Text(text),
                            files: vec![],
                            at: now_ms(),
                            button: data,
                            reply_to: Some(MsgRef { id: reply_to }),
                        };
                        let _ = tx.send(inbound);
                    }
                }
                Err(e) => tracing::warn!(device = %device.0, "a notice was not shown: {e}"),
            }
        });
        Ok(MsgRef { id })
    }
}

/// `notify.show`'s arguments (P4-18): urgency from the gateway's own marks on the text.
pub fn notify_args(text: &str, buttons: &[(String, String)], id: &str) -> Map<String, Value> {
    let urgency = if text.starts_with("‼️") {
        "urgent"
    } else if text.starts_with('❗') {
        "high"
    } else {
        "normal"
    };
    let mut args = Map::new();
    args.insert("title".into(), json!(TITLE));
    args.insert("text".into(), json!(text));
    args.insert("urgency".into(), json!(urgency));
    args.insert("reply".into(), json!(true));
    args.insert("id".into(), json!(id));
    if !buttons.is_empty() {
        // ponytail: the first three of the gateway's buttons; the rest are typed replies.
        let b: Vec<Value> = buttons
            .iter()
            .take(BUTTONS_MAX)
            .map(|(label, data)| json!({ "label": label, "data": data }))
            .collect();
        args.insert("buttons".into(), Value::Array(b));
    }
    args
}

/// The owner's answer in a `notify.show` result: `answer: {data}` (a button) or `{text}` (a
/// reply), in `structuredContent` or as the JSON text. None when there was none.
pub fn answer(r: &CallToolResult) -> Option<(String, Option<String>)> {
    let from_text = || {
        r.content
            .iter()
            .find_map(|c| serde_json::from_str::<Value>(c["text"].as_str()?).ok())
    };
    let body = r
        .structured_content
        .as_ref()
        .map(|m| Value::Object(m.clone()))
        .or_else(from_text)?;
    let a = &body["answer"];
    if let Some(data) = a["data"].as_str() {
        return Some((String::new(), Some(data.to_owned())));
    }
    let text = a["text"].as_str()?.trim();
    (!text.is_empty()).then(|| (text.to_owned(), None))
}

#[async_trait::async_trait]
impl Channel for DeviceChannel {
    fn name(&self) -> &'static str {
        DEVICE
    }

    fn budget(&self) -> Budget {
        Budget::CHAT
    }

    async fn next(&self, cancel: CancellationToken) -> Result<Vec<Inbound>> {
        let mut rx = self.rx.lock().await;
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

    /// ponytail: text only; files sent to a device are left out until a device can show them.
    async fn send(&self, chat: &ChatRef, out: &Outbound) -> Result<MsgRef> {
        self.show(chat, &out.text, &[]).await
    }

    async fn notify(
        &self,
        chat: &ChatRef,
        text: &str,
        buttons: &[(String, String)],
    ) -> Result<MsgRef> {
        self.show(chat, text, buttons).await
    }

    async fn draft(&self, _: &ChatRef, _: Option<&str>) -> Result<()> {
        Ok(())
    }

    async fn edit(&self, _: &ChatRef, _: &MsgRef, _: &str) -> Result<()> {
        Ok(())
    }

    /// An error, as the window's: a question that falls to a device is a no at once, not a wait.
    async fn ask(&self, _: &ChatRef, _: &str, _: CancellationToken) -> Result<Option<bool>> {
        Err(Error::Service(
            "A device is not asked questions through its notices.".into(),
        ))
    }
}
