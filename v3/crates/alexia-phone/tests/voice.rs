// SPDX-License-Identifier: AGPL-3.0-only
//! (P6-17) The phone's voice link against a real hub node in this process: open, the
//! microphone up, her speech down as events, close, and the ops Swift sends through `call`.
//! The hub side is built as tests/phone.rs and alexia-mesh's tests/voice.rs build it.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use alexia_mesh::link::Link;
use alexia_mesh::node::{Node, NodeConfig};
use alexia_mesh::pair::{pair_uri, parse_pair_uri};
use alexia_mesh::phone::{self as phone_wire, PhoneUp};
use alexia_mesh::voice::{encode, parse_up, VoiceDown, VoiceUp, VOICE_PCM_MAX};
use alexia_mesh::{DeviceId, Hello, Role, KEYCHAIN_HUB};
use alexia_phone::ffi::{call, event_json};
use alexia_phone::{Error, Phone, PhoneConfig, PhoneEvent};
use alexia_store::Store;
use serde_json::{json, Value};
use tokio::sync::mpsc;

/// Generous: a loaded Windows machine dialling over loopback, and a join's own 60 s.
const WAIT: Duration = Duration::from_secs(120);
/// How long "nothing more came" is watched for.
const QUIET: Duration = Duration::from_secs(2);

type Accepted = mpsc::UnboundedReceiver<(DeviceId, Link)>;

async fn hub() -> Arc<Node> {
    let store = Arc::new(Store::open_in_memory().expect("store"));
    let cfg = NodeConfig {
        keychain: KEYCHAIN_HUB.to_string(),
        name: "Studio PC".into(),
        role: Role::Hub,
        ephemeral: true,
        extra_addresses: vec![],
    };
    Node::start(cfg, store).await.expect("the hub starts")
}

async fn phone() -> Arc<Phone> {
    Phone::start(PhoneConfig {
        dir: PathBuf::new(),
        name: "Test iPhone".into(),
        app_version: "1.2.3".into(),
        ephemeral: true,
    })
    .await
    .expect("the phone starts")
}

/// The offer's URI with the hub's loopback address in front: two nodes on one machine.
async fn with_loopback(hub: &Node, uri: &str) -> String {
    let mut p = parse_pair_uri(uri).expect("the offer's URI parses");
    let status = hub.status().await.expect("status");
    let port = status["boundAddresses"]
        .as_array()
        .expect("bound addresses")
        .iter()
        .filter_map(|a| a.as_str()?.parse::<SocketAddr>().ok())
        .find(SocketAddr::is_ipv4)
        .expect("bound on IPv4")
        .port();
    p.addresses
        .insert(0, SocketAddr::from(([127, 0, 0, 1], port)));
    p.addresses.truncate(16);
    pair_uri(&p)
}

/// Pair `phone` with `hub` from the hub's offer.
async fn pair(hub: &Arc<Node>, phone: &Phone) {
    let offer = hub
        .pair_offer(&Hello {
            role: Role::Hub,
            platform: "test".into(),
            app_version: "0.0.0".into(),
            wake: vec![],
        })
        .await
        .expect("offer");
    let uri = with_loopback(hub, &offer.uri).await;
    let waiting = {
        let hub = hub.clone();
        tokio::spawn(async move { hub.pair_wait(&offer).await })
    };
    tokio::time::timeout(WAIT, phone.pair(&uri))
        .await
        .expect("the join settles in time")
        .expect("the phone pairs");
    tokio::time::timeout(WAIT, waiting)
        .await
        .expect("the wait settles in time")
        .unwrap()
        .expect("the hub pairs");
}

/// The hub accepting voice lines; each accepted link arrives on the returned channel.
async fn accepting_voice(hub: &Arc<Node>) -> Accepted {
    let (tx, rx) = mpsc::unbounded_channel();
    hub.accept_voice(move |device, link| {
        let _ = tx.send((device, link));
    })
    .await
    .expect("the hub serves voice");
    rx
}

