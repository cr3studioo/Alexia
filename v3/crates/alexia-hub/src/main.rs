// SPDX-License-Identifier: AGPL-3.0-only
//! Wires everything together on the Windows PC; CLI. The Agent is the brain (P2-38).
//!
//! The hub never names a plugin: ids come from manifests at runtime.

mod bridges;
mod call;
mod carry;
mod devices;
mod face;
mod fallback;
mod first_run;
mod kill;
mod latency;
mod listen;
mod media;
mod orb;
mod phone;
mod phone_feed;
mod proactive;
mod speech;
mod watchdog;

use std::error::Error;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use alexia_api::{Api, ApiParts};
use alexia_core::agent::{Agent, AgentParts};
use alexia_core::catalog::Catalog;
use alexia_core::chat::{Caps, FastChat};
use alexia_core::checker::Checker;
use alexia_core::commands::{self, QuickNotes};
use alexia_core::gpu::{self, GpuEvent};
use alexia_core::helpers::Helpers;
use alexia_core::lane::Lanes;
use alexia_core::local::{LocalJobs, Runtime};
use alexia_core::permissions;
use alexia_core::prompt::Skills;
use alexia_core::router::Router;
use alexia_core::subscription::{Cli, SubscriptionCli};
use alexia_core::tools::{namespaced, McpTooling};
use alexia_core::undo::UndoTool;
use alexia_core::{free, hf, resume, trace, Brain, Budget, Job, Limits, Provider, Urgency};
use alexia_core::{Bus, Event};
use alexia_gateway::{channels, Asker, ChannelSet, Gateway, GatewayConfig};
use alexia_mcp::{EventSink, HostConfig, McpHost, NoUpcalls, PluginId, Timings};
use alexia_scheduler::Scheduler;
use alexia_store::import::{import_v2, import_v2_files};
use alexia_store::{data_dir, now_ms, secrets, Layout, Store};
use proactive::HostSources;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

