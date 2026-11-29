// SPDX-License-Identifier: AGPL-3.0-only
//! (P6-15) The limb's voice against a real hub node over the voice link, with a fake mic and a
//! fake speaker (no sound device) and a fake idle clock. Nodes are ephemeral and in one process,
//! as in alexia-mesh's tests/voice.rs. Timings are short for the voice, generous for the waits.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alexia_mesh::link::Link;
use alexia_mesh::node::{Node, NodeConfig};
use alexia_mesh::presence::{Idle, WINDOW_MS};
use alexia_mesh::voice::{encode, parse_up, VoiceDown, VoiceUp};
use alexia_mesh::{DeviceId, MeshEvent, Reach, Role, KEYCHAIN_HUB, KEYCHAIN_LIMB};
use alexia_store::{DeviceRow, Store};
use alexia_voice::pcm;
use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;

// The binary's module, compiled into this test (a bin crate has no library to import).
#[allow(dead_code)]
#[path = "../src/voice.rs"]
mod voice;

use voice::{LimbVoice, Out, Seams, Timing};

/// Generous: a loaded Windows machine dialling over loopback.
const WAIT: Duration = Duration::from_secs(60);

fn idle(idle_ms: u64, locked: bool) -> Option<Idle> {
    Some(Idle { idle_ms, locked })
}

#[test]
fn want_table() {
    let used = idle(1_000, false);
    assert!(voice::want(true, used, Reach::Direct), "in use and direct");
    assert!(!voice::want(false, used, Reach::Direct), "switched off");
    assert!(
        !voice::want(true, idle(1_000, true), Reach::Direct),
        "locked"
    );
    assert!(
        !voice::want(true, idle(WINDOW_MS, false), Reach::Direct),
        "idle for the whole window"
    );
    assert!(voice::want(true, idle(WINDOW_MS - 1, false), Reach::Direct));
    assert!(!voice::want(true, used, Reach::Relayed), "relayed");
    assert!(!voice::want(true, used, Reach::Offline), "offline");
    assert!(!voice::want(true, None, Reach::Direct), "unknown idle");
}

// ---- the fakes ----

type Play = (String, usize, u32, f32);

/// The speaker: records what it is told, and reports an id finished at once.
struct Rec {
    plays: Mutex<Vec<Play>>,
    stops: Mutex<Vec<Option<String>>>,
    done: mpsc::UnboundedSender<String>,
}

impl Out for Rec {
    fn play(&self, id: &str, pcm: &[i16], rate: u32, volume: f32) {
        self.plays
            .lock()
            .unwrap()
            .push((id.to_string(), pcm.len(), rate, volume));
        let _ = self.done.send(id.to_string());
    }
    fn stop(&self, id: Option<&str>) {
        self.stops.lock().unwrap().push(id.map(str::to_string));
    }
}

/// Sets its flag when the mic is dropped.
struct Guard(Arc<AtomicBool>);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

struct Fake {
    idle: Mutex<Option<Idle>>,
    mic: Mutex<Option<mpsc::Receiver<Vec<i16>>>>,
    mic_opens: AtomicUsize,
    mic_dropped: Arc<AtomicBool>,
    rec: Arc<Rec>,
    done: Mutex<Option<mpsc::UnboundedReceiver<String>>>,
}

#[async_trait]
impl Seams for Fake {
    async fn idle(&self) -> Option<Idle> {
        *self.idle.lock().unwrap()
    }
    async fn reach(&self, _hub: &DeviceId) -> Reach {
        Reach::Direct
    }
    fn open_mic(
        &self,
        _name: Option<&str>,
    ) -> Result<(Box<dyn Send>, mpsc::Receiver<Vec<i16>>), String> {
        self.mic_opens.fetch_add(1, Ordering::SeqCst);
        let rx = self
            .mic
            .lock()
            .unwrap()
            .take()
            .ok_or("the mic is taken".to_string())?;
        Ok((Box::new(Guard(self.mic_dropped.clone())), rx))
    }
    fn open_speaker(
        &self,
        _name: Option<&str>,
    ) -> Result<(Arc<dyn Out>, mpsc::UnboundedReceiver<String>), String> {
        let done = self
            .done
            .lock()
            .unwrap()
            .take()
            .ok_or("the speaker is taken".to_string())?;
        Ok((self.rec.clone(), done))
    }
}

