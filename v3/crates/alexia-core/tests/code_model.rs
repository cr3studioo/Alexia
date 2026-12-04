// SPDX-License-Identifier: AGPL-3.0-only
//! P7-03 (DV-09, D213): the local code model against a fake `llama-server`, as
//! `tests/local_jobs.rs` does it.
//!
//! The fake is a small std-only Rust program compiled once with `rustc`. In the folder of the
//! `--model` file it writes `args.txt` (one line per start) and `chats.txt` (one line per chat
//! request: the port of the server that answered it, so a GPU and a CPU server of one model
//! tell apart); it answers `/health`, `/v1/models` (the `--alias` it was started with, as the real
//! server does) and a streamed `/v1/chat/completions`. Nothing leaves loopback.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use alexia_core::catalog::Catalog;
use alexia_core::commands::set_local_only;
use alexia_core::gpu::Machine;
use alexia_core::hf::{GgufMeta, Installed};
use alexia_core::local::{LocalJobs, Runtime, CODE_CTX};
use alexia_core::router::{Router, StepAsk};
use alexia_core::{Budget, ChatDone, ChatRequest, Job, ProviderError};
use alexia_store::{Content, Layout, MessageBody, Role, Store};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const FAKE: &str = r##"
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let val = |flag: &str| args.iter().position(|a| a == flag).map(|i| args[i + 1].clone()).unwrap();
    let (port, key, alias) = (val("--port"), val("--api-key"), val("--alias"));
    let dir = PathBuf::from(val("--model")).parent().unwrap().to_owned();
    let mut log = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("args.txt")).unwrap();
    writeln!(log, "{}", args.join(" ")).unwrap();
    drop(log);
    let listener = TcpListener::bind(format!("127.0.0.1:{port}")).unwrap();
    for conn in listener.incoming() {
        let Ok(mut s) = conn else { continue };
        let (key, dir, alias, port) = (key.clone(), dir.clone(), alias.clone(), port.clone());
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let mut b = [0u8; 4096];
            let end = loop {
                let n = s.read(&mut b).unwrap_or(0);
                if n == 0 { return; }
                buf.extend_from_slice(&b[..n]);
                if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break at + 4; }
            };
            let head = String::from_utf8_lossy(&buf[..end]).to_string();
            let lower = head.to_lowercase();
            let len: usize = lower.lines().find_map(|l| l.strip_prefix("content-length:")).map_or(0, |v| v.trim().parse().unwrap());
            while buf.len() < end + len {
                let n = s.read(&mut b).unwrap_or(0);
                if n == 0 { break; }
                buf.extend_from_slice(&b[..n]);
            }
            let line = head.lines().next().unwrap_or("").to_owned();
            let json = |code: &str, ctype: &str, body: &str| format!("HTTP/1.1 {code}\r\ncontent-type: {ctype}\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}", body.len());
            let reply = if line.starts_with("GET /health") {
                json("200 OK", "application/json", r#"{"status":"ok"}"#)
            } else if !lower.contains(&format!("authorization: bearer {}", key.to_lowercase())) {
                json("401 Unauthorized", "application/json", r#"{"error":{"message":"no key"}}"#)
            } else if line.starts_with("GET /v1/models") {
                json("200 OK", "application/json", &format!("{{\"data\":[{{\"id\":\"{alias}\"}}]}}"))
            } else {
                let mut log = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("chats.txt")).unwrap();
                writeln!(log, "{port}").unwrap();
                let text = "data: {\"choices\":[{\"delta\":{\"content\":\"fn main() {}\"},\"finish_reason\":null}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":1}}\n\ndata: [DONE]\n\n";
                json("200 OK", "text/event-stream", text)
            };
            let _ = s.write_all(reply.as_bytes());
        });
    }
}
"##;

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn scratch(name: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("alexia-code-{}-{name}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn fake_exe() {
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    EXE.get_or_init(|| {
        let dir = scratch("fake");
        let src = dir.join("fake.rs");
        std::fs::write(&src, FAKE).unwrap();
        let exe = dir.join(if cfg!(windows) { "fake.exe" } else { "fake" });
        let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
        let out = std::process::Command::new(rustc)
            .args(["--edition", "2021", "-O", "-o"])
            .arg(&exe)
            .arg(&src)
            .output()
            .expect("rustc runs");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        std::env::set_var("ALEXIA_LLAMA_SERVER", &exe);
        exe
    });
}

struct World {
    jobs: Arc<LocalJobs>,
    store: Arc<Store>,
    router: Arc<Router>,
    runtime: Arc<Runtime>,
    root: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A 24 GB GPU (so `gpu::fit` would put every layer of these models on it), an empty free
/// catalog, an in-memory store, and the real runtime on the fake `llama-server`.
fn world() -> World {
    fake_exe();
    let root = scratch("world");
    let store = Arc::new(Store::open_in_memory().unwrap());
    let catalog = Arc::new(Catalog::new(
        Vec::new(),
        Vec::new(),
        root.join("catalog.json"),
    ));
    let router = Arc::new(Router::new(Vec::new(), catalog, store.clone()));
    let runtime = Runtime::new(Layout::new(root.join("data")), reqwest::Client::new());
    let jobs = LocalJobs::new(runtime.clone(), store.clone(), router.clone());
    jobs.set_machine(Machine {
        vram_mb: 24_000,
        free_mb: 24_000,
        ram_mb: 32_000,
        gpu: Some("Fake GPU".into()),
    });
    World {
        jobs,
        store,
        router,
        runtime,
        root,
    }
}

const GB: u64 = 1_000_000_000;

/// One installed model in its own folder (the fake writes its logs there).
fn model(id: &str, arch: &str, bytes: u64, context: u32) -> Installed {
    let dir = scratch(id);
    let path = dir.join("model.gguf");
    std::fs::write(&path, b"x").unwrap();
    Installed {
        id: id.into(),
        path: path.clone(),
        meta: GgufMeta {
            arch: arch.into(),
            layers: 32,
            context,
            kv_bytes_per_token: 50_000,
            bytes,
            parts: vec![path],
            vision_projector: false,
        },
        mmproj: None,
    }
}

fn install(w: &World, models: &[Installed]) {
    w.store
        .kv_set(
            "_core",
            "local_models",
            &serde_json::to_value(models).unwrap(),
        )
        .unwrap();
}

fn folder(m: &Installed) -> &Path {
    m.path.parent().unwrap()
}

fn lines(m: &Installed, file: &str) -> Vec<String> {
    std::fs::read_to_string(folder(m).join(file))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The value after `flag` in one start's arguments.
fn arg(args: &str, flag: &str) -> Option<String> {
    let words: Vec<&str> = args.split_whitespace().collect();
    let at = words.iter().position(|w| *w == flag)?;
    words.get(at + 1).map(|v| (*v).to_owned())
}

fn pin(w: &World, job: Job, id: &str) {
    w.router.set_pins(job, vec![format!("local:{id}")]).unwrap();
}

fn pin_code(w: &World, id: &str) {
    w.router
        .set_pins(Job::Code, vec![format!("local:{id}")])
        .unwrap();
}

fn request() -> ChatRequest {
    let body: MessageBody =
        serde_json::from_value(serde_json::json!({ "content": Content::Text("write it".into()) }))
            .unwrap();
    ChatRequest {
        messages: vec![(Role::User, body)],
        system: None,
        tools: Vec::new(),
        max_tokens: None,
    }
}

async fn step(w: &World, job: Job) -> Result<ChatDone, ProviderError> {
    let (tx, _rx) = mpsc::channel(64);
    let ask = StepAsk {
        job,
        ..Default::default()
    };
    w.router
        .step(
            &request(),
            &ask,
            Budget {
                first_byte_ms: 30_000,
            },
            tx,
            CancellationToken::new(),
        )
        .await
}

#[tokio::test]
async fn code_not_local_by_default() {
    let w = world();
    let coder = model("coder", "qwen", 4 * GB, 32_768);
    install(&w, std::slice::from_ref(&coder));
    assert!(w.jobs.provider(Job::Code).await.is_none());
    assert!(w.runtime.pids().is_empty(), "nothing was started");

    // Even with the model running for another job, a code step does not use it.
    let (provider, id) = w.jobs.checker_model().await.unwrap();
    assert_eq!((provider.id(), id.as_str()), ("local:coder", "coder"));
    assert!(step(&w, Job::Code).await.is_err());
    assert!(
        lines(&coder, "chats.txt").is_empty(),
        "the code step never asked it"
    );
    w.runtime.stop_all().await;
}

#[tokio::test]
async fn code_local_when_pinned_runs_cpu() {
    let w = world();
    let coder = model("coder", "qwen", 4 * GB, 32_768);
    let checky = model("checky", "llama", 2 * GB, 8192);
    install(&w, &[coder.clone(), checky.clone()]);
    pin_code(&w, "coder");

    let provider = w
        .jobs
        .provider(Job::Code)
        .await
        .expect("a pinned code model starts");
    assert_eq!(provider.id(), "local-cpu:coder");
    let args = &lines(&coder, "args.txt")[0];
    // D213: no layer on the GPU, though this GPU holds the whole model.
    assert_eq!(arg(args, "--n-gpu-layers").as_deref(), Some("0"), "{args}");
    assert_eq!(
        arg(args, "--ctx-size"),
        Some(CODE_CTX.to_string()),
        "the model's 32k window is held to CODE_CTX: {args}"
    );
    assert!(
        !args.contains("--mmproj") && !args.contains("--embedding") && !args.contains("-ngld"),
        "{args}"
    );

    // The same machine gives a GPU job its layers: the CPU rule is the code job's own.
    w.jobs.checker_model().await.unwrap();
    let check_args = &lines(&checky, "args.txt")[0];
    assert_ne!(
        arg(check_args, "--n-gpu-layers").as_deref(),
        Some("0"),
        "{check_args}"
    );

    // The router's code step asks the pinned local model.
    let done = step(&w, Job::Code).await.unwrap();
    assert_eq!(done.provider, "local-cpu:coder");
    assert_eq!(done.model, "coder");
    let cpu = w.runtime.cpu_port("coder").unwrap().to_string();
    assert_eq!(lines(&coder, "chats.txt"), [cpu]);
    assert!(
        lines(&checky, "chats.txt").is_empty(),
        "only the pin is asked"
    );
    w.runtime.stop_all().await;
}

#[tokio::test]
async fn code_local_in_local_only_mode() {
    let w = world();
    let small = model("small", "llama", 2 * GB, 8192);
    let big = model("big", "qwen", 8 * GB, 8192);
    let bert = model("minilm", "bert", GB / 4, 512);
    install(&w, &[big.clone(), bert.clone(), small.clone()]);
    set_local_only(&w.store, true).unwrap();

    let provider = w
        .jobs
        .provider(Job::Code)
        .await
        .expect("local-only mode serves code here");
    // The smallest chat model, never the embedding model.
    assert_eq!(provider.id(), "local-cpu:small");
    let args = &lines(&small, "args.txt")[0];
    assert_eq!(arg(args, "--n-gpu-layers").as_deref(), Some("0"), "{args}");
    assert_eq!(arg(args, "--ctx-size").as_deref(), Some("8192"), "{args}");
    assert!(lines(&bert, "args.txt").is_empty());
    assert!(lines(&big, "args.txt").is_empty());

    let done = step(&w, Job::Code).await.unwrap();
    assert_eq!(done.provider, "local-cpu:small");
    w.runtime.stop_all().await;
}

#[tokio::test]
async fn chat_never_local_even_when_code_pinned() {
    let w = world();
    let coder = model("coder", "qwen", 4 * GB, 32_768);
    install(&w, std::slice::from_ref(&coder));
    pin_code(&w, "coder");
    for job in [Job::Chat, Job::Plan, Job::Step] {
        assert!(w.jobs.provider(job).await.is_none(), "{job:?}");
    }
    assert!(w.runtime.pids().is_empty(), "nothing was started");

    // With the code model running, chat, plan and step still never ask it.
    w.jobs.provider(Job::Code).await.unwrap();
    for job in [Job::Chat, Job::Plan, Job::Step] {
        assert!(step(&w, job).await.is_err(), "{job:?}");
    }
    assert!(lines(&coder, "chats.txt").is_empty());
    w.runtime.stop_all().await;
}

#[tokio::test]
async fn paused_gpu_does_not_stop_cpu_code_model() {
    let w = world();
    let coder = model("coder", "qwen", 4 * GB, 8192);
    install(&w, std::slice::from_ref(&coder));
    pin_code(&w, "coder");
    w.jobs.set_paused(true);

    // A game holds the GPU: the GPU jobs give up at once.
    assert!(w.jobs.provider(Job::Check).await.is_none());
    assert!(w.jobs.checker_model().await.is_none());
    assert!(w.runtime.pids().is_empty());

    // The code model runs on the CPU, so it still starts.
    let provider = w
        .jobs
        .provider(Job::Code)
        .await
        .expect("the CPU code model is not paused");
    assert_eq!(provider.id(), "local-cpu:coder");
    let args = &lines(&coder, "args.txt")[0];
    assert_eq!(arg(args, "--n-gpu-layers").as_deref(), Some("0"), "{args}");
    let done = step(&w, Job::Code).await.unwrap();
    assert_eq!(done.provider, "local-cpu:coder");
    w.runtime.stop_all().await;
}

/// The `--n-gpu-layers` of every start of `m`, in order.
fn layers(m: &Installed) -> Vec<String> {
    lines(m, "args.txt")
        .iter()
        .map(|a| arg(a, "--n-gpu-layers").unwrap())
        .collect()
}

#[tokio::test]
async fn same_model_for_check_and_code_runs_two_servers() {
    let w = world();
    let coder = model("coder", "qwen", 4 * GB, 8192);
    install(&w, std::slice::from_ref(&coder));
    pin(&w, Job::Check, "coder");
    pin_code(&w, "coder");

    let (check, _) = w.jobs.checker_model().await.unwrap();
    assert_eq!(check.id(), "local:coder");
    let code = w.jobs.provider(Job::Code).await.unwrap();
    assert_eq!(code.id(), "local-cpu:coder");
    // Asked again, each job keeps its own server.
    w.jobs.checker_model().await.unwrap();
    w.jobs.provider(Job::Code).await.unwrap();

    // D213: two starts of the one model, the check one on the GPU, the code one on the CPU.
    let starts = layers(&coder);
    assert_eq!(starts.len(), 2, "{starts:?}");
    assert_ne!(
        starts[0], "0",
        "the checker gets its GPU layers: {starts:?}"
    );
    assert_eq!(starts[1], "0", "the code model gets none: {starts:?}");
    assert_eq!(w.runtime.pids().len(), 2);
    assert_ne!(w.runtime.port("coder"), w.runtime.cpu_port("coder"));
    assert_eq!(w.runtime.running(), ["coder"]);

    // Stopping the model stops both.
    w.runtime.stop("coder").await;
    assert!(w.runtime.pids().is_empty());
}

#[tokio::test]
async fn local_only_check_and_code_do_not_share_a_server() {
    // The usual case: one small model, so the checker and the code job both pick it.
    let w = world();
    let small = model("small", "llama", 2 * GB, 8192);
    install(&w, std::slice::from_ref(&small));
    set_local_only(&w.store, true).unwrap();

    w.jobs.checker_model().await.unwrap();
    let done = step(&w, Job::Code).await.unwrap();
    assert_eq!(done.provider, "local-cpu:small");
    let starts = layers(&small);
    assert_eq!(starts.len(), 2, "{starts:?}");
    assert_ne!(starts[0], "0", "{starts:?}");
    assert_eq!(starts[1], "0", "{starts:?}");
    let cpu = w.runtime.cpu_port("small").unwrap().to_string();
    assert_eq!(lines(&small, "chats.txt"), [cpu]);
    w.runtime.stop_all().await;
}

#[tokio::test]
async fn code_step_starts_the_cpu_model_itself() {
    // Production: nothing calls `LocalJobs::provider(Job::Code)` before the step.
    let w = world();
    let coder = model("coder", "qwen", 4 * GB, 8192);
    install(&w, std::slice::from_ref(&coder));
    pin_code(&w, "coder");
    assert!(w.runtime.pids().is_empty());

    let done = step(&w, Job::Code).await.unwrap();
    assert_eq!(done.provider, "local-cpu:coder");
    assert_eq!(layers(&coder), ["0"]);
    // The next step reuses the server.
    step(&w, Job::Code).await.unwrap();
    assert_eq!(layers(&coder).len(), 1);
    assert_eq!(lines(&coder, "chats.txt").len(), 2);
    w.runtime.stop_all().await;
}

#[tokio::test]
async fn code_never_routes_to_the_gpu_server() {
    let w = world();
    let coder = model("coder", "qwen", 4 * GB, 8192);
    install(&w, std::slice::from_ref(&coder));
    pin(&w, Job::Check, "coder");
    pin_code(&w, "coder");

    // The checker runs `coder` on the GPU, registered with the router as a local provider.
    // Through a LocalJobs that is then dropped, so the router has nothing to start the CPU
    // code model with.
    let gone = LocalJobs::new(w.runtime.clone(), w.store.clone(), w.router.clone());
    gone.set_machine(Machine {
        vram_mb: 24_000,
        free_mb: 24_000,
        ram_mb: 32_000,
        gpu: Some("Fake GPU".into()),
    });
    gone.checker_model().await.unwrap();
    drop(gone);
    assert_ne!(layers(&coder), ["0"]);

    // The code pin names the model the GPU server serves; the step still does not ask it.
    assert!(step(&w, Job::Code).await.is_err());
    set_local_only(&w.store, true).unwrap();
    assert!(step(&w, Job::Code).await.is_err());
    assert!(
        lines(&coder, "chats.txt").is_empty(),
        "the GPU server was never asked for code"
    );
    assert!(w.runtime.cpu_port("coder").is_none());

    // The check job is still served by it, and never by the CPU server once that runs.
    w.jobs.provider(Job::Code).await.unwrap();
    let done = step(&w, Job::Check).await.unwrap();
    assert_eq!(done.provider, "local:coder");
    let gpu = w.runtime.port("coder").unwrap().to_string();
    assert_eq!(lines(&coder, "chats.txt"), [gpu]);
    w.runtime.stop_all().await;
}
