// SPDX-License-Identifier: AGPL-3.0-only
//! (P4-14) The limb's `Forward` upcalls with the hub's side scripted: a link made of in-process
//! channels, the test reading what the limb sends the hub and answering by hand.

use std::sync::Arc;
use std::time::Duration;

use alexia_mcp::alexia::PrivacyMode;
use alexia_mcp::jsonrpc::code;
use alexia_mcp::types::{CreateMessageParams, Root};
use alexia_mcp::{During, PluginId, Upcalls};
use alexia_mesh::link::Link;
use alexia_store::Store;
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

// The binary's module, compiled into this test (a bin crate has no library to import).
#[allow(dead_code)]
#[path = "../src/upcalls.rs"]
mod upcalls;

use upcalls::{Forward, KV_NS, KV_ROOTS, UNREACHABLE};

/// Generous: a loaded Windows machine.
const WAIT: Duration = Duration::from_secs(30);

fn plugin() -> PluginId {
    PluginId("some-plugin".into())
}

fn forward() -> (Arc<Forward>, Arc<Store>) {
    let store = Arc::new(Store::open_in_memory().unwrap());
    (Forward::new(store.clone(), "Test Mac".into()), store)
}

fn params() -> CreateMessageParams {
    serde_json::from_value(json!({
        "messages": [{ "role": "user", "content": { "type": "text", "text": "hi" } }],
        "maxTokens": 50,
        "temperature": 0.5
    }))
    .unwrap()
}

/// The hub's end of a link the limb's `Forward` took, and what `serve` would have been given.
struct Hub {
    rx: mpsc::Receiver<String>,
    tx: mpsc::Sender<String>,
    closed: CancellationToken,
    /// `serve`'s side; held so lines meant for it have somewhere to go.
    inner: Link,
}

impl Hub {
    fn new(forward: &Arc<Forward>) -> Hub {
        let (tx, limb_rx) = mpsc::channel(64);
        let (limb_tx, rx) = mpsc::channel(64);
        let closed = CancellationToken::new();
        let inner = forward.link(Link {
            rx: limb_rx,
            tx: limb_tx,
            closed: closed.clone(),
        });
        Hub {
            rx,
            tx,
            closed,
            inner,
        }
    }

    /// The next line the limb sent the hub, as JSON.
    async fn next(&mut self) -> Value {
        let line = tokio::time::timeout(WAIT, self.rx.recv())
            .await
            .expect("a line in time")
            .expect("the link is open");
        serde_json::from_str(&line).expect("the limb sends JSON")
    }

    async fn send(&self, v: Value) {
        self.tx.send(v.to_string()).await.expect("the link is open");
    }

    /// The next line that reached `serve`'s side, as JSON.
    async fn served(&mut self) -> Value {
        let line = tokio::time::timeout(WAIT, self.inner.rx.recv())
            .await
            .expect("a line in time")
            .expect("the inner link is open");
        serde_json::from_str(&line).unwrap()
    }
}

fn assert_unreachable(e: &alexia_mcp::jsonrpc::RpcError) {
    assert_eq!(e.code, code::CAPABILITY_NOT_AVAILABLE);
    assert_eq!(e.message, UNREACHABLE);
}

#[tokio::test]
async fn sample_reaches_hub_and_answers() {
    let (forward, _store) = forward();
    let mut hub = Hub::new(&forward);
    let (sink, mut frames) = mpsc::channel(8);
    let f = forward.clone();
    let asked = tokio::spawn(async move {
        f.sample(&plugin(), params(), Some(sink), CancellationToken::new())
            .await
    });

    let req = hub.next().await;
    assert_eq!(req["method"], "sampling/createMessage");
    assert_eq!(req["params"]["messages"][0]["content"]["text"], "hi");
    assert_eq!(req["params"]["maxTokens"], 50);
    assert_eq!(req["params"]["temperature"], 0.5);
    let id = req["id"].clone();
    let token = req["params"]["_meta"]["progressToken"].clone();
    assert!(!token.is_null(), "a progress token: {req}");

    // A request from the hub for `serve` passes through untouched.
    hub.send(json!({ "jsonrpc": "2.0", "id": 900, "method": "ping" }))
        .await;
    assert_eq!(hub.served().await["method"], "ping");

    hub.send(
        json!({ "jsonrpc": "2.0", "method": "notifications/progress",
        "params": { "progressToken": token, "progress": 1, "message": "thinking" } }),
    )
    .await;
    let frame = tokio::time::timeout(WAIT, frames.recv())
        .await
        .expect("a frame in time")
        .expect("the sink is open");
    assert_eq!(frame.progress, 1.0);
    assert_eq!(frame.message.as_deref(), Some("thinking"));

    let answer = json!({ "role": "assistant", "content": { "type": "text", "text": "hello" },
        "model": "m", "stopReason": "endTurn" });
    hub.send(json!({ "jsonrpc": "2.0", "id": id, "result": answer }))
        .await;
    let got = tokio::time::timeout(WAIT, asked)
        .await
        .expect("answered in time")
        .unwrap()
        .expect("the hub's answer");
    assert_eq!(got, answer);
}

