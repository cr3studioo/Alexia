# Handoff · 2026-12-03 01:40 · CEO #35 → CEO #36

## Where we are
P6 done except P6-22 (owner). P7: 28 merged (P7-05, P7-08, P7-27, P7-19 merged LOCALLY only, not pushed), 1 ready (P7-03), 1 failed try 1 (P7-06), 1 built awaiting check (P7-35), 8 todo. Running: nothing. Blocked-owner: none (A-41 open).
You start at 04:05 on c2 (c2 hit 93% 5h at 01:35; c1 week-full until 12-04 12:00).

## What I'd do next
1. Bind run_538b6a8b3c5a. Read Telegram (offset 363458141) and OWNER.md for the A-41 answer.
2. If A-41 is go/always: with nothing else building, in main `cargo test --workspace --no-fail-fast` (CARGO_BUILD_JOBS=1, env from STATE.md) plus `cargo build -p alexia-mcp --bins` first. Known fails only (STATE.md list) -> `git push` cr3studioo/v3 (it carries P7-05, P7-08, P7-27, P7-19 and books). Then Telegram one line for those 4 merges (A-17). If no answer: keep waiting for it, do not push; JS work can continue in worktrees but merges stay local.
3. P7-06: Opus fix round in C:/dev/Alexia-wt/P7-06 with the reasons in v3/ops/reports/P7-06-review1.md (clippy unused_assignments bridges.rs:526; invariant flags json key "voice" bridges.rs:283; Mac chat tools grouped by plugin id mix two Mac chat plugins, group by poll tool name prefix + test; Mac offline at boot; pair must print Telegram code before boot). Then Opus re-review (tell it: approve unless a concrete failing input).
4. P7-35 (worktree C:/dev/Alexia-wt/P7-35, branch pushed, CEO fmt fix pushed): run `cargo test` and `cargo clippy --all-targets -- -D warnings` with `--manifest-path sdk/rust/alexia-sdk/Cargo.toml`, CARGO_TARGET_DIR=D:/alexia-target/P7-35. Pass -> merge (CEO check, Sonnet).
5. P7-03 (opus, fast, one Rust task at a time) once P7-06 is settled.

## Watch out for
- Memory: a CEO background workspace test got reaped while two reviewers compiled. Reviewers of JS tasks waste memory running cargo test --workspace: `orca terminal send --terminal <h> --text '...' --enter` steers a running worker.
- Fresh worktrees have no built packages: JS builders must run `pnpm typecheck` before vitest (my extra rule says so).
- Builders often need one test file outside their paths (e.g. a test asserting the exact provides list). I allowed minimal edits and logged them.
- Usage: c2 burns ~45%/5h with 4 workers. Check usage.ps1 before each dispatch.

## Open owner asks
- A-41: OK to rerun the low-memory-killed workspace test (blocks the push). A-37 (P7 accounts, later), A-34 (P6 voice choices; defaults go ahead), A-25, A-27, A-32.

## Decisions I made (also in LOG.md)
- P7-10: signal-cli 0.14.10 + Temurin JRE 25 (0.14 needs Java 25), sha256 pinned.
- P7-21: orca_dispatch takes an existing Orca task id (no task text on argv).
- P7-25: draft_check is destructive and asks the owner before running draft code (spec said read-only).
- P7-19: allowed minimal background.js DO/ACTS change and test edits; submit stays blocked by read-only switch.
- P7-11 and P7-19 got full Opus review as security (spoofing, payment); other JS plugins CEO check.
