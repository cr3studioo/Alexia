// SPDX-License-Identifier: AGPL-3.0-only
//! (P5-02) The phone link and its wire: ephemeral nodes in one process whose pairing rows are
//! written straight into their scratch stores, as in tests/link.rs.

use std::sync::Arc;
use std::time::Duration;

use alexia_mesh::link::Link;
use alexia_mesh::node::{Node, NodeConfig};
use alexia_mesh::phone::{
    encode, parse_down, parse_up, PhoneButton, PhoneDown, PhoneFile, PhoneMessage, PhoneNotice,
    PhoneStatus, PhoneUp, RunState, SAY_BYTES_MAX, SAY_FILES_MAX, SENSE_ITEMS_MAX,
};
use alexia_mesh::{
    DeviceId, Error, MeshEvent, Reach, Role, KEYCHAIN_HUB, KEYCHAIN_PHONE, PHONE_PATH, PLATFORM_IOS,
};
use alexia_store::{DeviceRow, Store};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc};

/// Generous: a loaded Windows machine dialling over loopback.
const WAIT: Duration = Duration::from_secs(45);

async fn start(role: Role, keychain: &str) -> (Arc<Node>, Arc<Store>) {
    let store = Arc::new(Store::open_in_memory().expect("store"));
    let cfg = NodeConfig {
        keychain: keychain.to_string(),
        name: format!("test {role:?}"),
        role,
        ephemeral: true,
        extra_addresses: vec![],
    };
    let node = Node::start(cfg, store.clone()).await.expect("node starts");
    (node, store)
}

fn row(id: &str, endpoint: &str, role: &str, platform: &str, hints: Value) -> DeviceRow {
    DeviceRow {
        id: id.into(),
        name: id.into(),
        endpoint: endpoint.into(),
        role: role.into(),
        platform: platform.into(),
        hello: json!({}),
        hints,
        paired_at: alexia_store::now_ms(),
        last_seen: None,
        revoked_at: None,
    }
}

fn http() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

/// Where `node` answers on this machine: its IPv4 socket's port on 127.0.0.1.
async fn loopback_hints(node: &Node) -> Value {
    let status = node.status().await.expect("status");
    let addresses: Vec<String> = status["boundAddresses"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a.as_str()?.strip_prefix("0.0.0.0:"))
        .map(|port| format!("127.0.0.1:{port}"))
        .collect();
    assert!(!addresses.is_empty(), "an IPv4 socket: {status}");
    json!({ "directAddresses": addresses })
}

