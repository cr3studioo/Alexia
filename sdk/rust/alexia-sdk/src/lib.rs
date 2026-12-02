// SPDX-License-Identifier: Apache-2.0
//! Write an Alexia plugin in Rust: an MCP server on stdio plus the `alexia/*` layer.
//!
//! See `examples/hello` for a whole plugin. stdout is the wire: log with `eprintln!`.

mod alexia;
mod wire;

pub use alexia::Ctx;
pub use wire::{
    RpcError, INTERNAL_ERROR, INVALID_PARAMS, METHOD_NOT_FOUND, PARSE_ERROR, PROTOCOL_VERSION,
};

use alexia::Client;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::future::Future;
use std::io::BufRead;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use tokio::task::AbortHandle;
use wire::Incoming;

/// What a tool answers. A tool that failed at its job sets `is_error`.
#[derive(Debug, Default)]
pub struct ToolResult {
    pub text: String,
    /// Sent as `structuredContent`; MCP wants a JSON object.
    pub structured: Option<Value>,
    pub is_error: bool,
}

type ToolFuture = Pin<Box<dyn Future<Output = ToolResult> + Send>>;
type Handler = Arc<dyn Fn(Ctx, Map<String, Value>) -> ToolFuture + Send + Sync>;
/// Tool calls still running, by request id, so the host can cancel one.
type Running = Arc<Mutex<HashMap<String, AbortHandle>>>;

pub struct Plugin {
    name: String,
    version: String,
    tools: Vec<(Value, String, Handler)>,
    client: Arc<Client>,
}

impl Plugin {
    pub fn new(name: &str, version: &str) -> Plugin {
        Plugin {
            name: name.into(),
            version: version.into(),
            tools: Vec::new(),
            client: Arc::default(),
        }
    }

    /// Registers a tool. `meta` becomes the tool's `_meta`, e.g. `alexia/provides`.
    pub fn tool<F, Fut>(
        &mut self,
        name: &str,
        description: &str,
        input_schema: Value,
        meta: Option<Map<String, Value>>,
        f: F,
    ) where
        F: Fn(Ctx, Map<String, Value>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ToolResult> + Send + 'static,
    {
        let mut listed =
            json!({"name": name, "description": description, "inputSchema": input_schema});
        if let Some(meta) = meta {
            listed["_meta"] = Value::Object(meta);
        }
        let handler: Handler = Arc::new(move |ctx, args| Box::pin(f(ctx, args)));
        self.tools.push((listed, name.into(), handler));
    }

    /// Serves until the host closes stdin. Call it inside a tokio runtime.
    pub async fn run(self) -> std::io::Result<()> {
        // A plain thread reads stdin, so a response can arrive while any tool is waiting.
        let (tx, mut lines) = tokio::sync::mpsc::unbounded_channel();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let failed = line.is_err();
                if tx.send(line).is_err() || failed {
                    break;
                }
            }
        });
        let running = Running::default();
        while let Some(line) = lines.recv().await {
            self.line(&line?, &running)?;
        }
        Ok(())
    }

    fn line(&self, line: &str, running: &Running) -> std::io::Result<()> {
        if line.trim().is_empty() {
            return Ok(());
        }
        let message: Incoming = match serde_json::from_str(line) {
            Ok(m) => m,
            Err(e) => {
                let error = RpcError::new(PARSE_ERROR, e.to_string());
                return respond(&Value::Null, Err(error));
            }
        };
        match (message.id, message.method) {
            (Some(id), Some(method)) => self.request(id, &method, message.params, running),
            (Some(id), None) => {
                let outcome = match message.error {
                    Some(e) => Err(e),
                    None => Ok(message.result.unwrap_or(Value::Null)),
                };
                self.client.resolve(&id, outcome);
                Ok(())
            }
            (None, Some(method)) => {
                if method == "notifications/cancelled" {
                    let key = message.params["requestId"].to_string();
                    if let Some(task) = lock(running).remove(&key) {
                        task.abort();
                    }
                }
                Ok(())
            }
            (None, None) => Ok(()),
        }
    }

    fn request(
        &self,
        id: Value,
        method: &str,
        params: Value,
        running: &Running,
    ) -> std::io::Result<()> {
        let outcome = match method {
            "initialize" => Ok(json!({
                "protocolVersion": PROTOCOL_VERSION,
                "serverInfo": {"name": self.name, "version": self.version},
                "capabilities": {"tools": {"listChanged": true}},
            })),
            "ping" => Ok(json!({})),
            "tools/list" => {
                let tools: Vec<&Value> = self.tools.iter().map(|t| &t.0).collect();
                Ok(json!({"tools": tools}))
            }
            "tools/call" => match self.call(&id, params, running) {
                Ok(()) => return Ok(()),
                Err(e) => Err(e),
            },
            _ => Err(RpcError::new(METHOD_NOT_FOUND, "Method not found")),
        };
        respond(&id, outcome)
    }

    /// Starts a tool on its own task; it answers when it is done.
    fn call(&self, id: &Value, mut params: Value, running: &Running) -> Result<(), RpcError> {
        let name = params["name"].as_str().unwrap_or_default();
        let Some((_, _, handler)) = self.tools.iter().find(|t| t.1 == name) else {
            return Err(RpcError::new(INVALID_PARAMS, format!("no tool `{name}`")));
        };
        let ctx = Ctx {
            request_id: id.clone(),
            progress_token: params["_meta"].get("progressToken").cloned(),
            client: Arc::clone(&self.client),
        };
        let args = match params["arguments"].take() {
            Value::Object(map) => map,
            Value::Null => Map::new(),
            _ => return Err(RpcError::new(INVALID_PARAMS, "arguments must be an object")),
        };
        let handler = Arc::clone(handler);
        let task = tokio::spawn(async move { handler(ctx, args).await });
        let key = id.to_string();
        lock(running).insert(key.clone(), task.abort_handle());
        let (id, running) = (id.clone(), Arc::clone(running));
        tokio::spawn(async move {
            let result = match task.await {
                Ok(result) => result,
                // Cancelled by the host: it is not waiting for an answer.
                Err(e) if e.is_cancelled() => return,
                Err(e) => ToolResult {
                    text: format!("the tool crashed: {e}"),
                    is_error: true,
                    ..ToolResult::default()
                },
            };
            lock(&running).remove(&key);
            let mut body = json!({
                "content": [{"type": "text", "text": result.text}],
                "isError": result.is_error,
            });
            if let Some(structured) = result.structured {
                body["structuredContent"] = structured;
            }
            if let Err(e) = respond(&id, Ok(body)) {
                eprintln!("could not answer a tool call: {e}");
            }
        });
        Ok(())
    }
}

fn lock(running: &Running) -> std::sync::MutexGuard<'_, HashMap<String, AbortHandle>> {
    running.lock().unwrap_or_else(|e| e.into_inner())
}

fn respond(id: &Value, outcome: Result<Value, RpcError>) -> std::io::Result<()> {
    wire::write(&match outcome {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
    })
}