/// A paired phone and a hub accepting its voice lines.
async fn paired() -> (Arc<Node>, Arc<Phone>, Accepted) {
    let hub = hub().await;
    let phone = phone().await;
    pair(&hub, &phone).await;
    let accepted = accepting_voice(&hub).await;
    (hub, phone, accepted)
}

/// Open the phone's voice link and return the hub's end, its hello and `call on` read off.
async fn opened(phone: &Phone, accepted: &mut Accepted) -> Link {
    tokio::time::timeout(WAIT, phone.voice_open())
        .await
        .expect("voice_open answers in time")
        .expect("voice_open succeeds");
    let (_, mut h) = tokio::time::timeout(WAIT, accepted.recv())
        .await
        .expect("the hub gets the voice link in time")
        .expect("a link");
    recv(&mut h).await; // hello
    recv(&mut h).await; // call on
    h
}

async fn recv(link: &mut Link) -> String {
    tokio::time::timeout(WAIT, link.rx.recv())
        .await
        .expect("a line in time")
        .expect("the link is open")
}

async fn recv_up(link: &mut Link) -> VoiceUp {
    let line = recv(link).await;
    parse_up(&line).unwrap_or_else(|| panic!("a voice line: {line}"))
}

/// `n` × 3 zero bytes as base64.
fn pcm(n: usize) -> String {
    "AAAA".repeat(n)
}

fn play() -> VoiceDown {
    VoiceDown::Play {
        id: "u-1".into(),
        pcm: pcm(1_600),
        rate: 24_000,
        volume: 0.5,
    }
}