async fn wait_online(rx: &mut broadcast::Receiver<MeshEvent>, device: &str) {
    tokio::time::timeout(WAIT, async {
        loop {
            match rx.recv().await {
                Ok(MeshEvent::Online { device: d, reach }) if d.0 == device => {
                    assert_ne!(reach, Reach::Offline);
                    return;
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("events ended: {e}"),
            }
        }
    })
    .await
    .expect("the device comes online in time")
}

/// Pair `other` with `hub`: the hub knows it as `id` (role `role`, platform `platform`), it
/// knows the hub as "h". `other` connects, as a phone does, and both see each other online.
async fn pair(
    hub: &Arc<Node>,
    hub_store: &Store,
    other: &Arc<Node>,
    other_store: &Store,
    id: &str,
    role: &str,
    platform: &str,
) {
    let other_hints = loopback_hints(other).await;
    let hub_hints = loopback_hints(hub).await;
    hub_store
        .device_put(&row(id, &other.endpoint().0, role, platform, other_hints))
        .unwrap();
    other_store
        .device_put(&row("h", &hub.endpoint().0, "hub", "test", hub_hints))
        .unwrap();
    hub.sync_allowlist().await.unwrap();
    other.sync_allowlist().await.unwrap();
    let (mut hub_rx, mut other_rx) = (hub.events(), other.events());
    other
        .connect(&DeviceId("h".into()))
        .await
        .expect("connects");
    wait_online(&mut hub_rx, id).await;
    wait_online(&mut other_rx, "h").await;
}

/// A hub and a phone ("p" at the hub, a limb with `platform`), both online.
async fn hub_and_phone(platform: &str) -> (Arc<Node>, Arc<Store>, Arc<Node>) {
    let (hub, hub_store) = start(Role::Hub, KEYCHAIN_HUB).await;
    let (phone, phone_store) = start(Role::Limb, KEYCHAIN_PHONE).await;
    pair(
        &hub,
        &hub_store,
        &phone,
        &phone_store,
        "p",
        "limb",
        platform,
    )
    .await;
    (hub, hub_store, phone)
}

/// The hub accepting phones; each accepted line arrives on the returned channel.
async fn accepting_phones(hub: &Arc<Node>) -> mpsc::UnboundedReceiver<(DeviceId, Link)> {
    let (tx, rx) = mpsc::unbounded_channel();
    hub.accept_phones(move |device, link| {
        let _ = tx.send((device, link));
    })
    .await
    .expect("the hub serves phones");
    rx
}

async fn recv(link: &mut Link) -> String {
    tokio::time::timeout(WAIT, link.rx.recv())
        .await
        .expect("a line in time")
        .expect("the link is open")
}

fn hello() -> PhoneUp {
    PhoneUp::Hello {
        after: 3,
        notices_since: 5,
        app_version: "1".into(),
    }
}

#[tokio::test]
async fn phone_dials_its_hub_and_lines_flow_both_ways() {
    let (hub, _hub_store, phone) = hub_and_phone(PLATFORM_IOS).await;
    let mut accepted = accepting_phones(&hub).await;
    let mut p = tokio::time::timeout(WAIT, phone.dial_hub(&DeviceId("h".into())))
        .await
        .expect("dial_hub answers in time")
        .expect("dial_hub succeeds");
    let (from, mut h) = tokio::time::timeout(WAIT, accepted.recv())
        .await
        .expect("the hub gets the phone in time")
        .expect("a link");
    assert_eq!(
        from,
        DeviceId("p".into()),
        "the hub names the phone by its own row"
    );

    p.tx.send(encode(&hello())).await.unwrap();
    assert_eq!(parse_up(&recv(&mut h).await), Some(hello()));

    let took = PhoneDown::Took { id: "u-1".into() };
    h.tx.send(encode(&took)).await.unwrap();
    assert_eq!(parse_down(&recv(&mut p).await), Some(took));
    assert!(!p.closed.is_cancelled() && !h.closed.is_cancelled());
}

#[tokio::test]
async fn a_mac_limb_is_not_a_phone() {
    let (hub, _hub_store, mac) = hub_and_phone("darwin").await;
    let mut accepted = accepting_phones(&hub).await;
    let dialled = tokio::time::timeout(WAIT, mac.dial_hub(&DeviceId("h".into())))
        .await
        .expect("dial_hub answers in time");
    assert!(
        matches!(dialled, Err(Error::Refused(_))),
        "{:?}",
        dialled.err()
    );
    // The hub's host service itself said 403 "not a phone": no connect error header.
    let (base, secret) = mac.loopback();
    let res = http()
        .post(format!("{base}/bridge/{}{PHONE_PATH}", hub.endpoint().0))
        .bearer_auth(secret)
        .body("")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
    assert!(res.headers().get("x-alexia-connect-error").is_none());
    assert_eq!(res.text().await.unwrap(), r#"{"error":"not a phone"}"#);
    assert!(accepted.try_recv().is_err(), "on_phone never ran");
}

#[tokio::test]
async fn limb_link_still_works() {
    let (hub, hub_store, phone) = hub_and_phone(PLATFORM_IOS).await;
    // A node the hub's rows call a hub: the only kind a link into this host service is taken from.
    let (other, other_store) = start(Role::Hub, KEYCHAIN_HUB).await;
    pair(&hub, &hub_store, &other, &other_store, "m", "hub", "test").await;

    // One host service, both operations registered (phones first, then links).
    let mut phones = accepting_phones(&hub).await;
    let (tx, mut links) = mpsc::unbounded_channel();
    hub.accept_links(move |device, link| {
        let _ = tx.send((device, link));
    })
    .await
    .expect("the hub serves links too");

    let h = DeviceId("h".into());
    let mut m = tokio::time::timeout(WAIT, other.dial(&h))
        .await
        .expect("dial answers in time")
        .expect("dial succeeds");
    let (from, mut l) = tokio::time::timeout(WAIT, links.recv())
        .await
        .expect("the hub gets the link in time")
        .expect("a link");
    assert_eq!(from, DeviceId("m".into()));
    m.tx.send("{\"id\":1}".into()).await.unwrap();
    assert_eq!(recv(&mut l).await, "{\"id\":1}");
    l.tx.send("{\"id\":1,\"result\":{}}".into()).await.unwrap();
    assert_eq!(recv(&mut m).await, "{\"id\":1,\"result\":{}}");

    // The phone operation is still there after the link one was added.
    let mut p = tokio::time::timeout(WAIT, phone.dial_hub(&h))
        .await
        .expect("dial_hub answers in time")
        .expect("dial_hub succeeds");
    let (from, mut ph) = tokio::time::timeout(WAIT, phones.recv())
        .await
        .expect("the hub gets the phone in time")
        .expect("a link");
    assert_eq!(from, DeviceId("p".into()));
    p.tx.send(encode(&PhoneUp::Stop)).await.unwrap();
    assert_eq!(parse_up(&recv(&mut ph).await), Some(PhoneUp::Stop));
    assert!(
        links.try_recv().is_err(),
        "the phone's line is not a limb link"
    );
}

fn file(bytes: usize) -> PhoneFile {
    PhoneFile {
        name: "a.bin".into(),
        mime: "application/octet-stream".into(),
        data: STANDARD.encode(vec![7u8; bytes]),
    }
}

fn notice() -> PhoneNotice {
    PhoneNotice {
        id: Some(9),
        text: "The build is done.".into(),
        urgency: "normal".into(),
        at: 1_700_000_000_000,
        buttons: vec![PhoneButton {
            label: "Open".into(),
            data: "n:9:open".into(),
        }],
        seen: false,
    }
}

#[test]
fn wire_round_trips() {
    let ups = [
        hello(),
        PhoneUp::Say {
            id: "u-1".into(),
            text: "hi".into(),
            files: vec![file(10)],
            reply_to: Some("m-2".into()),
        },
        PhoneUp::Say {
            id: "u-2".into(),
            text: "plain".into(),
            files: vec![],
            reply_to: None,
        },
        PhoneUp::Button {
            id: "u-3".into(),
            data: "n:9:open".into(),
        },
        PhoneUp::Answer {
            ask: "a-1".into(),
            yes: true,
        },
        PhoneUp::Stop,
        PhoneUp::Presence {
            idle_ms: 0,
            locked: false,
        },
        PhoneUp::Sense {
            id: "u-4".into(),
            cap: "location.record".into(),
            items: vec![json!({ "lat": 50.08, "lon": 14.42 })],
        },
    ];
    for up in ups {
        assert_eq!(parse_up(&encode(&up)), Some(up.clone()), "{up:?}");
    }
    let downs = [
        PhoneDown::History {
            session: 1,
            messages: vec![PhoneMessage {
                id: 4,
                role: "assistant".into(),
                text: "Hello.".into(),
                at: 10,
            }],
        },
        PhoneDown::Notices {
            items: vec![notice()],
        },
        PhoneDown::Draft {
            text: Some("Writ".into()),
        },
        PhoneDown::Draft { text: None },
        PhoneDown::Reply {
            id: "r-1".into(),
            text: "Done.".into(),
            files: vec![file(3)],
        },
        PhoneDown::Notice { notice: notice() },
        PhoneDown::Ask {
            ask: "a-1".into(),
            text: "Send it?".into(),
        },
        PhoneDown::Took { id: "u-1".into() },
        PhoneDown::Run {
            run: "run-1".into(),
            state: RunState::Step,
            step: 2,
            summary: "Reading mail".into(),
        },
        PhoneDown::Status {
            status: PhoneStatus {
                running: 1,
                next: Some("Standup at 9".into()),
                unread: 2,
                last_reply: None,
                at: 11,
            },
        },
    ];
    for down in downs {
        assert_eq!(parse_down(&encode(&down)), Some(down.clone()), "{down:?}");
    }
    for state in [
        RunState::Started,
        RunState::Step,
        RunState::Done,
        RunState::Stopped,
        RunState::Failed,
    ] {
        let line = encode(&PhoneDown::Run {
            run: "r".into(),
            state,
            step: 0,
            summary: String::new(),
        });
        let Some(PhoneDown::Run { state: back, .. }) = parse_down(&line) else {
            panic!("{line}");
        };
        assert_eq!(back, state);
    }

    assert_eq!(
        encode(&hello()),
        r#"{"t":"hello","after":3,"noticesSince":5,"appVersion":"1"}"#
    );
    assert_eq!(encode(&PhoneUp::Stop), r#"{"t":"stop"}"#);
    assert_eq!(
        encode(&PhoneDown::Run {
            run: "r".into(),
            state: RunState::Done,
            step: 1,
            summary: "s".into(),
        }),
        r#"{"t":"run","run":"r","state":"done","step":1,"summary":"s"}"#
    );
    // Defaults: a Say without files or replyTo parses.
    assert_eq!(
        parse_up(r#"{"t":"say","id":"u","text":"x"}"#),
        Some(PhoneUp::Say {
            id: "u".into(),
            text: "x".into(),
            files: vec![],
            reply_to: None,
        })
    );
}

fn say(text: String, files: Vec<PhoneFile>) -> String {
    encode(&PhoneUp::Say {
        id: "u".into(),
        text,
        files,
        reply_to: None,
    })
}

fn sense(n: usize) -> String {
    encode(&PhoneUp::Sense {
        id: "u".into(),
        cap: "photos.index".into(),
        items: vec![json!({}); n],
    })
}

#[test]
fn parse_up_refuses_over_limits() {
    // At the limits: taken.
    assert!(parse_up(&say("x".into(), vec![file(1); SAY_FILES_MAX])).is_some());
    assert!(parse_up(&say("x".into(), vec![file(SAY_BYTES_MAX)])).is_some());
    assert!(parse_up(&sense(SENSE_ITEMS_MAX)).is_some());
    assert!(parse_up(&say("é".repeat(16_384), vec![])).is_some());

    // Over them: refused.
    assert_eq!(parse_up(&say("x".into(), vec![file(1); 5])), None);
    assert_eq!(
        parse_up(&say("x".into(), vec![file(9 * 1024 * 1024)])),
        None
    );
    assert_eq!(
        parse_up(&say("x".into(), vec![file(SAY_BYTES_MAX / 2 + 1); 2])),
        None,
        "the limit is on all files together"
    );
    assert_eq!(parse_up(&sense(501)), None);
    assert_eq!(parse_up(&say("x".repeat(16_385), vec![])), None);

    // Malformed: refused.
    assert_eq!(parse_up("not json"), None);
    assert_eq!(parse_up(r#"{"t":"shout","text":"x"}"#), None);
    let mut bad = file(1);
    bad.data = "not base64!".into();
    assert_eq!(parse_up(&say("x".into(), vec![bad])), None);
    assert_eq!(parse_down("{"), None);
}
