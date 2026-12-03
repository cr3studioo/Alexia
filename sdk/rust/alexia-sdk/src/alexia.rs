// SPDX-License-Identifier: Apache-2.0
//! The `alexia/*` layer: what a tool can ask its host while it runs.

use crate::wire::{self, RpcError, INTERNAL_ERROR};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

type Reply = oneshot::Sender<Result<Value, RpcError>>;

/// Our side's requests that are waiting for the host.
#[derive(Default)]
pub(crate) struct Client {
    next: AtomicI64,
    pending: Mutex<HashMap<i64, Reply>>,
}

impl Client {
    async fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        self.pending().insert(id, tx);
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if let Err(e) = wire::write(&message) {
            self.pending().remove(&id);
            return Err(RpcError::new(INTERNAL_ERROR, e.to_string()));
        }
        rx.await
            .unwrap_or_else(|_| Err(RpcError::new(INTERNAL_ERROR, "the host went away")))
    }

    /// Hands a response line to whoever is waiting for it.
    pub(crate) fn resolve(&self, id: &Value, outcome: Result<Value, RpcError>) {
        let waiting = id.as_i64().and_then(|id| self.pending().remove(&id));
        if let Some(tx) = waiting {
            // The tool may have been cancelled meanwhile; then nobody wants it.
            let _ = tx.send(outcome);
        }
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, HashMap<i64, Reply>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// What a tool handler is given: the call it is serving and a way back to the host.
#[derive(Clone)]
pub struct Ctx {
    pub(crate) request_id: Value,
    pub(crate) progress_token: Option<Value>,
    pub(crate) client: Arc<Client>,
}

fn field(mut result: Value, key: &str) -> Result<Value, RpcError> {
    match result.get_mut(key) {
        Some(v) => Ok(v.take()),
        None => Err(RpcError::new(
            INTERNAL_ERROR,
            format!("the host's answer has no `{key}`"),
        )),
    }
}

fn wrong(key: &str) -> RpcError {
    RpcError::new(
        INTERNAL_ERROR,
        format!("the host's `{key}` has the wrong type"),
    )
}

impl Ctx {
    /// The id of the `tools/call` being served, as the host sent it.
    pub fn request_id(&self) -> &Value {
        &self.request_id
    }

    /// Every declared setting, with the owner's value or the default.
    pub async fn settings(&self) -> Result<Map<String, Value>, RpcError> {
        let r = self
            .client
            .request("alexia/settings/get", json!({}))
            .await?;
        match field(r, "settings")? {
            Value::Object(map) => Ok(map),
            _ => Err(wrong("settings")),
        }
    }

    /// Writes one of your own `status` widgets.
    pub async fn status(&self, key: &str, value: &str) -> Result<(), RpcError> {
        let params = json!({"key": key, "value": value});
        self.client.request("alexia/settings/set", params).await?;
        Ok(())
    }

    pub async fn kv_get(&self, key: &str) -> Result<Option<Value>, RpcError> {
        let params = json!({"key": key});
        let mut r = self.client.request("alexia/storage/kv/get", params).await?;
        Ok(r.get_mut("value").map(Value::take))
    }

    pub async fn kv_set(&self, key: &str, value: Value) -> Result<(), RpcError> {
        let params = json!({"key": key, "value": value});
        self.client.request("alexia/storage/kv/set", params).await?;
        Ok(())
    }

    /// Returns the new row's id.
    pub async fn insert(&self, table: &str, row: Value) -> Result<i64, RpcError> {
        let params = json!({"table": table, "row": row});
        let r = self.client.request("alexia/storage/insert", params).await?;
        field(r, "rowid")?.as_i64().ok_or_else(|| wrong("rowid"))
    }

    /// `filter` is the wire's `where`; pass `Value::Null` for every row.
    pub async fn select(
        &self,
        table: &str,
        filter: Value,
        limit: Option<u64>,
    ) -> Result<Vec<Value>, RpcError> {
        let mut params = json!({"table": table});
        if !filter.is_null() {
            params["where"] = filter;
        }
        if let Some(limit) = limit {
            params["limit"] = json!(limit);
        }
        let r = self.client.request("alexia/storage/select", params).await?;
        match field(r, "rows")? {
            Value::Array(rows) => Ok(rows),
            _ => Err(wrong("rows")),
        }
    }

    /// Calls a capability by name. The result is an MCP `CallToolResult`.
    pub async fn capability(&self, cap: &str, args: Value) -> Result<Value, RpcError> {
        let mut params = json!({"cap": cap});
        if !args.is_null() {
            params["arguments"] = args;
        }
        self.client.request("alexia/capability/call", params).await
    }

    /// `(answers, here)`: would anything answer `cap`, and is such a thing installed.
    pub async fn answers(&self, cap: &str) -> Result<(bool, bool), RpcError> {
        let params = json!({"cap": cap});
        let r = self.client.request("alexia/answers", params).await?;
        let flag = |key: &str| r[key].as_bool().ok_or_else(|| wrong(key));
        Ok((flag("answers")?, flag("here")?))
    }

    /// Does nothing when the caller did not ask for progress.
    pub async fn progress(&self, progress: f64, total: Option<f64>, message: &str) {
        let Some(token) = &self.progress_token else {
            return;
        };
        let mut params = json!({"progressToken": token, "progress": progress});
        if let Some(total) = total {
            params["total"] = json!(total);
        }
        if !message.is_empty() {
            params["message"] = json!(message);
        }
        let note = json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": params});
        if let Err(e) = wire::write(&note) {
            eprintln!("could not report progress: {e}");
        }
    }

    /// Asks the owner's model and returns the text of its answer.
    pub async fn sample(&self, messages: Value, max_tokens: u32) -> Result<String, RpcError> {
        let params = json!({"messages": messages, "maxTokens": max_tokens});
        let r = self
            .client
            .request("sampling/createMessage", params)
            .await?;
        let content = field(r, "content")?;
        // MCP allows one block or a list of them.
        let blocks = match content {
            Value::Array(blocks) => blocks,
            block => vec![block],
        };
        Ok(blocks.iter().filter_map(|b| b["text"].as_str()).collect())
    }
}