fn fake() -> (Arc<Fake>, mpsc::Sender<Vec<i16>>) {
    let (mic_tx, mic_rx) = mpsc::channel(64);
    let (done_tx, done_rx) = mpsc::unbounded_channel();
    let fake = Fake {
        idle: Mutex::new(idle(0, false)),
        mic: Mutex::new(Some(mic_rx)),
        mic_opens: AtomicUsize::new(0),
        mic_dropped: Arc::new(AtomicBool::new(false)),
        rec: Arc::new(Rec {
            plays: Mutex::default(),
            stops: Mutex::default(),
            done: done_tx,
        }),
        done: Mutex::new(Some(done_rx)),
    };
    (Arc::new(fake), mic_tx)
}

fn timing() -> Timing {
    Timing {
        tick: Duration::from_millis(50),
        backoff_min: Duration::from_millis(200),
        backoff_max: Duration::from_millis(400),
    }
}

// ---- two nodes ----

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

fn row(id: &str, endpoint: &str, role: &str, hints: Value) -> DeviceRow {
    DeviceRow {
        id: id.into(),
        name: id.into(),
        endpoint: endpoint.into(),
        role: role.into(),
        platform: "test".into(),
        hello: json!({}),
        hints,
        paired_at: alexia_store::now_ms(),
        last_seen: None,
        revoked_at: None,
    }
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
                Ok(MeshEvent::Online { device: d, .. }) if d.0 == device => return,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("events ended: {e}"),
            }
        }
    })
    .await
    .expect("the device comes online in time")
}

fn h() -> DeviceId {
    DeviceId("h".into())
}

/// A hub (knows the device as "d") and a limb (knows the hub as "h"), connected; the limb's store.
async fn hub_and_limb() -> (Arc<Node>, Arc<Node>, Arc<Store>) {
    let (hub, hub_store) = start(Role::Hub, KEYCHAIN_HUB).await;
    let (limb, limb_store) = start(Role::Limb, KEYCHAIN_LIMB).await;
    let limb_hints = loopback_hints(&limb).await;
    let hub_hints = loopback_hints(&hub).await;
    hub_store
        .device_put(&row("d", &limb.endpoint().0, "limb", limb_hints))
        .unwrap();
    limb_store
        .device_put(&row("h", &hub.endpoint().0, "hub", hub_hints))
        .unwrap();
    hub.sync_allowlist().await.unwrap();
    limb.sync_allowlist().await.unwrap();
    let (mut hub_rx, mut limb_rx) = (hub.events(), limb.events());
    limb.connect(&h()).await.expect("connects");
    wait_online(&mut hub_rx, "d").await;
    wait_online(&mut limb_rx, "h").await;
    (hub, limb, limb_store)
}

type Accepted = mpsc::UnboundedReceiver<(DeviceId, Link)>;

async fn accepting_voice(hub: &Arc<Node>) -> Accepted {
    let (tx, rx) = mpsc::unbounded_channel();
    hub.accept_voice(move |device, link| {
        let _ = tx.send((device, link));
    })
    .await
    .expect("the hub serves voice");
    rx
}

async fn recv_up(link: &mut Link) -> VoiceUp {
    let line = tokio::time::timeout(WAIT, link.rx.recv())
        .await
        .expect("a line in time")
        .expect("the link is open");
    parse_up(&line).expect("a voice line")
}

async fn send_down(link: &Link, down: &VoiceDown) {
    link.tx.send(encode(down)).await.expect("the link is open");
}

/// Everything running: the hub's end of the link, after the limb's hello.
struct Day {
    fake: Arc<Fake>,
    mic: mpsc::Sender<Vec<i16>>,
    hub_end: Link,
    cancel: CancellationToken,
    run: tokio::task::JoinHandle<()>,
    // Kept alive: dropping a node closes its mesh.
    _hub: Arc<Node>,
    _limb: Arc<Node>,
}

