// SPDX-License-Identifier: AGPL-3.0-only
//! (P5-06) The phone's core against a real hub node in this process: pairing from the offer's
//! URI, the phone link both ways, and the C ABI. The hub side is built as alexia-mesh's own
//! tests/pair.rs and tests/phone.rs build it.

use std::ffi::{c_char, CStr, CString};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::ptr;
use std::sync::Arc;
use std::time::Duration;

use alexia_mesh::link::Link;
use alexia_mesh::node::{Node, NodeConfig};
use alexia_mesh::pair::{pair_uri, parse_pair_uri};
use alexia_mesh::phone::{encode, parse_up, PhoneDown, PhoneUp};
use alexia_mesh::{DeviceId, Hello, Role, KEYCHAIN_HUB, PLATFORM_IOS};
use alexia_phone::{Error, Phone, PhoneConfig, PhoneEvent};
use alexia_store::{DeviceRow, Store};
use serde_json::Value;
use tokio::sync::mpsc;

/// Generous: a loaded Windows machine dialling over loopback, and a join's own 60 s.
const WAIT: Duration = Duration::from_secs(120);

async fn hub(name: &str) -> Arc<Node> {
    let store = Arc::new(Store::open_in_memory().expect("store"));
    let cfg = NodeConfig {
        keychain: KEYCHAIN_HUB.to_string(),
        name: name.into(),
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

/// Pair `phone` with `hub` from the hub's offer. Returns (the hub's row on the phone, the
/// phone's row on the hub).
async fn pair(hub: &Arc<Node>, phone: &Phone) -> (DeviceRow, DeviceRow) {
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
    let hub_row = tokio::time::timeout(WAIT, phone.pair(&uri))
        .await
        .expect("the join settles in time")
        .expect("the phone pairs");
    let phone_row = tokio::time::timeout(WAIT, waiting)
        .await
        .expect("the wait settles in time")
        .unwrap()
        .expect("the hub pairs");
    (hub_row, phone_row)
}

/// The hub accepting phones; each accepted link arrives on the returned channel.
async fn accepting_phones(hub: &Arc<Node>) -> mpsc::UnboundedReceiver<(DeviceId, Link)> {
    let (tx, rx) = mpsc::unbounded_channel();
    hub.accept_phones(move |device, link| {
        let _ = tx.send((device, link));
    })
    .await
    .expect("the hub serves phones");
    rx
}

/// Connect `phone` and return the hub's end of the link, as `on_phone` handed it over.
async fn connected(
    phone: &Phone,
    accepted: &mut mpsc::UnboundedReceiver<(DeviceId, Link)>,
) -> (DeviceId, Link) {
    tokio::time::timeout(WAIT, phone.connect(0, 0))
        .await
        .expect("connect answers in time")
        .expect("connect succeeds");
    tokio::time::timeout(WAIT, accepted.recv())
        .await
        .expect("the hub gets the phone in time")
        .expect("a link")
}

async fn recv(link: &mut Link) -> String {
    tokio::time::timeout(WAIT, link.rx.recv())
        .await
        .expect("a line in time")
        .expect("the link is open")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairs_from_the_qr_text_and_connects() {
    let hub = hub("Studio PC").await;
    let phone = phone().await;
    assert!(phone.hub().unwrap().is_none());

    let (hub_row, phone_row) = pair(&hub, &phone).await;
    assert_eq!(hub_row.role, "hub");
    assert_eq!(hub_row.name, "Studio PC");
    assert_eq!(hub_row.endpoint, hub.endpoint().0);
    assert_eq!(phone.hub().unwrap().map(|h| h.id), Some(hub_row.id));
    assert_eq!(phone_row.role, "limb");
    assert_eq!(phone_row.platform, PLATFORM_IOS);
    assert_eq!(phone_row.name, "Test iPhone");

    let mut accepted = accepting_phones(&hub).await;
    let (from, mut h) = connected(&phone, &mut accepted).await;
    assert_eq!(from, DeviceId(phone_row.id));
    assert!(phone.connected());
    let first = recv(&mut h).await;
    assert!(
        first.starts_with(r#"{"t":"hello","after":0,"#),
        "the first line is the Hello: {first}"
    );
    assert_eq!(
        parse_up(&first),
        Some(PhoneUp::Hello {
            after: 0,
            notices_since: 0,
            app_version: "1.2.3".into(),
        })
    );

    // The phone's lines reach the hub; the hub's reach the phone as events.
    phone.send(&PhoneUp::Stop).await.expect("send");
    assert_eq!(parse_up(&recv(&mut h).await), Some(PhoneUp::Stop));
    h.tx.send("not a PhoneDown".into()).await.unwrap();
    let took = PhoneDown::Took { id: "u-1".into() };
    h.tx.send(encode(&took)).await.unwrap();
    assert_eq!(
        phone.next(WAIT).await,
        Some(PhoneEvent::Down(took)),
        "the line that is not a PhoneDown was dropped"
    );

    phone.stop().await;
    hub.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn closed_is_an_event() {
    let hub = hub("Studio PC").await;
    let phone = phone().await;
    pair(&hub, &phone).await;
    let mut accepted = accepting_phones(&hub).await;
    let (_, mut h) = connected(&phone, &mut accepted).await;
    recv(&mut h).await; // the Hello

    drop(h);
    assert_eq!(phone.next(WAIT).await, Some(PhoneEvent::Closed));
    assert!(!phone.connected());
    let sent = phone.send(&PhoneUp::Stop).await;
    assert!(matches!(sent, Err(Error::NotConnected)), "{sent:?}");
    assert_eq!(
        phone.next(Duration::from_millis(200)).await,
        None,
        "one Closed per link"
    );

    phone.stop().await;
    hub.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairing_again_replaces_the_hub() {
    let first = hub("Studio PC").await;
    let second = hub("Office PC").await;
    let phone = phone().await;

    let (first_row, _) = pair(&first, &phone).await;
    assert_eq!(
        phone.hub().unwrap().map(|h| h.id),
        Some(first_row.id.clone())
    );
    let (second_row, _) = pair(&second, &phone).await;
    assert_ne!(second_row.id, first_row.id);
    assert_eq!(second_row.endpoint, second.endpoint().0);

    let now = phone.hub().unwrap().expect("a hub");
    assert_eq!(now.id, second_row.id);
    assert_eq!(now.endpoint, second.endpoint().0);
    let old = phone
        .store()
        .device(&first_row.id)
        .unwrap()
        .expect("the first hub's row is kept");
    assert!(
        old.revoked_at.is_some(),
        "the first hub is revoked: {old:?}"
    );
    let hubs: Vec<String> = phone
        .store()
        .devices()
        .unwrap()
        .into_iter()
        .filter(|d| d.role == "hub")
        .map(|d| d.id)
        .collect();
    assert_eq!(hubs, vec![second_row.id]);

    phone.stop().await;
    first.close().await;
    second.close().await;
}

/// Each answer string, read and freed.
#[allow(unsafe_code)]
fn take(s: *mut c_char) -> Option<Value> {
    if s.is_null() {
        return None;
    }
    // SAFETY: a string the library just handed out, freed exactly once, here.
    let text = unsafe { CStr::from_ptr(s) }.to_str().unwrap().to_string();
    unsafe { alexia_phone::ffi::alexia_phone_free_string(s) };
    Some(serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}")))
}

/// The C ABI as Swift sees it. A plain `#[test]`: the handle brings its own runtime.
#[test]
#[allow(unsafe_code)]
fn ffi_round_trip() {
    use alexia_phone::ffi::{
        alexia_phone_call, alexia_phone_next, alexia_phone_start, alexia_phone_stop, AlexiaPhone,
    };

    let call = |phone: *mut AlexiaPhone, request: &str| {
        let request = CString::new(request).unwrap();
        // SAFETY: a live handle and a NUL-terminated request.
        take(unsafe { alexia_phone_call(phone, request.as_ptr()) }).expect("an answer")
    };

    // Settings it can't read: null, with a sentence.
    let bad = CString::new("{").unwrap();
    let mut error: *mut c_char = ptr::null_mut();
    // SAFETY: a NUL-terminated config and a writable error slot.
    let none = unsafe { alexia_phone_start(bad.as_ptr(), &mut error) };
    assert!(none.is_null());
    let sentence = {
        assert!(!error.is_null(), "an error sentence");
        // SAFETY: the sentence the library just wrote, freed once.
        let s = unsafe { CStr::from_ptr(error) }
            .to_str()
            .unwrap()
            .to_string();
        unsafe { alexia_phone::ffi::alexia_phone_free_string(error) };
        s
    };
    assert!(!sentence.is_empty());

    let config =
        CString::new(r#"{"dir":"","name":"Test iPhone","appVersion":"1.2.3","ephemeral":true}"#)
            .unwrap();
    let mut error: *mut c_char = ptr::null_mut();
    // SAFETY: as above.
    let phone = unsafe { alexia_phone_start(config.as_ptr(), &mut error) };
    assert!(!phone.is_null(), "the phone starts: {:?}", take(error));
    assert!(error.is_null());

    let status = call(phone, r#"{"op":"status"}"#);
    assert_eq!(status["ok"]["paired"], false, "{status}");
    assert_eq!(status["ok"]["hub"], Value::Null, "{status}");
    assert_eq!(status["ok"]["connected"], false, "{status}");

    let unknown = call(phone, r#"{"op":"dance"}"#);
    assert!(unknown["error"].is_string(), "{unknown}");
    let not_json = call(phone, "not json");
    assert!(not_json["error"].is_string(), "{not_json}");
    let unpaired = call(phone, r#"{"op":"connect","after":0,"noticesSince":0}"#);
    assert_eq!(
        unpaired["error"], "This iPhone isn't paired with your PC yet.",
        "{unpaired}"
    );
    let offline = call(phone, r#"{"op":"send","up":{"t":"stop"}}"#);
    assert_eq!(
        offline["error"], "Not connected to your PC right now.",
        "{offline}"
    );
    assert_eq!(
        call(phone, r#"{"op":"disconnect"}"#)["ok"],
        serde_json::json!({})
    );

    // SAFETY: a live handle; a null request is an error answer, never a dereference.
    let null_request = take(unsafe { alexia_phone_call(phone, ptr::null()) }).expect("an answer");
    assert!(null_request["error"].is_string(), "{null_request}");
    // SAFETY: a null handle is an error answer too.
    let null_phone =
        take(unsafe { alexia_phone_call(ptr::null_mut(), ptr::null()) }).expect("an answer");
    assert!(null_phone["error"].is_string(), "{null_phone}");

    // SAFETY: a live handle.
    assert_eq!(
        take(unsafe { alexia_phone_next(phone, 10) }),
        None,
        "nothing came"
    );

    // SAFETY: a live handle, not used again.
    unsafe { alexia_phone_stop(phone) };
    // SAFETY: null does nothing.
    unsafe { alexia_phone_stop(ptr::null_mut()) };
}
