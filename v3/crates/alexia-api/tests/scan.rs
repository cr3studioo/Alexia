// SPDX-License-Identifier: AGPL-3.0-only
//! P7-37 (EX-06): scanned submissions. The rules over fixture folders written here, then the
//! library install held by a block finding and let through by "Install anyway", against the
//! same kind of local fake registry `tests/library.rs` serves. No network beyond loopback.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alexia_api::scan::{scan, Finding, Level};
use alexia_api::{Api, ApiParts};
use alexia_core::agent::{Agent, AgentParts};
use alexia_core::catalog::Catalog;
use alexia_core::checker::Checker;
use alexia_core::local::{LocalJobs, Runtime};
use alexia_core::prompt::Skills;
use alexia_core::router::Router;
use alexia_core::tools::McpTooling;
use alexia_core::{Brain, BrainError, Bus, DraftSink, Lane, Limits, Reply, Turn};
use alexia_gateway::{Asker, ChannelSet, WindowQuestions};
use alexia_mcp::{HostConfig, McpHost, NoUpcalls, PluginId, Timings};
use alexia_scheduler::Scheduler;
use alexia_store::{secrets, Layout, Store};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

/// Generous: a loaded Windows machine is slow.
const WAIT: Duration = Duration::from_secs(60);

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("alexia-scan-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Removed on drop.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn manifest(id: &str, caps: &[&str]) -> Value {
    json!({
        "manifest_version": 1,
        "id": id,
        "name": format!("Plugin {id}"),
        "summary": "A plugin that exists for tests.",
        "version": "1.0.0",
        "license": "AGPL-3.0-only",
        "entry": { "run": "node", "args": ["index.js"] },
        "alexia_protocol": 15,
        "mcp_protocol": "2025-11-25",
        "requires": caps.iter().map(|c| json!({ "cap": c, "why": "For the test." })).collect::<Vec<_>>(),
    })
}

/// A plugin folder holding `manifest` and `files` (relative names, `/`-separated).
fn plugin(tag: &str, manifest: &Value, files: &[(&str, &[u8])]) -> Folder {
    let dir = scratch(tag);
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    for (name, bytes) in files {
        let path = name.split('/').fold(dir.clone(), |p, part| p.join(part));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    Folder(dir)
}

fn at(found: &[Finding], level: Level) -> Vec<&Finding> {
    found.iter().filter(|f| f.level == level).collect()
}

#[test]
fn spawn_without_permission_blocks() {
    let p = plugin(
        "spawn",
        &manifest("spawny", &[]),
        &[(
            "index.js",
            b"// starts a helper\nconst { spawn } = require('child_process')\nspawn('helper')\n",
        )],
    );
    let found = scan(&p.0);
    let blocks = at(&found, Level::Block);
    assert_eq!(blocks.len(), 1, "{found:?}");
    assert_eq!(blocks[0].file, "index.js");
    assert_eq!(blocks[0].line, Some(2));
    assert!(blocks[0].said.contains("proc.spawn"), "{found:?}");
    assert!(blocks[0].said.contains("seems to"), "{found:?}");
}

#[test]
fn declared_spawn_is_fine() {
    let p = plugin(
        "declared",
        &manifest("spawny", &["proc.spawn"]),
        &[(
            "index.js",
            b"const { spawn } = require('child_process')\nspawn('helper')\n",
        )],
    );
    assert_eq!(scan(&p.0), vec![]);
}

#[test]
fn eval_blocks() {
    let p = plugin(
        "eval",
        &manifest("evaly", &[]),
        &[
            ("index.js", b"const run = (code) => eval(code)\n"),
            (
                "tool.py",
                b"import importlib\nexec(source)\nimportlib.import_module(name)\n",
            ),
            ("other.js", b"const f = new Function('a', body)\n"),
        ],
    );
    let found = scan(&p.0);
    let files: Vec<&str> = at(&found, Level::Block)
        .iter()
        .map(|f| f.file.as_str())
        .collect();
    assert_eq!(files, ["index.js", "other.js", "tool.py"], "{found:?}");
    // A method called `exec` in JavaScript (a regex) is not Python's `exec(`.
    let p = plugin(
        "regex",
        &manifest("regexy", &[]),
        &[("index.js", b"const m = /a+/.exec(text)\n")],
    );
    assert_eq!(scan(&p.0), vec![]);
}

#[test]
fn minified_line_blocks() {
    let long = format!("var a='{}';\n", "x".repeat(2_001));
    let p = plugin(
        "minified",
        &json!({ "id": "mini", "assets": ["vendor"] }),
        &[
            ("index.js", long.as_bytes()),
            // The same line under a declared asset path is the plugin's to ship.
            ("vendor/lib.js", long.as_bytes()),
        ],
    );
    let found = scan(&p.0);
    let blocks = at(&found, Level::Block);
    assert_eq!(blocks.len(), 1, "{found:?}");
    assert_eq!(blocks[0].file, "index.js");
    assert_eq!(blocks[0].line, Some(1));
    assert!(blocks[0].said.contains("minified"), "{found:?}");
}

#[test]
fn postinstall_blocks() {
    let p = plugin(
        "postinstall",
        &manifest("installer", &[]),
        &[(
            "package.json",
            br#"{ "name": "x", "scripts": { "postinstall": "node setup.js", "test": "node t.js" } }"#,
        )],
    );
    let found = scan(&p.0);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].level, Level::Block);
    assert_eq!(found[0].file, "package.json");
    assert!(found[0].said.contains("postinstall"), "{found:?}");
}