async fn day() -> Day {
    let (hub, limb, store) = hub_and_limb().await;
    let mut accepted = accepting_voice(&hub).await;
    let (fake, mic) = fake();
    let cancel = CancellationToken::new();
    let voice = LimbVoice::with_seams(limb.clone(), h(), store, fake.clone(), timing());
    let run = tokio::spawn(voice.run(cancel.clone()));
    let (from, mut hub_end) = tokio::time::timeout(WAIT, accepted.recv())
        .await
        .expect("the limb dials in time")
        .expect("a link");
    assert_eq!(from, DeviceId("d".into()));
    match recv_up(&mut hub_end).await {
        VoiceUp::Hello {
            mic, speaker: s, ..
        } => assert!(mic && s, "hello offers the mic and the speaker"),
        other => panic!("the first line is hello, got {other:?}"),
    }
    Day {
        fake,
        mic,
        hub_end,
        cancel,
        run,
        _hub: hub,
        _limb: limb,
    }
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    tokio::time::timeout(WAIT, async {
        while !ok() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

async fn finish(mut d: Day) {
    d.cancel.cancel();
    tokio::time::timeout(WAIT, d.run)
        .await
        .expect("run ends after cancel")
        .unwrap();
    // The link closes with it.
    tokio::time::timeout(WAIT, async { while d.hub_end.rx.recv().await.is_some() {} })
        .await
        .expect("the hub's end closes");
}

// ---- tests ----

#[tokio::test]
async fn streams_audio_after_hello() {
    let mut d = day().await;
    // Five 20 ms frames make one 100 ms `audio` line.
    for _ in 0..5 {
        d.mic.send(vec![1_000i16; 320]).await.unwrap();
    }
    match recv_up(&mut d.hub_end).await {
        VoiceUp::Audio { pcm: data } => {
            assert_eq!(pcm::decode(&data).expect("pcm").len(), 1_600);
        }
        other => panic!("audio expected, got {other:?}"),
    }
    finish(d).await;
}

#[tokio::test]
async fn plays_and_reports_played() {
    let mut d = day().await;
    let sound = pcm::encode(&vec![500i16; 1_600]);
    send_down(
        &d.hub_end,
        &VoiceDown::Play {
            id: "u-1".into(),
            pcm: sound,
            rate: 16_000,
            volume: 0.5,
        },
    )
    .await;
    assert_eq!(
        recv_up(&mut d.hub_end).await,
        VoiceUp::Played { id: "u-1".into() }
    );
    let plays = d.fake.rec.plays.lock().unwrap().clone();
    assert_eq!(plays, vec![("u-1".to_string(), 1_600, 16_000, 0.5)]);
    finish(d).await;
}

#[tokio::test]
async fn stop_stops() {
    let d = day().await;
    send_down(
        &d.hub_end,
        &VoiceDown::Stop {
            id: Some("u-7".into()),
        },
    )
    .await;
    let rec = d.fake.rec.clone();
    until("the speaker to be stopped", || {
        rec.stops.lock().unwrap().contains(&Some("u-7".to_string()))
    })
    .await;
    finish(d).await;
}

#[tokio::test]
async fn stops_when_locked() {
    let mut d = day().await;
    *d.fake.idle.lock().unwrap() = idle(0, true);
    // The limb closes the link: the hub's end runs dry.
    tokio::time::timeout(WAIT, async { while d.hub_end.rx.recv().await.is_some() {} })
        .await
        .expect("the link closes once the Mac is locked");
    let dropped = d.fake.mic_dropped.clone();
    until("the mic to be closed", || dropped.load(Ordering::SeqCst)).await;
    finish(d).await;
}

#[tokio::test]
async fn backs_off_on_failure() {
    // A hub that serves no voice: every dial is refused.
    let (hub, limb, store) = hub_and_limb().await;
    let (fake, _mic) = fake();
    let cancel = CancellationToken::new();
    let voice = LimbVoice::with_seams(limb.clone(), h(), store, fake.clone(), timing());
    let dials = voice.dials();
    let run = tokio::spawn(voice.run(cancel.clone()));
    until("two dials", || dials.load(Ordering::SeqCst) >= 2).await;
    let before = dials.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    let after = dials.load(Ordering::SeqCst);
    // The waits are at least 200, 400, 400 ms: at most 3 more dials in 1.2 s (a tick of 50 ms
    // without a back-off would make about 24).
    assert!(after - before <= 4, "dialled {} more times", after - before);
    assert_eq!(
        fake.mic_opens.load(Ordering::SeqCst),
        0,
        "a refused dial never opens the microphone"
    );
    cancel.cancel();
    tokio::time::timeout(WAIT, run)
        .await
        .expect("run ends after cancel")
        .unwrap();
    drop(hub);
}