const USAGE: &str = "usage:
  alexia-hub run                                   start everything; Ctrl+C stops it cleanly
  alexia-hub tools                                 load plugins, print every enabled plugin's tools
  alexia-hub plugins                               print the status of every plugin found
  alexia-hub import-v2 [--files-only] <v2-folder>  import a v2 data folder
  alexia-hub secret set|clear <key>                store (value asked, never shown) or remove a secret
  alexia-hub secret set|clear <plugin>.<key>       the same for a plugin's declared `password` setting
  alexia-hub secret list                           the key names that can be set
  alexia-hub secret import-v2 [--overwrite]        copy v2's secrets on this PC into v3 (v2 untouched)
  alexia-hub pair                                  print the pairing code of each unpaired channel
  alexia-hub latency [--last N] [--html FILE] [--check]  the latency dashboard
  alexia-hub install | uninstall                   start the hub at boot (Windows Task Scheduler)
  alexia-hub activity [--last N] [TEXT]            the audited tool calls, newest first; TEXT filters
  alexia-hub runs [--last N]                       the newest runs
  alexia-hub runs show <id>                        one run, step by step, as text
  alexia-hub approvals                             the questions still waiting for an answer, with ids
  alexia-hub models [list]                         local models, whether each fits this GPU, the pins
  alexia-hub models import <repo> <quant>          download a GGUF from Hugging Face
  alexia-hub models import-file <path>             use a GGUF already on this PC
  alexia-hub models use <job> <pin>|auto           pin a job to <provider>/<model>,
                                                   subscription:<cli> or local:<id>; auto unpins
  alexia-hub models games add|remove <folder>      a folder whose programs are games (the GPU steps aside)
  alexia-hub models games list                     those folders
  alexia-hub scope add|remove <folder>             a folder Alexia may work in
  alexia-hub scope list                            those folders
  alexia-hub encrypt                               encrypt the database (stop the hub first)
  alexia-hub notices [--week | --last N]           what she raised or kept back, newest first
  alexia-hub quiet [HH:MM HH:MM [low|normal|high|urgent]]  show or set quiet hours
  alexia-hub quiet pause <minutes> | resume        only urgent things for a while
  alexia-hub brief --now [morning|evening|weekly]  ask the running hub for a brief
  alexia-hub silent list | allow <tool id> | remove <tool id>
                                                   what she may do on her own without asking
  alexia-hub mute list | remove <id>               the sources of notices you muted
  alexia-hub devices                               paired devices: id, name, platform, reach, last seen, plugins
  alexia-hub devices pair                          show a pairing code (QR, text, <data>/pair.svg); waits 5 min
  alexia-hub devices revoke <id>                   unpair a device and remove its server
  alexia-hub devices wake <id|hub>                 send Wake-on-LAN to a computer's network cards
  alexia-hub kill | resume                         stop everything on every device, or start again
  alexia-hub localonly on|off                      nothing leaves this PC (Telegram pauses), or back
  alexia-hub guest add <name> | list | remove <id> who else may talk to Alexia on Telegram
  alexia-hub api token [--new]                     the script token for /v1/ask and /v1/notify; --new replaces it
  alexia-hub api hooks [add <name> \"<prompt>\" | remove <name>]  incoming webhooks; add prints the secret once
  alexia-hub speech on|off                         the PC's microphone listens, or not (within 5 s)
  alexia-hub speech status                         the speech engine, what it hears, the GPU
  alexia-hub speech devices                        this PC's microphones and speakers
  alexia-hub speech call on|off                    speak in your call: her voice and your mic into the virtual cable
  alexia-hub speech captions on|off                caption the sound this PC plays";

/// The CLI's word. Two halves: the whole word quoted is a plugin id (§7).
const VOICE_WORD: &str = "speech";

type Res<T> = Result<T, Box<dyn Error>>;

#[tokio::main]
async fn main() -> ExitCode {
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .try_init();
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let words: Vec<Option<&str>> = args.iter().map(|a| a.to_str()).collect();
    let result = match (words.as_slice(), args.as_slice()) {
        ([Some("run")], _) => run().await,
        ([Some("tools")], _) => tools().await,
        ([Some("plugins")], _) => plugins().await,
        ([Some("secret"), Some("list")], _) => {
            secret_keys().iter().for_each(|k| println!("{k}"));
            Ok(())
        }
        ([Some("secret"), Some("set"), Some(k)], _) => secret_set(k),
        ([Some("secret"), Some("clear"), Some(k)], _) => secret_clear(k),
        ([Some("secret"), Some("import-v2"), flags @ ..], _)
            if matches!(flags, [] | [Some("--overwrite")]) =>
        {
            return secret_import_v2(!flags.is_empty());
        }
        ([Some("pair")], _) => pair().await,
        ([Some("latency"), rest @ ..], _) => return latency(rest),
        ([Some("install")], _) => watchdog::install().map_err(Into::into),
        ([Some("uninstall")], _) => watchdog::uninstall().map_err(Into::into),
        ([Some("activity"), rest @ ..], _) => activity(rest),
        ([Some("runs"), Some("show"), Some(id)], _) => run_show(id),
        ([Some("runs"), rest @ ..], _) => runs(rest),
        ([Some("approvals")], _) => approvals(),
        ([Some("models")] | [Some("models"), Some("list")], _) => models_list().await,
        ([Some("models"), Some("import"), Some(repo), Some(quant)], _) => {
            models_import(repo, quant).await
        }
        ([Some("models"), Some("import-file"), _], [_, _, path]) => models_import_file(path),
        ([Some("models"), Some("use"), Some(job), Some(pin)], _) => models_use(job, pin),
        ([Some("models"), Some("games"), Some("list")], _) => games(None),
        ([Some("models"), Some("games"), Some(verb @ ("add" | "remove")), _], [.., folder]) => {
            games(Some((verb, folder.as_os_str())))
        }
        ([Some("scope"), Some("list")], _) => scope(None),
        ([Some("scope"), Some(verb @ ("add" | "remove")), _], [.., folder]) => {
            scope(Some((verb, folder.as_os_str())))
        }
        ([Some("encrypt")], _) => encrypt(),
        ([Some("notices"), rest @ ..], _) => notices(rest),
        ([Some("quiet")], _) => quiet(commands::quiet_show),
        ([Some("quiet"), Some("pause"), Some(minutes)], _) => quiet_pause(minutes),
        ([Some("quiet"), Some("resume")], _) => quiet(commands::quiet_resume),
        ([Some("quiet"), Some(from), Some(to)], _) => {
            quiet(|s, now| commands::quiet_set(s, from, to, None, now))
        }
        ([Some("quiet"), Some(from), Some(to), Some(urgency)], _) => {
            quiet(|s, now| commands::quiet_set(s, from, to, Some(urgency), now))
        }
        ([Some("brief"), Some("--now")], _) => brief_ask("morning"),
        ([Some("brief"), Some("--now"), Some(kind)], _) => brief_ask(kind),
        ([Some("silent"), Some("list")], _) => store().and_then(|s| say(commands::silent_list(&s))),
        ([Some("silent"), Some("allow"), Some(tool)], _) => silent_allow(tool).await,
        ([Some("silent"), Some("remove"), Some(tool)], _) => {
            store().and_then(|s| say(commands::silent_remove(&s, tool)))
        }
        ([Some("mute"), Some("list")], _) => {
            store().and_then(|s| say(commands::mute_list(&s, now_ms())))
        }
        ([Some("mute"), Some("remove"), Some(id)], _) => mute_remove(id),
        ([Some("devices")], _) => devices_list(),
        ([Some("devices"), Some("pair")], _) => devices_pair().await,
        ([Some("devices"), Some("revoke"), Some(id)], _) => devices_revoke(id).await,
        ([Some("devices"), Some("wake"), Some(id)], _) => devices_wake(id).await,
        ([Some("devices"), Some("clipboard"), Some(v)], _) => {
            store().and_then(|s| say(carry::set_follows(&s, v)))
        }
        ([Some(w), Some(v @ ("on" | "off"))], _) if *w == VOICE_WORD => voice_set(*v == "on"),
        ([Some(w), Some("status")], _) if *w == VOICE_WORD => voice_status(),
        ([Some(w), Some("devices")], _) if *w == VOICE_WORD => voice_devices(),
        ([Some(w), Some("call"), Some(v @ ("on" | "off"))], _) if *w == VOICE_WORD => {
            call_set(*v == "on")
        }
        ([Some(w), Some("captions"), Some(v @ ("on" | "off"))], _) if *w == VOICE_WORD => {
            captions_set(*v == "on")
        }
        ([Some("api"), Some("token")], _) => api_token(false),
        ([Some("api"), Some("token"), Some("--new")], _) => api_token(true),
        ([Some("api"), Some("hooks")], _) => api_hooks_list(),
        ([Some("api"), Some("hooks"), Some("add"), Some(name), Some(prompt)], _) => {
            api_hook_add(name, prompt)
        }
        ([Some("api"), Some("hooks"), Some("remove"), Some(name)], _) => api_hook_remove(name),
        ([Some("kill")], _) => kill_cli(),
        ([Some("resume")], _) => resume_cli(),
        ([Some("localonly"), Some(w @ ("on" | "off"))], _) => local_only_cli(*w == "on"),
        ([Some("guest"), Some("add"), Some(name)], _) => {
            store().and_then(|s| say(commands::guest_add(&s, name, now_ms())))
        }
        ([Some("guest"), Some("list")], _) => store().and_then(|s| say(commands::guest_list(&s))),
        ([Some("guest"), Some("remove"), Some(id)], _) => {
            store().and_then(|s| say(commands::guest_remove(&s, id, now_ms())))
        }
        ([Some("import-v2"), Some("--files-only"), _], [_, _, folder]) => import(folder, true),
        ([Some("import-v2"), w], [_, folder]) if *w != Some("--files-only") => {
            import(folder, false)
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// `ALEXIA_NODE`, else `node` on PATH, else the literal `node`.
fn node() -> PathBuf {
    if let Some(p) = std::env::var_os("ALEXIA_NODE") {
        return PathBuf::from(p);
    }
    let name = format!("node{}", std::env::consts::EXE_SUFFIX);
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join(&name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("node"))
}

fn plugin_dirs(layout: &Layout) -> Vec<PathBuf> {
    let mut dirs = vec![layout.extensions()];
    dirs.extend(std::env::var_os("ALEXIA_PLUGINS_DIR").map(PathBuf::from));
    dirs
}

struct Hub {
    store: Arc<Store>,
    host: McpHost,
    bus: Bus,
    /// The host's dialer; `run` gives it the mesh node (P4-37).
    dial: Arc<devices::MeshDial>,
}

/// Logs every plugin event at info, from the moment the bus exists.
fn log_plugin_events(bus: &Bus) {
    let mut rx = bus.subscribe();
    tokio::spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        loop {
            match rx.recv().await {
                Ok(e) => {
                    if let Event::Plugin(p) = &*e {
                        tracing::info!("{p:?}");
                    }
                }
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
        }
    });
}

/// Store → bus → host, not started. The enabled list is kv `_core`/`enabled`; absent means all.
fn open(layout: &Layout) -> Res<(Hub, Vec<PluginId>)> {
    let store = Arc::new(Store::open(&layout.db())?);
    let dirs = plugin_dirs(layout);
    let enabled = enabled_plugins(&store, layout)?;
    let bus = Bus::new(1024);
    log_plugin_events(&bus);
    let sink: EventSink = {
        let bus = bus.clone();
        Arc::new(move |e| bus.publish(Event::Plugin(e)))
    };
    // Without a node (every verb but `run`) a device's server is offline, never refused.
    let dial = devices::MeshDial::new(store.clone(), devices::DIAL_WITHIN);
    let cfg = HostConfig {
        layout: Layout::new(layout.root.clone()),
        plugin_dirs: dirs,
        node: node(),
        timings: Timings::default(),
        dial: Some(dial.clone()),
    };
    let host = McpHost::new(cfg, store.clone(), Arc::new(NoUpcalls), sink);
    Ok((
        Hub {
            store,
            host,
            bus,
            dial,
        },
        enabled,
    ))
}

/// kv `_core`/`enabled`, else every plugin found.
fn enabled_plugins(store: &Store, layout: &Layout) -> Res<Vec<PluginId>> {
    Ok(match store.kv_get("_core", "enabled")? {
        Some(v) => serde_json::from_value::<Vec<String>>(v)
            .map_err(|_| "The list of enabled plugins is not readable.")?
            .into_iter()
            .map(PluginId)
            .collect(),
        None => McpHost::scan(&plugin_dirs(layout)).into_keys().collect(),
    })
}

/// `open` → `start`, for the verbs that only look at plugins, with no hub running. A plugin whose
/// manifest provides `chat.poll` is not started: a chat channel connects as soon as it starts,
/// so it runs only inside the hub. Returns those plugins too.
async fn boot(layout: &Layout) -> Res<(Hub, Vec<PluginId>)> {
    let (hub, enabled) = open(layout)?;
    // The manifests as `start` will read them; the host knows none before it starts.
    let found = McpHost::scan(&plugin_dirs(layout));
    let (chat, start): (Vec<PluginId>, Vec<PluginId>) = enabled.into_iter().partition(|id| {
        found
            .get(id)
            .is_some_and(|d| d.manifest.provides.iter().any(|c| c == bridges::POLL))
    });
    hub.host.start(&start).await?;
    Ok((hub, chat))
}

/// What `tools`, `plugins` and `silent allow` say beside a hub that has not listed yet.
const NOT_LISTED: &str =
    "The hub is running and has not listed its tools yet. Try again in a minute.";
/// `plugins`' state for an enabled chat channel `boot` did not start.
const CHAT_NOT_STARTED: &str = "not started (a chat channel; it runs only inside the hub)";

/// The tools and plugins in kv `_core`/`tools.live`'s shape: the running hub's own listing, or,
/// with no hub running, one made now by `boot`. Also the chat channels `boot` did not start.
async fn listing() -> Res<(serde_json::Value, Vec<PluginId>)> {
    let layout = Layout::new(data_dir());
    if hub_running(&layout.root)? {
        return match Store::open(&layout.db())?.kv_get("_core", bridges::TOOLS_LIVE)? {
            Some(live) if live["tools"].is_array() => Ok((live, vec![])),
            _ => Err(NOT_LISTED.into()),
        };
    }
    let (hub, chat) = boot(&layout).await?;
    let mut live = bridges::tools_live(&hub.host.tools().await, &hub.host.plugins());
    hub.host.shutdown().await;
    for p in live["plugins"].as_array_mut().into_iter().flatten() {
        if chat.iter().any(|c| p["id"] == c.0.as_str()) {
            p["state"] = CHAT_NOT_STARTED.into();
            p["enabled"] = true.into();
        }
    }
    Ok((live, chat))
}

/// A string field of a `tools.live` entry, or "".
fn text(v: &serde_json::Value) -> &str {
    v.as_str().unwrap_or("")
}

/// The entries of `tools.live`'s array `key`.
fn entries<'a>(
    live: &'a serde_json::Value,
    key: &str,
) -> impl Iterator<Item = &'a serde_json::Value> {
    live[key].as_array().into_iter().flatten()
}

/// Runs `f` every `period`, first after one period, until `root` is cancelled.
fn every(
    tracker: &TaskTracker,
    root: &CancellationToken,
    period: Duration,
    f: impl Fn() + Send + 'static,
) {
    let cancel = root.child_token();
    tracker.spawn(async move {
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tick.tick() => f(),
            }
        }
    });
}

/// Spawns an announcement (the offline gap, the v2 import). It waits 500 ms, unless `root` is cancelled first.
fn announce_gap(tracker: &TaskTracker, root: &CancellationToken, bus: Bus, text: String) {
    let cancel = root.child_token();
    tracker.spawn(async move {
        tokio::select! {
            _ = cancel.cancelled() => {}
            // ponytail: fixed pause so the gateway has subscribed to the bus; an event bus has no replay.
            _ = tokio::time::sleep(Duration::from_millis(500)) => bus.publish(Event::Say {
                at: now_ms(),
                text,
                urgency: Urgency::Normal,
                job: None,
                notice: None,
                to: None,
            }),
        }
    });
}