#[test]
fn writes_outside_folder_block() {
    let p = plugin(
        "outside",
        &manifest("writer", &[]),
        &[(
            "index.js",
            b"fs.writeFileSync('notes.txt', a)\nfs.writeFileSync('../../escape.txt', b)\n",
        )],
    );
    let found = scan(&p.0);
    let blocks = at(&found, Level::Block);
    assert_eq!(blocks.len(), 1, "{found:?}");
    assert_eq!(blocks[0].line, Some(2));
}

#[test]
fn fetch_without_net_warns() {
    let code: &[u8] = b"const r = await fetch(url)\n";
    let p = plugin("fetch", &manifest("fetchy", &[]), &[("index.js", code)]);
    let found = scan(&p.0);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].level, Level::Warn);
    assert!(found[0].said.contains("net.request"), "{found:?}");
    // Declared: nothing to say.
    let p = plugin(
        "fetch-ok",
        &manifest("fetchy", &["net.request"]),
        &[("index.js", code)],
    );
    assert_eq!(scan(&p.0), vec![]);
}

#[test]
fn env_and_keychain_warn() {
    let p = plugin(
        "env",
        &manifest("envy", &[]),
        &[(
            "index.js",
            b"const dir = process.env.ALEXIA_PLUGIN_DIR\nconst home = process.env.HOME\nconst keytar = require('keytar')\n",
        )],
    );
    let found = scan(&p.0);
    let warns = at(&found, Level::Warn);
    assert_eq!(warns.len(), 2, "{found:?}");
    assert_eq!(
        warns[0].line,
        Some(2),
        "only the read beyond its own folder"
    );
    assert!(warns[1].said.contains("keychain"), "{found:?}");
}

#[test]
fn native_binary_warns() {
    let p = plugin(
        "native",
        &manifest("nativey", &[]),
        &[
            ("bin/tool.exe", b"MZ\x90\x00\x03\x00"),
            // No telling name: found by its first bytes.
            ("bin/helper", b"\x7fELF\x02\x01\x01\x00"),
            ("addon.node", b"\xcf\xfa\xed\xfe\x07\x00"),
        ],
    );
    let found = scan(&p.0);
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(found.iter().all(|f| f.level == Level::Warn), "{found:?}");
    let files: Vec<&str> = found.iter().map(|f| f.file.as_str()).collect();
    assert_eq!(files, ["addon.node", "bin/helper", "bin/tool.exe"]);
}

#[test]
fn unused_permission_noted() {
    let p = plugin(
        "unused",
        &manifest("asker", &["proc.spawn", "net.download", "fs.own_dir"]),
        &[("index.js", b"console.log('hello')\n")],
    );
    let found = scan(&p.0);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|f| f.level == Level::Note), "{found:?}");
    let said: Vec<&str> = found.iter().map(|f| f.said.as_str()).collect();
    assert!(said.iter().any(|s| s.contains("proc.spawn")), "{said:?}");
    assert!(said.iter().any(|s| s.contains("net.download")), "{said:?}");
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let kind = e.file_type().unwrap();
        if e.file_name() == "node_modules" || kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            copy_tree(&e.path(), &to.join(e.file_name()));
        } else {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}

#[test]
fn clean_plugin_has_no_findings() {
    let hello = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("..")
        .join("plugins")
        .join("hello");
    assert!(hello.join("plugin.json").is_file(), "{}", hello.display());
    let to = Folder(scratch("hello"));
    copy_tree(&hello, &to.0);
    assert_eq!(scan(&to.0), vec![]);
}

// ---- the library install, against a fake registry ----

struct Silent;

#[async_trait::async_trait]
impl Brain for Silent {
    async fn reply(
        &self,
        _turn: Turn,
        _draft: DraftSink,
        _cancel: CancellationToken,
    ) -> Result<Reply, BrainError> {
        Ok(Reply {
            text: String::new(),
            files: vec![],
            lane: Lane::Task,
            model: None,
            spans: vec![],
        })
    }
}