#[tokio::test]
async fn cancel_propagates() {
    let (forward, _store) = forward();
    let mut hub = Hub::new(&forward);
    let cancel = CancellationToken::new();
    let (f, c) = (forward.clone(), cancel.clone());
    let asked = tokio::spawn(async move { f.sample(&plugin(), params(), None, c).await });

    let req = hub.next().await;
    assert_eq!(req["method"], "sampling/createMessage");
    cancel.cancel();
    let n = hub.next().await;
    assert_eq!(n["method"], "notifications/cancelled");
    assert_eq!(n["params"]["requestId"], req["id"]);
    assert!(n.get("id").is_none(), "a notification: {n}");
    let got = tokio::time::timeout(WAIT, asked)
        .await
        .expect("ends in time")
        .unwrap();
    assert!(got.is_err());

    // A late answer to the cancelled request is taken and dropped, not handed to `serve`.
    hub.send(json!({ "jsonrpc": "2.0", "id": req["id"], "result": {} }))
        .await;
    hub.send(json!({ "jsonrpc": "2.0", "id": 901, "method": "ping" }))
        .await;
    assert_eq!(hub.served().await["id"], 901);
}

#[tokio::test]
async fn capability_call_forwarded() {
    let (forward, _store) = forward();
    let mut hub = Hub::new(&forward);
    let f = forward.clone();
    let asked = tokio::spawn(async move {
        let mut args = Map::new();
        args.insert("city".into(), json!("Prague"));
        f.host_call(&plugin(), "weather.now", args, CancellationToken::new())
            .await
    });

    let req = hub.next().await;
    assert_eq!(req["method"], "alexia/capability/call");
    assert_eq!(req["params"]["cap"], "weather.now");
    assert_eq!(req["params"]["arguments"], json!({ "city": "Prague" }));
    hub.send(json!({ "jsonrpc": "2.0", "id": req["id"],
        "result": { "content": [{ "type": "text", "text": "Sunny." }] } }))
        .await;
    let got = tokio::time::timeout(WAIT, asked)
        .await
        .expect("answered in time")
        .unwrap()
        .expect("always mine: forwarded")
        .expect("the hub's result");
    assert_eq!(got.content[0]["text"], "Sunny.");

    // The hub's error comes back as it is.
    let f = forward.clone();
    let asked = tokio::spawn(async move {
        f.host_call(
            &plugin(),
            "nobody.has",
            Map::new(),
            CancellationToken::new(),
        )
        .await
    });
    let req = hub.next().await;
    hub.send(json!({ "jsonrpc": "2.0", "id": req["id"],
        "error": { "code": -32050, "message": "Nothing on the PC can do that." } }))
        .await;
    let e = tokio::time::timeout(WAIT, asked)
        .await
        .expect("answered in time")
        .unwrap()
        .expect("forwarded")
        .expect_err("the hub's error");
    assert_eq!(e.message, "Nothing on the PC can do that.");
}