async fn run() -> Res<()> {
    if secrets::in_memory() {
        eprintln!("Secrets are in memory (ALEXIA_SECRETS_IN_MEMORY is set): nothing is read from or saved to the keychain.");
    }
    let layout = Layout::new(data_dir());
    // Before step 1: one hub per PC (D-P2D-3). Held until the process ends.
    // A second hub says so and ends cleanly (exit 0): the sign-in task restarts a hub that
    // failed, so a refusal must not count as a failure while the app's hub holds the lock.
    let _lock = match hub_lock(&layout.root) {
        Ok(lock) => lock,
        Err(e) if e.to_string() == ANOTHER_HUB => {
            eprintln!("{ANOTHER_HUB}");
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    // §2.6 steps 1 and 2: store → bus → host with `NoUpcalls`, not started yet.
    let (hub, mut enabled) = open(&layout)?;
    // P7-52: v2's data on the desktop app's first start, before any plugin starts.
    let brought = first_run::v2_folder()
        .and_then(|v2| first_run::import(&hub.store, &layout, &v2, secrets::read_v2_vault));
    if let Some(Ok(_)) = &brought {
        // v2's kv `_core`/`enabled` and its plugins came over with it.
        enabled = enabled_plugins(&hub.store, &layout)?;
    }
    let brought = brought.map(|r| r.map_or_else(|e| e, |b| b.said()));
    let root = CancellationToken::new();
    {
        let stop = root.clone();
        tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                stop.cancel()
            }
        });
    }
    // With ALEXIA_HUB_STOP_ON_EOF=1, stdin reaching EOF behaves like Ctrl+C (a real Ctrl+C can't
    // be sent to a child on Windows without unsafe code). The desktop shell relies on this in
    // production: it is how quitting the app stops a hub the app started (P2D-13).
    if std::env::var_os("ALEXIA_HUB_STOP_ON_EOF").is_some_and(|v| v == "1") {
        let stop = root.clone();
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            stop.cancel();
        });
    }
    let tracker = TaskTracker::new();
    let result = serve(&hub, &enabled, &layout, &root, &tracker, brought).await;
    // Every exit after `open` ends here, so plugin children stop and the next boot sees a clean stop.
    root.cancel();
    // The window's address goes with the server (step 12); an app reading it now starts a new hub.
    let _ = std::fs::remove_file(window_json(&layout));
    tracker.close();
    // The heartbeat must be done before `clean_stop`, or a late tick looks like a crash.
    if tokio::time::timeout(Duration::from_secs(5), tracker.wait())
        .await
        .is_err()
    {
        tracing::warn!("some tasks did not stop within 5 s");
    }
    hub.host.shutdown().await;
    watchdog::clean_stop(&hub.store, now_ms());
    hub.bus.publish(Event::ShuttingDown);
    println!("Stopped.");
    result
}

/// What a second `alexia-hub run` says (D-P2D-3).
const ANOTHER_HUB: &str = "Another Alexia hub is already running on this computer.";

/// `<data>/hub.lock`, opened so no other process can open it while this one runs. On Windows
/// `share_mode(0)` makes a second open fail with a sharing violation (error 32). Off Windows
/// the handle is kept and a failure is ignored.
fn hub_lock(root: &Path) -> Res<Option<std::fs::File>> {
    let path = root.join("hub.lock");
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const ERROR_SHARING_VIOLATION: i32 = 32;
        std::fs::create_dir_all(root)?;
        options.share_mode(0);
        match options.open(&path) {
            Ok(f) => Ok(Some(f)),
            Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => Err(ANOTHER_HUB.into()),
            Err(e) => Err(format!("The hub's lock file could not be opened: {e}").into()),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = std::fs::create_dir_all(root);
        Ok(options.open(&path).ok())
    }
}

fn window_json(layout: &Layout) -> PathBuf {
    layout.root.join("window.json")
}

/// `ALEXIA_WINDOW_PORT`, else 0 (any free port).
fn window_port() -> Res<u16> {
    match std::env::var("ALEXIA_WINDOW_PORT") {
        Ok(p) if !p.trim().is_empty() => p
            .trim()
            .parse()
            .map_err(|_| "ALEXIA_WINDOW_PORT is not a port number (0 to 65535).".into()),
        _ => Ok(0),
    }
}

/// `ALEXIA_UI_DIR` when it is an absolute folder path; else None (the page then says so).
fn ui_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("ALEXIA_UI_DIR")?);
    if dir.is_absolute() {
        Some(dir)
    } else {
        tracing::warn!("ALEXIA_UI_DIR is not an absolute path; the window's files are not served");
        None
    }
}

/// `{"port":..,"pid":..}`, written to `.tmp` and renamed so a reader never sees half of it.
/// The token is not in it.
fn write_window_json(layout: &Layout, port: u16) -> std::io::Result<()> {
    let path = window_json(layout);
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::json!({ "port": port, "pid": std::process::id() });
    std::fs::write(&tmp, body.to_string())?;
    std::fs::rename(&tmp, &path)
}

