// SPDX-License-Identifier: AGPL-3.0-only
//! Channels: instant ack, merging, drafts, delivery.

mod channel;
pub use channel::*;
mod gateway;
pub use gateway::{notice_buttons, one_conversation, owner_session, Gateway};
mod ask;
pub use ask::{Asker, ChannelSet, WindowQuestions};
pub mod bridge;
pub mod channels;
mod voice;

use std::path::PathBuf;
use std::sync::Arc;

use alexia_store::Store;
use tokio_util::sync::CancellationToken;

use channels::telegram;

/// (G-03, INTERFACES §7) The chat channel's name, as its `name()` says it: the one source for
/// every crate that must key the store or a run's origin by it. No crate outside the gateway
/// names the channel or reaches into `channels::<adapter>`.
pub const CHAT_CHANNEL: &str = telegram::NAME;

/// (G-03) The chat channel against the service at `base` with `token` (the limb's fallback,
/// and tests against a fake service). The hub's own comes from [`channels::configured`].
pub fn chat_channel(
    base: &str,
    token: &str,
    store: Arc<Store>,
    cache: PathBuf,
) -> Arc<dyn Channel> {
    Arc::new(telegram::Telegram::new(
        telegram::api::Api::new(base, token.to_owned()),
        store,
        cache,
    ))
}

/// (G-03) One message the chat service had for the bot, as [`ChatPoll::poll`] returns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Polled {
    /// The poll offset after this one is `update + 1`.
    pub update: i64,
    /// None: the update was not a message (a button, say).
    pub message: Option<PolledMessage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolledMessage {
    pub chat: i64,
    pub id: i64,
    /// The text, else the caption.
    pub text: Option<String>,
    pub from_bot: bool,
}

/// (G-03) Polls the chat service directly, so the caller sees a conflict (another poller:
/// [`Error::Conflict`]) that the gateway's channel retries quietly. The limb's fallback uses it
/// to know the hub is back.
pub struct ChatPoll {
    api: telegram::api::Api,
}

impl ChatPoll {
    pub fn new(base: &str, token: &str) -> ChatPoll {
        ChatPoll {
            api: telegram::api::Api::new(base, token.to_owned()),
        }
    }

    /// One long poll of at most `wait_s` seconds from `offset`.
    pub async fn poll(
        &self,
        offset: i64,
        wait_s: u32,
        cancel: &CancellationToken,
    ) -> Result<Vec<Polled>> {
        let updates = self.api.get_updates(offset, wait_s, cancel).await?;
        Ok(updates
            .into_iter()
            .map(|u| Polled {
                update: u.update_id,
                message: u.message.map(|m| PolledMessage {
                    chat: m.chat.id,
                    id: m.message_id,
                    text: m.text.or(m.caption),
                    from_bot: m.from.is_some_and(|f| f.is_bot),
                }),
            })
            .collect())
    }
}
