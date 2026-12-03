// SPDX-License-Identifier: Apache-2.0
//! A whole plugin: one tool that provides `demo.greet`.

use alexia_sdk::{Ctx, Plugin, ToolResult};
use serde_json::{json, Map, Value};

async fn greet(ctx: Ctx, args: Map<String, Value>) -> ToolResult {
    let settings = match ctx.settings().await {
        Ok(s) => s,
        Err(e) => {
            return ToolResult {
                text: e.to_string(),
                is_error: true,
                ..ToolResult::default()
            }
        }
    };
    let who = args.get("who").and_then(Value::as_str).unwrap_or_default();
    let text = |key: &str, or: &'static str| {
        let value = settings.get(key).and_then(Value::as_str);
        value.unwrap_or(or).to_string()
    };
    let greeting = text("greeting", "Hello");
    let mut said = match text("tone", "warm").as_str() {
        "formal" => format!("{greeting}, {who}. A pleasure"),
        "plain" => format!("{greeting}, {who}"),
        _ => format!("{greeting}, {who} \u{2014} good to see you"),
    };
    let exclaim = settings.get("exclaim").and_then(Value::as_bool);
    said.push(if exclaim == Some(true) { '!' } else { '.' });
    ToolResult {
        text: said,
        ..ToolResult::default()
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let mut plugin = Plugin::new("hello-rust", "0.1.0");
    let schema = json!({
        "type": "object",
        "properties": {"who": {"type": "string", "description": "The name to greet."}},
        "required": ["who"],
    });
    let mut meta = Map::new();
    meta.insert("alexia/provides".into(), json!(["demo.greet"]));
    plugin.tool(
        "greet",
        "Greet someone by name. Use when the user introduces themselves or says hello.",
        schema,
        Some(meta),
        greet,
    );
    plugin.run().await
}