fn bad(result: alexia_phone::Result<()>) -> String {
    match result {
        Err(Error::Bad(sentence)) => sentence,
        other => panic!("a sentence: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn open_sends_hello_and_call_on() {
    let (hub, phone, mut accepted) = paired().await;
    tokio::time::timeout(WAIT, phone.voice_open())
        .await
        .expect("voice_open answers in time")
        .expect("voice_open succeeds");
    let (_, mut h) = tokio::time::timeout(WAIT, accepted.recv())
        .await
        .expect("the hub gets the voice link in time")
        .expect("a link");
    let first = recv(&mut h).await;
    assert_eq!(
        first, r#"{"t":"hello","mic":true,"speaker":true,"appVersion":"1.2.3"}"#,
        "the first line is the hello"
    );
    assert_eq!(recv_up(&mut h).await, VoiceUp::Call { on: true });

    // A second open while one is open does nothing.
    tokio::time::timeout(WAIT, phone.voice_open())
        .await
        .expect("voice_open answers in time")
        .expect("a second open is Ok");
    assert!(
        tokio::time::timeout(QUIET, accepted.recv()).await.is_err(),
        "no second voice link"
    );
    assert!(
        tokio::time::timeout(QUIET, h.rx.recv()).await.is_err(),
        "no second hello on the first link"
    );

    phone.stop().await;
    hub.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn audio_reaches_the_hub() {
    let (hub, phone, mut accepted) = paired().await;
    let mut h = opened(&phone, &mut accepted).await;

    // ~100 ms of 16 kHz mono i16: 3,200 bytes.
    let chunks = [pcm(1_067), pcm(1_066)];
    for chunk in &chunks {
        phone.voice_audio(chunk).await.expect("audio is sent");
    }
    for chunk in chunks {
        assert_eq!(
            recv_up(&mut h).await,
            VoiceUp::Audio { pcm: chunk },
            "in order"
        );
    }

    // Over the wire's limit, or not base64: a sentence, and nothing reaches the hub.
    let too_big = pcm(VOICE_PCM_MAX / 3 + 1);
    assert!(!bad(phone.voice_audio(&too_big).await).is_empty());
    assert!(!bad(phone.voice_audio("not base64!").await).is_empty());
    phone.voice_audio(&pcm(1)).await.expect("audio is sent");
    assert_eq!(
        recv_up(&mut h).await,
        VoiceUp::Audio { pcm: pcm(1) },
        "the refused lines never left"
    );

    phone.stop().await;
    hub.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn play_arrives_as_a_voice_event() {
    let (hub, phone, mut accepted) = paired().await;
    let mut h = opened(&phone, &mut accepted).await;

    h.tx.send("not a VoiceDown".into()).await.unwrap();
    h.tx.send(encode(&play())).await.unwrap();
    let state = VoiceDown::State {
        listening: true,
        speaking: true,
    };
    h.tx.send(encode(&state)).await.unwrap();
    assert_eq!(
        phone.next(WAIT).await,
        Some(PhoneEvent::Voice(play())),
        "the line that is not a VoiceDown was dropped"
    );
    assert_eq!(phone.next(WAIT).await, Some(PhoneEvent::Voice(state)));

    // Swift played it: the hub hears so.
    phone.voice_played("u-1").await.expect("played is sent");
    assert_eq!(recv_up(&mut h).await, VoiceUp::Played { id: "u-1".into() });
    assert!(!bad(phone.voice_played("not an id!").await).is_empty());

    phone.stop().await;
    hub.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn close_sends_call_off_then_voice_closed() {
    let (hub, phone, mut accepted) = paired().await;
    let mut h = opened(&phone, &mut accepted).await;

    tokio::time::timeout(WAIT, phone.voice_close())
        .await
        .expect("voice_close answers in time");
    assert_eq!(recv_up(&mut h).await, VoiceUp::Call { on: false });
    assert_eq!(phone.next(WAIT).await, Some(PhoneEvent::VoiceClosed));
    assert_eq!(phone.next(QUIET).await, None, "one VoiceClosed per link");
    assert!(!bad(phone.voice_audio(&pcm(1)).await).is_empty());
    // Closing with nothing open is fine.
    tokio::time::timeout(WAIT, phone.voice_close())
        .await
        .expect("voice_close answers in time");

    // The hub ending the link is one VoiceClosed too, and a new open works after it.
    let h = opened(&phone, &mut accepted).await;
    drop(h);
    assert_eq!(phone.next(WAIT).await, Some(PhoneEvent::VoiceClosed));
    assert_eq!(phone.next(QUIET).await, None, "one VoiceClosed per link");
    assert!(!bad(phone.voice_audio(&pcm(1)).await).is_empty());
    let mut h = opened(&phone, &mut accepted).await;
    phone.voice_audio(&pcm(1)).await.expect("audio is sent");
    assert_eq!(recv_up(&mut h).await, VoiceUp::Audio { pcm: pcm(1) });

    phone.stop().await;
    hub.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn audio_without_open_is_a_sentence() {
    let phone = phone().await;
    let sentence = bad(phone.voice_audio(&pcm(1)).await);
    assert_eq!(sentence, "No call is open with your PC.");
    assert_eq!(bad(phone.voice_played("u-1").await), sentence);

    // Unpaired: opening is NotPaired, as `connect`.
    let open = phone.voice_open().await;
    assert!(matches!(open, Err(Error::NotPaired)), "{open:?}");
    assert_eq!(bad(phone.voice_audio(&pcm(1)).await), sentence);
    assert_eq!(phone.next(Duration::from_millis(200)).await, None);

    phone.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn phone_link_and_voice_link_independent() {
    let (hub, phone, mut voices) = paired().await;
    let (tx, mut phones) = mpsc::unbounded_channel::<(DeviceId, Link)>();
    hub.accept_phones(move |device, link| {
        let _ = tx.send((device, link));
    })
    .await
    .expect("the hub serves phones");

    // The voice link alone.
    let mut v = opened(&phone, &mut voices).await;
    assert!(!phone.connected(), "opening voice is not connecting");
    assert!(phones.try_recv().is_err(), "no phone link was dialled");

    // The phone link next to it; closing the voice link leaves the phone link up.
    tokio::time::timeout(WAIT, phone.connect(0, 0))
        .await
        .expect("connect answers in time")
        .expect("connect succeeds");
    let (_, mut p) = tokio::time::timeout(WAIT, phones.recv())
        .await
        .expect("the hub gets the phone in time")
        .expect("a link");
    recv(&mut p).await; // the phone link's hello
    tokio::time::timeout(WAIT, phone.voice_close())
        .await
        .expect("voice_close answers in time");
    assert_eq!(recv_up(&mut v).await, VoiceUp::Call { on: false });
    assert_eq!(phone.next(WAIT).await, Some(PhoneEvent::VoiceClosed));
    assert!(phone.connected(), "the phone link is still up");
    phone.send(&PhoneUp::Stop).await.expect("send");
    assert_eq!(
        phone_wire::parse_up(&recv(&mut p).await),
        Some(PhoneUp::Stop)
    );

    // Voice again; the phone link ending leaves the voice link up.
    let mut v = opened(&phone, &mut voices).await;
    phone.disconnect().await;
    assert_eq!(phone.next(WAIT).await, Some(PhoneEvent::Closed));
    phone.voice_audio(&pcm(2)).await.expect("audio is sent");
    assert_eq!(recv_up(&mut v).await, VoiceUp::Audio { pcm: pcm(2) });
    assert_eq!(
        phone.next(QUIET).await,
        None,
        "no VoiceClosed from the phone link's end"
    );

    phone.stop().await;
    hub.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ffi_ops_round_trip() {
    let (hub, phone, mut accepted) = paired().await;

    // Before any call: a sentence.
    let early = call(&phone, &json!({ "op": "voice.audio", "pcm": pcm(1) })).await;
    assert!(matches!(early, Err(Error::Bad(_))), "{early:?}");

    assert_eq!(
        call(&phone, &json!({ "op": "voice.open" }))
            .await
            .expect("voice.open"),
        json!({})
    );
    let (_, mut h) = tokio::time::timeout(WAIT, accepted.recv())
        .await
        .expect("the hub gets the voice link in time")
        .expect("a link");
    assert!(matches!(recv_up(&mut h).await, VoiceUp::Hello { .. }));
    assert_eq!(recv_up(&mut h).await, VoiceUp::Call { on: true });

    assert_eq!(
        call(&phone, &json!({ "op": "voice.audio", "pcm": pcm(3) }))
            .await
            .expect("voice.audio"),
        json!({})
    );
    assert_eq!(recv_up(&mut h).await, VoiceUp::Audio { pcm: pcm(3) });
    for refused in [
        json!({ "op": "voice.audio" }),
        json!({ "op": "voice.audio", "pcm": pcm(VOICE_PCM_MAX / 3 + 1) }),
        json!({ "op": "voice.played" }),
        json!({ "op": "voice.played", "id": "no spaces allowed" }),
    ] {
        let answer = call(&phone, &refused).await;
        assert!(
            matches!(&answer, Err(Error::Bad(s)) if !s.is_empty()),
            "{refused}: {answer:?}"
        );
    }

    // Her speech comes out of `next` wrapped, so its tag never meets a PhoneDown's.
    h.tx.send(encode(&play())).await.unwrap();
    let event = phone.next(WAIT).await.expect("an event");
    let wrapped: Value = serde_json::from_str(&event_json(event)).unwrap();
    assert_eq!(
        wrapped,
        json!({
            "t": "speech",
            "line": { "t": "play", "id": "u-1", "pcm": pcm(1_600), "rate": 24_000, "volume": 0.5 }
        })
    );
    assert_eq!(
        call(&phone, &json!({ "op": "voice.played", "id": "u-1" }))
            .await
            .expect("voice.played"),
        json!({})
    );
    assert_eq!(recv_up(&mut h).await, VoiceUp::Played { id: "u-1".into() });

    assert_eq!(
        call(&phone, &json!({ "op": "voice.close" }))
            .await
            .expect("voice.close"),
        json!({})
    );
    assert_eq!(recv_up(&mut h).await, VoiceUp::Call { on: false });
    let event = phone.next(WAIT).await.expect("an event");
    let closed: Value = serde_json::from_str(&event_json(event)).unwrap();
    assert_eq!(closed, json!({ "t": "speechClosed" }));
    assert_eq!(
        call(&phone, &json!({ "op": "voice.close" }))
            .await
            .expect("closing twice is Ok"),
        json!({})
    );

    // The phone link's own encodings are unchanged.
    let closed: Value = serde_json::from_str(&event_json(PhoneEvent::Closed)).unwrap();
    assert_eq!(closed, json!({ "t": "closed" }));

    phone.stop().await;
    hub.close().await;
}
