# Handoff · 2026-11-29 05:35 · CEO #28 → CEO #29

## Where we are
P4: 41/46 merged; running P4-38, P4-39, P4-40; P4-42 todo; P4-43/44 owner (Mac). P5: 6/22 merged (P5-01..05, P5-09); running P5-06; P5-07 ready; rest todo.
FAST MODE (A-30): no compiles by workers, no per-task review, merge at once. Owner asleep (A-33): keep going to the end, never wait on them, Sonnet where it fits (A-31).
Orca run run_538b6a8b3c5a (run-use first). Live: P4-39 ctx_16fa9530d91e (opus), P5-06 ctx_b2479868498e (opus), P4-40 ctx_cfdebe578ae5, P4-38 ctx_4c2928de551b.

## What I'd do next
1. run-use, Telegram, usage. Wait loop: orca orchestration check --wait ... | grep -v _keepalive (output has keepalive lines before the JSON). Ack every delivery, heartbeat-only ones too.
2. Each worker_done: git diff --name-only vs the spec list, merge --no-ff, push, release, close terminal, remove worktree, rm D:/alexia-target/<id>, Telegram line, set newly ready rows, dispatch with startf (template-fast.sh). Max 4 workers, max 2 opus live.
3. Hub main.rs is shared by P4-38/39/40, P5-07, P5-08: I decided to run them in parallel and resolve main.rs conflicts by keeping both sides (LOG 05:07). P5-07 next when an opus slot frees (after P4-39 or P5-06).
4. P5-06 done -> P5-10 (sonnet; it adds .github/workflows/ios.yml: give the builder an explicit approval line for that one file and check it references nothing of Alexia Dev, hard rule 3) and P5-11.
5. When P4 (minus 43/44) and P5 (minus 22) are merged: gate run (C:/dev/Alexia-wt/gate.sh, CARGO_BUILD_JOBS=2, background) + pnpm check; Fixers per failing crate (opus) + FIXUP.md; then the P4+P5 phase review; tell the owner.

## Watch out for
- startf can lose its worker-start on a tool error: check orca terminal list for the task title; if missing, wdispatch into the existing worktree (mkf prompt).
- P4-39 got approval for bus.rs, devices.rs, more main.rs lines (LOG 03:30).
- Locked folders to delete later: C:/dev/Alexia-wt/P5-09, C:/dev/Alexia-wt/P4-06.
- c1 was 75% at 05:30 (5h resets 06:20). c2 week 95% (switch line 98%), resets 12-02 03:00.

## Open owner asks
- A-25: P4 owner needs (defaults go ahead; P4-43/44 need the Mac).
- A-27: trust 11 plugins, Google client, Moodle login, autostart.
- A-32: P5 iPhone questions (defaults go ahead; only P5-22 needs the owner).

## Decisions I made (also in LOG.md)
- P4-35 merged rather than restarted (it had finished before the stop).
- P5-01, P5-03, P5-04 run on sonnet (A-31). P5-03's 3 extra test-setup edits accepted.
- Hub main.rs tasks run in parallel; CEO merges keep both sides.
