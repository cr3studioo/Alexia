# STATE

RUNNING: CEO #28 (c1), resumed 2026-11-29 01:30 at the owner's request. Rules in force: A-30 fast mode, A-31 Sonnet by default.
Orca run: run_538b6a8b3c5a (bind with `orca orchestration run-use --id run_538b6a8b3c5a` first).
Live workers: P5-03 ctx_6591d6cb89d3, P4-37 ctx_770c2ddf03c2, P5-02 ctx_83f48062c9f9, P5-01 ctx_8786cc292ce6 (A-26: 4 max). P5 planned 11-29 (22 tasks); P5-03, P5-04 ready next.
P0-P3 done (P3 45/45). P4: 40 of 46 merged (P4-35, P4-14, P4-36 on 11-29). Running: P4-37. Next: P4-38/39/40 after P4-37. Owner tasks P4-43/44 wait for the Mac.
Fast builder: `. C:/dev/Alexia-wt/template-fast.sh; startf <id> <phase> <model> ""` (same as start, no-compile prompt). Old `start` compiles: don't use it in fast mode.
THE REAL HUB RUNS: C:\dev\Alexia-wt\hub-binlexia-hub.exe (build of 11-28 14:55: P3-41, P3-43, P4-02, P4-30; prev exe hub-binlexia-hub.prev.exe). Not autostarted (A-27 4 open): after a reboot start it as below.
- START IT ONLY like this (PowerShell): Invoke-CimMethod Win32_Process Create with CommandLine `cmd.exe /c "set ALEXIA_PLUGINS_DIR=C:\dev\Alexia\plugins&& C:\dev\Alexia-wt\hub-binlexia-hub.exe run >>C:\dev\Alexia-wt\hub-out.log 2>>C:\dev\Alexia-wt\hub-err.log"` and ProcessStartupInformation CreateFlags 0x200|0x08000000, ShowWindow 0. To update: Stop-Process, copy release exe over hub-bin, start as above. Never two hubs.
Open owner asks: A-25 (P4 owner needs; defaults go ahead), A-32 (P5 owner needs; defaults go ahead), A-27 (trust 11 plugins, Google client, Moodle login, autostart). Telegram: last update_id processed 363458139.
New flakes 11-28 (LATER): gateway notice_buttons.rs, alexia-api local_models token_not_echoed (shared Credential Manager entry), wasm slow_compile. All pass alone.

Helpers in C:\dev\Alexia-wt (source them in the Bash tool):
- template.sh: `start <id> <phase> <model> <extra>` (worktree + Claude terminal on `Use next` + dispatch). term.sh: `wterm`, `wdispatch`, `wtpath`. rv.sh: `rv <id> <phase>` (Opus reviewer). tread.sh: `tread <dispatchId>`. tg.sh: `tg 'text'` (export V3_OPS_TG_TOKEN and V3_OPS_TG_CHAT from the User env first). msgs.py prints a check result.
- Waiting: in the FOREGROUND, the loop in HANDOFF.md. Answer a question with the msg id of THAT question, never the first msg id in the file.
- Usage: `powershell -NoProfile -File C:\Users\vacla\.claude-usage\usage.ps1`.
- Main-checkout Rust checks: CARGO_TARGET_DIR=D:/alexia-target/main, OPENSSL_SRC_PERL=C:/dev/Alexia-wt/tools/strawberry-perl/perl/bin/perl.exe, CARGO_INCREMENTAL=0, CARGO_BUILD_JOBS=2. Long ones: run_in_background. Use `cargo test --no-fail-fast` (otherwise a known failure hides later test binaries).
- After a worktree merge: `git worktree unlock <path>`, `git worktree remove --force <path>`, AND delete `D:\alexia-target\<id>` (D: filled to 0 bytes on 11-26 from ~17 old targets, ~470 GB).
- START IT ONLY like this (PowerShell), or `orca terminal close` Ctrl+C kills it (happened twice on 11-26): Invoke-CimMethod Win32_Process Create with CommandLine `cmd.exe /c "set ALEXIA_PLUGINS_DIR=C:\dev\Alexia\plugins&& C:\dev\Alexia-wt\hub-bin\alexia-hub.exe run >>C:\dev\Alexia-wt\hub-out.log 2>>C:\dev\Alexia-wt\hub-err.log"` and ProcessStartupInformation CreateFlags 0x200|0x08000000 (CREATE_NEW_PROCESS_GROUP|CREATE_NO_WINDOW), ShowWindow 0.
- To update it: Stop-Process the alexia-hub pid, copy the new release exe over hub-bin, start as above. window.json stays after a kill; the hub starts anyway. Never run a second hub (lock).
Owner standing rules: A-12 do by-hand steps yourself; A-13 subscriptions off; A-17 Telegram line after every merge; A-18 two accounts; A-22/A-23 Rust output on D:\alexia-target\<id>; A-24 (B) low-risk Sonnet tasks get a CEO check, security/core/Opus tasks keep full review; A-26 at most 4 workers, one full JS test run at a time; A-28 owner works on c2 up to 95% 5h.
CEO check for a JS plugin: allowed paths, capabilities bound with _meta alexia/provides, text to PowerShell/AppleScript only via stdin or env, destructive annotations, plugin vitest, `node v3/ci/invariants.mjs` AND `pnpm invariants`, pnpm lint, pnpm typecheck.
Known failures: D: same-drive (trust_makes_tools_reviewed, servers_persist, add_server_hosted_unreviewed); gateway follow.rs x3 under full-workspace load (pass alone); pnpm unit: compute-connect paused reader, compute-plugins cancel, plugin-panels memory panel, plugins/memory locked.test.js (date); invariant 11 (rate limits).
Memory: 16 GB. Two cargo builds plus Claude sessions get runs killed ("critically low on memory"). Builders and reviewers: CARGO_BUILD_JOBS=1-2, touched crates only; the CEO runs the full workspace after merge.
Not Alexia: RustDesk on this PC has no service; started by hand 11-26 (stop-service line removed from %APPDATA%\RustDesk\config\RustDesk2.toml). Dies at reboot/logoff until the owner clicks Install service. If the owner says it is offline: start `rustdesk.exe --server` then `rustdesk.exe` via WMI as above.
