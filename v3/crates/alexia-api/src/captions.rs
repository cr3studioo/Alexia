// SPDX-License-Identifier: AGPL-3.0-only
//! Live captions (D-P6-14): anything in the hub pushes a line to the `CaptionFeed`, and
//! `GET /api/captions` streams it to whoever is watching. `GET /captions` is a page that shows
//! them. Nothing is kept: a caption nobody is watching is gone.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use tokio::sync::broadcast;
use tokio_stream::wrappers::ReceiverStream;

use crate::{json as answer, Api};

/// One line of what is being said.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Caption {
    /// "you", "alexia", "call", "screen", or a device's name.
    pub who: String,
    pub text: String,
    /// false while it is still being said (a partial), true once final.
    pub done: bool,
    pub at: alexia_store::Ms,
}

/// Cheap to clone. No history: a broadcast of 128 for live watchers only.
#[derive(Clone)]
pub struct CaptionFeed {
    tx: broadcast::Sender<Caption>,
}

impl Default for CaptionFeed {
    fn default() -> Self {
        CaptionFeed {
            tx: broadcast::channel(128).0,
        }
    }
}

impl CaptionFeed {
    /// Sends `c` to every watcher; with none, it is simply dropped.
    pub fn push(&self, c: Caption) {
        let _ = self.tx.send(c);
    }

    /// How many streams are open right now.
    pub fn watching(&self) -> usize {
        self.tx.receiver_count()
    }
}

impl Api {
    pub fn captions(&self) -> CaptionFeed {
        self.captions.clone()
    }
}

const KEEPALIVE: Duration = Duration::from_secs(15);

/// `/api/captions`, behind the gate like every `/api/*` route.
pub(crate) fn routes() -> Router<Arc<Api>> {
    Router::new().route("/api/captions", get(stream))
}

/// `/captions`: answered outside the gate (a page being opened has no token to send), so it
/// checks the `Host` itself, then serves the page with the token in place, as `statics` does.
pub(crate) fn page(api: Arc<Api>) -> Router {
    Router::new().route("/captions", get(show)).with_state(api)
}

async fn show(State(api): State<Arc<Api>>, request: Request) -> Response {
    if !request
        .headers()
        .get("host")
        .and_then(|h| h.to_str().ok())
        .is_some_and(loopback_host)
    {
        return answer::text(403, "not for you");
    }
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        PAGE.replacen("__TOKEN__", api.token(), 1),
    )
        .into_response()
}

/// `127.0.0.1` or `127.0.0.1:<port>`, as the gate checks it.
fn loopback_host(host: &str) -> bool {
    host.strip_prefix("127.0.0.1").is_some_and(|rest| {
        rest.is_empty()
            || rest
                .strip_prefix(':')
                .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    })
}

async fn stream(State(api): State<Arc<Api>>) -> Response {
    // Subscribed before the answer goes out, so `watching()` counts it at once.
    let mut feed = api.captions.tx.subscribe();
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, Infallible>>(32);
    tokio::spawn(async move {
        let mut beat = tokio::time::interval(KEEPALIVE);
        loop {
            let chunk = tokio::select! {
                // The watcher went away.
                _ = tx.closed() => return,
                _ = beat.tick() => Bytes::from_static(b": keepalive\n\n"),
                got = feed.recv() => match got {
                    Ok(c) => Bytes::from(format!(
                        "event: caption\ndata: {}\n\n",
                        serde_json::to_string(&c).unwrap_or_default()
                    )),
                    // A slow watcher skips what it missed.
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => return,
                },
            };
            if tx.send(Ok(chunk)).await.is_err() {
                return;
            }
        }
    });
    (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from_stream(ReceiverStream::new(rx)),
    )
        .into_response()
}

const PAGE: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>Alexia captions</title>
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
html,body{margin:0;height:100%;background:#111;color:#eee;font:32px/1.35 system-ui,sans-serif}
body{display:flex;flex-direction:column;justify-content:flex-end;padding:16px;box-sizing:border-box}
.l{margin:6px 0}.l.you{color:#8ecbff}.l.alexia{color:#ffd78a}.l.other{color:#b5e8a8}
.l.part{opacity:.65}
#none{display:none;color:#aaa}
</style></head>
<body>
<div id="lines" data-token="__TOKEN__"></div>
<div id="none">Open this from Alexia's window.</div>
<script>
(function () {
  var box = document.getElementById('lines')
  var token = box.getAttribute('data-token')
  if (!token || token.indexOf('__TOK' + 'EN__') === 0) {
    document.getElementById('none').style.display = 'block'
    return
  }
  var lines = []
  function draw() {
    box.textContent = ''
    lines.forEach(function (c) {
      var d = document.createElement('div')
      var who = c.who === 'you' || c.who === 'alexia' ? c.who : 'other'
      d.className = 'l ' + who + (c.done ? '' : ' part')
      d.textContent = c.text
      box.appendChild(d)
    })
  }
  function add(c) {
    var last = lines[lines.length - 1]
    if (last && !last.done && last.who === c.who) lines[lines.length - 1] = c
    else lines.push(c)
    if (lines.length > 8) lines = lines.slice(-8)
    draw()
  }
  function got(block) {
    var kind = '', data = ''
    block.split('\n').forEach(function (l) {
      if (l.indexOf('event: ') === 0) kind = l.slice(7)
      else if (l.indexOf('data: ') === 0) data += l.slice(6)
    })
    if (kind === 'caption' && data) { try { add(JSON.parse(data)) } catch (e) {} }
  }
  function watch() {
    fetch('/api/captions', { headers: { 'x-alexia-token': token } }).then(function (r) {
      var reader = r.body.getReader(), dec = new TextDecoder(), buf = ''
      function pump() {
        return reader.read().then(function (s) {
          if (s.done) throw new Error('closed')
          buf += dec.decode(s.value, { stream: true })
          var i
          while ((i = buf.indexOf('\n\n')) >= 0) { got(buf.slice(0, i)); buf = buf.slice(i + 2) }
          return pump()
        })
      }
      return pump()
    }).catch(function () { setTimeout(watch, 2000) })
  }
  watch()
})()
</script>
</body></html>
"##;
