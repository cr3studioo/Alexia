# BOARD
| ID | Title | Phase | Model | Depends | Touches | Status | Tries | Branch | Note |
| -- | ----- | ----- | ----- | ------- | ------- | ------ | ----- | ------ | ---- |
| P0-01 | Cargo workspace skeleton | P0 | sonnet | none | v3/Cargo.toml, crate stubs | merged | 1 | cr3studioo/v3-P0-01 | |
| P0-02 | Store shared types, layout, error | P0 | opus | P0-01 | alexia-store types/layout/error | merged | 1 | cr3studioo/v3-P0-02 | |
| P0-03 | MCP wire types, host types, core bus | P0 | opus | P0-02 | alexia-mcp wire, alexia-core bus | merged | 1 | cr3studioo/v3-P0-03 | |
| P0-04 | Store: open, migration 1, sqlite-vec | P0 | opus | P0-02 | alexia-store db/migrations | merged | 1 | cr3studioo/v3-P0-04 | |
| P0-05 | Store: plugin namespaces | P0 | opus | P0-04 | alexia-store namespace | merged | 2 | cr3studioo/v3-P0-05 | |
| P0-06 | Store: secrets in Credential Manager | P0 | opus | P0-05 | alexia-store secrets | merged | 1 | cr3studioo/v3-P0-06 | |
| P0-07 | Store: the v2 importer | P0 | opus | P0-06 | alexia-store import | merged | 2 | cr3studioo/v3-P0-07 | |
| P0-08 | Manifest parsing, compatibility, discovery | P0 | opus | P0-03 | alexia-mcp manifest | merged | 3 | cr3studioo/v3-P0-08 | |
| P0-09 | The mcp-fixture test server | P0 | sonnet | P0-03 | alexia-mcp bin/mcp-fixture | merged | 1 | cr3studioo/v3-P0-09 | |
| P0-10 | Plugin process and JSON-RPC connection | P0 | opus | P0-08, P0-09 | alexia-mcp process/job/conn, Cargo.toml | merged | 2 | cr3studioo/v3-P0-10 | |
| P0-11 | McpHost: start, handshake, tools, call_tool | P0 | opus | P0-10, P0-04 | alexia-mcp host | merged | 1 | cr3studioo/v3-P0-11 | |
| P0-12 | Supervision: lazy, idle, heartbeat, backoff | P0 | opus | P0-11 | alexia-mcp host/supervise | merged | 2 | cr3studioo/v3-P0-12 | |
| P0-13 | The alexia/* layer, capabilities, purge | P0 | opus | P0-12, P0-06 | alexia-mcp host/serve | merged | 1 | cr3studioo/v3-P0-13 | |
| P0-14 | alexia-hub CLI | P0 | sonnet | P0-13, P0-07 | alexia-hub main/tests | merged | 2 | cr3studioo/v3-P0-14 | |
| P0-15 | v2 plugins conformance test | P0 | sonnet | P0-14, P0-19 | alexia-hub tests/v2_plugins | merged | 2 | cr3studioo/v3-P0-15 | |
| P0-16 | CI: v3 workflow, invariant script | P0 | sonnet | P0-15 | .github/workflows/v3.yml, v3/ci | merged | 2 | cr3studioo/v3-P0-16 |  |
| P0-17 | Purge and settings parity follow-ups | P0 | opus | P0-13 | alexia-mcp host/serve, tests/purge, tests/alexia_layer | merged | 1 | cr3studioo/v3-P0-17 | |
| P0-18 | De-flake idle_lazy_plugin_stops | P0 | sonnet | P0-12 | alexia-mcp tests/supervise.rs | merged | 1 | cr3studioo/v3-P0-18 | |
| P1-01 | Core shared types, module stubs, P1 dependencies | P1 | opus | P0-15 | v3/Cargo.toml, v3/Cargo.lock, v3/specs/INTERFACES.md, ale... | merged | 1 | cr3studioo/v3-P1-01 | |
| P1-02 | Gateway types, gateway and hub stubs | P1 | opus | P1-01 | alexia-gateway/{Cargo.toml, src/lib.rs, src/channel.rs, s... | merged | 2 | cr3studioo/v3-P1-02 |  |
| P1-03 | Store: migration 2, channel chats, spans, tries_since, env secrets | P1 | opus | P0-07 | alexia-store/{src/lib.rs, src/types.rs, src/db.rs, src/mi... | merged | 1 | cr3studioo/v3-P1-03 | |
| P1-04 | OpenAI-compatible provider and v2's free ladder | P1 | opus | P1-01 | alexia-core/{src/openai.rs, src/free.rs, tests/openai.rs} | merged | 2 | cr3studioo/v3-P1-04 |  |
| P1-05 | Free chat catalog | P1 | opus | P1-04 | alexia-core/{src/catalog.rs, tests/catalog.rs} | merged | 3 | cr3studioo/v3-P1-05 |  |
| P1-06 | Router::hedged with a latency budget | P1 | opus | P1-05, P1-03 | alexia-core/{src/router.rs, tests/router.rs} | merged | 1 | cr3studioo/v3-P1-06 |  |
| P1-07 | Lane classifier and the Lanes brain | P1 | opus | P1-01 | alexia-core/{src/lane.rs, tests/lane.rs} | merged | 1 | cr3studioo/v3-P1-07 |  |
| P1-08 | FastChat: the chat lane brain | P1 | opus | P1-06, P1-03, P0-13 | alexia-core/{src/chat.rs, tests/chat.rs} | merged | 1 | cr3studioo/v3-P1-08 |  |
| P1-09 | Telegram Bot API client | P1 | opus | P1-02 | alexia-gateway/{src/channels/telegram/api.rs, tests/teleg... | merged | 1 | cr3studioo/v3-P1-09 |  |
| P1-10 | Telegram channel: poll, pairing, offsets, buttons | P1 | opus | P1-09, P1-03 | alexia-gateway/{src/channels/mod.rs, src/channels/telegra... | merged | 3 | cr3studioo/v3-P1-10 |  |
| P1-11 | Gateway loop: ack, merge, steer, drafts, spans | P1 | opus | P1-02, P1-03 | alexia-gateway/{src/gateway.rs, tests/gateway.rs} | merged | 2 | cr3studioo/v3-P1-11 |  |
| P1-12 | Approvals and voice notes | P1 | opus | P1-11 | alexia-gateway/{src/ask.rs, src/voice.rs, tests/ask_voice... | merged | 1 | cr3studioo/v3-P1-12 |  |
| P1-13 | V2Bridge: v2 core as the task lane | P1 | opus | P1-02, P1-03 | alexia-hub/src/bridge.rs | merged | 2 | cr3studioo/v3-P1-13 |  |
| P1-14 | v2: parallel tool calls | P1 | opus | none | packages/core/src/agent.ts, packages/core/test/agent.test.ts | merged | 1 | cr3studioo/v3-P1-14 | |
| P1-15 | Latency dashboard | P1 | sonnet | P1-02, P1-03 | alexia-hub/src/latency.rs | merged | 2 | cr3studioo/v3-P1-15 |  |
| P1-16 | Hub watchdog | P1 | sonnet | P1-02 | alexia-hub/src/watchdog.rs | merged | 1 | cr3studioo/v3-P1-16 | |
| P1-17 | Hub wiring and CLI | P1 | sonnet | P1-07, P1-08, P1-10, P1-12, P1-13, P1-15, P1-16, P1-25 | v3/Cargo.toml, hub Cargo.toml/main.rs/media.rs/tests/cli_p1.rs, Cargo.lock | merged | 1 | cr3studioo/v3-P1-17 |  |
| P1-18 | End-to-end latency test | P1 | sonnet | P1-17, P1-26 | alexia-hub/tests/telegram_e2e.rs | merged | 2 | cr3studioo/v3-P1-18 | |
| P0-19 | Host display name and unwritten tables | P0 | opus | P0-13 | alexia-mcp lib.rs, tests/alexia_layer; alexia-store namespace | merged | 2 | cr3studioo/v3-P0-19 | |
| P0-20 | De-flake idle_lazy_plugin_stops, round 2 | P0 | sonnet | P0-18 | alexia-mcp tests/supervise.rs | merged | 1 | cr3studioo/v3-P0-20 | |
| P0-21 | Purge keeps going when one step fails | P0 | sonnet | P0-17 | alexia-store secrets, alexia-mcp host purge, tests/purge | merged | 1 | cr3studioo/v3-P0-21 | |
| P0-22 | Close idle-stop vs incoming-call race | P0 | opus | P0-21 | alexia-mcp host, supervise, tests/supervise | merged | 1 | cr3studioo/v3-P0-22 |  |
| P0-23 | v2 conformance: real junction assert, temp cleanup | P0 | sonnet | P0-15 | alexia-hub tests/v2_plugins | merged | 2 | cr3studioo/v3-P0-23 | |
| P0-24 | invariants.mjs: out-of-line test mod, header | P0 | sonnet | P0-16 | v3/ci/invariants.mjs | merged | 1 | cr3studioo/v3-P0-24 | |
| P0-25 | One plugin-id rule | P0 | sonnet | P0-21, P0-22 | alexia-store lib/namespace/secrets/import, alexia-mcp manifest/host, alexia-hub main | merged | 1 | cr3studioo/v3-P0-25 |  |
| P1-19 | Watchdog hardening | P1 | sonnet | P1-16 | alexia-hub/src/watchdog.rs | merged | 1 | cr3studioo/v3-P1-19 | |
| P1-20 | Hub: latency offsets and hidden console | P1 | sonnet | none | alexia-hub/src/{latency.rs, watchdog.rs}, INTERFACES.md | merged | 1 | cr3studioo/v3-P1-20 |  |
| P1-21 | Telegram api: file transfers and retry_after | P1 | sonnet | none | alexia-gateway telegram/api.rs, tests/telegram_api.rs | merged | 1 | cr3studioo/v3-P1-21 |  |
| P1-22 | Core: tool rows on the wire, catalog temp file | P1 | sonnet | none | alexia-core openai.rs, catalog.rs, tests | merged | 1 | cr3studioo/v3-P1-22 |  |
| P1-23 | Gateway: spawned tasks on the tracker | P1 | opus | none | alexia-gateway/{src/gateway.rs, tests/gateway.rs} | merged | 1 | cr3studioo/v3-P1-23 |  |
| P1-24 | v2 agent: dangling tool ids at the ceiling | P1 | sonnet | none | packages/core/src/agent.ts, test/agent.test.ts | merged | 1 | cr3studioo/v3-P1-24 |  |
| P1-25 | One time helper; brain spans measured from the turn | P1 | opus | P1-20, P1-22, P1-23, P0-25 | store types/db/import, core lib/catalog/router/lane/chat+tests, gateway.rs, hub bridge/watchdog/latency, INTERFACES | merged | 1 | cr3studioo/v3-P1-25 |  |
| P0-26 | De-flake junk_is_skipped_and_logged | P0 | sonnet | none | alexia-mcp tests/conn.rs | merged | 1 | cr3studioo/v3-P0-26 |  |
| P1-26 | Documents to task lane; no empty turns; bounded fetches | P1 | opus | P1-07, P1-17, P1-23, P1-25 | core brain/lane/chat+tests, gateway channel/gateway+test, hub bridge/Cargo.toml, INTERFACES.md | merged | 1 | cr3studioo/v3-P1-26 | |
| P1-27 | De-flake call_at_idle_deadline_never_gone | P1 | sonnet | none | alexia-mcp tests/supervise.rs | merged | 1 | cr3studioo/v3-P1-27 |  |
| P1-28 | Telegram stays inside the gateway; one base64 | P1 | sonnet | P1-10, P1-17 | ci/invariants.mjs, gateway Cargo.toml + telegram/mod.rs, Cargo.lock | merged | 1 | cr3studioo/v3-P1-28 | |
| P1-29 | Telegram: finish only what was delivered; pairing closes once paired | P1 | opus | P1-28 | gateway telegram/mod.rs, tests/telegram_channel.rs | merged | 1 | cr3studioo/v3-P1-29 | |
| P1-30 | Approvals: test the 10-minute give-up and scheduled jobs | P1 | sonnet | P1-28 | gateway Cargo.toml, tests/ask_voice.rs | merged | 1 | cr3studioo/v3-P1-30 | |
| P1-31 | v2 agent: dangling tool ids on a stop | P1 | sonnet | none | packages/core/src/agent.ts, test/agent.test.ts | merged | 1 | cr3studioo/v3-P1-31 | |
| P1-32 | Hub run: clean stop on every exit, Ctrl+C wins, boot prune | P1 | sonnet | none | alexia-hub src/main.rs, tests/cli_p1.rs | merged | 1 | cr3studioo/v3-P1-32 | |
| P1-33 | The 50-real-message latency run | P1 | sonnet | P1-18 | v3/ops/reports/P1-latency.md | merged | 1 | cr3studioo/v3 | owner waived 50; 3 real msgs, ack max 86 ms |
| P1-34 | secret import-v2: copy v2 secrets into v3, once | P1 | opus | none | store secrets.rs+tests/v2_secrets.rs, gateway channels/mod.rs, hub main.rs, INTERFACES.md | merged | 1 | cr3studioo/v3-P1-34 | owner runs import once |
| P1-35 | Time the bridge's save; synchronous = NORMAL in WAL | P1 | opus | none | hub bridge.rs, store db.rs | merged | 1 | cr3studioo/v3-P1-35 | |
| P2-01 | Core P2 types, module stubs, dependencies, INTERFACES.md | P2 | opus | P1-18 | v3/Cargo.toml, v3/Cargo.lock, v3/specs/INTERFACES.md, alexia-core/{Cargo.toml, src/lib.... | merged | 1 | cr3studioo/v3-P2-01 | |
| P2-02 | MCP host P2 interfaces: host calls, reviewed, wasm stub | P2 | sonnet | P2-01 | v3/Cargo.lock, v3/specs/INTERFACES.md, alexia-mcp/{Cargo.toml, src/lib.rs, src/wasm.rs ... | merged | 1 | cr3studioo/v3-P2-02 | P2-22: lock+fail-open notes |
| P2-03 | Store: migration 3 (audit, live runs, approvals, jobs) | P2 | opus | none | alexia-store/{src/lib.rs, src/types.rs, src/db.rs, src/migrations.rs, tests/p2.rs} | merged | 1 | cr3studioo/v3-P2-03 | |
| P2-04 | Tools on the OpenAI-compatible wire | P2 | sonnet | P2-01 | alexia-core/{src/openai.rs, tests/openai.rs} | merged | 1 | cr3studioo/v3-P2-04 | |
| P2-05 | Candidates know tools, vision and context; rank by what a re | P2 | sonnet | P2-01 | alexia-core/{src/catalog.rs, src/router.rs, tests/router.rs, tests/catalog.rs} | merged | 1 | cr3studioo/v3-P2-05 | |
| P2-06 | The asker exists before the gateway | P2 | sonnet | P2-01 | alexia-gateway/{src/lib.rs, src/gateway.rs, src/ask.rs, tests/gateway.rs, tests/ask_voi... | merged | 1 | cr3studioo/v3-P2-06 | |
| P2-07 | Steering into a running run | P2 | sonnet | P2-06 | alexia-core/{src/brain.rs, tests/types.rs, tests/chat.rs, tests/lane.rs}, alexia-gatewa... | merged | 2 | cr3studioo/v3-P2-07 | |
| P2-08 | Media takes a cancel token | P2 | sonnet | P2-07 | alexia-gateway/{src/channel.rs, src/voice.rs, src/gateway.rs, tests/ask_voice.rs}, alex... | merged | 1 | cr3studioo/v3-P2-08 | (see LOG) |
| P2-09 | Hub: dead code and stale allow(dead_code) | P2 | sonnet | none | alexia-hub/src/{latency.rs, watchdog.rs} | merged | 1 | cr3studioo/v3-P2-09 | stale comments watchdog.rs:2,4 |
| P2-10 | Secrets: no echo, read errors kept, in-memory only for tests | P2 | sonnet | none | alexia-store/{src/secrets.rs, tests/secrets.rs, tests/v2_secrets.rs}, alexia-hub/{src/m... | merged | 1 | cr3studioo/v3-P2-10 | |
| P2-11 | Channels exception narrowed to service names | P2 | sonnet | P2-01 | v3/ci/invariants.mjs, alexia-gateway/src/channels/mod.rs | merged | 2 | cr3studioo/v3-P2-11 | INTERFACES.md row needs bot-api marker |
| P2-12 | Permission modes, scope, never-touch, spoken boundaries | P2 | opus | P2-01 | alexia-core/{src/permissions.rs, tests/permissions.rs} | merged | 3 | cr3studioo/v3-P2-12 | follow-up P2-42 |
| P2-13 | The safety checker | P2 | opus | P2-01 | alexia-core/{src/checker.rs, tests/checker.rs} | merged | 1 | cr3studioo/v3-P2-13 | |
| P2-14 | Redaction before cloud | P2 | sonnet | P2-01 | alexia-core/{src/redact.rs, tests/redact.rs} | merged | 3 | cr3studioo/v3-P2-14 | |
| P2-15 | Trimming the step trace | P2 | sonnet | P2-01 | alexia-core/{src/trim.rs, tests/trim.rs} | merged | 2 | cr3studioo/v3-P2-15 | |
| P2-16 | System prompt, skills, injection guard | P2 | sonnet | P2-01 | alexia-core/{src/prompt.rs, tests/prompt.rs} | merged | 1 | cr3studioo/v3-P2-16 | |
| P2-17 | Router for task steps: model per job, $0 cap, catalog news | P2 | sonnet | P2-04, P2-05, P2-14 | alexia-core/{src/router.rs, src/catalog.rs, tests/router_steps.rs} | merged | 1 | cr3studioo/v3-P2-17 | ctx_c4932a2b7e3b |
| P2-18 | Tooling over the MCP host | P2 | sonnet | P2-02 | alexia-core/{src/tools.rs, tests/tools.rs} | merged | 2 | cr3studioo/v3-P2-18 | follow-up P2-50 |
| P2-19 | Trace, runs and the audit log | P2 | sonnet | P2-01, P2-03, P2-14 | alexia-core/{src/trace.rs, tests/trace.rs} | merged | 2 | cr3studioo/v3-P2-19 | |
| P2-20 | The agent loop | P2 | opus | P2-07, P2-12, P2-13, P2-14, P2-15, P2-16, P2-17, P2-18, P2-19, P2-45, P2-59 | alexia-core/{src/agent.rs, tests/agent.rs} | merged | 1 | cr3studioo/v3-P2-20 | |
| P2-21 | Upcalls: sampling, tasks for plugins, elicit, roots, attachm | P2 | sonnet | P2-20, P2-02, P2-72 | alexia-core/{src/upcalls.rs, tests/upcalls.rs} | merged | 2 | cr3studioo/v3-P2-21 | |
| P2-22 | MCP: compute/run locally, host-answered capabilities | P2 | sonnet | P2-02 | alexia-mcp/{src/serve.rs, src/host.rs, src/bin/mcp-fixture.rs, tests/compute.rs} | merged | 1 | cr3studioo/v3-P2-22 | follow-up P2-44 |
| P2-23 | Hot reload of plugins | P2 | sonnet | P2-22 | alexia-mcp/{src/host.rs, src/supervise.rs, tests/reload.rs} | merged | 1 | cr3studioo/v3-P2-23 | |
| P2-24 | WASM plugins in a capability sandbox | P2 | sonnet | P2-23, P2-47 | alexia-mcp/{src/wasm.rs, src/host.rs, fixtures/wasm-hello/**, tests/fixtures/wasm-hello... | merged | 1 | cr3studioo/v3-P2-24 | rust-version 1.87 follow-up |
| P2-25 | Commands | P2 | sonnet | P2-20, P2-45, P2-72, P2-36 | alexia-core/{src/commands.rs, tests/commands.rs} | merged | 3 | cr3studioo/v3-P2-25 | |
| P2-26 | Resume after restart; jobs that run for days | P2 | sonnet | P2-20, P2-72 | alexia-core/{src/resume.rs, tests/resume.rs} | merged | 1 | cr3studioo/v3-P2-26 | |
| P2-27 | Parallel helpers | P2 | sonnet | P2-20, P2-72 | alexia-core/{src/helpers.rs, tests/helpers.rs} | merged | 2 | cr3studioo/v3-P2-27 | |
| P2-28 | Undo | P2 | sonnet | P2-20, P2-72 | alexia-core/{src/undo.rs, tests/undo.rs} | merged | 1 | cr3studioo/v3-P2-28 | |
| P2-29 | Approvals inbox | P2 | sonnet | P2-03, P2-06, P2-08 | alexia-gateway/{src/ask.rs, tests/approvals.rs} | merged | 1 | cr3studioo/v3-P2-29 | ctx_fbfeef8c3b31 |
| P2-30 | Scheduled jobs | P2 | sonnet | P2-01, P2-03 | alexia-scheduler/{Cargo.toml, src/lib.rs, tests/scheduler.rs}, v3/Cargo.lock | merged | 2 | cr3studioo/v3-P2-30 | |
| P2-31 | Managed llama.cpp, speculative decoding | P2 | sonnet | P2-01 | alexia-core/{src/local.rs, tests/local.rs} | merged | 3 | cr3studioo/v3-P2-31 | |
| P2-32 | GPU: fit, load cap, steps aside for games | P2 | sonnet | P2-01 | alexia-core/{src/gpu.rs, tests/gpu.rs} | merged | 1 | cr3studioo/v3-P2-32 | |
| P2-33 | Hugging Face import and GGUF split files | P2 | sonnet | P2-01 | alexia-core/{src/hf.rs, tests/hf.rs} | merged | 2 | cr3studioo/v3-P2-33 | |
| P2-34 | Local vision, local embeddings, the local checker model | P2 | sonnet | P2-31, P2-32, P2-33, P2-21 | alexia-core/{src/local.rs, src/upcalls.rs, tests/local_jobs.rs} | merged | 1 | cr3studioo/v3-P2-34 | |
| P2-35 | Subscriptions through their official CLIs | P2 | sonnet | P2-17 | alexia-core/{src/subscription.rs, tests/subscription.rs} | merged | 1 | cr3studioo/v3-P2-35 | |
| P2-36 | Compare two models | P2 | sonnet | P2-17 | alexia-core/{src/compare.rs, tests/compare.rs} | merged | 4 | cr3studioo/v3-P2-36 | |
| P2-37 | Encrypted database at rest | P2 | opus | P2-02, P2-03, P2-10 | v3/Cargo.toml, v3/Cargo.lock, alexia-store/{Cargo.toml, src/db.rs, src/encrypt.rs, src/... | merged | 1 | cr3studioo/v3-P2-37 | crash-recovery follow-up (review) |
| P2-38 | Hub wiring: Agent is the brain, bridge deleted | P2 | opus | P2-08..P2-11, P2-20..P2-37, P2-42, P2-44, P2-45, P2-46, P2-47, P2-50, P2-60, P2-62, P2-73, P2-74 | alexia-hub/{Cargo.toml, src/main.rs, src/bridge.rs (delete), src/media.rs, tests/cli_p2... | merged | 1 | cr3studioo/v3-P2-38 | |
| P2-39 | End-to-end: the agent on the real binary | P2 | sonnet | P2-38, P2-43 | alexia-hub/tests/{agent_e2e.rs, telegram_e2e.rs, common/mod.rs} | merged | 1 | cr3studioo/v3-P2-39 | |
| P2-40 | Every v2 plugin on the Rust host | P2 | sonnet | P2-38 | alexia-hub/tests/v2_plugins.rs | merged | 1 | cr3studioo/v3-P2-40 | |
| P2-41 | Twenty real tasks on the PC | P2 | sonnet | P2-39, P2-40, P2-48 | v3/ops/reports/P2-tasks.md | dropped | 0 | | owner waived (A-19); P2D verifies on the real app |
| P2-42 | Permissions fail closed: trailing dots, bad boundary entries | P2 | sonnet | P2-12 | alexia-core/{src/permissions.rs, tests/permissions.rs} | merged | 1 | cr3studioo/v3-P2-42 | |
| P2-43 | telegram_e2e ack check survives a loaded machine | P2 | sonnet | none | alexia-hub/{tests/telegram_e2e.rs, src/latency.rs} | merged | 3 | cr3studioo/v3-P2-43 | |
| P2-44 | compute/run: checked path used; copies no collide/leak | P2 | sonnet | P2-22 | alexia-mcp/{src/serve.rs, tests/compute.rs} | merged | 1 | cr3studioo/v3-P2-44 | |
| P2-45 | McpHost::manifests, the agent's source of plugin commands and skills | P2 | sonnet | P2-23 | alexia-mcp/{src/host.rs, tests/manifests.rs} | merged | 1 | cr3studioo/v3-P2-45 | |
| P2-46 | Permissions fail closed: kv read errors, unannotated deletes, ~ and file:// paths | P2 | opus | P2-42 | alexia-core/{src/permissions.rs, tests/permissions.rs} | merged | 1 | cr3studioo/v3-P2-46 | FILE:// uppercase follow-up |
| P2-47 | MCP: plugin requests keep cancel and progress; tools unreviewed until read | P2 | opus | P2-45 | alexia-mcp/{src/conn.rs, src/host.rs, src/serve.rs, src/bin/mcp-fixture.rs, tests/conn.rs, tests/compute.rs} | merged | 1 | cr3studioo/v3-P2-47 | |
| P2-48 | Hub: the P2 CLI verbs | P2 | opus | P2-38 | alexia-hub/{src/main.rs, tests/cli_p2.rs} | merged | 1 | cr3studioo/v3-P2-48 | |
| P2-49 | Small cleanups: trim's helpers private, one now_ms | P2 | sonnet | none | alexia-core/{src/trim.rs, tests/trim.rs}, alexia-gateway/src/channels/telegram/mod.rs | merged | 1 | cr3studioo/v3-P2-49 | |
| P2-50 | Tooling: no UNC paths from file URIs; call() applies list() limits | P2 | sonnet | P2-18 | alexia-core/{src/tools.rs, tests/tools.rs} | merged | 1 | cr3studioo/v3-P2-50 | |
| P2-51 | Core safety edges: odd file URIs, skill symlinks, secret JSON keys | P2 | opus | none | alexia-core/{permissions,prompt,redact}+tests, INTERFACES.md | merged | 1 | cr3studioo/v3-P2-51 | ctx_32aa086e89a4 |
| P2-52 | rust-version 1.87 | P2 | sonnet | none | v3/Cargo.toml | merged | 1 | cr3studioo/v3-P2-52 | ctx_c2bdcdb7adbf |
| P2-53 | OpenAI wire: unanswered calls, odd deltas, nameless calls | P2 | sonnet | none | alexia-core/{src/openai.rs, tests/openai.rs} | merged | 1 | cr3studioo/v3-P2-53 | ctx_933217f350f0 |
| P2-54 | Store: encryption crash-safe, no keychain in tests; resume start | P2 | opus | P2-51 | alexia-store/{encrypt,db,tests}, alexia-core/{trace}+tests, INTERFACES.md | merged | 1 | cr3studioo/v3-P2-54 | |
| P2-55 | MCP: early cancel reaches request; WASM compile off runtime | P2 | opus | P2-52 | alexia-mcp/{conn,wasm,host}+tests | merged | 1 | cr3studioo/v3-P2-55 | |
| P2-56 | Scheduler: one-shot survives shutdown; Every no overlap | P2 | opus | none | alexia-scheduler/{src/lib.rs, tests/scheduler.rs} | merged | 1 | cr3studioo/v3-P2-56 | |
| P2-57 | Local models: hf hashing/cache/paths; GPU parsing | P2 | sonnet | none | alexia-core/{hf,gpu}+tests | merged | 1 | cr3studioo/v3-P2-57 | ctx_905ac878e85b |
| P2-58 | Gateway: file message not overtaken by steers | P2 | sonnet | P2-38 | alexia-gateway/{src/gateway.rs, tests/gateway.rs} | deferred | 0 | | after P2 (CEO: finish faster) |
| P2-59 | Chat lane redacted: hedged redacts every cloud request | P2 | opus | P2-17 | alexia-core/{router.rs, tests/router.rs, router_steps.rs, chat.rs} | merged | 1 | cr3studioo/v3-P2-59 | ctx_ede66379757c |
| P2-60 | Scheduler tools hold Weak<Scheduler>; no wiring cycle | P2 | opus | P2-56 | alexia-scheduler/{src/lib.rs, tests/scheduler.rs} | merged | 1 | cr3studioo/v3-P2-60 | |
| P2-61 | One file URI decoder; no network paths; undo stays in plugin | P2 | opus | P2-51 | alexia-mcp/{uri,lib,serve}+tests, alexia-core/{permissions,tools}+tests | merged | 2 | cr3studioo/v3-P2-61 | |
| P2-62 | New plugins unreviewed; GPU watcher hands hub what it needs | P2 | opus | P2-55, P2-57 | alexia-mcp/{host,supervise,tests/hold.rs}, alexia-core/{gpu}+tests | merged | 2 | cr3studioo/v3-P2-62 | |
| P2-63 | One redaction of secrets, in alexia-mcp | P2 | opus | P2-38, P2-61 | alexia-mcp/{Cargo.toml,redact,process,lib}+tests, Cargo.lock, alexia-core/redact | deferred | 0 | | after P2 (CEO: finish faster) |
| P2-64 | One Job Object, scheduled approvals own chat, stricter name check | P2 | sonnet | P2-38, P2-63 | alexia-mcp/lib.rs, alexia-core/local.rs, gateway/{ask.rs,approvals}, ci/invariants.mjs | deferred | 0 | | after P2 (CEO: finish faster) |
| P2-65 | Store: test dirs cleaned, keychain probe per process, plain kept | P2 | opus | P2-54 | alexia-store/{tests/*, src/secrets.rs, src/encrypt.rs} | merged | 1 | cr3studioo/v3-P2-65 | |
| P2-66 | MCP: test folders cleaned up | P2 | sonnet | P2-55, P2-61 | alexia-mcp/tests/{scratch,alexia_layer,compute,host,manifest(s),purge,reload,supervise,types_p2,wasm}.rs | merged | 1 | cr3studioo/v3-P2-66 | |
| P2-67 | Core: test dirs cleaned; registry export unique per call | P2 | opus | P2-61, P2-62 | alexia-core/{tests/*, src/gpu.rs} | merged | 1 | cr3studioo/v3-P2-67 | |
| P2-68 | Router: notes per run, keychain cached, bad pins said | P2 | opus | P2-20 | alexia-core/{src/router.rs, tests/router_steps.rs, src/agent.rs} | merged | 1 | cr3studioo/v3-P2-68 | |
| P2-69 | OpenAI wire: blank text empty; answered by next tool turns | P2 | sonnet | none | alexia-core/{src/openai.rs, tests/openai.rs} | merged | 1 | cr3studioo/v3-P2-69 | |
| P2-70 | Gateway: unsent question not a denial; test dirs cleaned | P2 | opus | P2-58, P2-64 | alexia-gateway/{src/ask.rs, tests/*} | deferred | 0 | | after P2 (CEO: finish faster) |
| P2-71 | Hub and MCP conn tests: test folders cleaned up | P2 | sonnet | P2-39, P2-48, P2-63, P2-66 | alexia-hub/{tests/*, src/media.rs}, alexia-mcp/tests/conn.rs | deferred | 0 | | after P2 (CEO: finish faster) |
| P2-72 | Agent exposes its parts | P2 | sonnet | P2-20 | alexia-core/{src/agent.rs, tests/agent.rs} | merged | 1 | cr3studioo/v3-P2-72 | |
| P2-73 | Agent: slash commands only from the owner's chat; attached f | P2 | opus | P2-21, P2-25, P2-68 | alexia-core/{src/agent.rs, tests/agent.rs, src/commands.rs, tests/commands.rs} | merged | 1 | cr3studioo/v3-P2-73 | |
| P2-74 | Scheduler: no slash-command prompts; only a shutdown keeps a | P2 | opus | none | alexia-scheduler/{src/lib.rs, tests/scheduler.rs} | merged | 1 | cr3studioo/v3-P2-74 | |
| P2-75 | Agent loop edges: a stop mid-gate is recorded, the asked mod | P2 | opus | P2-73, P2-27 | alexia-core/{src/agent.rs, tests/agent.rs} | deferred | 0 | | after P2 (CEO: finish faster) |
| P2-76 | One permission gate: undo and plugin commands go through the | P2 | opus | P2-75, P2-77, P2-25, P2-28 | alexia-core/{src/agent.rs, tests/agent.rs, src/undo.rs, tests/undo.rs, src/commands.rs, te | deferred | 0 | | after P2 (CEO: finish faster) |
| P2-77 | Router: a local job never leaves the computer; compare redac | P2 | opus | P2-68, P2-73 | alexia-core/{src/router.rs, tests/router_steps.rs, src/compare.rs, tests/compare.rs, src/c | deferred | 0 | | after P2 (CEO: finish faster) |
| P2-78 | Tooling: a plugin's file link is sent only from where the pl | P2 | opus | P2-67 | alexia-core/{src/tools.rs, tests/tools.rs} | dropped | 0 | | superseded by P7-50 (final review) |
| P2-79 | Subscriptions: a clean environment, no Codex shell on tool o | P2 | opus | none | alexia-core/{src/subscription.rs, tests/subscription.rs} | merged | 2 | cr3studioo/v3-P2-79 | |
| P2-80 | Resume: a live job's age counts from its last step; every en | P2 | sonnet | none | alexia-core/{src/resume.rs, tests/resume.rs} | merged | 1 | cr3studioo/v3-P2-80 | |
| P2-81 | Say goes to its run's chat and carries the run's files | P2 | sonnet | P2-48, P2-70, P2-74, P2-80 | alexia-core/{src/bus.rs, src/resume.rs, tests/resume.rs}, alexia-scheduler/{src/lib.rs, te | deferred | 0 | | after P2 (CEO: finish faster) |
| P2-82 | MCP: a WASM start that is given up on stops the module; comp | P2 | opus | P2-66 | alexia-mcp/{src/wasm.rs, tests/wasm.rs, src/serve.rs, tests/compute.rs} | merged | 1 | cr3studioo/v3-P2-82 | |
| P2D-01 | alexia-api: server, gate, static shell, hub wiring | P2D | opus | P2-39 | alexia-api/**, alexia-hub/{main.rs,tests/window.rs}, INTERFACES.md, invariants.mjs | merged | 1 | cr3studioo/v3-P2D-01 | |
| P2D-02 | Contract: record v2 answers, replay against hub | P2D | sonnet | P2D-01 | alexia-hub/{tools/record-v2.mjs,tests/contract*} | merged | 1 | cr3studioo/v3-P2D-02 | |
| P2D-03 | Core seam: window origin, progress, step frames, asker | P2D | opus | none | alexia-core/**, alexia-gateway/{lib,ask,gateway}, alexia-scheduler/lib | merged | 1 | cr3studioo/v3-P2D-03 | |
| P2D-04 | State, setup and settings | P2D | opus | P2D-02 | alexia-api/{state.rs,tests/state.rs} | merged | 1 | cr3studioo/v3-P2D-04 | |
| P2D-05 | Chat in the window: stream, stop, approve, commands, files | P2D | opus | P2D-02, P2D-03 | alexia-api/{chat,offers}, alexia-hub/main.rs | merged | 2 | cr3studioo/v3-P2D-05 | |
| P2D-06 | Plugins screen: panes, settings, trust, install, servers | P2D | opus | P2D-02 | alexia-api/plugins, alexia-mcp/{host.rs,tests/servers.rs} | merged | 2 | cr3studioo/v3-P2D-06 | |
| P2D-07 | Board: tables, actions, learned skills | P2D | opus | P2D-02 | alexia-api/{board,learned} | merged | 1 | cr3studioo/v3-P2D-07 | |
| P2D-08 | Library: plugins and skills from the shelf | P2D | opus | P2D-02, P2D-06 | alexia-api/library | merged | 2 | cr3studioo/v3-P2D-08 | |
| P2D-09 | Local models and local stats | P2D | opus | P2D-02 | alexia-api/local_models, alexia-core/{hf.rs,local.rs} | merged | 1 | cr3studioo/v3-P2D-09 | |
| P2D-10 | Compute screen, no paired computers | P2D | opus | P2D-02 | alexia-api/compute | merged | 1 | cr3studioo/v3-P2D-10 | |
| P2D-11 | Image editor and research viewer | P2D | opus | P2D-02, P2D-03 | alexia-api/{editor,research} | merged | 1 | cr3studioo/v3-P2D-11 | |
| P2D-12 | PC actions proven; hub runs in owner session | P2D | opus | P2D-04, P2D-05, P2D-06 | alexia-hub/{Cargo.toml,watchdog.rs,tests/pc_actions.rs} | merged | 1 | cr3studioo/v3-P2D-12 | |
| P2D-13 | Tauri shell starts or attaches to the hub | P2D | opus | P2D-01 | src-tauri/src/main.rs, scripts/sidecar.mjs | merged | 2 | cr3studioo/v3-P2D-13 | |
| P2D-14 | Coverage and loopback checks | P2D | sonnet | P2D-04..P2D-13 | v3/ci/invariants.mjs, contract/gate.json | merged | 1 | cr3studioo/v3-P2D-14 | |
| P2D-15 | End to end on the real app on this PC | P2D | sonnet | P2D-01..P2D-14 | v3/ops/reports/P2D-e2e.md, p2d-e2e.ps1 | merged | 1 | cr3studioo/v3-P2D-15 | |
| P2D-16 | Computer plugin: real focus, no typing into the wrong window | P2D | opus | none | plugins/computer/{windows.js,index.js,test/windows.test.js} | merged | 1 | cr3studioo/v3-P2D-16 | |
| P2D-17 | Computer plugin: typing guard follows what a plan opens (front(), openApp, UWP, replay) | P2D | opus | P2D-16 | plugins/computer/{windows,index,task,replay,desktop}.js + tests | merged | 1 | cr3studioo/v3-P2D-17 | |
| P2D-18 | Computer plugin: open_url targets the browser only once it is in front | P2D | opus | P2D-17 | plugins/computer/{task,replay,index}.js + tests | merged | 1 | cr3studioo/v3-P2D-18 | |
| P2D-19 | Computer plugin: elements sees the window a turn just opened (pc_actions 5x) | P2D | opus | P2D-18 | plugins/computer/{windows,index}.js + test, pc_actions.rs if racy | merged | 1 | cr3studioo/v3-P2D-19 | |
| P3-00 | P2D carry-over: private sessions atomic, no user name in fixtures (L3, L5) | P3 | opus | none | alexia-store/{src/db.rs, tests/kv_update.rs}, alexia-api/{src/lib.rs, src/private.rs (n... | merged | 1 | cr3studioo/v3-P3-00 | tests weaker than spec; ok |
| P3-01 | P2D carry-over: one home for alexia-api's helpers, stale allows gone (L1, L2) | P3 | sonnet | P3-00 | alexia-api/src/{util.rs (new), lib.rs, json.rs, chat.rs, plugins.rs, offers.rs, gate.rs... | merged | 1 | cr3studioo/v3-P3-01 | CEO removed dead ResearchState |
| P3-02 | INTERFACES and capabilities for P3 | P3 | opus | none | v3/specs/INTERFACES.md, docs/spec/capabilities.md | merged | 1 | cr3studioo/v3-P3-02 | merged by planner, no review |
| P3-03 | Ten plugin skeletons and the lockfile | P3 | sonnet | P3-02 | plugins/{google-account, microsoft-account, day-planner, mail-desk, task-list, page-wat... | merged | 1 | cr3studioo/v3-P3-03 |  |
| P3-04 | Store migration 4 (notices, mutes) and the bus additions | P3 | opus | P3-00, P3-02 | alexia-store/{src/migrations.rs, src/db.rs, src/types.rs, src/lib.rs, tests/notices.rs}... | merged | 2 | cr3studioo/v3-P3-04 | |
| P3-05 | McpHost: call every provider of a capability | P3 | opus | P3-02 | alexia-mcp/{src/host.rs, src/bin/mcp-fixture.rs, tests/fanout.rs} | merged | 2 | cr3studioo/v3-P3-05 | |
| P3-06 | Act silently: the proactive permission rule and the owner's list | P3 | opus | P3-02 | alexia-core/{src/run.rs, src/permissions.rs, src/agent.rs, tests/silent.rs} | merged | 2 | cr3studioo/v3-P3-06 | |
| P3-07 | Scheduler: watches, quiet hours, pause | P3 | opus | P3-04 | alexia-scheduler/{src/lib.rs, src/watch.rs, src/quiet.rs, src/notices.rs, src/decide.rs... | merged | 2 | cr3studioo/v3-P3-07 | quiet hours default off; set 00-08 in P3-31/33 |
| P3-08 | Scheduler: notice intake, the decider, deadline radar | P3 | opus | P3-05, P3-07 | alexia-scheduler/{src/notices.rs, src/decide.rs, src/lib.rs, tests/decide.rs, tests/int... | merged | 2 | cr3studioo/v3-P3-08 | d789634 |
| P3-09 | Scheduler: morning brief, evening wrap-up, weekly review, while you were away | P3 | opus | P3-08 | alexia-scheduler/{src/brief.rs, src/lib.rs, tests/brief.rs} | merged | 2 | cr3studioo/v3-P3-09 | 9176d74 |
| P3-10 | Scheduler: follow-through, check-ins, overnight errands, reminders and timers | P3 | opus | P3-09 | alexia-scheduler/{src/follow.rs, src/lib.rs, tests/follow.rs}, alexia-core/src/prompt.rs | merged | 1 | cr3studioo/v3-P3-10 | merged + description fix |
| P3-11 | Scheduler: patterns, routine, automation and skill suggestions | P3 | opus | P3-10 | alexia-scheduler/{src/patterns.rs, src/lib.rs, tests/patterns.rs} | merged | 1 | cr3studioo/v3-P3-11 | Opus review approve |
| P3-12 | Gateway: notice buttons, feedback, quick capture, owner activity | P3 | sonnet | P3-01, P3-04 | alexia-gateway/{src/gateway.rs, src/channel.rs, src/channels/telegram/mod.rs, src/chann... | merged | 1 | cr3studioo/v3-P3-12 | Later time shown in UTC (LATER) |
| P3-13 | Memory: recall by meaning, sources, corrections, forget | P3 | sonnet | P3-02 | plugins/memory/{search.js, capture.js, index.js, plugin.json, test/search.test.js, test... | merged | 2 | cr3studioo/v3-P3-13 |  |
| P3-14 | Memory: life graph, people, goals, contacts, people nudges | P3 | sonnet | P3-13 | plugins/memory/{graph.js (new), capture.js, index.js, plugin.json, test/graph.test.js} | merged | 2 | cr3studioo/v3-P3-14 | CEO added genitive weekdays |
| P3-15 | Memory: timeline, nightly tidy-up, profile file, import, locked facts | P3 | sonnet | P3-14 | plugins/memory/{timeline.js (new), import.js (new), garden.js, profile.js, index.js, pl... | merged | 3 | cr3studioo/v3-P3-15 | opus fixer; locks everywhere |
| P3-16 | Core: learn from every conversation, one memory, locked memory stays locked | P3 | opus | P3-00, P3-06, P3-12 | alexia-core/{src/agent.rs, src/chat.rs, tests/capture_everywhere.rs}, alexia-api/src/ch... | merged | 1 | cr3studioo/v3-P3-16 | 7ae2c5a |
| P3-17 | Memory screen | P3 | sonnet | P3-15 | plugins/memory/{plugin.json, index.js, test/panel.test.js} | merged | 2 | cr3studioo/v3-P3-17 | manifest keys fixed |
| P3-18 | Document library and notes sync | P3 | sonnet | P3-03 | plugins/notes-library/** | merged | 2 | cr3studioo/v3-P3-18 | folder/Markdown; Apple Notes waits V3-4 |
| P3-19 | Screen memory | P3 | opus | P3-03 | plugins/screen-memory/** | merged | 1 | cr3studioo/v3-P3-19 | inert until P3-34 (front window) |
| P3-20 | Google: calendar, mail reading, contacts | P3 | opus | P3-03 | plugins/google-account/** | merged | 1 | cr3studioo/v3-P3-20 | token in memory only: follow-up |
| P3-21 | Microsoft 365: calendar, mail reading, contacts | P3 | opus | P3-03 | plugins/microsoft-account/** | merged | 1 | cr3studioo/v3-P3-21 | unconnected (no account) |
| P3-22 | Day planner: daily plan, smart scheduling, leave-now, meeting prep | P3 | sonnet | P3-03 | plugins/day-planner/** | merged | 2 | cr3studioo/v3-P3-22 | CEO fixed morning DST bounds |
| P3-23 | Mail desk: triage, inbox watch, packages, bills | P3 | sonnet | P3-03 | plugins/mail-desk/** | merged | 3 | cr3studioo/v3-P3-23 | opus fixer; time-window poll |
| P3-24 | Replies in your voice and sending email (always asks) | P3 | opus | P3-20, P3-21, P3-23 | plugins/google-account/{mail.js, index.js, plugin.json, test/send.test.js}, plugins/mic... | merged | 2 | cr3studioo/v3-P3-24 | sending waits for P3-35 |
| P3-25 | Commitments: keeps your promises, early | P3 | sonnet | P3-02 | plugins/commitments/{index.js, ledger.js, plugin.json, test/notice.test.js, test/due.te... | merged | 1 | cr3studioo/v3-P3-25 | |
| P3-26 | Tasks, and reminders by place or person | P3 | sonnet | P3-03 | plugins/task-list/** | merged | 1 | cr3studioo/v3-P3-26 | person items in brief (no recall since) |
| P3-27 | Page watch: website changes, school portal, your interests | P3 | sonnet | P3-03 | plugins/page-watch/** | merged | 3 | cr3studioo/v3-P3-27 | opus fixer; SSRF guarded |
| P3-28 | Health nudges | P3 | sonnet | P3-02 | plugins/apple-context/{nudges.js (new), index.js, plugin.json, test/nudges.test.js} | merged | 2 | cr3studioo/v3-P3-28 | heart on by default (A-21) |
| P3-29 | Study desk: study mode, meeting and lecture notes | P3 | sonnet | P3-03 | plugins/study-desk/** | merged | 2 | cr3studioo/v3-P3-29 | 7-day exam window |
| P3-30 | Errand kit: travel planner, bookings, forms and paperwork | P3 | sonnet | P3-03 | plugins/errand-kit/** | merged | 1 | cr3studioo/v3-P3-30 | CEO fixed listRoots guard |
| P3-31 | Hub: wiring, sources over the host, PC activity, CLI, slash commands | P3 | sonnet | P3-06, P3-11, P3-12, P3-16 | alexia-hub/{Cargo.toml, src/main.rs, src/proactive.rs (new), tests/cli_p3.rs}, alexia-c... | merged | 1 | cr3studioo/v3-P3-31 | approve, Opus review |
| P3-32 | A simulated week, proven | P3 | sonnet | P3-31, P3-14, P3-25, P3-37 | alexia-hub/tests/week.rs | merged | 1 | cr3studioo/v3-P3-32 | CEO check (A-24), test-only |
| P3-33 | On this PC: the real hub, the owner's week begins | P3 | sonnet | P3-00..P3-32 | v3/ops/reports/{P3-e2e.md, P3-week.md, p3-e2e.ps1} | merged | 1 | cr3studioo/v3-P3-33 | real run 7 PASS, step 5 expected, brief seen |
| P3-34 | computer.screenshot reports the front window and lock state (screen memory needs it) | P3 | opus | P3-19 | plugins/computer/{index.js, windows.js, macos.js, test/**} | merged | 2 | cr3studioo/v3-P3-34 | |
| P3-35 | Hosts offer elicitation: host side (reviewed plugins only, During, ELICIT_WAIT 100 s) | P3 | opus | P3-05, P3-24 | alexia-mcp host + core brain.rs, INTERFACES.md (see spec) | merged | 2 | cr3studioo/v3-P3-35 | 3b0eecb |
| P3-36 | Asker::elicit: owner prompt in window or Telegram, Approve/Deny | P3 | opus | P3-35 | alexia-gateway + api ask path (see spec) | merged | 1 | cr3studioo/v3-P3-36 | 6e969c5 |
| P4-01 | Capabilities for P4 | P4 | opus | none | docs/spec/capabilities.md | merged | 1 | cr3studioo/v3-P4-01 | 31df6e9; CEO fixed job.watch + vision.describe |
| P4-02 | alexia-mesh crate: types, errors, module stubs, dependencies, lockfile | P4 | opus | none | alexia-mesh/{Cargo.toml, src/lib.rs, src/types.rs, src/error.rs, src/{node,control,pair... | merged | 1 | cr3studioo/v3-P4-02 | approve; connect/ rustfmt-ed |
| P4-03 | Store migration 5: devices, fallback sync, guests | P4 | opus | none | alexia-store/{src/migrations.rs, src/devices.rs (new), src/types.rs, src/lib.rs, tests/... | merged | 1 | cr3studioo/v3-P4-03 | approve |
| P4-04 | Mesh node: connect in-process, identity, allowlist, peer events | P4 | opus | P4-02, P4-03 | alexia-mesh/{src/node.rs, src/control.rs, tests/node.rs} | merged | 1 | cr3studioo/v3-P4-04 | approve |
| P4-05 | Pair a device with a code or a QR | P4 | opus | P4-04 | alexia-mesh/{src/pair.rs, src/qr.rs, tests/pair.rs} | merged | 1 | cr3studioo/v3-P4-05 | |
| P4-06 | The link: MCP over the mesh, and the hub's operations | P4 | opus | P4-04 | alexia-mesh/{src/link.rs, src/ops.rs, tests/link.rs} | merged | 1 | cr3studioo/v3-P4-06 | 2 bugs in FIXUP.md |
| P4-07 | Presence and wake-on-LAN | P4 | sonnet | P4-02 | alexia-mesh/{src/presence.rs, src/wol.rs, tests/presence.rs, tests/wol.rs} | merged | 1 | cr3studioo/v3-P4-07 | approve |
| P4-08 | TR-05 proven: the mesh refuses what it must | P4 | opus | P4-05, P4-06 | alexia-mesh/tests/security.rs, v3/ops/reports/P4-mesh-security.md | merged | 0 | cr3studioo/v3-P4-08 | fast, no build yet |
| P4-09 | Limb: the device's plugins served to the hub | P4 | opus | P4-06 | alexia-limb/{src/main.rs, src/cli.rs, src/serve.rs, src/service.rs (stub), tests/limb.rs} | merged | 0 | cr3studioo/v3-P4-09 | fast, no build yet |
| P4-10 | Limb: runs at login, logs, status | P4 | sonnet | P4-09 | alexia-limb/{src/service.rs, tests/service.rs} | merged | 0 | cr3studioo/v3-P4-10 | fast, no build yet |
| P4-11 | McpHost: remote servers through a dialer; offline is not a crash | P4 | opus | P3-35 | alexia-mcp/{src/lib.rs, src/host.rs, tests/remote.rs} | merged | 1 | cr3studioo/v3-P4-11 | approve |
| P4-12 | McpHost: each call on the best device | P4 | opus | P4-11 | alexia-mcp/{src/host.rs, tests/prefer.rs} | merged | 1 | cr3studioo/v3-P4-12 | approve |
| P4-13 | Core: one tool across devices, with a device argument | P4 | opus | P4-11 | alexia-core/{src/tools.rs, tests/device_tools.rs} | merged | 1 | cr3studioo/v3-P4-13 | untested (A-30) |
| P4-14 | Limb: its plugins' upcalls go to the hub | P4 | opus | P4-09, P3-35 | alexia-limb/{src/upcalls.rs, tests/upcalls.rs, src/main.rs (one line), src/serve.rs (on... | merged | 0 | cr3studioo/v3-P4-14 | merged 11-29 fast |
| P4-15 | Ten plugin skeletons and the lockfile | P4 | sonnet | P4-01 | plugins/{device-clipboard, file-courier, device-notify, window-deck, file-finder, pc-ca... | merged | 1 | cr3studioo/v3-P4-15 | b1225f5 |
| P4-16 | device-clipboard: clipboard, history | P4 | sonnet | P4-15 | plugins/device-clipboard/** | merged | 1 | cr3studioo/v3-P4-16 | 5c8bfc1 |
| P4-17 | file-courier: files in chunks between devices | P4 | sonnet | P4-15 | plugins/file-courier/** | merged | 2 | cr3studioo/v3-P4-17 | 2392a47 |
| P4-18 | device-notify: native notifications with a reply | P4 | sonnet | P4-15 | plugins/device-notify/** | merged | 1 | cr3studioo/v3-P4-18 | CEO check |
| P4-19 | window-deck: apps, windows, saved layouts | P4 | sonnet | P4-15 | plugins/window-deck/** | merged | 1 | cr3studioo/v3-P4-19 | c016c60 CEO check |
| P4-20 | file-finder: instant search, tidy folders | P4 | sonnet | P4-15 | plugins/file-finder/** | merged | 1 | cr3studioo/v3-P4-20 | 996a9a5 CEO check |
| P4-21 | documents: edits | P4 | sonnet | P4-01 | plugins/documents/{edit.js (new), index.js, plugin.json, test/edit.test.js} | merged | 1 | cr3studioo/v3-P4-21 | b03913a CEO check |
| P4-22 | pc-care: system controls, maintenance, power | P4 | sonnet | P4-15 | plugins/pc-care/** | merged | 1 | cr3studioo/v3-P4-22 | e53ed91 CEO check |
| P4-23 | shell-runner: shell, scripts, installs, finished jobs | P4 | opus | P4-15 | plugins/shell-runner/** | merged | 3 | cr3studioo/v3-P4-23 | f4279b5; CEO made done_when plain text |
| P4-24 | browser-pilot: the plugin and its local socket | P4 | opus | P4-15 | plugins/browser-pilot/{index.js, socket.js, pilot.js, plugin.json, test/**} | merged | 1 | cr3studioo/v3-P4-24 | approve |
| P4-25 | browser-pilot: the extension | P4 | opus | P4-24 | plugins/browser-pilot/extension/**, plugins/browser-pilot/test/extension.test.js | merged | 0 | cr3studioo/v3-P4-25 | fast, no build yet |
| P4-26 | screen-ink: draws on screen, her cursor | P4 | sonnet | P4-15 | plugins/screen-ink/** | merged | 1 | cr3studioo/v3-P4-26 | 810796c CEO check |
| P4-27 | screen-look: look at my screen, help, read any text | P4 | sonnet | P4-15 | plugins/screen-look/** | merged | 1 | cr3studioo/v3-P4-27 | 9543623 CEO check |
| P4-28 | computer: accessibility first, her own cursor | P4 | opus | P4-01 | plugins/computer/{windows.js, macos.js, index.js, ghost.js (new), test/ghost.test.js, t... | merged | 2 | cr3studioo/v3-P4-28 | d635001 |
| P4-29 | computer: recorded workflows | P4 | opus | P4-28 | plugins/computer/{record.js (new), index.js, windows.js, macos.js, test/record.test.js} | merged | 2 | cr3studioo/v3-P4-29 | approve |
| P4-30 | Core: the local-only rule | P4 | opus | none | alexia-core/{src/router.rs, src/permissions.rs, src/run.rs, tests/local_only.rs} | merged | 1 | cr3studioo/v3-P4-30 | approve |
| P4-31 | Core: the guest rule | P4 | opus | P4-30, P4-03 | alexia-core/{src/permissions.rs, src/run.rs, tests/guest.rs} | merged | 1 | cr3studioo/v3-P4-31 | approve |
| P4-32 | Gateway: notices and the conversation follow the owner | P4 | sonnet | none | alexia-gateway/{src/gateway.rs, tests/follow.rs} | merged | 1 | cr3studioo/v3-P4-32 | c47e58e |
| P4-33 | Gateway: guests on Telegram | P4 | opus | P4-03, P4-31, P4-32 | alexia-gateway/{src/gateway.rs, src/channels/telegram/mod.rs, tests/guests.rs} | merged | 1 | cr3studioo/v3-P4-33 | |
| P4-34 | Core: local-only and guests applied in the loop | P4 | opus | P4-30, P4-31, P3-16 | alexia-core/{src/agent.rs, tests/guest_turns.rs} | merged | 0 | cr3studioo/v3-P4-34 | fast; chat.rs guest leak in FIXUP |
| P4-35 | INTERFACES.md for P4 | P4 | opus | P3-35, P4-01..P4-07 | v3/specs/INTERFACES.md | merged | 0 | cr3studioo/v3-P4-35 | merged 11-29 (finished before the stop) |
| P4-36 | Limb: wake the PC, then the fallback brain | P4 | sonnet | P4-07, P4-14, P4-33, P3-16, P3-36 | alexia-limb/{src/watch.rs (new), src/fallback.rs (new), tests/fallback.rs, src/main.rs ... | merged | 0 | cr3studioo/v3-P4-36 | merged 11-29 fast |
| P4-37 | Hub: mesh, devices, presence, notices that follow | P4 | opus | P3-31, P4-05, P4-06, P4-07, P4-11, P4-12, P4-13, P4-32 | alexia-hub/{Cargo.toml, src/main.rs, src/devices.rs (new), src/face.rs (new), tests/dev... | merged | 0 | cr3studioo/v3-P4-37 | merged 11-29 fast |
| P4-38 | Hub: the clipboard follows, files move between devices | P4 | sonnet | P4-37, P4-16, P4-17 | alexia-hub/{src/carry.rs (new), src/main.rs, tests/carry.rs} | merged | 0 | cr3studioo/v3-P4-38 | fast, untested |
| P4-39 | Kill switch from any device; local-only and guest commands | P4 | opus | P4-37, P4-34, P4-33, P4-36 | alexia-hub/{src/kill.rs (new), src/main.rs, tests/kill.rs}, alexia-core/src/commands.rs... | merged | 0 | cr3studioo/v3-P4-39 | fast; main.rs conflict resolved by CEO (both sides) |
| P4-40 | Hub: the fallback's turns come home | P4 | sonnet | P4-37, P4-36 | alexia-hub/{src/fallback.rs (new), src/main.rs, tests/fallback_sync.rs} | merged | 0 | cr3studioo/v3-P4-40 | fast, untested |
| P4-41 | The window joins the handoff | P4 | sonnet | P3-16, P4-32, P4-46 | alexia-api/{src/chat.rs, tests/handoff.rs} | merged | 1 | cr3studioo/v3-P4-41 | approve; CEO swapped Live/BusyGuard drop order |
| P4-42 | A day across devices, simulated | P4 | sonnet | P4-38, P4-39, P4-40, P4-41 | alexia-hub/tests/mesh_day.rs | merged | 0 | cr3studioo/v3-P4-42 | fast, untested |
| P4-43 | Owner: the Mac limb, paired, the hands on both computers | P4 | sonnet | P4-42, all plugin tasks | v3/ops/reports/{P4-e2e.md, p4-mac.sh} | todo | 0 |  |  |
| P4-44 | Owner: the PC off, wake, fallback, the browser extension | P4 | sonnet | P4-43 | v3/ops/reports/{P4-e2e.md, P4-fallback.md} | todo | 0 |  |  |
| P4-45 | Bind the clipboard and file-courier tools to their capabilities | P4 | sonnet | P4-16, P4-17 | plugins/{device-clipboard,file-courier}/{index.js,test/load.test.js} | merged | 1 | cr3studioo/v3-P4-45 | 82b4db8 CEO check |
| P4-46 | Gateway: the current session and moving it, for the window | P4 | sonnet | P4-32 | alexia-gateway/{src/gateway.rs, tests/follow.rs} | merged | 1 | cr3studioo/v3-P4-46 | approve; window channel needed by P4-41 |
| P3-37 | Reminders and timers ring in the chat that asked | P3 | sonnet | P3-10 | alexia-scheduler/{src/notices.rs, src/follow.rs, tests/follow.rs} | merged | 1 | cr3studioo/v3-P3-37 | CEO check pass |
| P3-38 | "Stop" on a plugin notice mutes that plugin only | P3 | sonnet | none | alexia-scheduler/{src/notices.rs, src/decide.rs, src/brief.rs, tests/mute_provider.rs} | merged | 1 | cr3studioo/v3-P3-38 | approve, Opus review |
| P3-39 | Schedule watches: only reviewed read-only caps, no unlocked | P3 | opus | none | alexia-scheduler/{src/lib.rs, src/watch.rs, tests/watch.rs, tests/watch_gate.rs}, alexia-hub/src/proactive.rs | merged | 1 | cr3studioo/v3-P3-39 | approve, Opus review |
| P3-40 | Plugin upcalls to memory.* never unlocked | P3 | opus | none | alexia-mcp/{src/serve.rs, tests/upcall_lock.rs} | merged | 1 | cr3studioo/v3-P3-40 | approve, Opus review |
| P3-41 | Mutes and proactive config fail closed on bad reads | P3 | opus | none | alexia-scheduler/{src/quiet.rs, src/decide.rs, src/notices.rs, tests/fail_closed.rs} | merged | 1 | cr3studioo/v3-P3-41 | approve |
| P3-42 | Missing openWorldHint counts as open world | P3 | opus | P4-30, P4-31 | alexia-core/{src/permissions.rs, tests/open_world_default.rs} | merged | 1 | cr3studioo/v3-P3-42 | CEO fix: 3 builtins openWorldHint false |
| P3-43 | Plugin notice keys prefixed by provider; done() to owner only | P3 | opus | P3-39, P3-41 | alexia-scheduler/{src/notices.rs, src/lib.rs, tests/notice_keys.rs}, alexia-hub/src/proactive.rs | merged | 1 | cr3studioo/v3-P3-43 | approve |
| P3-33-ops | Apply A-21 settings to the real hub data | P3 | sonnet | P3-33 | owner data folder, v3/ops/reports/P3-33-ops.md | merged | 1 | cr3studioo/v3-P3-33-ops | settings applied, backup on D: |
| P5-01 | Capabilities for P5 | P5 | sonnet | none | docs/spec/capabilities.md | merged | 0 | cr3studioo/v3-P5-01 | merged 11-29 fast |
| P5-02 | Mesh: the phone link and its wire | P5 | opus | none | alexia-mesh/{src/types.rs, src/lib.rs, src/phone.rs (new), src/link.rs, tests/phone.rs} | merged | 0 | cr3studioo/v3-P5-02 | merged 11-29 fast |
| P5-03 | Gateway: one conversation on every channel | P5 | sonnet | none | alexia-gateway/{src/gateway.rs, src/lib.rs, tests/one_conversation.rs}, alexia-api/src/... | merged | 0 | cr3studioo/v3-P5-03 | merged 11-29 fast |
| P5-04 | Telegram: rich replies | P5 | sonnet | none | alexia-gateway/{src/channels/telegram/html.rs (new), src/channels/telegram/api.rs, src/... | merged | 0 | cr3studioo/v3-P5-04 | merged 11-29 fast |
| P5-05 | place-log and photo-finder plugins | P5 | sonnet | P5-01 | plugins/{place-log, photo-finder}/**, pnpm-lock.yaml | merged | 0 | cr3studioo/v3-P5-05 | merged 11-29 fast |
| P5-06 | alexia-phone: the phone's core and its C ABI | P5 | opus | P5-02 | alexia-phone/{Cargo.toml, src/lib.rs, src/phone.rs, src/ffi.rs, include/alexia_phone.h,... | merged | 0 | cr3studioo/v3-P5-06 | fast, untested |
| P5-07 | Hub: the phone channel | P5 | opus | P4-37, P5-02, P5-03 | alexia-hub/{src/phone.rs (new), src/main.rs, src/devices.rs} | merged | 0 | cr3studioo/v3-P5-07 | fast, untested |
| P5-08 | Hub: runs, status and sense for the phone | P5 | opus | P5-07, P5-01 | alexia-hub/{src/phone_feed.rs (new), src/phone.rs, src/main.rs} | merged | 0 | cr3studioo/v3-P5-08 | fast, untested |
| P5-09 | iOS: the project, its targets, the wire in Swift | P5 | sonnet | P5-02 | apps/ios/{project.yml, .gitignore, README.md, Alexia/{Info.plist, Alexia.entitlements, ... | merged | 0 | cr3studioo/v3-P5-09 | merged 11-29 fast |
| P5-10 | iOS: build scripts and the ios CI job | P5 | sonnet | P5-06, P5-09 | apps/ios/scripts/{build-core.sh, ipa.sh}, .github/workflows/ios.yml | merged | 0 | cr3studioo/v3-P5-10 | fast; ios.yml checked: read-only, no Dev refs |
| P5-11 | iOS: the core in Swift, pairing, the app's life | P5 | opus | P5-06, P5-09 | apps/ios/Alexia/{Core/Core.swift, App/AlexiaApp.swift, App/RootView.swift, Views/PairVi... | merged | 0 | cr3studioo/v3-P5-11 | fast, Swift unbuilt |
| P5-12 | iOS: the conversation, drawn richly | P5 | sonnet | P5-11 | apps/ios/Alexia/{Views/ChatView.swift, Views/MessageView.swift, Views/AskSheet.swift, M... | merged | 0 | cr3studioo/v3-P5-12 | fast, Swift unbuilt |
| P5-13 | iOS: battery-aware sync and background refresh | P5 | sonnet | P5-11 | apps/ios/Alexia/{Background/Refresh.swift, Sense/PlacesSync.swift, Sense/PhotosSync.swi... | merged | 0 | cr3studioo/v3-P5-13 | fast, Swift unbuilt |
| P5-14 | iOS: notification digest and Watch quick replies | P5 | sonnet | P5-13 | apps/ios/Alexia/Notify/{Notifier.swift (new), NotificationDelegate.swift, DigestSync.sw... | merged | 0 | cr3studioo/v3-P5-14 | fast, Swift unbuilt |
| P5-15 | iOS: where the owner has been | P5 | sonnet | P5-13, P5-01 | apps/ios/Alexia/Sense/{Places.swift, PlacesSync.swift}, apps/ios/AlexiaKit/{Sources/Ale... | merged | 0 | cr3studioo/v3-P5-15 | fast, Swift unbuilt |
| P5-16 | iOS: the photo index | P5 | sonnet | P5-13, P5-01 | apps/ios/Alexia/Sense/{PhotoIndexer.swift (new), PhotosSync.swift}, apps/ios/AlexiaKit/... | merged | 0 | cr3studioo/v3-P5-16 | fast, Swift unbuilt |
| P5-17 | iOS: Shortcuts and "Hey Siri, Alexia" | P5 | sonnet | P5-11 | apps/ios/Alexia/Intents/{AskAlexiaIntent.swift, TellAlexiaIntent.swift, AlexiaShortcuts... | merged | 0 | cr3studioo/v3-P5-17 | fast, Swift unbuilt |
| P5-18 | iOS: the share sheet | P5 | sonnet | P5-11 | apps/ios/AlexiaShare/ShareViewController.swift, apps/ios/AlexiaKit/{Sources/AlexiaKit/S... | merged | 0 | cr3studioo/v3-P5-18 | fast, Swift unbuilt |
| P5-19 | iOS: the widget and the live task | P5 | sonnet | P5-13 | apps/ios/AlexiaWidgets/{Widgets.swift, StatusWidget.swift (new), TaskActivity.swift (ne... | merged | 0 | cr3studioo/v3-P5-19 | fast, Swift unbuilt |
| P5-20 | INTERFACES.md for P5 | P5 | opus | P4-35, P5-02, P5-03, P5-06, P5-07 | v3/specs/INTERFACES.md | merged | 0 | cr3studioo/v3-P5-20 | fast, docs |
| P5-21 | A phone day, simulated | P5 | sonnet | P4-42, P5-04, P5-08 | alexia-hub/{tests/phone_day.rs (new), Cargo.toml (dev-dependency)}, v3/Cargo.lock | merged | 0 | cr3studioo/v3-P5-21 | fast, untested |
| P5-22 | Owner: the iPhone, installed and used for a day | P5 | sonnet | P5-21, P5-10..P5-19 | v3/ops/reports/P5-e2e.md | todo | 0 |  |  |
| FIX-hub | Gate fix: alexia-hub builds, clippy, tests | P5 | opus | P5-21 | crates/alexia-hub | merged | 0 | cr3studioo/v3-FIX-hub | 185 hub tests green |
| FIX-mesh | Gate fix: alexia-mesh, alexia-limb, alexia-phone | P5 | opus | P5-21 | crates/{alexia-mesh, alexia-limb, alexia-phone} | merged | 0 | cr3studioo/v3-FIX-mesh | 5 test-only fixes; clippy+tests green |
| FIX-core | Gate fix: core+gateway failing tests, P4-34 guest leak | P5 | opus | P5-21 | crates/{alexia-core, alexia-gateway} | merged | 0 | cr3studioo/v3-FIX-core | core+gateway green; P4-13, P4-34 fixed |
| G-01 | The Mac fallback obeys kill and local-only | P5 | opus | none | hub/src/{fallback.rs,kill.rs}, limb/src/{fallback.rs,watch.rs} | merged | 0 | cr3studioo/v3-G-01 | kill race at link close moved to G-03 |
| G-02 | Kill: nothing lost, holds by reason, fail-closed resume | P5 | opus | none | scheduler, mcp host.rs, hub kill.rs | merged | 0 | cr3studioo/v3-G-02 | kill tests 7/7; core hold calls left to G-03 |
| G-03 | Invariants clean and the gateway boundary | P5 | opus | G-01, G-02, G-04 | core commands.rs, hub 4 files, limb fallback.rs, gateway lib.rs | merged | 0 | cr3studioo/v3-G-03 | invariants 0, kill pushed before hold |
| G-04 | Device ids, phone cache, sense dedup | P5 | opus | none | mesh types/pair, hub phone/phone_feed/devices, ios Sense | merged | 0 | cr3studioo/v3-G-04 | targeted tests pass; full hub suite at gate |

| P6-01 | Capabilities for P6: voice.session and the engine wire | P6 | opus |  | docs/spec/capabilities.md | merged | 0 | cr3studioo/v3-P6-01 | docs; meaning texts filled by worker |
| P6-02 | alexia-voice: the crate, PCM, the engine wire, voice setting | P6 | opus |  | alexia-voice/{Cargo.toml, src/lib.rs, src/pcm.rs, src/engine.rs, src/policy.rs, src/device | merged | 0 | cr3studioo/v3-P6-02 | clippy, 15 tests, fmt by CEO |
| P6-03 | Mesh: the voice link and its lines | P6 | opus |  | alexia-mesh/{src/types.rs, src/lib.rs, src/voice.rs (new), src/link.rs, tests/voice.rs} | merged | 0 | cr3studioo/v3-P6-03 | CEO build; op renamed speech |
| P6-04 | alexia-voice: microphones, speakers, loopback | P6 | opus | P6-02 | alexia-voice/{src/device.rs, tests/device.rs} | merged | 0 | cr3studioo/v3-P6-04 | CEO vm gate |
| P6-05 | alexia-voice: speaking while thinking | P6 | sonnet | P6-02 | alexia-voice/{src/speak.rs, tests/speak.rs} | merged | 0 | cr3studioo/v3-P6-05 | CEO build, 1 clippy fix |
| P6-06 | alexia-voice: turn-taking, barge-in, follow-up | P6 | opus | P6-02 | alexia-voice/{src/turns.rs, tests/turns.rs} | merged | 0 | cr3studioo/v3-P6-06 | CEO vm gate |
| P6-07 | live-voice: the plugin, its downloads, the session server | P6 | sonnet | P6-01 | plugins/live-voice/{plugin.json, package.json, README.md, index.js, server.js, fetch.js, w | merged | 0 | cr3studioo/v3-P6-07 | CEO fixed namespace + stub lint |
| P6-08 | live-voice: hearing (VAD, wake word, whisper on the GPU, lan | P6 | sonnet | P6-07 | plugins/live-voice/{hear.js, vad.js, wake.js, stt.js, test/hear.test.js, test/stt.test.js} | merged | 0 | cr3studioo/v3-P6-08 | CEO JS check; sherpa API unverified |
| P6-09 | live-voice: speaking (local voices, chosen voice, tuning, ex | P6 | sonnet | P6-07 | plugins/live-voice/{speak.js, tts.js, test/speak.test.js, test/tts.test.js} | merged | 0 | cr3studioo/v3-P6-09 | CEO JS check, 1 lint fix |
| P6-10 | live-voice: knows your voice | P6 | sonnet | P6-07 | plugins/live-voice/{speaker.js, test/speaker.test.js} | merged | 0 | cr3studioo/v3-P6-10 | CEO JS check ok; sherpa API unverified |
| P6-11 | Hub: the engine session and the PC's own mic | P6 | opus | P6-02, P6-03, P6-04 | alexia-hub/{src/listen.rs (new), src/main.rs, Cargo.toml}, v3/Cargo.lock | merged | 1 | cr3studioo/v3-P6-11 | merged ba3751df |
| P6-12 | Hub: the speech channel | P6 | opus | P6-05, P6-06, P6-11 | alexia-hub/{src/speech.rs (new), src/main.rs} | merged | 4 | cr3studioo/v3-P6-12 | merged 1b1ad197 after fixer x2 |
| P6-13 | Window: live captions stream and page | P6 | sonnet |  | alexia-api/{src/captions.rs (new), src/lib.rs, tests/captions.rs} | merged | 0 | cr3studioo/v3-P6-13 | vm gate (lib + captions tests) |
| P6-14 | Hub: in-call mode and captions | P6 | sonnet | P6-12, P6-13 | alexia-hub/{src/call.rs (new), src/main.rs} | merged | 1 | cr3studioo/v3-P6-14 | merged 5cc25343; notices off in calls |
| P6-15 | Limb: the Mac's mic and speaker over the voice link | P6 | sonnet | P6-03, P6-04 | alexia-limb/{src/voice.rs (new), src/cli.rs, Cargo.toml, tests/voice.rs}, v3/Cargo.lock | merged | 0 | cr3studioo/v3-P6-15 | vm gate; CLI renamed speech |
| P6-16 | Gateway: voice notes to text | P6 | sonnet |  | alexia-gateway/{src/voice.rs, src/gateway.rs, tests/voice_notes.rs} | merged | 1 | cr3studioo/v3-P6-16 | fix round; vm gate |
| P6-17 | alexia-phone: voice over the voice link | P6 | opus | P6-03 | alexia-phone/{src/phone.rs, src/ffi.rs, tests/voice.rs} | merged | 0 | cr3studioo/v3-P6-17 | vm gate; events renamed speech |
| P6-18 | iOS: call her like a phone | P6 | sonnet | P6-17 | apps/ios/Alexia/{Voice/CallView.swift, Voice/CallAudio.swift, Intents/CallAlexiaIntent.swi | merged | 0 | cr3studioo/v3-P6-18 | paths ok; Swift unbuilt (ios CI) |
| P6-19 | iOS: voice notes from the phone | P6 | sonnet | P6-18 | apps/ios/Alexia/{Voice/Recorder.swift, Views/ChatView.swift}, apps/ios/AlexiaKit/{Sources/ | merged | 0 | cr3studioo/v3-P6-19 | CEO: WAV not m4a; UTF-8 fix |
| P6-20 | INTERFACES.md for P6 | P6 | opus | P6-03, P6-11, P6-12, P6-13, P6-14, P6-17 | v3/specs/INTERFACES.md | merged | 1 | cr3studioo/v3-P6-20 | merged 45b13534 |
| P6-21 | A voice day, simulated | P6 | sonnet | P6-12, P6-14, P6-16 | alexia-hub/tests/voice_day.rs (new) | merged | 4 | cr3studioo/v3-P6-21 | approve, re-review |
| P6-22 | Owner: voice on the PC, the Mac and the iPhone | P6 | sonnet | P6-08, P6-09, P6-10, P6-15, P6-18, P6-19, P6-21 | v3/ops/reports/P6-e2e.md | todo | 0 |  |  |
| P6-23 | Voice: only owner voice once enrolled and in calls; urgent notices spoken | P6 | opus | none | alexia-voice turns, alexia-hub speech/call, alexia-gateway channel | merged | 1 | cr3studioo/v3-P6-23 | approve, Opus review; Channel::unprompted in INTERFACES |
| P6-24 | voice.render gives WAV and takes a mood | P6 | sonnet | none | plugins/voice/{render.js, index.js, test/render.test.js} | merged | 1 | cr3studioo/v3-P6-24 | CEO check |
| G-05 | mesh_day limb kill regression | P5 | opus | G-01, G-02, G-03 | hub mesh_day/kill/fallback, core commands.rs, limb src, mcp host.rs | merged | 1 | cr3studioo/v3-G-05 | test only: held job fires once after resume |
| P7-01 | Contracts for P7: capabilities and interfaces | P7 | opus |  | docs/spec/capabilities.md, v3/specs/INTERFACES.md | merged | 1 | cr3studioo/v3-P7-01 | approve, Opus review; CEO added known-list line |
| P7-02 | New plugins' packages and the lockfile | P7 | sonnet |  | 18 new plugins/<id>/package.json, plugins/study-desk/package.json, pnpm-lock.yaml | merged | 1 | cr3studioo/v3-P7-02 | CEO check; baileys pinned 6.7.24 |
| P7-03 | Core: deep-thinking switch and the local code model | P7 | opus | P7-01 | alexia-core/{src/router.rs, src/catalog.rs, src/local.rs, src/commands.rs, src/lane.rs,... | merged | 2 | cr3studioo/v3-P7-03 | merged LOCAL; push waits workspace test (A-41) |
| P7-04 | Core: plan first, reads the room, says what she can't do, tu | P7 | opus | P7-03 | alexia-core/{src/agent.rs, src/prompt.rs, src/commands.rs, src/plan.rs (new), src/room.... | merged | 1 | cr3studioo/v3-P7-04 | merged LOCAL; Opus approve |
| P7-05 | Gateway: channels that plugins provide | P7 | opus | P7-01 | alexia-gateway/{src/bridge.rs (new), src/ask.rs, src/gateway.rs, src/lib.rs, tests/brid... | merged | 1 | cr3studioo/v3-P7-05 | approve, Opus review; merged LOCALLY, push waits A-41 |
| P7-06 | Hub: plugin channels found, wired and paired | P7 | opus | P7-05 | alexia-hub/{src/bridges.rs (new), src/main.rs, tests/bridges.rs} | merged | 2 | cr3studioo/v3-P7-06 | merged LOCAL; push waits workspace test (A-41) |
| P7-07 | whatsapp-chat: WhatsApp, self-chat only | P7 | sonnet | P7-01, P7-02 | plugins/whatsapp-chat/** (not package.json) | merged | 1 | cr3studioo/v3-P7-07 | CEO check; canSendTo + fromMe self-chat gate both ways |
| P7-08 | imessage-chat: iMessage on the Mac, own handle only | P7 | sonnet | P7-01, P7-02 | plugins/imessage-chat/** (not package.json) | merged | 1 | cr3studioo/v3-P7-08 | CEO check; self-chat only; text via env, SQL integer-only |
| P7-09 | discord-chat: a Discord bot for the owner | P7 | sonnet | P7-01, P7-02 | plugins/discord-chat/** (not package.json) | merged | 1 | cr3studioo/v3-P7-09 | CEO check (A-24 B); owner gating is P7-05 bridge |
| P7-10 | signal-chat: Signal Note to Self | P7 | sonnet | P7-01, P7-02 | plugins/signal-chat/** (not package.json) | merged | 1 | cr3studioo/v3-P7-10 | CEO check; signal-cli 0.14.10 + JRE 25, sha256 pinned |
| P7-11 | email-chat: a mailbox she reads and answers | P7 | sonnet | P7-01, P7-02 | plugins/email-chat/** (not package.json) | merged | 1 | cr3studioo/v3-P7-11 | approve, Opus review (spoofing checked) |
| P7-12 | web-research: quick search, fact-check, deep research in the | P7 | sonnet | P7-01 | plugins/web-research/{plugin.json, index.js, worker.py, deep.js (new), factcheck.js (ne... | merged | 1 | cr3studioo/v3-P7-12 | CEO check |
| P7-13 | source-reader: YouTube and papers | P7 | sonnet | P7-01, P7-02 | plugins/source-reader/** (not package.json) | merged | 1 | cr3studioo/v3-P7-13 | CEO check; CEO lint fix (error cause) |
| P7-14 | report-maker: reports and slides | P7 | sonnet | P7-01, P7-02 | plugins/report-maker/** (not package.json) | merged | 1 | cr3studioo/v3-P7-14 | CEO check |
| P7-15 | data-desk: data analysis and charts | P7 | sonnet | P7-01, P7-02 | plugins/data-desk/** (not package.json) | merged | 1 | cr3studioo/v3-P7-15 | CEO check; query DuckDB external access off+locked |
| P7-16 | study-desk: maths and physics tutor | P7 | sonnet | P7-02 | plugins/study-desk/{plugin.json, index.js, tools.js, maths.js (new), skills/tutor/SKILL... | merged | 1 | cr3studioo/v3-P7-16 | CEO check |
| P7-17 | documents: translate a document | P7 | sonnet | P7-01 | plugins/documents/{plugin.json, index.js, translate.js (new), test/translate.test.js (n... | merged | 1 | cr3studioo/v3-P7-17 | CEO check |
| P7-18 | shopping: buying research and price comparison | P7 | sonnet | P7-01, P7-02 | plugins/shopping/** (not package.json) | merged | 1 | cr3studioo/v3-P7-18 | CEO check; site selectors unverified |
| P7-19 | browser-pilot: submit forms, buy only with a yes | P7 | sonnet | P7-01 | plugins/browser-pilot/{plugin.json, index.js, pilot.js, submit.js (new), extension/cont... | merged | 1 | cr3studioo/v3-P7-19 | approve, Opus review; submit asks first, card fields refused |
| P7-20 | mail-desk: orders and complaint emails | P7 | sonnet | P7-01 | plugins/mail-desk/{plugin.json, index.js, orders.js (new), complaint.js (new), test/ord... | merged | 1 | cr3studioo/v3-P7-20 | CEO check; drafts only, no send |
| P7-21 | code-workers: Codex, OpenCode and Orca | P7 | sonnet | P7-01, P7-02 | plugins/code-workers/** (not package.json) | merged | 1 | cr3studioo/v3-P7-21 | CEO check; task on stdin; orca_dispatch takes existing task id |
| P7-22 | claude-code: approve its prompts from Telegram | P7 | opus |  | plugins/claude-code/{index.js, plugin.json, approve.js (new), approve-server.js (new), ... | merged | 4 | cr3studioo/v3-P7-22 | approve on review 4 |
| P7-23 | dev-desk: repos, logs and release notes | P7 | sonnet | P7-01, P7-02 | plugins/dev-desk/** (not package.json) | merged | 1 | cr3studioo/v3-P7-23 | CEO check |
| P7-24 | dev-desk: CI, issues and PRs, previews on the phone | P7 | sonnet | P7-23 | plugins/dev-desk/{plugin.json, index.js, github.js (new), ci.js (new), triage.js (new),... | merged | 1 | cr3studioo/v3-P7-24 | CEO check; posts ask (open-world) |
| P7-25 | plugin-smith: she writes her own plugins | P7 | sonnet | P7-01, P7-02 | plugins/plugin-smith/** (not package.json) | merged | 1 | cr3studioo/v3-P7-25 | CEO check; draft_check destructive + owner yes before running |
| P7-26 | av-tools: video and audio | P7 | sonnet | P7-01, P7-02 | plugins/av-tools/** (not package.json) | merged | 1 | cr3studioo/v3-P7-26 | CEO check; ffmpeg sha256-pinned, roots-scoped, never overwrites |
| P7-27 | iPhone: health to the hub | P7 | sonnet | P7-01 | apps/ios/Alexia/{Sense/Health.swift, Sense/HealthSync.swift, Background/Refresh.swift, ... | merged | 1 | cr3studioo/v3-P7-27 | CEO check; Swift unbuilt here; hub test in A-41 run |
| P7-28 | life-log: sleep and fitness | P7 | sonnet | P7-01, P7-02 | plugins/life-log/** (not package.json) | merged | 1 | cr3studioo/v3-P7-28 | CEO check |
| P7-29 | life-log: medication, habits, journal and mood | P7 | sonnet | P7-28 | plugins/life-log/{plugin.json, index.js, meds.js, habits.js, journal.js, test/meds.test... | merged | 1 | cr3studioo/v3-P7-29 | CEO check |
| P7-30 | kitchen: meals and groceries | P7 | sonnet | P7-01, P7-02 | plugins/kitchen/** (not package.json) | merged | 1 | cr3studioo/v3-P7-30 | CEO check; loads |
| P7-31 | weather-desk: weather-aware suggestions | P7 | sonnet | P7-01, P7-02 | plugins/weather-desk/** (not package.json) | merged | 1 | cr3studioo/v3-P7-31 | CEO check; CEO comment fix |
| P7-32 | Window and hub: the orb's feed, page and moods | P7 | sonnet | P7-01, P7-06 | alexia-api/{src/orb.rs (new), src/skins.rs, src/imports.rs, src/scripts.rs, src/automat... | merged | 1 | cr3studioo/v3-P7-32 | merged LOCAL; CEO fmt fix; orb tests ok |
| P7-33 | App: the orb window; now-playing | P7 | sonnet | P7-02, P7-32 | src-tauri/{src/orb.rs (new), src/main.rs, capabilities/orb.json (new)}, plugins/now-pla... | merged | 1 | cr3studioo/v3-P7-33 | merged 12-03 after CEO 37 handoff; checks by CEO 38 |
| P7-34 | persona: conversation styles, a bond that grows, celebrating | P7 | sonnet | P7-01 | plugins/persona/{plugin.json, index.js, styles.js (new), bond.js (new), test/styles.tes... | merged | 1 | cr3studioo/v3-P7-34 | CEO check |
| P7-35 | SDKs for Rust and Python | P7 | sonnet | P7-01 | sdk/rust/alexia-sdk/**, sdk/python/**, sdk/README.md (all new) | merged | 1 | cr3studioo/v3-P7-35 | CEO check: fmt, clippy, 5 Rust + 5 Python tests |
| P7-36 | Skins | P7 | sonnet | P7-32 | alexia-api/{src/skins.rs, tests/skins.rs}, packages/ui/src/theme.ts, packages/ui/test/t... | merged | 1 | cr3studioo/v3-P7-36 | merged LOCAL; CEO check ok |
| P7-37 | Scanned submissions and one-click MCP import | P7 | opus | P7-32 | alexia-api/{src/scan.rs (new), src/imports.rs, src/library.rs, src/plugins.rs, tests/sc... | merged | 1 | cr3studioo/v3-P7-37 | CEO fixed invariant literal; merged 12-04 |
| P7-38 | Scripts API and incoming webhooks | P7 | opus | P7-32 | alexia-api/{src/scripts.rs, src/gate.rs, tests/scripts.rs}, alexia-hub/{src/main.rs, te... | merged | 2 | cr3studioo/v3-P7-38 | Opus approve; merged 12-04 |
| P7-39 | Automations page and outgoing bridges | P7 | sonnet | P7-02, P7-38 | alexia-api/{src/automations.rs, tests/automations.rs}, packages/ui/{src/automations.ts ... | merged | 1 | cr3studioo/v3-P7-39 | Opus approve; merged 12-04 |
| P7-40 | Owner: everything else, on the real devices | P7 | sonnet | P7-01..P7-39 | v3/ops/reports/P7-e2e.md | blocked-owner | 0 |  | A-46: owner device session |
| P7-41 | pair without starting plugins (phase-review M1) | P7 | opus | P7-06, P7-39 | alexia-hub/{src/main.rs, src/bridges.rs, tests/cli_p7.rs}, alexia-store/src/db.rs | merged | 2 | cr3studioo/v3-P7-41 | review changes, fix 1, merged 12-04 |
| P7-42 | Long plugin jobs outlive the 120 s call limit | P7 | opus | P7-21, P7-22, P7-26 | alexia-mcp/{conn.rs, host.rs, mcp-fixture, tests}, plugins/{claude-code,code-workers,av-tools} | merged | 2 | cr3studioo/v3-P7-42 | fix 1, CEO verified; merged |
| P7-43 | Pairing codes: guess limit per service, OS codes | P7 | opus | P7-05 | alexia-gateway/{bridge.rs, telegram/mod.rs, Cargo.toml, tests/bridge.rs}, v3/Cargo.lock | merged | 1 | cr3studioo/v3-P7-43 | Opus approve; merged 12-04 |
| P7-44 | A revoked device's voice link closes at once | P7 | opus | none | alexia-hub/src/listen.rs | merged | 1 | cr3studioo/v3-P7-44 | Opus changes=fmt only, CEO fmt; merged |
| P7-45 | Hook payloads behind the untrusted-text guard | P7 | opus | P7-38 | alexia-api/{scripts.rs, tests/scripts.rs} | merged | 1 | cr3studioo/v3-P7-45 | Opus changes (fmt, test name), CEO fixed; merged |
| P7-46 | The orb takes the active skin's colours | P7 | sonnet | P7-36 | alexia-api/{orb.rs, tests/orb.rs} | merged | 1 | cr3studioo/v3-P7-46 | CEO check; merged 12-04 |
| P7-47 | Window: scannable link QR, live automations page | P7 | sonnet | P7-10, P7-39 | packages/ui/{widgets.ts, app.css, automations.ts, 2 tests} | merged | 1 | cr3studioo/v3-P7-47 | CEO fixed newline literal, QR colours; merged |
| P7-48 | Purchase buttons always ask; OpenCode no-sandbox note | P7 | opus | P7-19, P7-42 | plugins/{browser-pilot/submit.js, code-workers/index.js}, tests | merged | 1 | cr3studioo/v3-P7-48 | Opus approve; merged 12-04 |
| P7-49 | study-desk maths time limit; life-log late steps | P7 | sonnet | P7-16, P7-28 | plugins/{study-desk, life-log} | merged | 1 | cr3studioo/v3-P7-49 | CEO check; merged 12-04 |
| P7-50 | Plugin file link sent only from its own or owner folders | P7 | opus | none | alexia-core/{src/tools.rs, tests/tools.rs}, alexia-mcp/src/host.rs, INTERFACES.md | merged | 1 | cr3studioo/v3-P7-50 | review approve; merged 12-04 |
| P7-51 | hub tools/plugins/silent allow never start plugins beside hub | P7 | opus | P7-41, P7-50 | alexia-hub/{src/main.rs, src/bridges.rs, tests/cli_p7.rs, tests/bridges.rs}, INTERFACES.md | merged | 1 | cr3studioo/v3-P7-51 | review approve; merged 12-04 |
| P7-52 | Desktop app imports v2 data into hub on first start | P7 | opus | P7-51 | alexia-hub/{src/first_run.rs, src/main.rs, tests/first_run.rs}, src-tauri/src/main.rs, INTERFACES.md | merged | 2 | cr3studioo/v3-P7-52 | 1 fix round; re-review approve; merged 12-04 |
| P7-53 | Alexia Dev own hub folder, window.json, keychain entries | P7 | opus | P7-52 | src-tauri/src/{main.rs, hub.rs, vault.rs}, alexia-store/{src/secrets.rs, tests/keychain_service.rs}, INTERFACES.md | running | 1 | cr3studioo/v3-P7-53 | ctx_36d56d1b9e75 final-review MUST 4 |
