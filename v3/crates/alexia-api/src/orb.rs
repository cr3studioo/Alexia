// SPDX-License-Identifier: AGPL-3.0-only
//! The orb (D-P7-9): the hub sets its state on the `OrbFeed`, `GET /api/orb` streams it, and
//! `GET /orb` is a small transparent page that draws it. Unlike captions, the last state is
//! kept, so a new watcher sees it at once.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use alexia_store::now_ms;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Router};
use serde_json::{json, Value};
use tokio::sync::watch;
use tokio_stream::wrappers::ReceiverStream;

use crate::gate::Sent;
use crate::util::CORE;
use crate::{json as answer, Api};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mood {
    Calm,
    Thinking,
    Listening,
    Speaking,
    Happy,
    Concerned,
    Sleepy,
    Playful,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrbState {
    pub mood: Mood,
    /// A short reaction that plays once over the mood: "game", "jobDone", "welcomeBack",
    /// "win", "notice", or None.
    pub blink: Option<String>,
    /// From `music.now`, while playing: (title, artist). Never sent anywhere but this page.
    pub music: Option<(String, String)>,
    /// kv `_core`/`orb`.quiet (P7-33 sets it).
    pub quiet: bool,
    pub at: alexia_store::Ms,
}

/// Cheap to clone; keeps the last state for a new watcher (unlike captions).
#[derive(Clone)]
pub struct OrbFeed {
    tx: Arc<watch::Sender<OrbState>>,
}

impl Default for OrbFeed {
    fn default() -> Self {
        let calm = OrbState {
            mood: Mood::Calm,
            blink: None,
            music: None,
            quiet: false,
            at: 0,
        };
        OrbFeed {
            tx: Arc::new(watch::channel(calm).0),
        }
    }
}

impl OrbFeed {
    /// Keeps `s`. Watchers are woken only when it differs in more than `at`, or it blinks.
    pub fn set(&self, s: OrbState) {
        self.tx.send_if_modified(|now| {
            let changed = s.blink.is_some()
                || (now.mood, &now.blink, &now.music, now.quiet)
                    != (s.mood, &s.blink, &s.music, s.quiet);
            if changed {
                *now = s;
            }
            changed
        });
    }

    pub fn current(&self) -> OrbState {
        self.tx.borrow().clone()
    }

    /// A watcher of the state; it counts in `watching` until dropped.
    pub fn subscribe(&self) -> watch::Receiver<OrbState> {
        self.tx.subscribe()
    }

    /// How many streams are open right now.
    pub fn watching(&self) -> usize {
        self.tx.receiver_count()
    }
}

impl Api {
    pub fn orb(&self) -> OrbFeed {
        self.orb.clone()
    }
}

const KEEPALIVE: Duration = Duration::from_secs(15);

/// `/api/orb` and `/api/orb/quiet`, behind the gate like every `/api/*` route.
pub(crate) fn routes() -> Router<Arc<Api>> {
    Router::new()
        .route("/api/orb", get(stream))
        .route("/api/orb/quiet", post(quiet))
}

/// `/orb`: outside the gate as `/captions` is, so it checks the `Host` itself.
pub(crate) fn page(api: Arc<Api>) -> Router {
    Router::new().route("/orb", get(show)).with_state(api)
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

async fn quiet(State(api): State<Arc<Api>>, Extension(Sent(sent)): Extension<Sent>) -> Response {
    let Some(on) = sent.get("on").and_then(Value::as_bool) else {
        return answer::said(
            400,
            "Say whether the orb is quiet: \"on\" is true or false.",
        );
    };
    if let Err(e) = api.parts.store.kv_set(CORE, "orb", &json!({ "quiet": on })) {
        tracing::warn!("_core.orb could not be written: {e}");
        return answer::said(500, "That could not be saved.");
    }
    let mut state = api.orb.current();
    state.quiet = on;
    state.blink = None;
    state.at = now_ms();
    api.orb.set(state);
    answer::ok(json!({ "ok": true }))
}

async fn stream(State(api): State<Arc<Api>>) -> Response {
    // Subscribed before the answer goes out, so `watching()` counts it at once.
    let mut feed = api.orb.subscribe();
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, Infallible>>(8);
    tokio::spawn(async move {
        let mut beat = tokio::time::interval(KEEPALIVE);
        // The first tick is immediate; the state sent at connect already says we are here.
        beat.tick().await;
        let first = event(&feed.borrow_and_update());
        if tx.send(Ok(first)).await.is_err() {
            return;
        }
        loop {
            let chunk = tokio::select! {
                // The watcher went away.
                _ = tx.closed() => return,
                _ = beat.tick() => Bytes::from_static(b": keepalive\n\n"),
                changed = feed.changed() => match changed {
                    Ok(()) => event(&feed.borrow_and_update()),
                    Err(_) => return,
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

fn event(s: &OrbState) -> Bytes {
    Bytes::from(format!(
        "event: orb\ndata: {}\n\n",
        serde_json::to_string(s).unwrap_or_default()
    ))
}

const PAGE: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>Alexia orb</title>
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
html,body{margin:0;height:100%;background:transparent;overflow:hidden}
body{display:flex;align-items:center;justify-content:center;font:12px system-ui,sans-serif;color:#aaa}
.sway{display:flex}
.orb{width:96px;height:96px;border-radius:50%;--orb:#7fb2ff;--speed:6s;
background:radial-gradient(circle at 35% 30%,#fff 0,var(--orb) 38%,transparent 72%),radial-gradient(circle,var(--orb) 0,transparent 70%);
animation:breathe var(--speed) ease-in-out infinite}
.orb[data-mood=thinking]{--orb:#b18cff;--speed:2.4s}
.orb[data-mood=listening]{--orb:#4fd8c4;--speed:1.8s}
.orb[data-mood=speaking]{--orb:#ffd78a;--speed:1.1s}
.orb[data-mood=happy]{--orb:#8fe08a;--speed:2s}
.orb[data-mood=concerned]{--orb:#ff8a6b;--speed:1.5s}
.orb[data-mood=sleepy]{--orb:#5a6592;--speed:9s}
.orb[data-mood=playful]{--orb:#ff8fd0;--speed:1.4s}
@keyframes breathe{50%{transform:scale(1.1)}}
.music .sway{animation:sway 3s ease-in-out infinite}
@keyframes sway{25%{transform:rotate(-8deg) translateX(-6px)}75%{transform:rotate(8deg) translateX(6px)}}
.blink{border-radius:50%;animation:ripple .9s ease-out 1}
@keyframes ripple{from{box-shadow:0 0 0 0 rgba(255,255,255,.7)}to{box-shadow:0 0 0 18px rgba(255,255,255,0)}}
.quiet .orb{opacity:.5}
.quiet *{animation:none!important}
@media (prefers-reduced-motion:reduce){*{animation:none!important}}
#none{display:none}
</style>
<style id="skin"></style></head>
<body>
<div class="sway"><div id="ring"><div id="orb" class="orb" data-mood="calm" data-tauri-drag-region data-token="__TOKEN__" role="img" aria-label="Alexia: calm"></div></div></div>
<div id="none">Open this from Alexia's window.</div>
<script>
(function () {
  var orb = document.getElementById('orb'), ring = document.getElementById('ring')
  var token = orb.getAttribute('data-token')
  if (!token || token.indexOf('__TOK' + 'EN__') === 0) {
    document.getElementById('none').style.display = 'block'
    return
  }
  function show(s) {
    orb.setAttribute('data-mood', s.mood)
    orb.setAttribute('aria-label', 'Alexia: ' + s.mood)
    orb.title = s.music ? s.music.filter(Boolean).join(' - ') : ''
    document.body.classList.toggle('quiet', !!s.quiet)
    document.body.classList.toggle('music', !!s.music)
    if (s.blink) {
      ring.classList.remove('blink')
      void ring.offsetWidth
      ring.classList.add('blink')
    }
  }
  function got(block) {
    var kind = '', data = ''
    block.split('\n').forEach(function (l) {
      if (l.indexOf('event: ') === 0) kind = l.slice(7)
      else if (l.indexOf('data: ') === 0) data += l.slice(6)
    })
    if (kind === 'orb' && data) { try { show(JSON.parse(data)) } catch (e) {} }
  }
  // The active skin's orb colours; on any error the last ones stay.
  function skin() {
    fetch('/api/skins/active.css', { headers: { 'x-alexia-token': token } }).then(function (r) {
      if (!r.ok) return
      return r.text().then(function (css) { document.getElementById('skin').textContent = css })
    }).catch(function () {})
  }
  function watch() {
    fetch('/api/orb', { headers: { 'x-alexia-token': token } }).then(function (r) {
      // Again on every reconnect.
      skin()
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
  skin()
  setInterval(skin, 60000)
  watch()
})()
</script>
</body></html>
"##;