#[derive(Clone)]
struct Registry {
    base: String,
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
}

impl Registry {
    async fn start() -> Registry {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let files: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
        let held = files.clone();
        tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                tokio::spawn(serve_one(sock, held.clone()));
            }
        });
        let r = Registry { base, files };
        r.json("/v0/plugins.json", json!({ "plugins": [] }));
        r.json("/v0/skills.json", json!({ "skills": [] }));
        r.json("/v0/revoked.json", json!({ "plugins": [], "skills": [] }));
        r
    }

    fn put(&self, path: &str, body: Vec<u8>) {
        self.files.lock().unwrap().insert(path.to_owned(), body);
    }

    fn json(&self, path: &str, v: Value) {
        self.put(path, v.to_string().into_bytes());
    }

    /// `bytes` at `/files/<name>`, offered as plugin `id`.
    fn offer(&self, id: &str, name: &str, bytes: Vec<u8>) {
        let url = format!("{}/files/{name}", self.base);
        let row = json!({
            "id": id,
            "name": format!("Plugin {id}"),
            "summary": "A plugin that exists for tests.",
            "version": "1.0.0",
            "license": "AGPL-3.0-only",
            "url": url,
            "sha256": format!("{:x}", Sha256::digest(&bytes)),
            "alexia_protocol": 15,
            "mcp_protocol": "2025-11-25",
            "requires": [],
            "provides": [],
            "updated_at": 0
        });
        self.put(&format!("/files/{name}"), bytes);
        self.json("/v0/plugins.json", json!({ "plugins": [row.clone()] }));
        self.json(&format!("/v0/plugins/{id}.json"), row);
    }
}

async fn serve_one(mut sock: TcpStream, files: Arc<Mutex<HashMap<String, Vec<u8>>>>) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        match sock.read(&mut tmp).await {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
        }
    }
    let head = String::from_utf8_lossy(&buf).into_owned();
    let path = head
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .split('?')
        .next()
        .unwrap_or("/")
        .to_owned();
    let found = files.lock().unwrap().get(&path).cloned();
    let Some(body) = found else {
        let _ = sock
            .write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
            .await;
        return;
    };
    let head = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/octet-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    let _ = sock.write_all(head.as_bytes()).await;
    let _ = sock.write_all(&body).await;
    let _ = sock.flush().await;
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in files {
        w.start_file(*name, opts).unwrap();
        w.write_all(bytes).unwrap();
    }
    w.finish().unwrap().into_inner()
}

struct World {
    api: Arc<Api>,
    host: McpHost,
    store: Arc<Store>,
    reg: Registry,
    port: u16,
    root: PathBuf,
    ext: PathBuf,
    cancel: CancellationToken,
}

