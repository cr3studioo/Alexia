// SPDX-License-Identifier: AGPL-3.0-only
//! The engine wire (PHASE.md D-P6-3): newline-delimited JSON between the hub and the speech
//! engine over TCP on 127.0.0.1, one object per line, tagged by `"t"`, camelCase, at most
//! [`LINE_MAX`] bytes a line. `pcm` is [`crate::pcm::encode`]'s base64.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::{Error, Result};

/// The longest line either side sends, in bytes, without its `\n`.
pub const LINE_MAX: usize = 1 << 20;

/// How long [`Session::connect`] waits for the TCP connection.
const CONNECT_WAIT: Duration = Duration::from_secs(3);
/// How long it then waits for the engine's first line (it may still be loading its models).
const FIRST_LINE_WAIT: Duration = Duration::from_secs(30);
/// Lines buffered each way.
const QUEUE: usize = 256;
/// The longest `id` (`say`, `hush`, `audio`, `said`, `error`).
const ID_MAX: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Converse,
    Captions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Speaker {
    Owner,
    Other,
    Unknown,
}

/// Hub → engine.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum EngineUp {
    /// The first line; a wrong token closes the socket.
    Hello {
        token: String,
        app_version: String,
    },
    Open {
        src: String,
        mode: Mode,
    },
    /// 16 kHz, 20–200 ms.
    Audio {
        src: String,
        pcm: String,
    },
    Close {
        src: String,
    },
    /// Her voice is playing where `src` hears it.
    Playing {
        src: String,
        on: bool,
    },
    /// Listen without the wake word for `ms`; 0 ends it.
    Follow {
        src: String,
        ms: u64,
    },
    Say {
        id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lang: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        speed: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mood: Option<String>,
    },
    /// Stop rendering `id`; none = all.
    Hush {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    Gpu {
        allowed: bool,
    },
}

/// Engine → hub.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum EngineDown {
    Ready {
        wake: String,
        langs: Vec<String>,
        enrolled: bool,
    },
    Wake {
        src: String,
    },
    Partial {
        src: String,
        text: String,
    },
    Heard {
        src: String,
        text: String,
        lang: String,
        speaker: Speaker,
    },
    Barge {
        src: String,
    },
    Audio {
        id: String,
        pcm: String,
        rate: u32,
    },
    Said {
        id: String,
    },
    /// `text` is a sentence for the owner.
    Error {
        #[serde(default)]
        id: Option<String>,
        text: String,
    },
}

/// The PC's own mic.
pub const SRC_HUB: &str = "hub";
/// The call loopback (VO-10).
pub const SRC_CALL: &str = "hub:call";
/// The screen's sound (VO-14 captions).
pub const SRC_SCREEN: &str = "hub:screen";

/// `[a-z0-9:-]{1,40}`: a device id, `hub`, `hub:call` or `hub:screen`.
pub fn valid_src(s: &str) -> bool {
    (1..=40).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b':' || c == b'-')
}

/// `[A-Za-z0-9._:-]{1,64}`: the hub's own sentence ids.
fn valid_id(s: &str) -> bool {
    (1..=ID_MAX).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b':' | b'-'))
}

/// One line, without its `\n`.
pub fn encode_line<T: Serialize>(line: &T) -> String {
    serde_json::to_string(line).expect("the engine's wire types always serialize")
}

/// The engine's line. `None`: malformed, over [`LINE_MAX`], an unknown `"t"` (the caller ignores
/// it), a bad `src` or `id`.
pub fn parse_down(line: &str) -> Option<EngineDown> {
    if line.len() > LINE_MAX {
        return None;
    }
    let down: EngineDown = serde_json::from_str(line).ok()?;
    let ok = match &down {
        EngineDown::Ready { .. } => true,
        EngineDown::Wake { src }
        | EngineDown::Partial { src, .. }
        | EngineDown::Heard { src, .. }
        | EngineDown::Barge { src } => valid_src(src),
        EngineDown::Audio { id, .. } | EngineDown::Said { id } => valid_id(id),
        EngineDown::Error { id, .. } => id.as_deref().is_none_or(valid_id),
    };
    ok.then_some(down)
}

/// The hub's line: the engine side's half, for tests and fakes. `None` as [`parse_down`].
pub fn parse_up(line: &str) -> Option<EngineUp> {
    if line.len() > LINE_MAX {
        return None;
    }
    let up: EngineUp = serde_json::from_str(line).ok()?;
    let ok = match &up {
        EngineUp::Hello { .. } | EngineUp::Gpu { .. } => true,
        EngineUp::Open { src, .. }
        | EngineUp::Audio { src, .. }
        | EngineUp::Close { src }
        | EngineUp::Playing { src, .. }
        | EngineUp::Follow { src, .. } => valid_src(src),
        EngineUp::Say { id, .. } => valid_id(id),
        EngineUp::Hush { id } => id.as_deref().is_none_or(valid_id),
    };
    ok.then_some(up)
}

