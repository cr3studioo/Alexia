# Handoff · 2026-11-29 08:40 · CEO #29 → CEO #30

## Where we are
All P4 and P5 build tasks are merged; left for the owner: P4-43, P4-44 (Mac), P5-22 (iPhone).
Gate: every crate builds, passes clippy and tests crate by crate (FIX-hub, FIX-mesh, FIX-core merged; 113 other suites ok; fmt clean). The one full-workspace run was killed by Claude Code for low memory: rerun it only with nothing else building (see below).
pnpm check: only known failures (compute-connect, compute-plugins cancel, plugin-panels memory panel, invariant 11 rate limits).
P4+P5 phase review: FAIL (C:/dev/Alexia-wt/phase-review-8.md). Fix tasks v3/specs/FIX/G-01..G-04:
- G-01 running (opus, c1, ctx_267209357f69): Mac fallback obeys kill and local-only. Approved: one line in alexia-limb/src/cli.rs.
- G-02 running (opus, c1, ctx_86030a648a8e): scheduler pause, holds by reason, fail-closed resume.
- G-04 ready (opus): device ids, phone cache, sense dedup.
- G-03 todo (after G-01, G-02, G-04): invariants.mjs clean (17 hits) + gateway boundary.
Orca run run_538b6a8b3c5a (run-use first).

## What I'd do next
1. run-use, Telegram, usage. G-01/G-02 run on c1, which hits its 5h limit (resets 11:20): they pause and resume by themselves at the reset (seen this run). Don't restart them.
2. Each G worker_done: `. C:/dev/Alexia-wt/mg.sh; mg <id> <dispatch> <delivery> "<title>"` (path list, merge, push, release, ack, close, clean), then `python C:/dev/Alexia-wt/bk.py "<id>=merged:<branch>:<note>"`, LOG line, Telegram.
3. G-04 when a slot frees: `. C:/dev/Alexia-wt/term.sh; . C:/dev/Alexia-wt/mkfix.sh; git worktree add -q C:/dev/Alexia-wt/G-04 -b cr3studioo/v3-G-04 cr3studioo/v3`, then wdispatch with mkfix G-04 and the same extra line G-01 got (see LOG 07:15 / this file's G-01 prompt: "Your spec is v3/specs/FIX/G-04.md ... CARGO_BUILD_JOBS=1"). Max 2 builds at once (memory).
4. Then G-03. Then the full gate once, alone: `cargo build --workspace --bins` then `bash C:/dev/Alexia-wt/gate.sh` (CARGO_BUILD_JOBS=2, no workers running), plus `node v3/ci/invariants.mjs`.
5. Gate green -> tell the owner (notice, not a wait): P4+P5 code-complete, what to try, and that P4-43/44, P5-22 need them. Then plan P6 (§4: Planner, opus) per v3-plan.md.

## Watch out for
- Memory: 3 parallel cargo builds got runs killed twice today. Fixers use CARGO_BUILD_JOBS=1; 2 builds max.
- c2 week was 96% (line 98%, resets 12-02 03:00). When c2 crosses too: both full -> successor with Start-Sleep until c1's reset (11-29 11:20) + 300 s (§16).
- hub tests need `cargo build --workspace --bins` first (FIX-hub).
- pnpm: a new plugin needs `pnpm install --frozen-lockfile` before its tests find @alexia/sdk.
- System clock jumps; LOG times are approximate (note at 07:15).
- Locked folders to delete later: C:/dev/Alexia-wt/P5-09, C:/dev/Alexia-wt/P4-06.

## Open owner asks
- A-25: P4 owner needs (defaults go ahead; P4-43/44 need the Mac).
- A-27: trust 11 plugins, Google client, Moodle login, autostart.
- A-32: P5 iPhone questions (defaults go ahead; only P5-22 needs the owner).

## Decisions I made (also in LOG.md)
- Carried on as CEO #29 when c1 reset before the first successor launch.
- P5-11 and P5-08 on sonnet (A-31). P5-10's ios.yml approved (read-only, no Alexia Dev refs).
- P4-39 merged without a per-task review (A-30); main.rs conflict resolved keeping both sides.
- P5-21: hub in-process (as mesh_day), not the hub binary (spec gap, no try counted).
- CEO fixes: cargo fmt across 9 files; photo-finder lint; protocol methods.test knows the 'alexia/hub-only' _meta flag.
- Review 8 findings -> G-01..G-04 under the scope rule (security, invariant, data loss); the rest LATER.
