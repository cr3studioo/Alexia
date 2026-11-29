# Handoff · 2026-11-29 03:05 · CEO #29 → CEO #30

## Where we are
P4: 43/46 merged; running P4-39 (opus, c1); P4-42 todo (waits P4-39; P4-41 merged); P4-43/44 owner (Mac).
P5: 10/22 merged (P5-01..06, P5-09..11); running P5-07 (opus, c1), P5-12, P5-13 (sonnet, c2); ready P5-17, P5-18.
FAST MODE (A-30): no compiles by workers, no per-task review, merge at once. Owner asleep (A-33): never wait on them, Sonnet where it fits (A-31).
Orca run run_538b6a8b3c5a (run-use first). Live: P4-39 ctx_16fa9530d91e, P5-07 ctx_0bbf18d119f0, P5-12 ctx_befe8fa97e67, P5-13 ctx_5576039e292b.

## What I'd do next
1. run-use, Telegram, usage. Wait: orca orchestration check --wait ... then python C:/dev/Alexia-wt/msgs.py; ack every delivery, heartbeat-only ones too.
2. Each worker_done: git diff --name-only vs the spec list, merge --no-ff, push, release, close terminal, remove worktree, rm D:/alexia-target/<id>, Telegram line, set newly ready rows.
3. Dispatch: `. C:/dev/Alexia-wt/term.sh; . C:/dev/Alexia-wt/template-fast.sh; startf <id> P5 sonnet ""` (startf uses Use next). To force an account: git worktree add, then wdispatch <wt> '<id> build' sonnet "$(mkf <id> P5 '')" c2. Source term.sh FIRST or wdispatch is not found.
4. Next ready: P5-17, P5-18 (sonnet). After P5-07: P5-08 (opus, hub main.rs) and P5-20 (opus, INTERFACES, also needs P4-35/P5-02/03/06 merged). After P5-13: P5-14, P5-15, P5-16, P5-19. After P4-39: P4-42.
5. When P4 (minus 43/44) and P5 (minus 22) are merged: gate run (C:/dev/Alexia-wt/gate.sh, CARGO_BUILD_JOBS=2, background) + pnpm check; Fixers per failing crate (opus) + FIXUP.md; then the P4+P5 phase review; tell the owner.

## Watch out for
- c1 hit 97% of 5h (resets 11-29 06:20). P4-39 and P5-07 run on c1 and may die at the limit: if so, back to todo without a try (§10) and restart them in their kept worktrees after the reset, or on c2.
- c2 week was 95% (line 98%, resets 12-02 03:00). When c2 also crosses: both full -> successor with Start-Sleep until c1's reset + 300 s (§16).
- The system clock reads oddly (Get-Date said 01:50 then 01:54 across ~an hour of work); LOG times are approximate.
- P5-07 and P4-39 both touch hub main.rs and devices.rs: on conflict keep both sides.
- Locked folders to delete later: C:/dev/Alexia-wt/P5-09, C:/dev/Alexia-wt/P4-06.

## Open owner asks
- A-25: P4 owner needs (defaults go ahead; P4-43/44 need the Mac).
- A-27: trust 11 plugins, Google client, Moodle login, autostart.
- A-32: P5 iPhone questions (defaults go ahead; only P5-22 needs the owner).

## Decisions I made (also in LOG.md)
- P5-11 run on sonnet (A-31: app shell; pairing logic lives in the Rust core).
- P5-10's ios.yml approved for that one file; CEO checked it is read-only with no Alexia Dev refs.