/// INTERFACES §2.6 steps 3 to 12, in that order (steps 1 and 2 are `open`).
async fn serve(
    hub: &Hub,
    enabled: &[PluginId],
    layout: &Layout,
    root: &CancellationToken,
    tracker: &TaskTracker,
    brought: Option<String>,
) -> Res<()> {
    const DAY_MS: i64 = 24 * 60 * 60 * 1000;
    let (store, bus, host) = (hub.store.clone(), hub.bus.clone(), hub.host.clone());

    // 3. Providers → catalog → router (+ signed-in subscription CLIs) → channels → asker → checker.
    let free_providers = free::configured();
    let rows = free_providers.iter().map(|p| p.row().clone()).collect();
    let providers: Vec<Arc<dyn Provider>> = free_providers
        .into_iter()
        .map(|p| Arc::new(p) as Arc<dyn Provider>)
        .collect();
    let catalog = Arc::new(Catalog::new(
        providers.clone(),
        rows,
        layout.cache().join("v3-free-models.json"),
    ));
    let router = Arc::new(Router::new(providers, catalog.clone(), store.clone()));
    register_subscriptions(&router).await;
    // P4-39: the kill switch and local-only; Telegram goes through it so it can be paused.
    let switch = kill::Parts::new(store.clone(), bus.clone(), host.clone(), root);
    let channels = ChannelSet::new();
    for c in channels::configured(store.clone(), layout) {
        channels.add(switch.channel(c));
    }
    // P1-17: "no channel" means none configured; the mesh face and the phone don't count.
    let none_configured = channels.all().is_empty();
    let asker = Asker::with_window(
        channels.clone(),
        store.clone(),
        bus.clone(),
        alexia_gateway::WindowQuestions::default(),
    );
    let checker = Arc::new(Checker::new(None));

    // 4. Tooling with no builtins yet: the ones below need the agent.
    let tooling = Arc::new(McpTooling::new(host.clone(), vec![]));

    // 5. The agent.
    let caps: Arc<dyn Caps> = Arc::new(host.clone());
    let agent = Agent::new(AgentParts {
        router: router.clone(),
        tools: tooling.clone(),
        store: store.clone(),
        bus: bus.clone(),
        ask: asker.clone(),
        checker: checker.clone(),
        caps: caps.clone(),
        layout: Layout::new(layout.root.clone()),
        limits: Limits::default(),
        host: host.clone(),
    });

    // 6. The builtins that hold a `Weak` back-reference, then the scheduler's.
    tooling.add_builtin(Helpers::new(&agent));
    tooling.add_builtin(UndoTool::new(&agent));
    let scheduler = Scheduler::with_sources(
        store.clone(),
        bus.clone(),
        kill::Killable::new(&switch, agent.clone()),
        Arc::new(HostSources::new(host.clone())),
    );
    tooling.add_builtin(scheduler.tools());
    // P4-38: the clipboard follows the owner; `devices.send_file`.
    tooling.add_builtin(carry::wire(&host, &store, &bus, tracker, root));

    // P4-37: the mesh node and a server per paired device, before `host.start` enables them.
    let mesh = devices::Mesh::start(&store, &host, &hub.dial).await;
    let enabled = mesh
        .as_ref()
        .map_or_else(|| enabled.to_vec(), |m| m.enabled(enabled));

    // No listing from an earlier run: `tools` waits for this hub's own (`Bridges::sync`).
    let _ = store.kv_set("_core", bridges::TOOLS_LIVE, &serde_json::json!({}));
    // 7. Residents spawned from here on get the agent's offers.
    host.set_upcalls(agent.clone());
    host.start(&enabled).await?;
    // Before anything runs: a hub that was stopped stays stopped (its first look is at once).
    switch.spawn(tracker, root.child_token());
    // P6-11: the speech engine's session and the PC's own mic; devices' voice links come in
    // through the node below.
    let listen = listen::Listen::new(
        store.clone(),
        caps.clone(),
        env!("CARGO_PKG_VERSION").to_owned(),
    );
    tracker.spawn(listen.clone().run(root.child_token()));
    if let Some(m) = &mesh {
        m.attach(&host, &bus, tracker, root, devices::Options::default())
            .await;
        host.set_prefer(m.prefer());
        tooling.set_prefer(m.prefer());
        channels.add(m.face.clone());
        // P5-07: the phone is a channel; its links come in through the node (D-P5-1).
        let phone = phone::PhoneChannel::new(
            store.clone(),
            bus.clone(),
            layout.cache(),
            m.presence.clone(),
        );
        channels.add(phone.clone());
        m.set_phones(phone.clone());
        // P5-08: Run, Status and Sense for the phone.
        let feed = phone_feed::PhoneFeed::new(phone.clone(), store.clone(), host.clone());
        phone.set_feed(feed.clone());
        feed.spawn(&bus, root.clone());
        if let Err(e) = m.node.accept_phones(move |d, l| phone.attach(d, l)).await {
            tracing::warn!("phones can't reach the hub: {e}");
        }
        let voice = listen.clone();
        if let Err(e) = m.node.accept_voice(move |d, l| voice.attach(d, l)).await {
            tracing::warn!("devices can't send the hub their sound: {e}");
        }
    }
    // P6-12: speech is a face of the gateway; its chat is the source that heard the owner.
    let speech = speech::SpeechChannel::new(listen.clone(), store.clone(), channels.clone());
    channels.add(speech.clone());
    tracker.spawn(speech.clone().run(root.child_token()));
    // P4-40: the Mac's fallback turns come home; its context is kept fresh.
    if mesh.is_some() {
        fallback::Fallback::new(host.clone(), store.clone(), bus.clone()).attach(
            tracker,
            root,
            fallback::EVERY,
        );
    }

    // 8. Skills: the data folder's and each enabled plugin's declared folders (filled by `start`).
    let mut skill_dirs = vec![layout.skills()];
    for p in host.manifests() {
        skill_dirs.extend(p.manifest.skills.iter().map(|f| p.path.join(f)));
    }
    let (skills, problems) = Skills::load(&skill_dirs);
    for p in problems {
        tracing::warn!(folder = %p.dir.display(), "a skill was not loaded: {}", p.why);
    }
    let skills = Arc::new(skills);
    tooling.add_builtin(skills.clone());

    // 9. Local models.
    let runtime = Runtime::new(Layout::new(layout.root.clone()), reqwest::Client::new());
    let jobs = LocalJobs::new(runtime.clone(), store.clone(), router.clone());
    agent.set_local_jobs(jobs.clone());
    {
        // Starting the checker's model can take a while; boot does not wait for it.
        let (jobs, checker) = (jobs.clone(), checker.clone());
        tracker.spawn(async move {
            if let Some(model) = jobs.checker_model().await {
                checker.set_model(Some(model));
            }
        });
    }
    {
        let (c, runtime) = (root.child_token(), runtime.clone());
        tracker.spawn(async move { runtime.run(c).await });
    }

    // 10. Chat to the fast lane, the rest to the agent.
    let fast_chat = Arc::new(FastChat::new(
        router.clone(),
        caps.clone(),
        store.clone(),
        Budget::CHAT,
    ));
    let lanes = Arc::new(Lanes::new(fast_chat.clone(), agent.clone()));
    // DY-10: "+ buy milk" is a note before it is anything else.
    let brain: Arc<dyn Brain> =
        kill::Killable::new(&switch, Arc::new(QuickNotes::new(agent.clone(), lanes)));
    let media = Arc::new(media::McpMedia {
        caps,
        host: host.clone(),
        cache: layout.cache(),
    });
    if none_configured {
        println!(
            "No channel is set up. Run `alexia-hub secret set <key>` with one of: {}",
            channels::secret_keys().join(", ")
        );
    }
    let gateway = Gateway::with_channels(
        GatewayConfig::default(),
        store.clone(),
        bus.clone(),
        brain.clone(),
        media,
        channels.clone(),
    );
    // HB-04: the window is a face of the handoff. Its channel is registered after the chats, so
    // questions go to them first, and before the gateway runs; the api gets the clone below.
    let window = Arc::new(alexia_api::WindowChannel::new(&bus));
    channels.add(window.clone());
    let handoff = gateway.clone();
    if let Some(m) = &mesh {
        gateway.set_follow(m.follow());
    }
    for (channel, code) in channels::pairing_codes(&store)? {
        println!("Send {code} to the {channel} bot to pair it.");
    }
    // ponytail: no store accessor for the `imports` table (store is off-limits here); an import
    // that created no sessions would still print this line.
    if store.sessions()?.is_empty() {
        println!("Import v2 first (`alexia-hub import-v2`).");
    }
    let gap = watchdog::offline_gap(&store, now_ms());

    {
        let c = root.child_token();
        let catalog = catalog.clone();
        tracker.spawn(async move { catalog.run(c).await });
    }
    // P7-06: every plugin that binds `chat.poll` is a channel while it is provided.
    let bridges = bridges::Bridges::new(
        host.clone(),
        store.clone(),
        layout.cache(),
        channels.clone(),
    );
    tracker.spawn(bridges.clone().run(bus.clone(), root.child_token()));
    {
        let c = root.child_token();
        tracker.spawn(async move {
            if let Err(e) = gateway.run(c).await {
                tracing::error!("the gateway stopped: {e}");
            }
        });
    }

    // 11. Scheduler → PC activity → resumed runs → GPU watch → catalog news.
    {
        let (c, scheduler) = (root.child_token(), scheduler.clone());
        tracker.spawn(async move {
            if let Err(e) = scheduler.run(c).await {
                tracing::error!("the scheduler stopped: {e}");
            }
        });
    }
    proactive::spawn_activity_watch(bus.clone(), root.child_token());
    // Stopped: nothing is picked up again until `/resume`. Resumed runs die with a kill.
    let resumed = if switch.killed() {
        0
    } else {
        resume::resume_all(agent.clone(), tracker, switch.runs()).await
    };
    if resumed > 0 {
        tracing::info!("{resumed} unfinished runs picked up again");
    }
    watch_gpu(
        tracker,
        root,
        &store,
        host.clone(),
        runtime.clone(),
        jobs.clone(),
        switch.clone(),
        listen.clone(),
    );
    {
        let (bus, catalog) = (bus.clone(), catalog.clone());
        every(tracker, root, Duration::from_secs(600), move || {
            if let Some(text) = news_text(&catalog.news()) {
                bus.publish(Event::Say {
                    at: now_ms(),
                    text,
                    urgency: Urgency::Normal,
                    job: None,
                    notice: None,
                    to: None,
                });
            }
        });
    }

    // 12. The window's API, on 127.0.0.1 only (D-P2D-2); its port in `window.json`.
    let api = Api::new(ApiParts {
        layout: Layout::new(layout.root.clone()),
        store: store.clone(),
        bus: bus.clone(),
        host,
        tooling,
        agent,
        brain,
        router,
        catalog,
        scheduler,
        asker,
        channels,
        skills,
        runtime,
        jobs,
        ui_dir: ui_dir(),
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
    })?;
    // P6-14: captions, and the call's cable; after the speech channel and the Api's feed.
    tracker.spawn(
        call::Calls::new(
            listen.clone(),
            speech.clone(),
            api.captions(),
            store.clone(),
        )
        .run(root.child_token()),
    );
    // P7-32: the orb's moods, onto the Api's feed.
    let moods = orb::Moods::new(
        bus.clone(),
        api.orb(),
        store.clone(),
        api.parts.host.clone(),
        Some(listen.clone()),
        Some(speech.clone()),
        api.parts.jobs.clone(),
    );
    tracker.spawn(moods.run(root.child_token()));
    api.join_handoff(handoff, &window);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", window_port()?)).await?;
    let port = listener.local_addr()?.port();
    write_window_json(layout, port)?;
    {
        let c = root.child_token();
        tracker.spawn(async move {
            if let Err(e) = api.serve(listener, c).await {
                tracing::error!("the window's server stopped: {e}");
            }
        });
    }
    tracing::info!("the window answers on 127.0.0.1:{port}");
    // The same window for the owner's other computers, through their limbs (mesh window.rs).
    if let Some(m) = &mesh {
        let tunnel = move |_, link| {
            tokio::spawn(async move {
                match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
                    Ok(tcp) => alexia_mesh::window::tunnel(link, tcp).await,
                    Err(e) => tracing::warn!("a computer's window found no window ({e})"),
                }
            });
        };
        if let Err(e) = m.node.accept_window(tunnel).await {
            tracing::warn!("other computers can't open the window: {e}");
        }
    }

    tracker.spawn(watchdog::heartbeat(store.clone(), root.child_token()));
    let invalidate = fast_chat.clone();
    every(tracker, root, Duration::from_secs(600), move || {
        invalidate.invalidate()
    });
    let (prune, cache) = (store.clone(), layout.cache());
    let prune = move || {
        if let Err(e) = prune.prune_spans(now_ms().saturating_sub(30 * DAY_MS)) {
            tracing::warn!("pruning old spans failed: {e}");
        }
        phone::prune_files(&cache, phone::FILES_KEEP);
    };
    prune();
    every(tracker, root, Duration::from_millis(DAY_MS as u64), prune);
    if let Some(text) = gap {
        announce_gap(tracker, root, bus.clone(), text);
    }
    // P7-52: once, after the window and the channels are up.
    if let Some(text) = brought {
        announce_gap(tracker, root, bus, text);
    }

    println!("Alexia hub is running. Press Ctrl+C to stop.");
    root.cancelled().await;
    if let Some(m) = mesh {
        m.node.close().await;
    }
    Ok(())
}

