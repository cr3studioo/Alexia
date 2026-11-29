// SPDX-License-Identifier: AGPL-3.0-only
//! (P6-03) The voice link and its wire: ephemeral nodes in one process whose pairing rows are
//! written straight into their scratch stores, as in tests/phone.rs.

use std::sync::Arc;
use std::time::Duration;

use alexia_mesh::link::Link;
use alexia_mesh::node::{Node, NodeConfig};
use alexia_mesh::voice::{encode, parse_down, parse_up, VoiceDown, VoiceUp, VOICE_PCM_MAX};
use alexia_mesh::{
    DeviceId, Error, MeshEvent, Reach, Role, KEYCHAIN_HUB, KEYCHAIN_LIMB, PHONE_PATH, PLATFORM_IOS,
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

/// A hub and a device ("d" at the hub, a limb with `platform`; the device knows the hub as "h"),
/// connected and both online.
async fn hub_and_device(platform: &str) -> (Arc<Node>, Arc<Node>) {
    let (hub, hub_store) = start(Role::Hub, KEYCHAIN_HUB).await;
    let (device, device_store) = start(Role::Limb, KEYCHAIN_LIMB).await;
    let device_hints = loopback_hints(&device).await;
    let hub_hints = loopback_hints(&hub).await;
    hub_store
        .device_put(&row(
            "d",
            &device.endpoint().0,
            "limb",
            platform,
            device_hints,
        ))
        .unwrap();
    device_store
        .device_put(&row("h", &hub.endpoint().0, "hub", "test", hub_hints))
        .unwrap();
    hub.sync_allowlist().await.unwrap();
    device.sync_allowlist().await.unwrap();
    let (mut hub_rx, mut device_rx) = (hub.events(), device.events());
    device
        .connect(&DeviceId("h".into()))
        .await
        .expect("connects");
    wait_online(&mut hub_rx, "d").await;
    wait_online(&mut device_rx, "h").await;
    (hub, device)
}

type Accepted = mpsc::UnboundedReceiver<(DeviceId, Link)>;

/// The hub accepting voice lines; each accepted line arrives on the returned channel.
async fn accepting_voice(hub: &Arc<Node>) -> Accepted {
    let (tx, rx) = mpsc::unbounded_channel();
    hub.accept_voice(move |device, link| {
        let _ = tx.send((device, link));
    })
    .await
    .expect("the hub serves voice");
    rx
}

async fn recv(link: &mut Link) -> String {
    tokio::time::timeout(WAIT, link.rx.recv())
        .await
        .expect("a line in time")
        .expect("the link is open")
}

fn h() -> DeviceId {
    DeviceId("h".into())
}

/// `device` dials the hub's voice operation; the hub's end, from `accepted`, names it "d".
async fn dial(device: &Node, accepted: &mut Accepted) -> (Link, Link) {
    let d = tokio::time::timeout(WAIT, device.dial_voice(&h()))
        .await
        .expect("dial_voice answers in time")
        .expect("dial_voice succeeds");
    let (from, hub_end) = tokio::time::timeout(WAIT, accepted.recv())
        .await
        .expect("the hub gets the device in time")
        .expect("a link");
    assert_eq!(
        from,
        DeviceId("d".into()),
        "the hub names the device by its row"
    );
    (d, hub_end)
}

/// `n` raw bytes as one `pcm` string.
fn pcm(n: usize) -> String {
    STANDARD.encode(vec![1u8; n])
}

fn hello() -> VoiceUp {
    VoiceUp::Hello {
        mic: true,
        speaker: false,
        app_version: "1.2".into(),
    }
}

#[test]
fn lines_match_the_wire() {
    let ups = [
        (
            hello(),
            r#"{"t":"hello","mic":true,"speaker":false,"appVersion":"1.2"}"#,
        ),
        (
            VoiceUp::Audio { pcm: "AAAA".into() },
            r#"{"t":"audio","pcm":"AAAA"}"#,
        ),
        (
            VoiceUp::Played { id: "u-1".into() },
            r#"{"t":"played","id":"u-1"}"#,
        ),
        (VoiceUp::Call { on: true }, r#"{"t":"call","on":true}"#),
    ];
    for (up, wire) in ups {
        assert_eq!(encode(&up), wire);
        assert_eq!(parse_up(wire), Some(up));
    }
    let downs = [
        (
            VoiceDown::Play {
                id: "u-1".into(),
                pcm: "AAAA".into(),
                rate: 24_000,
                volume: 0.5,
            },
            r#"{"t":"play","id":"u-1","pcm":"AAAA","rate":24000,"volume":0.5}"#,
        ),
        (
            VoiceDown::Stop {
                id: Some("u-1".into()),
            },
            r#"{"t":"stop","id":"u-1"}"#,
        ),
        (VoiceDown::Stop { id: None }, r#"{"t":"stop"}"#),
        (
            VoiceDown::State {
                listening: true,
                speaking: false,
            },
            r#"{"t":"state","listening":true,"speaking":false}"#,
        ),
    ];
    for (down, wire) in downs {
        assert_eq!(encode(&down), wire);
        assert_eq!(parse_down(wire), Some(down));
    }
}

#[test]
fn oversized_pcm_and_bad_id_are_none() {
    let audio = |pcm: String| encode(&VoiceUp::Audio { pcm });
    let play = |id: &str, pcm: String| {
        encode(&VoiceDown::Play {
            id: id.into(),
            pcm,
            rate: 16_000,
            volume: 1.0,
        })
    };
    let played = |id: &str| encode(&VoiceUp::Played { id: id.into() });
    let stop = |id: &str| {
        encode(&VoiceDown::Stop {
            id: Some(id.into()),
        })
    };

    // At the limits: taken.
    assert!(parse_up(&audio(pcm(VOICE_PCM_MAX))).is_some());
    assert!(parse_down(&play("u-1", pcm(VOICE_PCM_MAX))).is_some());
    let longest = "a".repeat(64);
    assert!(parse_up(&played(&longest)).is_some());
    assert!(parse_down(&stop("Ab-9")).is_some());

    // Over them: refused.
    assert_eq!(parse_up(&audio(pcm(VOICE_PCM_MAX + 1))), None);
    assert_eq!(parse_down(&play("u-1", pcm(VOICE_PCM_MAX + 1))), None);
    assert_eq!(parse_up(&audio(pcm(10 * VOICE_PCM_MAX))), None);

    // Not base64: refused.
    assert_eq!(parse_up(&audio("not base64!".into())), None);
    assert_eq!(parse_down(&play("u-1", "####".into())), None);

    // Ids outside [A-Za-z0-9-]{1,64}: refused, wherever they are.
    let too_long = "a".repeat(65);
    for bad in ["", too_long.as_str(), "a b", "a_b", "é", "a/b", "a\n"] {
        assert_eq!(parse_up(&played(bad)), None, "{bad:?}");
        assert_eq!(parse_down(&stop(bad)), None, "{bad:?}");
        assert_eq!(parse_down(&play(bad, pcm(2))), None, "{bad:?}");
    }

    // Malformed: refused.
    assert_eq!(parse_up("not json"), None);
    assert_eq!(parse_up(r#"{"t":"shout"}"#), None);
    assert_eq!(parse_up(r#"{"t":"audio"}"#), None);
    assert_eq!(parse_down(r#"{"t":"play","id":"u-1"}"#), None);
    assert_eq!(parse_down("{"), None);
}

#[tokio::test]
async fn mac_dials_voice_and_lines_flow() {
    let (hub, mac) = hub_and_device("macos").await;
    let mut accepted = accepting_voice(&hub).await;
    let (mut d, mut hub_end) = dial(&mac, &mut accepted).await;

    let ups = [
        hello(),
        VoiceUp::Audio { pcm: pcm(3_200) },
        VoiceUp::Audio { pcm: pcm(3_199) },
    ];
    for up in &ups {
        d.tx.send(encode(up)).await.unwrap();
    }
    for up in ups {
        assert_eq!(parse_up(&recv(&mut hub_end).await), Some(up), "in order");
    }

    let downs = [
        VoiceDown::Play {
            id: "u-1".into(),
            pcm: pcm(4_800),
            rate: 24_000,
            volume: 0.35,
        },
        VoiceDown::Stop {
            id: Some("u-1".into()),
        },
    ];
    for down in &downs {
        hub_end.tx.send(encode(down)).await.unwrap();
    }
    for down in downs {
        assert_eq!(parse_down(&recv(&mut d).await), Some(down), "in order");
    }
    assert!(!d.closed.is_cancelled() && !hub_end.closed.is_cancelled());
}

#[tokio::test]
async fn phone_may_dial_voice() {
    let (hub, phone) = hub_and_device(PLATFORM_IOS).await;
    let mut accepted = accepting_voice(&hub).await;
    let (d, mut hub_end) = dial(&phone, &mut accepted).await;
    let call = VoiceUp::Call { on: true };
    d.tx.send(encode(&call)).await.unwrap();
    assert_eq!(parse_up(&recv(&mut hub_end).await), Some(call));
}

#[tokio::test]
async fn unpaired_and_revoked_are_refused() {
    let (hub, mac) = hub_and_device("macos").await;
    let mut accepted = accepting_voice(&hub).await;
    assert!(hub.revoke(&DeviceId("d".into())).await.expect("revoke"));
    // The device still trusts the hub; the hub refuses it.
    let dialled = tokio::time::timeout(WAIT, mac.dial_voice(&h()))
        .await
        .expect("dial_voice answers in time");
    assert!(
        matches!(dialled, Err(Error::Refused(_))),
        "{:?}",
        dialled.err()
    );

    // A node with no row for the hub has nothing to dial.
    let (stranger, _store) = start(Role::Limb, KEYCHAIN_LIMB).await;
    let dialled = tokio::time::timeout(WAIT, stranger.dial_voice(&h()))
        .await
        .expect("dial_voice answers in time");
    assert!(
        matches!(dialled, Err(Error::NotPaired)),
        "{:?}",
        dialled.err()
    );
    assert!(accepted.try_recv().is_err(), "on_voice never ran");
}

#[tokio::test]
async fn phone_link_unchanged() {
    let (hub, mac) = hub_and_device("macos").await;
    let mut voices = accepting_voice(&hub).await;
    let (tx, mut phones) = mpsc::unbounded_channel::<(DeviceId, Link)>();
    hub.accept_phones(move |device, link| {
        let _ = tx.send((device, link));
    })
    .await
    .expect("the hub serves phones too");

    // The Mac is no phone, whatever else the hub serves.
    let dialled = tokio::time::timeout(WAIT, mac.dial_hub(&h()))
        .await
        .expect("dial_hub answers in time");
    assert!(
        matches!(dialled, Err(Error::Refused(_))),
        "{:?}",
        dialled.err()
    );
    let (base, secret) = mac.loopback();
    let res = http()
        .post(format!("{base}/bridge/{}{PHONE_PATH}", hub.endpoint().0))
        .bearer_auth(&secret)
        .body("")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
    assert!(res.headers().get("x-alexia-connect-error").is_none());
    assert_eq!(res.text().await.unwrap(), r#"{"error":"not a phone"}"#);
    assert!(phones.try_recv().is_err(), "on_phone never ran");

    // Its voice line is still taken, after the phone operation was added.
    let (d, mut hub_end) = dial(&mac, &mut voices).await;
    d.tx.send(encode(&hello())).await.unwrap();
    assert_eq!(parse_up(&recv(&mut hub_end).await), Some(hello()));
    assert!(
        phones.try_recv().is_err(),
        "a voice line is not a phone line"
    );
}
