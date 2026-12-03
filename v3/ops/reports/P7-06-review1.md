msg_7baabbfcd268 worker_done P7-06 review: changes "{\"taskId\":\"task_cb4e953696d0\",\"dispatchId\":\"ctx_c2b39164bf13\",\"outcome\":\"succeeded\"}"
   VERDICT: changes
REASONS:
- Done-when fails: cargo clippy --workspace --all-targets -D warnings errors at v3/crates/alexia-hub/src/bridges.rs:526 (unused_assignments: dirty = false is overwritten at :535 before read). Restructure the run loop (e.g. let dirty = matches!(...) per iteration).
- Done-when fails: node v3/ci/invariants.mjs reports v3/crates/alexia-hub/src/bridges.rs:283 names plugin "voice" (the json key "voice" in chat.send args); needs a form the invariant accepts without editing the checker.
- Logic bug, Mac plugins: bridges.rs:420 gathers chat.send/edit/react/typing from every tool with u.plugin == t.plugin; for a Mac all tools share the mesh server id and are named <plugin>.<tool> (alexia-limb/src/serve.rs:187), so two chat plugins on one Mac get mixed tools and service B can send via service A's chat.send. Group by the poll tool's name prefix when t.device is Some, plus a test.
- Mac offline at hub start: offline set (bridges.rs:345) is only filled by PeerOffline events after run subscribes, so a Mac already offline at boot whose tools the host still lists gets a dead channel until the next PeerOnline/Offline.
- pair regression risk: main.rs pair() now prints Telegram's code only after boot() (host.start) succeeds; a plugin start failure now hides Telegram's code that used to print. Print Telegram lines before boot.
- Done-when not verified: cargo test --workspace and the hub --test bridges/cli/telegram_e2e runs were killed by the host for low memory; report 