/// §2.6 step 3 (review 6 #10, MO-05): each installed, signed-in subscription CLI becomes a
/// (not local) provider, so a `subscription:<cli>` pin can be used. Missing or signed out: skipped.
async fn register_subscriptions(router: &Router) {
    for cli in [Cli::ClaudeCode, Cli::Codex] {
        let Some(found) = SubscriptionCli::find(cli) else {
            tracing::info!("{cli:?} is not installed; skipped");
            continue;
        };
        match found.check().await {
            Ok(()) => {
                tracing::info!("{} registered", found.id());
                router.set_provider(Arc::new(found), false);
            }
            Err(why) => tracing::info!("{cli:?} skipped: {why}"),
        }
    }
}

/// The GPU watch (P2-62) and the loop that acts on it: a game steps every local model and every
/// plugin on the GPU aside until it ends; the speech engine is told (D-P6-12).
#[allow(clippy::too_many_arguments)]
fn watch_gpu(
    tracker: &TaskTracker,
    root: &CancellationToken,
    store: &Arc<Store>,
    host: McpHost,
    runtime: Arc<Runtime>,
    jobs: Arc<LocalJobs>,
    switch: Arc<kill::Parts>,
    listen: Arc<listen::Listen>,
) {
    let ours: Arc<dyn Fn() -> Vec<u32> + Send + Sync> = {
        let (host, runtime) = (host.clone(), runtime.clone());
        Arc::new(move || {
            let mut pids = runtime.pids();
            pids.extend(host.plugins().iter().filter_map(|p| host.pid(&p.id)));
            pids
        })
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    tracker.spawn(gpu::Watch::new(store.clone(), ours).run(root.child_token(), tx));
    let cancel = root.child_token();
    tracker.spawn(async move {
        loop {
            let event = tokio::select! {
                () = cancel.cancelled() => return,
                e = rx.recv() => match e { Some(e) => e, None => return },
            };
            match event {
                GpuEvent::StepAside { procs } => {
                    listen.set_gpu(false);
                    jobs.set_paused(true);
                    runtime.stop_all().await;
                    let on_gpu: Vec<PluginId> = host
                        .plugins()
                        .into_iter()
                        .map(|p| p.id)
                        .filter(|id| {
                            host.pid(id)
                                .is_some_and(|pid| procs.iter().any(|g| g.pid == pid))
                        })
                        .collect();
                    host.hold(&on_gpu).await;
                }
                GpuEvent::GameOver => {
                    listen.set_gpu(true);
                    host.release();
                    // A kill's or local-only's holds outlast the game.
                    switch.rehold().await;
                    jobs.set_paused(false);
                }
            }
        }
    });
}

/// The catalog's new models as one sentence; None when there are none.
fn news_text(news: &[alexia_core::catalog::Candidate]) -> Option<String> {
    if news.is_empty() {
        return None;
    }
    let names: Vec<String> = news
        .iter()
        .map(|c| format!("{} ({})", c.model, c.provider))
        .collect();
    Some(format!("New free models I can use: {}.", names.join(", ")))
}

/// Every key `secret` accepts: the channels' keys and one `provider_<id>` per free provider.
fn secret_keys() -> Vec<String> {
    channels::secret_keys()
        .iter()
        .map(|k| (*k).to_owned())
        .chain(
            free::ladder()
                .into_iter()
                .map(|r| format!("provider_{}", r.id)),
        )
        .collect()
}

/// `key` as (owner, key): one of [`secret_keys`] for `_core`, or `<plugin>.<key>` for a `password`
/// setting a discovered manifest declares. Never echoes `key`: it may be a pasted token (P2-10).
fn known_key(key: &str) -> Res<(String, String)> {
    let mut keys = secret_keys();
    if keys.iter().any(|k| k == key) {
        return Ok(("_core".into(), key.into()));
    }
    for m in McpHost::scan(&plugin_dirs(&Layout::new(data_dir())))
        .into_values()
        .map(|d| d.manifest)
    {
        for k in m.password_keys() {
            let full = format!("{}.{k}", m.id);
            if full == key {
                return Ok((m.id, k));
            }
            keys.push(full);
        }
    }
    Err(format!("That is not a known key. Known keys: {}", keys.join(", ")).into())
}

/// With the in-memory backend on, a `set` or `clear` would be lost when this process exits.
fn refuse_in_memory() -> Res<()> {
    if secrets::in_memory() {
        return Err("Secrets are in memory for tests, so nothing would be saved. Unset ALEXIA_SECRETS_IN_MEMORY.".into());
    }
    Ok(())
}

fn secret_set(key: &str) -> Res<()> {
    use std::io::IsTerminal;
    let (owner, key) = known_key(key)?;
    refuse_in_memory()?;
    let value = if std::io::stdin().is_terminal() {
        rpassword::prompt_password("Paste the value (it won't be shown): ")?
    } else {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        line
    };
    let value = value.trim();
    if value.is_empty() {
        return Err("No value was given; nothing was saved.".into());
    }
    secrets::set(&owner, &key, value)?;
    println!("Saved.");
    Ok(())
}

fn secret_clear(key: &str) -> Res<()> {
    let (owner, key) = known_key(key)?;
    refuse_in_memory()?;
    secrets::delete(&owner, &key)?;
    println!("Cleared.");
    Ok(())
}

// ---- the script API and hooks (P7-38): the store and the keychain only; the hub may be stopped ----

/// `api token [--new]`: the script token, made on first use; `--new` replaces it.
fn api_token(rotate: bool) -> Res<()> {
    let env = secrets::env_name("_core", "script_token");
    let pinned = std::env::var(&env).is_ok_and(|v| !v.is_empty());
    if rotate && pinned {
        let said = format!("{env} is set, so a new token would not be used. Unset it first.");
        return Err(said.into());
    }
    if secrets::in_memory() && !pinned {
        eprintln!("Secrets are in memory (ALEXIA_SECRETS_IN_MEMORY is set): the token is lost when this exits.");
    }
    println!("{}", Api::script_token(rotate)?);
    Ok(())
}

/// `api hooks`: every hook with its instruction and calls; never a secret.
fn api_hooks_list() -> Res<()> {
    let hooks = Api::hooks(&store()?)?;
    if hooks.is_empty() {
        println!("No hooks.");
    }
    for h in hooks {
        let name = h["name"].as_str().unwrap_or("");
        let prompt = h["prompt"].as_str().unwrap_or("");
        let count = h["count"].as_u64().unwrap_or(0);
        let last = h["lastAt"].as_i64().map_or_else(|| "never".into(), utc);
        println!("{name}  {count} calls, last {last}  {prompt}");
    }
    Ok(())
}

/// `api hooks add <name> "<prompt>"`: the secret is printed this once and never again.
fn api_hook_add(name: &str, prompt: &str) -> Res<()> {
    if secrets::in_memory() {
        eprintln!("Secrets are in memory (ALEXIA_SECRETS_IN_MEMORY is set): the secret is lost when this exits.");
    }
    let secret = Api::add_hook(&store()?, name, prompt)?;
    println!("{secret}");
    println!("That is the secret of hook {name}, shown only now. Send it as X-Alexia-Secret with POST /hook/{name} on the window's 127.0.0.1 port.");
    Ok(())
}

/// `api hooks remove <name>`.
fn api_hook_remove(name: &str) -> Res<()> {
    Api::remove_hook(&store()?, name)?;
    println!("Removed hook {name}; its secret opens nothing now.");
    Ok(())
}

/// `secret import-v2`: copies v2's Credential Manager vault into v3's store. Names only, never values.
fn secret_import_v2(overwrite: bool) -> ExitCode {
    let blob = match secrets::read_v2_vault() {
        Ok(Some(b)) => b,
        Ok(None) => {
            println!("No v2 secrets found on this PC.");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let mut expected: Vec<(String, String)> = secret_keys()
        .into_iter()
        .map(|k| ("_core".to_owned(), k))
        .collect();
    for m in McpHost::scan(&plugin_dirs(&Layout::new(data_dir())))
        .into_values()
        .map(|d| d.manifest)
    {
        expected.extend(m.password_keys().into_iter().map(|k| (m.id.clone(), k)));
    }
    let r = match first_run::import_secrets(&blob, &expected, overwrite) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    r.copied.iter().for_each(|n| println!("copied\t{n}"));
    r.kept.iter().for_each(|n| {
        println!("kept\t{n} (v3 already has one; --overwrite replaces it)");
    });
    r.not_in_v2.iter().for_each(|n| println!("not in v2\t{n}"));
    r.unusable.iter().for_each(|n| println!("unusable\t{n}"));
    r.failed.iter().for_each(|n| println!("failed\t{n}"));
    println!(
        "{} copied, {} kept, {} not in v2.",
        r.copied.len(),
        r.kept.len(),
        r.not_in_v2.len()
    );
    if r.failed.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Telegram's code, then each plugin channel's (P7-06), as the running hub stored them.
async fn pair() -> Res<()> {
    let store = store()?;
    for (channel, code) in channels::pairing_codes(&store)? {
        println!("{channel}\t{code}");
    }
    // P7-41: the codes the running hub made, read from kv. No plugin starts here: a second
    // WhatsApp or Signal session beside the hub's takes its messages and can break the link.
    const PREFIX: &str = "bridge_code.";
    let mut any = false;
    for key in store.kv_keys("_core", PREFIX)? {
        let Some(code) = store.kv_get("_core", &key)? else {
            continue;
        };
        let Some(code) = code.as_str() else { continue };
        println!("{}\t{code}", &key[PREFIX.len()..]);
        any = true;
    }
    if !any {
        eprintln!(
            "No plugin channel has a code yet. Start the hub once with the channel plugin \
             enabled, then run pair again."
        );
    }
    Ok(())
}

fn latency(rest: &[Option<&str>]) -> ExitCode {
    if rest.iter().any(Option::is_none) {
        eprintln!("The arguments to latency must be text.");
        return ExitCode::from(2);
    }
    let args: Vec<String> = rest.iter().flatten().map(|a| (*a).to_owned()).collect();
    let opts = match latency::parse(&args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    match Store::open(&Layout::new(data_dir()).db()) {
        Ok(store) => ExitCode::from(u8::try_from(latency::run(&store, &opts)).unwrap_or(1)),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

// ---- the P2 verbs (P2-48): parsing and printing only; the work is the library's ----

fn store() -> Res<Store> {
    Ok(Store::open(&Layout::new(data_dir()).db())?)
}

/// UTC "YYYY-MM-DD HH:MM:SS" from epoch ms.
fn utc(ms: alexia_store::Ms) -> String {
    let (y, m, d, h, mi, s) = alexia_store::civil_utc(ms);
    format!("{y:04}-{m:02}-{d:02} {h:02}:{mi:02}:{s:02}")
}

/// `[--last N] words…` → (N, words).
fn last_n<'a>(rest: &[Option<&'a str>], default: u32) -> Res<(u32, Vec<&'a str>)> {
    let mut words = rest
        .iter()
        .map(|w| w.ok_or("The arguments must be text."))
        .collect::<Result<Vec<&str>, _>>()?;
    let mut n = default;
    if let Some(i) = words.iter().position(|w| *w == "--last") {
        n = words
            .get(i + 1)
            .and_then(|v| v.parse().ok())
            .filter(|n| *n > 0)
            .ok_or("--last needs a number of at least 1.")?;
        words.drain(i..=i + 1);
    }
    Ok((n, words))
}

/// AC-12: one line per audited call, newest first.
fn activity(rest: &[Option<&str>]) -> Res<()> {
    let (n, words) = last_n(rest, 50)?;
    let text = words.join(" ");
    let rows = trace::activity(&store()?, Some(text.as_str()).filter(|t| !t.is_empty()), n)?;
    if rows.is_empty() {
        println!("No tool calls recorded.");
    }
    for r in rows {
        let ok = match r.ok {
            Some(true) => "ok",
            Some(false) => "failed",
            None => "-",
        };
        println!(
            "{}\t{}\t{}\t{}\t{ok}\t{}",
            utc(r.at),
            r.run,
            r.tool,
            r.decision,
            r.summary
        );
    }
    Ok(())
}

/// TR-08: the newest runs, one line each.
fn runs(rest: &[Option<&str>]) -> Res<()> {
    let (n, words) = last_n(rest, 20)?;
    if !words.is_empty() {
        return Err(USAGE.into());
    }
    let rows = store()?.runs(n)?;
    if rows.is_empty() {
        println!("No runs recorded.");
    }
    for (id, at, body) in rows {
        let summary = trace::summary(&body);
        let first = summary.lines().next().unwrap_or("");
        println!("{id}\t{}\t{}\t{first}", utc(at), trace::ending(&body));
    }
    Ok(())
}

/// TR-08: one run replayed as text.
fn run_show(id: &str) -> Res<()> {
    match trace::replay(&store()?, id)? {
        Some(text) => {
            println!("{text}");
            Ok(())
        }
        None => Err("No run has that id. `alexia-hub runs` lists them.".into()),
    }
}

/// AC-10: the questions still waiting, with their ids.
fn approvals() -> Res<()> {
    let rows = store()?.approvals_pending()?;
    if rows.is_empty() {
        println!("No questions are waiting.");
    }
    for a in rows {
        let detail = a.detail.map(|d| format!("\t{d}")).unwrap_or_default();
        println!(
            "{}\t{}\t{}\t{}{detail}",
            a.id,
            utc(a.asked_at),
            a.run,
            a.text
        );
    }
    Ok(())
}

/// A router over no providers: enough to read and write the owner's pins.
fn pins_router(store: Arc<Store>) -> Router {
    let cache = Layout::new(data_dir()).cache().join("v3-free-models.json");
    Router::new(vec![], Arc::new(Catalog::new(vec![], vec![], cache)), store)
}

/// Installed local models with their fit on this GPU, then the pins per job.
async fn models_list() -> Res<()> {
    // ponytail: fit at an 8k context; a job that asks for more context can fit less well.
    const CTX: u32 = 8192;
    let store = Arc::new(store()?);
    let machine = gpu::machine().await;
    let headroom = gpu::headroom_mb(&store);
    match &machine {
        Some(m) => println!(
            "gpu\t{}\t{} MB free of {} MB",
            m.gpu.as_deref().unwrap_or("unknown"),
            m.free_mb,
            m.vram_mb
        ),
        None => println!("gpu\tnone found (no NVIDIA GPU or driver)"),
    }
    for i in hf::installed(&store) {
        let fit = machine.as_ref().map_or("no GPU", |gpu_now| {
            let m = &i.meta;
            let ctx = match m.context {
                0 => CTX,
                c => c.min(CTX),
            };
            match gpu::fit(
                gpu_now,
                m.bytes,
                m.layers,
                m.kv_bytes_per_token,
                ctx,
                headroom,
            )
            .verdict
            {
                gpu::Verdict::Fits => "fits",
                gpu::Verdict::Tight => "fits, tightly",
                gpu::Verdict::TooBig => "too big for the GPU",
            }
        });
        let mb = i.meta.bytes.div_ceil(1024 * 1024);
        println!("model\tlocal:{}\t{}\t{mb} MB\t{fit}", i.id, i.meta.arch);
    }
    for (job, pins) in pins_router(store).pins() {
        println!("pin\t{job}\t{}", pins.join(", "));
    }
    Ok(())
}

/// MO-13: download `repo`'s `quant` and record it.
async fn models_import(repo: &str, quant: &str) -> Res<()> {
    let layout = Layout::new(data_dir());
    let store = Store::open(&layout.db())?;
    println!("Downloading… (Ctrl+C stops; running this again resumes)");
    let client = reqwest::Client::new();
    let m = hf::import_repo(
        repo,
        quant,
        &layout,
        &client,
        None,
        CancellationToken::new(),
    )
    .await?;
    hf::record(&store, &m)?;
    println!("installed\tlocal:{}", m.id);
    Ok(())
}

/// MO-13: a GGUF already on disk, used where it lies.
fn models_import_file(path: &OsStr) -> Res<()> {
    let layout = Layout::new(data_dir());
    let store = Store::open(&layout.db())?;
    let m = hf::import_file(Path::new(path), &layout, false)?;
    hf::record(&store, &m)?;
    println!("installed\tlocal:{}", m.id);
    Ok(())
}

/// MO-14, MO-05: `auto` unpins the job; anything else becomes its one pin.
fn models_use(job: &str, pin: &str) -> Res<()> {
    let job: Job = serde_json::from_value(serde_json::json!(job))
        .map_err(|_| "Jobs are chat, plan, step, code, vision, check and local.")?;
    let store = Arc::new(store()?);
    let pins = if pin == "auto" {
        vec![]
    } else if let Some(id) = pin.strip_prefix("local:") {
        if !hf::installed(&store).iter().any(|i| i.id == id) {
            return Err("No local model has that id. `alexia-hub models` lists them.".into());
        }
        vec![pin.to_owned()]
    } else if pin
        .strip_prefix("subscription:")
        .is_some_and(|c| !c.is_empty())
        || pin
            .split_once('/')
            .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
    {
        vec![pin.to_owned()]
    } else {
        return Err("A pin is <provider>/<model>, subscription:<cli>, local:<id> or auto.".into());
    };
    let unpinned = pins.is_empty();
    pins_router(store).set_pins(job, pins)?;
    println!(
        "{}",
        if unpinned {
            "Unpinned: the router picks."
        } else {
            "Pinned."
        }
    );
    Ok(())
}

/// `add`/`remove` one folder in `list`. A folder added must exist.
fn edit_folders(list: &mut Vec<String>, verb: &str, folder: &OsStr) -> Res<()> {
    let abs = std::path::absolute(folder)?;
    let text = abs
        .to_str()
        .ok_or("The folder's name must be text.")?
        .to_owned();
    if verb == "add" {
        if !abs.is_dir() {
            return Err("That folder does not exist.".into());
        }
        if !list.contains(&text) {
            list.push(text);
        }
    } else {
        let before = list.len();
        list.retain(|f| f != &text);
        if list.len() == before {
            return Err("That folder is not in the list.".into());
        }
    }
    Ok(())
}

/// MO-09: `_core.gpu.games`, the folders `gpu::game_dirs` adds to Steam's and Epic's.
fn games(edit: Option<(&str, &OsStr)>) -> Res<()> {
    let store = store()?;
    let mut list: Vec<String> = match store.settings("_core")?.get("gpu.games") {
        None => vec![],
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|_| "The saved game folders are not readable, so nothing was changed.")?,
    };
    if let Some((verb, folder)) = edit {
        edit_folders(&mut list, verb, folder)?;
        store.set_setting("_core", "gpu.games", &serde_json::json!(list))?;
    }
    list.iter().for_each(|f| println!("{f}"));
    Ok(())
}

/// TR-01: the `roots` of `_core.scope`; what is listed is what `permissions::scope` reads back.
fn scope(edit: Option<(&str, &OsStr)>) -> Res<()> {
    const UNREADABLE: &str = "The saved folders are not readable, so nothing was changed.";
    let layout = Layout::new(data_dir());
    let store = Store::open(&layout.db())?;
    if let Some((verb, folder)) = edit {
        if verb == "add" && permissions::never_touch(&std::path::absolute(folder)?, &layout.root) {
            return Err("That folder is on the never-touch list, so it cannot be added.".into());
        }
        let mut saved = match store.kv_get("_core", "scope")? {
            Some(serde_json::Value::Object(o)) => o,
            None | Some(serde_json::Value::Null) => serde_json::Map::new(),
            Some(_) => return Err(UNREADABLE.into()),
        };
        let mut roots: Vec<String> = match saved.get("roots") {
            None | Some(serde_json::Value::Null) => vec![],
            Some(v) => serde_json::from_value(v.clone()).map_err(|_| UNREADABLE)?,
        };
        edit_folders(&mut roots, verb, folder)?;
        saved.insert("roots".into(), serde_json::json!(roots));
        store.kv_set("_core", "scope", &serde_json::Value::Object(saved))?;
    }
    let scope = permissions::scope(&store, &layout.root);
    if scope.everywhere {
        println!("everywhere");
    }
    scope.roots.iter().for_each(|r| println!("{}", r.display()));
    Ok(())
}

/// TR-09. The library refuses while the hub holds the database.
fn encrypt() -> Res<()> {
    if secrets::in_memory() {
        eprintln!("Secrets are in memory (ALEXIA_SECRETS_IN_MEMORY is set): the key is lost when this exits.");
    }
    alexia_store::encrypt::encrypt(&Layout::new(data_dir()).db())?;
    println!(
        "Encrypted. The key is in Credential Manager; without it the database cannot be read."
    );
    Ok(())
}

// ---- the P3 verbs (P3-31): the work is core's, shared with the slash commands ----

/// Prints what a command answered; its refusal is the error.
fn say(answer: Result<String, String>) -> Res<()> {
    println!("{}", answer?);
    Ok(())
}

/// The newest notices, one line each; `--week` is everything touched in the last seven days.
fn notices(rest: &[Option<&str>]) -> Res<()> {
    const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1000;
    let week = rest.contains(&Some("--week"));
    let (n, words) = last_n(rest, if week { u32::MAX } else { 20 })?;
    if words.iter().any(|w| *w != "--week") {
        return Err(USAGE.into());
    }
    let since = if week { now_ms() - WEEK_MS } else { 0 };
    let rows = store()?.notices_since(since, n)?;
    if rows.is_empty() {
        println!("No notices recorded.");
    }
    for r in rows {
        let text = r.text.split_whitespace().collect::<Vec<_>>().join(" ");
        println!(
            "{}\t{}\t{}\t{}\t{}\t{text}",
            r.id,
            utc(r.updated_at),
            r.state,
            r.urgency,
            r.source
        );
    }
    Ok(())
}

fn quiet(f: impl FnOnce(&Store, alexia_store::Ms) -> Result<String, String>) -> Res<()> {
    say(f(&store()?, now_ms()))
}

fn quiet_pause(minutes: &str) -> Res<()> {
    let minutes: u64 = minutes
        .parse()
        .map_err(|_| "Say how many minutes: alexia-hub quiet pause 60.")?;
    quiet(|s, now| commands::quiet_pause(s, minutes, now))
}

/// Whether a hub holds `hub.lock`. Off Windows the lock tells nothing, so one is assumed.
fn hub_running(root: &Path) -> Res<bool> {
    if cfg!(not(windows)) {
        return Ok(true);
    }
    match hub_lock(root) {
        // Taken here, so nothing held it; dropped at once.
        Ok(_) => Ok(false),
        Err(e) if e.to_string() == ANOTHER_HUB => Ok(true),
        Err(e) => Err(e),
    }
}

/// kv `_core`/`brief.ask`: the running scheduler's brief clock picks it up within a minute.
fn brief_ask(kind: &str) -> Res<()> {
    if !matches!(kind, "morning" | "evening" | "weekly") {
        return Err("A brief is morning, evening or weekly.".into());
    }
    let layout = Layout::new(data_dir());
    if !hub_running(&layout.root)? {
        return Err("The hub is not running.".into());
    }
    Store::open(&layout.db())?.kv_set(
        "_core",
        alexia_scheduler::brief::ASK,
        &serde_json::json!({ "kind": kind, "at": now_ms() }),
    )?;
    println!("Asked: the {kind} brief comes within a minute.");
    Ok(())
}

/// `kill`: kv `_core`/`killed`, from "pc". A running hub carries it out within a second
/// (`kill::LOOK`); one that starts later starts stopped.
fn kill_cli() -> Res<()> {
    let running = hub_running(&Layout::new(data_dir()).root)?;
    commands::set_killed(&store()?, "pc", now_ms())?;
    println!("Stopped. Say /resume to Alexia, or run `alexia-hub resume`, to start again.");
    if !running {
        println!("The hub is not running; it starts stopped.");
    }
    Ok(())
}

/// `resume`: the PC is an owner face. A running hub starts again within a second.
fn resume_cli() -> Res<()> {
    if commands::clear_killed(&store()?)? {
        println!("{}", commands::RESUMED);
    } else {
        println!("Nothing is stopped.");
    }
    Ok(())
}

/// `localonly on|off`: kv `_core`/`local_only`; a running hub holds or releases the plugins
/// that reach the internet and pauses or resumes Telegram within a second.
/// `speech on|off`: the running hub picks it up within 5 s.
fn voice_set(on: bool) -> Res<()> {
    let store = store()?;
    let mut settings = alexia_voice::policy::VoiceSettings::load(&store);
    settings.listening = on;
    settings.save(&store)?;
    println!(
        "{}",
        if on {
            "Listening is on: the running hub opens the PC's microphone within 5 seconds."
        } else {
            "Listening is off: the running hub closes the PC's microphone within 5 seconds."
        }
    );
    Ok(())
}

/// `speech call on|off`: in-call mode (D-P6-13); the running hub reads it within 2 s.
fn call_set(on: bool) -> Res<()> {
    let store = store()?;
    let mut settings = alexia_voice::policy::VoiceSettings::load(&store);
    settings.in_call = on;
    settings.save(&store)?;
    println!(
        "{}",
        if on {
            "In-call mode is on: pick “CABLE Output” as the microphone in your call app."
        } else {
            "In-call mode is off: her voice and your microphone no longer go into the call."
        }
    );
    Ok(())
}

/// `speech captions on|off`: captions of the sound this PC plays (D-P6-14); read within 2 s.
fn captions_set(on: bool) -> Res<()> {
    let store = store()?;
    let mut settings = alexia_voice::policy::VoiceSettings::load(&store);
    settings.captions = on;
    settings.save(&store)?;
    println!(
        "{}",
        if on {
            "Captions of this PC's sound are on: open the captions page in the window to read them."
        } else {
            "Captions of this PC's sound are off."
        }
    );
    Ok(())
}

/// `voice status`, from the running hub's snapshot (written every 5 s).
fn voice_status() -> Res<()> {
    let snapshot = store()?.kv_get(listen::STATUS_NS, listen::STATUS_KEY)?;
    println!("{}", voice_status_text(snapshot.as_ref(), now_ms()));
    Ok(())
}

/// One sentence for a `voice_status` snapshot; older than 15 s means no hub wrote it.
fn voice_status_text(snapshot: Option<&serde_json::Value>, now: alexia_store::Ms) -> String {
    let Some(s) = snapshot.filter(|s| s["at"].as_i64().is_some_and(|at| now - at <= 15_000)) else {
        return "The hub isn't running, so nothing is listening.".to_owned();
    };
    if s["open"] != serde_json::json!(true) {
        return "The speech engine isn't open: listening is off or no plugin answers voice.session."
            .to_owned();
    }
    let sources: Vec<&str> = s["sources"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .collect();
    format!(
        "The speech engine is open and hears {}; the PC's microphone is {}; the GPU is {}.",
        sources.join(", "),
        if s["mic"] == serde_json::json!(true) {
            "on"
        } else {
            "off"
        },
        if s["gpu"] == serde_json::json!(false) {
            "taken by a game"
        } else {
            "allowed"
        },
    )
}

/// `voice devices`: this PC's sound devices, one sentence.
fn voice_devices() -> Res<()> {
    let all = alexia_voice::device::devices();
    let names = |input: bool| -> String {
        let list: Vec<String> = all
            .iter()
            .filter(|d| if input { d.input } else { d.output })
            .map(|d| {
                let default = if input {
                    d.default_input
                } else {
                    d.default_output
                };
                if default {
                    format!("{} (default)", d.name)
                } else {
                    d.name.clone()
                }
            })
            .collect();
        if list.is_empty() {
            "none".to_owned()
        } else {
            list.join(", ")
        }
    };
    println!("Microphones: {}. Speakers: {}.", names(true), names(false));
    Ok(())
}

fn local_only_cli(on: bool) -> Res<()> {
    commands::set_local_only(&store()?, on)?;
    println!(
        "{}",
        if on {
            commands::LOCAL_ONLY_ON
        } else {
            commands::LOCAL_ONLY_OFF
        }
    );
    Ok(())
}

/// The tool's own annotations decide: the running hub's listing, else the plugins `boot` starts.
async fn silent_allow(tool: &str) -> Res<()> {
    let (live, _) = listing().await?;
    let open_world = entries(&live, "tools")
        .find(|t| {
            t["hidden"] != true
                && namespaced(&PluginId(text(&t["plugin"]).to_owned()), text(&t["tool"])) == tool
        })
        .map(|t| t["openWorld"] == true);
    if open_world.is_none() {
        return Err(format!(
            "No plugin has a tool called {tool}. A tool id is <plugin>__<tool>, as `alexia-hub tools` lists them; Alexia's own tools are allowed with /silent in your chat."
        )
        .into());
    }
    say(commands::silent_allow(&store()?, tool, open_world))
}

fn mute_remove(id: &str) -> Res<()> {
    let number: i64 = id
        .trim_start_matches('#')
        .parse()
        .map_err(|_| "Say which one by its number: `alexia-hub mute list` shows them.")?;
    if !store()?.mute_remove(number)? {
        return Err("There is no mute with that number.".into());
    }
    println!("Removed.");
    Ok(())
}

// ---- the device verbs (P4-37) ----

/// One line per paired device. Reach and plugins are what the running hub last saw; with no
/// hub running every device is offline.
fn devices_list() -> Res<()> {
    let store = store()?;
    let rows = store.devices()?;
    if rows.is_empty() {
        println!("No device is paired. `alexia-hub devices pair` pairs one.");
    }
    let live = store.kv_get("_core", devices::LIVE)?.unwrap_or_default();
    for d in rows {
        let now = &live[d.id.as_str()];
        let reach = now["reach"].as_str().unwrap_or("offline");
        let plugins: Vec<&str> = now["plugins"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str())
            .collect();
        let seen = d.last_seen.map_or_else(|| "never".to_owned(), utc);
        println!(
            "{}\t{}\t{}\t{reach}\t{seen}\t{}",
            d.id,
            d.name,
            devices::platform(&d),
            plugins.join(", ")
        );
    }
    Ok(())
}

/// The longest `devices pair` waits for a device to join: the code's own 5 minutes, unless
/// `ALEXIA_PAIR_WAIT_MS` says less (tests).
fn pair_wait() -> Duration {
    std::env::var("ALEXIA_PAIR_WAIT_MS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .map_or(Duration::from_secs(300), Duration::from_millis)
}

/// HB-18: a pairing offer as a QR in the terminal, as text and as `<data>/pair.svg`, then the
/// wait for a device to join it.
async fn devices_pair() -> Res<()> {
    let layout = Layout::new(data_dir());
    let store = Arc::new(Store::open(&layout.db())?);
    let node = alexia_mesh::node::Node::start(
        alexia_mesh::node::NodeConfig {
            keychain: alexia_mesh::KEYCHAIN_HUB.into(),
            name: devices::computer_name(),
            role: alexia_mesh::Role::Hub,
            ephemeral: secrets::in_memory(),
            extra_addresses: vec![],
        },
        store,
    )
    .await?;
    let result = pair_on(&node, &layout).await;
    node.close().await;
    result
}

async fn pair_on(node: &alexia_mesh::node::Node, layout: &Layout) -> Res<()> {
    let offer = node.pair_offer(&devices::hello().await).await?;
    let svg = layout.root.join("pair.svg");
    std::fs::create_dir_all(&layout.root)?;
    std::fs::write(&svg, &offer.qr_svg)?;
    println!("{}", offer.qr_text);
    println!("On the other computer, scan this or run `alexia-limb pair` with:");
    println!("{}", offer.uri);
    println!(
        "The code is {}. The QR is also in {}.",
        offer.code,
        svg.display()
    );
    match tokio::time::timeout(pair_wait(), node.pair_wait(&offer)).await {
        Ok(Ok(row)) => {
            println!("Paired with {} ({}).", row.name, row.id);
            Ok(())
        }
        Ok(Err(e)) => Err(e.into()),
        Err(_) => {
            let _ = node.pair_cancel(&offer).await;
            Err("No device joined in time. Nothing was paired.".into())
        }
    }
}

/// Unpairs `id` and removes its server. A running hub drops its link within 30 s.
async fn devices_revoke(id: &str) -> Res<()> {
    let layout = Layout::new(data_dir());
    let (hub, _) = open(&layout)?;
    if !hub.store.device_revoke(id, now_ms())? {
        return Err("No paired device has that id. `alexia-hub devices` lists them.".into());
    }
    // Nothing enabled: the servers are loaded so one can be removed, and none is started.
    hub.host.start(&[]).await?;
    let pid = PluginId(id.to_owned());
    if hub.host.servers().iter().any(|s| s.id == id) {
        hub.host.remove(&pid).await?;
    }
    hub.host.shutdown().await;
    println!("Revoked. {id} can no longer reach this hub.");
    Ok(())
}

/// Wake-on-LAN to the MACs a device sent in its Hello (`hub`: this PC's own).
async fn devices_wake(id: &str) -> Res<()> {
    let macs: Vec<String> = if id == devices::HUB {
        alexia_mesh::wol::own_macs().await
    } else {
        let row = store()?
            .device(id)?
            .filter(|d| d.revoked_at.is_none())
            .ok_or("No paired device has that id. `alexia-hub devices` lists them.")?;
        row.hello["wake"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m.as_str().map(str::to_owned))
            .collect()
    };
    let macs: Vec<[u8; 6]> = macs
        .iter()
        .filter_map(|m| alexia_mesh::wol::parse_mac(m))
        .collect();
    if macs.is_empty() {
        return Err("No network card is known for it, so it can't be woken.".into());
    }
    alexia_mesh::wol::wake(&macs).await?;
    println!("Wake sent to {} network card(s).", macs.len());
    Ok(())
}

async fn tools() -> Res<()> {
    let (live, chat) = listing().await?;
    for t in entries(&live, "tools") {
        let desc = text(&t["description"]).lines().next().unwrap_or("");
        let hidden = if t["hidden"] == true {
            "\t(hidden)"
        } else {
            ""
        };
        println!(
            "{}\t{}\t{desc}{hidden}",
            text(&t["plugin"]),
            text(&t["tool"])
        );
    }
    for p in entries(&live, "plugins") {
        if matches!(text(&p["state"]), "refused" | "unhealthy") {
            eprintln!("! {}\t{}", text(&p["id"]), text(&p["sentence"]));
        }
    }
    if !chat.is_empty() {
        let names: Vec<&str> = chat.iter().map(|c| c.0.as_str()).collect();
        eprintln!(
            "Not started, as a chat channel runs only inside the hub: {}.",
            names.join(", ")
        );
    }
    Ok(())
}

async fn plugins() -> Res<()> {
    let (live, _) = listing().await?;
    for p in entries(&live, "plugins") {
        let on = if p["enabled"] == true {
            "enabled"
        } else {
            "disabled"
        };
        let sentence = p["sentence"]
            .as_str()
            .map(|s| format!("\t{s}"))
            .unwrap_or_default();
        println!(
            "{}\t{}\t{}\t{on}{sentence}",
            text(&p["id"]),
            text(&p["state"]),
            text(&p["version"])
        );
    }
    Ok(())
}

fn import(folder: &OsStr, files_only: bool) -> Res<()> {
    let layout = Layout::new(data_dir());
    let v2 = Path::new(folder);
    if files_only {
        if !v2.is_dir() {
            return Err("The v2 folder does not exist.".into());
        }
        println!("files\t{}", import_v2_files(v2, &layout)?);
    } else {
        let store = Store::open(&layout.db())?;
        let report = import_v2(&store, v2, &layout)?;
        for (table, rows) in &report.rows {
            println!("imported {table}\t{rows}");
        }
        println!("files\t{}", report.files);
        for item in &report.skipped {
            println!("skipped\t{item}");
        }
    }
    for m in McpHost::scan(&plugin_dirs(&layout))
        .into_values()
        .map(|d| d.manifest)
    {
        for key in m.password_keys() {
            if matches!(secrets::get(&m.id, &key), Ok(None)) {
                println!("secret missing\t{}.{key}", m.id);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real time: the hub has no tokio `test-util`.
    #[tokio::test]
    async fn gap_announcement_never_delays_stop() {
        let bus = Bus::new(16);
        let mut rx = bus.subscribe();
        let (tracker, root) = (TaskTracker::new(), CancellationToken::new());
        announce_gap(&tracker, &root, bus.clone(), "gap".into());
        root.cancel();
        tracker.close();
        tokio::time::timeout(Duration::from_millis(100), tracker.wait())
            .await
            .expect("the announcement held up the stop");
        assert!(rx.try_recv().is_err(), "a cancelled announcement was said");

        let (tracker, root) = (TaskTracker::new(), CancellationToken::new());
        announce_gap(&tracker, &root, bus, "gap".into());
        let e = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("no announcement")
            .unwrap();
        assert!(matches!(&*e, Event::Say { text, .. } if text == "gap"));
    }
}
