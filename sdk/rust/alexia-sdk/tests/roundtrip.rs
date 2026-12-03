// SPDX-License-Identifier: Apache-2.0
//! Drives the example binary the way the hub does: JSON lines on stdio.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

struct Host {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
}

impl Host {
    fn start() -> Host {
        let mut child = Command::new(env!("CARGO_BIN_EXE_hello"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn hello");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Host {
            child,
            stdin,
            lines,
        }
    }

    fn send(&mut self, message: Value) {
        writeln!(self.stdin, "{message}").expect("write");
        self.stdin.flush().expect("flush");
    }

    fn read(&mut self) -> Value {
        let line = self
            .lines
            .recv_timeout(Duration::from_secs(60))
            .expect("a line from the plugin");
        serde_json::from_str(&line).expect("JSON")
    }

    /// Calls `greet`, answers the settings request, returns the tool's response.
    fn greet(&mut self, settings: Value) -> Value {
        self.send(json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": {"name": "greet", "arguments": {"who": "Sam"}}}));
        let asked = self.read();
        assert_eq!(asked["method"], "alexia/settings/get");
        self.send(json!({"jsonrpc": "2.0", "id": asked["id"], "result": {"settings": settings}}));
        self.read()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn initialize_answers_2025_11_25() {
    let mut host = Host::start();
    host.send(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "Alexia", "version": "3.0.0"}}}));
    let answer = host.read();
    assert_eq!(answer["id"], 1);
    assert_eq!(answer["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(answer["result"]["serverInfo"]["name"], "hello-rust");
}

#[test]
fn tools_list_has_meta_provides() {
    let mut host = Host::start();
    host.send(json!({"jsonrpc": "2.0", "id": "a", "method": "tools/list", "params": {}}));
    let answer = host.read();
    assert_eq!(answer["id"], "a");
    let tool = &answer["result"]["tools"][0];
    assert_eq!(tool["name"], "greet");
    assert_eq!(tool["_meta"]["alexia/provides"], json!(["demo.greet"]));
}

#[test]
fn tools_call_greets() {
    let mut host = Host::start();
    let answer = host.greet(json!({"greeting": "Hello", "tone": "plain", "exclaim": false}));
    assert_eq!(answer["id"], 7);
    assert_eq!(answer["result"]["content"][0]["text"], "Hello, Sam.");
    assert_eq!(answer["result"]["isError"], false);
}

#[test]
fn settings_get_round_trip() {
    let mut host = Host::start();
    let answer = host.greet(json!({"greeting": "Ahoj", "tone": "formal", "exclaim": true}));
    assert_eq!(
        answer["result"]["content"][0]["text"],
        "Ahoj, Sam. A pleasure!"
    );
}

#[test]
fn unknown_method_is_method_not_found() {
    let mut host = Host::start();
    host.send(json!({"jsonrpc": "2.0", "id": 3, "method": "nothing/here"}));
    let answer = host.read();
    assert_eq!(answer["id"], 3);
    assert_eq!(answer["error"]["code"], -32601);
}