#[tokio::test]
async fn no_link_sentence() {
    let (forward, _store) = forward();
    let e = forward
        .sample(&plugin(), params(), None, CancellationToken::new())
        .await
        .expect_err("no link");
    assert_unreachable(&e);
    let e = forward
        .elicit(&plugin(), json!({}), None, CancellationToken::new())
        .await
        .expect_err("no link");
    assert_unreachable(&e);
    let e = forward
        .host_call(
            &plugin(),
            "weather.now",
            Map::new(),
            CancellationToken::new(),
        )
        .await
        .expect("forwarded even with no link")
        .expect_err("no link");
    assert_unreachable(&e);

    // A request in flight when the link closes gets the sentence too, and so does the next one.
    let mut hub = Hub::new(&forward);
    let f = forward.clone();
    let asked = tokio::spawn(async move {
        f.sample(&plugin(), params(), None, CancellationToken::new())
            .await
    });
    assert_eq!(hub.next().await["method"], "sampling/createMessage");
    hub.closed.cancel();
    let e = tokio::time::timeout(WAIT, asked)
        .await
        .expect("ends in time")
        .unwrap()
        .expect_err("the link closed");
    assert_unreachable(&e);
    let e = tokio::time::timeout(WAIT, async {
        loop {
            let got = forward
                .sample(&plugin(), params(), None, CancellationToken::new())
                .await;
            match got {
                Err(e) if e.message == UNREACHABLE => return e,
                _ => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
    })
    .await
    .expect("detached in time");
    assert_unreachable(&e);

    // detach() alone also leaves nothing to send to.
    let _hub = Hub::new(&forward);
    forward.detach();
    let e = forward
        .sample(&plugin(), params(), None, CancellationToken::new())
        .await
        .expect_err("detached");
    assert_unreachable(&e);
}

#[tokio::test]
async fn roots_are_local() {
    let (forward, store) = forward();
    let mut hub = Hub::new(&forward);
    assert!(forward.roots(&plugin()).await.is_empty(), "none chosen yet");

    let chosen = json!([
        { "uri": "file:///Users/owner/Documents", "name": "Documents" },
        { "uri": "file:///Users/owner/Projects" }
    ]);
    store.kv_set(KV_NS, KV_ROOTS, &chosen).unwrap();
    let roots: Vec<Root> = forward.roots(&plugin()).await;
    assert_eq!(roots.len(), 2);
    assert_eq!(roots[0].uri, "file:///Users/owner/Documents");
    assert_eq!(roots[0].name.as_deref(), Some("Documents"));
    assert_eq!(roots[1].uri, "file:///Users/owner/Projects");
    assert!(forward.offers(&plugin()).roots.is_some());

    // Nothing went to the hub for them.
    assert!(hub.rx.try_recv().is_err(), "roots never ask the hub");
    // Unreadable: none, not an error.
    store.kv_set(KV_NS, KV_ROOTS, &json!("not a list")).unwrap();
    assert!(forward.roots(&plugin()).await.is_empty());
    hub.closed.cancel();
}

#[tokio::test]
async fn elicit_forwarded() {
    let (forward, _store) = forward();
    let mut hub = Hub::new(&forward);
    let question = json!({ "message": "Delete the draft?",
        "requestedSchema": { "type": "object", "properties": { "ok": { "type": "boolean" } } } });

    let during = During {
        conversation: Some("7".into()),
        ended: CancellationToken::new(),
    };
    let (f, q, d) = (forward.clone(), question.clone(), during.clone());
    let asked = tokio::spawn(async move {
        f.elicit(&plugin(), q, Some(d), CancellationToken::new())
            .await
    });
    let req = hub.next().await;
    assert_eq!(req["method"], "elicitation/create");
    assert_eq!(req["params"], question);
    let answer = json!({ "action": "accept", "content": { "ok": true } });
    hub.send(json!({ "jsonrpc": "2.0", "id": req["id"], "result": answer }))
        .await;
    let got = tokio::time::timeout(WAIT, asked)
        .await
        .expect("answered in time")
        .unwrap()
        .expect("the owner's answer");
    assert_eq!(got, answer);

    // The question does not outlive the call it came in: the hub is told to drop it.
    let (f, q, d) = (forward.clone(), question.clone(), during.clone());
    let asked = tokio::spawn(async move {
        f.elicit(&plugin(), q, Some(d), CancellationToken::new())
            .await
    });
    let req = hub.next().await;
    assert_eq!(req["method"], "elicitation/create");
    during.ended.cancel();
    let n = hub.next().await;
    assert_eq!(n["method"], "notifications/cancelled");
    assert_eq!(n["params"]["requestId"], req["id"]);
    let got = tokio::time::timeout(WAIT, asked)
        .await
        .expect("ends in time")
        .unwrap();
    assert!(got.is_err());
}

#[tokio::test]
async fn offers_and_facts_from_hub() {
    let (forward, _store) = forward();
    // Before any hub: sampling and form elicitation, and roots.
    let before = forward.offers(&plugin());
    assert!(before.sampling.is_some() && before.roots.is_some());
    assert!(before.elicitation.and_then(|e| e.form).is_some());
    let facts = forward.host_facts();
    assert_eq!(facts.display_name, "Alexia on Test Mac");
    assert!(matches!(facts.privacy_mode, PrivacyMode::Local));

    let mut hub = Hub::new(&forward);
    hub.send(
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25",
        "clientInfo": { "name": "alexia", "version": "3.0.0" },
        "capabilities": { "roots": {}, "sampling": {} } } }),
    )
    .await;
    // `serve` still answers initialize.
    assert_eq!(hub.served().await["method"], "initialize");
    hub.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .await;
    assert_eq!(hub.served().await["method"], "notifications/initialized");

    let req = hub.next().await;
    assert_eq!(req["method"], "alexia/host/info");
    hub.send(json!({ "jsonrpc": "2.0", "id": req["id"], "result": {
        "platform": "win32", "arch": "x64", "alexiaVersion": "3.0.0", "alexiaProtocol": 15,
        "displayName": "Ada", "privacyMode": "combined",
        "paths": { "cacheDir": "C:\\cache" }, "locale": "cs-CZ" } }))
        .await;
    let facts = tokio::time::timeout(WAIT, async {
        loop {
            let f = forward.host_facts();
            if f.locale == "cs-CZ" {
                return f;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("facts cached in time");
    assert_eq!(facts.display_name, "Ada on Test Mac");
    assert!(matches!(facts.privacy_mode, PrivacyMode::Combined));

    // The hub offered sampling but no elicitation: so does the limb now.
    let now = forward.offers(&plugin());
    assert!(now.sampling.is_some() && now.roots.is_some());
    assert!(now.elicitation.is_none());
}