/// `voice.session`'s text, `{"port","token"}` (capabilities.md, P6-01).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    pub port: u16,
    pub token: String,
}

/// `None` unless `text` is exactly `{"port": <1..=65535>, "token": "<32 hex>"}`.
pub fn parse_session(text: &str) -> Option<SessionInfo> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Raw {
        port: u16,
        token: String,
    }
    // An object only: serde would also take `[port, token]` for a struct.
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    if !value.is_object() {
        return None;
    }
    let raw: Raw = serde_json::from_value(value).ok()?;
    let hex = raw.token.len() == 32 && raw.token.bytes().all(|c| c.is_ascii_hexdigit());
    (raw.port != 0 && hex).then_some(SessionInfo {
        port: raw.port,
        token: raw.token,
    })
}

/// One open engine socket. Dropping `tx` or cancelling `closed` closes it; `closed` also fires
/// when the engine closes its end.
pub struct Session {
    pub tx: mpsc::Sender<EngineUp>,
    pub rx: mpsc::Receiver<EngineDown>,
    pub closed: CancellationToken,
}

impl Session {
    /// TCP to 127.0.0.1:port (never another address), sends Hello, then pumps lines both ways.
    /// Malformed lines from the engine are dropped. Err(Engine) if it can't connect within 3 s
    /// (or the engine says nothing for 30 s); Err(Refused) if it closes before any line.
    pub async fn connect(info: &SessionInfo, app_version: &str) -> Result<Session> {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, info.port));
        let stream = match tokio::time::timeout(CONNECT_WAIT, TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => stream,
            _ => return Err(Error::Engine),
        };
        let (read, mut write) = stream.into_split();
        let hello = EngineUp::Hello {
            token: info.token.clone(),
            app_version: app_version.to_string(),
        };
        let hello = format!("{}\n", encode_line(&hello));
        write
            .write_all(hello.as_bytes())
            .await
            .map_err(|_| Error::Refused)?;

        let mut read = BufReader::new(read);
        let first = match tokio::time::timeout(FIRST_LINE_WAIT, read_line(&mut read)).await {
            Err(_) => return Err(Error::Engine),
            Ok(Ok(Some(line))) => line,
            Ok(_) => return Err(Error::Refused),
        };

        let (up_tx, mut up_rx) = mpsc::channel::<EngineUp>(QUEUE);
        let (down_tx, down_rx) = mpsc::channel::<EngineDown>(QUEUE);
        let closed = CancellationToken::new();
        if let Some(down) = first.as_deref().and_then(parse_down) {
            // The queue is new and empty: this cannot fail.
            let _ = down_tx.try_send(down);
        }

        let reader_closed = closed.clone();
        tokio::spawn(async move {
            loop {
                let line = tokio::select! {
                    _ = reader_closed.cancelled() => break,
                    line = read_line(&mut read) => line,
                };
                match line {
                    Ok(Some(Some(text))) => match parse_down(&text) {
                        Some(down) => {
                            if down_tx.send(down).await.is_err() {
                                break;
                            }
                        }
                        None => tracing::debug!("engine: dropped a line it can't read"),
                    },
                    Ok(Some(None)) => tracing::debug!("engine: dropped a line over the limit"),
                    Ok(None) | Err(_) => break,
                }
            }
            reader_closed.cancel();
        });

        let writer_closed = closed.clone();
        tokio::spawn(async move {
            loop {
                let up = tokio::select! {
                    _ = writer_closed.cancelled() => break,
                    up = up_rx.recv() => up,
                };
                let Some(up) = up else { break };
                let line = format!("{}\n", encode_line(&up));
                if write.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
            }
            writer_closed.cancel();
            let _ = write.shutdown().await;
        });

        Ok(Session {
            tx: up_tx,
            rx: down_rx,
            closed,
        })
    }
}

/// The next line without its `\n` (or `\r\n`). `Ok(None)` at the end; `Ok(Some(None))` for a
/// line over [`LINE_MAX`] (skipped to its end) or one that isn't UTF-8.
async fn read_line<R: AsyncBufRead + Unpin>(r: &mut R) -> std::io::Result<Option<Option<String>>> {
    let mut buf = Vec::new();
    let n = (&mut *r)
        .take(LINE_MAX as u64 + 1)
        .read_until(b'\n', &mut buf)
        .await?;
    if n == 0 {
        return Ok(None);
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
    } else if buf.len() > LINE_MAX {
        loop {
            buf.clear();
            let n = (&mut *r)
                .take(LINE_MAX as u64)
                .read_until(b'\n', &mut buf)
                .await?;
            if n == 0 || buf.last() == Some(&b'\n') {
                return Ok(Some(None));
            }
        }
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(Some(String::from_utf8(buf).ok()))
}