impl Drop for World {
    fn drop(&mut self) {
        self.cancel.cancel();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn world(name: &str) -> World {
    std::env::set_var(secrets::MEMORY_BACKEND_ENV, "1");
    let root = scratch(name);
    let data = root.join("data");
    let ext = root.join("ext");
    std::fs::create_dir_all(&ext).unwrap();
    let store = Arc::new(Store::open_in_memory().unwrap());
    let reg = Registry::start().await;
    store
        .kv_set("_core", "registry", &json!(format!("{}/", reg.base)))
        .unwrap();
    let bus = Bus::new(256);
    let host = McpHost::new(
        HostConfig {
            layout: Layout::new(data.clone()),
            plugin_dirs: vec![ext.clone()],
            node: PathBuf::from("node"),
            timings: Timings::default(),
            dial: None,
        },
        store.clone(),
        Arc::new(NoUpcalls),
        Arc::new(|_| {}),
    );
    host.start(&[]).await.unwrap();
    let catalog = Arc::new(Catalog::new(vec![], vec![], root.join("catalog.json")));
    let router = Arc::new(Router::new(vec![], catalog.clone(), store.clone()));
    let channels = ChannelSet::new();
    let asker = Asker::with_window(
        channels.clone(),
        store.clone(),
        bus.clone(),
        WindowQuestions::default(),
    );
    let tooling = Arc::new(McpTooling::new(host.clone(), vec![]));
    let agent = Agent::new(AgentParts {
        router: router.clone(),
        tools: tooling.clone(),
        store: store.clone(),
        bus: bus.clone(),
        ask: asker.clone(),
        checker: Arc::new(Checker::new(None)),
        caps: Arc::new(host.clone()),
        layout: Layout::new(data.clone()),
        limits: Limits::default(),
        host: host.clone(),
    });
    let brain: Arc<dyn Brain> = Arc::new(Silent);
    let scheduler = Scheduler::new(store.clone(), bus.clone(), brain.clone());
    let (skills, _) = Skills::load(&[]);
    let runtime = Runtime::new(Layout::new(data.clone()), reqwest::Client::new());
    let jobs = LocalJobs::new(runtime.clone(), store.clone(), router.clone());
    let api = Api::new(ApiParts {
        layout: Layout::new(data),
        store: store.clone(),
        bus,
        host: host.clone(),
        tooling,
        agent,
        brain,
        router,
        catalog,
        scheduler,
        asker,
        channels,
        skills: Arc::new(skills),
        runtime,
        jobs,
        ui_dir: None,
        app_version: "3.0.0".into(),
    })
    .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let cancel = CancellationToken::new();
    tokio::spawn(api.clone().serve(listener, cancel.clone()));
    World {
        api,
        host,
        store,
        reg,
        port,
        root,
        ext,
        cancel,
    }
}

async fn send(port: u16, token: &str, method: &str, path: &str, body: Option<&Value>) -> Value {
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nx-alexia-token: {token}\r\n"
    );
    let body = body.map(Value::to_string).unwrap_or_default();
    if method != "GET" {
        req.push_str(&format!(
            "content-type: application/json\r\ncontent-length: {}\r\n",
            body.len()
        ));
    }
    req.push_str("\r\n");
    req.push_str(&body);
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(WAIT, s.read_to_end(&mut raw))
        .await
        .expect("the server answered in time")
        .unwrap();
    let split = raw
        .windows(4)
        .position(|x| x == b"\r\n\r\n")
        .expect("a full head");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    assert!(head.starts_with("HTTP/1.1 200"), "{path}: {head}");
    let mut rest = raw[split + 4..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        let mut out = Vec::new();
        while let Some(end) = rest.windows(2).position(|x| x == b"\r\n") {
            let size = usize::from_str_radix(std::str::from_utf8(&rest[..end]).unwrap().trim(), 16)
                .unwrap();
            if size == 0 {
                break;
            }
            out.extend_from_slice(&rest[end + 2..end + 2 + size]);
            rest.drain(..end + 4 + size);
        }
        rest = out;
    }
    serde_json::from_slice(&rest)
        .unwrap_or_else(|_| panic!("not JSON: {}", String::from_utf8_lossy(&rest)))
}

#[tokio::test]
async fn library_install_refused_then_anyway_unreviewed() {
    let w = world("anyway").await;
    let m = manifest("spawner", &[]).to_string();
    let code: &[u8] = b"const { spawn } = require('child_process')\nspawn('helper')\n";
    let bytes = zip_of(&[
        ("package/plugin.json", m.as_bytes()),
        ("package/index.js", code),
    ]);
    w.reg.offer("spawner", "spawner.zip", bytes);
    let token = w.api.token().to_owned();
    let install = |anyway: bool| {
        let body = json!({ "id": "spawner", "kind": "plugin", "confirm": true, "anyway": anyway });
        let token = token.clone();
        let port = w.port;
        async move { send(port, &token, "POST", "/api/library/install", Some(&body)).await }
    };

    // Held: nothing installed, the findings said, and the way past them offered.
    let got = install(false).await;
    assert_eq!(got["ok"], false, "{got}");
    assert_eq!(got["confirm"], true, "{got}");
    let findings = got["findings"].as_array().expect("findings");
    assert!(
        findings
            .iter()
            .any(|f| f["level"] == "block" && f["file"] == "index.js"),
        "{got}"
    );
    assert_eq!(
        got["said"],
        format!("{} problems; read them before installing.", findings.len())
    );
    assert!(!w.ext.join("spawner").exists());
    assert!(w
        .host
        .plugins()
        .iter()
        .all(|p| p.id != PluginId("spawner".into())));

    // "Install anyway": installed, not enabled, unreviewed, and the findings on the screen.
    let got = install(true).await;
    assert_eq!(got["ok"], true, "{got}");
    assert!(w.ext.join("spawner").join("index.js").is_file());
    let status = w
        .host
        .plugins()
        .into_iter()
        .find(|p| p.id == PluginId("spawner".into()))
        .expect("the host loaded it");
    assert!(!status.enabled);
    let unreviewed = w.store.kv_get("_core", "unreviewed").unwrap().unwrap();
    assert!(
        unreviewed.as_array().unwrap().contains(&json!("spawner")),
        "{unreviewed}"
    );
    let screen = send(w.port, &token, "GET", "/api/plugins", None).await;
    let problems = screen["problems"].as_array().unwrap();
    assert!(
        problems
            .iter()
            .any(|p| p["plugin"] == "spawner" && p["level"] == "block"),
        "{screen}"
    );
}
