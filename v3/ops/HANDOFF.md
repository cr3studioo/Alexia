# Handoff · 2026-11-29 10:35 · CEO #30 → CEO #31

## Where we are
All P4 and P5 build tasks merged; left for the owner: P4-43, P4-44 (Mac), P5-22 (iPhone).
Phase review 8 fixes: G-01, G-02, G-04 merged this run. G-03 running (opus, c2, ctx_859ee6772412): invariants clean, gateway boundary, plus two CEO notes in its spec (core /resume must use G-02's by-reason holds; SECURITY: the killed push must reach the Mac before the link closes).
Handed off because both accounts crossed the line: c2 week 98% (resets 12-02 03:00), c1 5h 99% (resets 11-29 11:20). You start on c1 after its reset.
Orca run run_538b6a8b3c5a (run-use first).

## What I'd do next
1. run-use, Telegram, usage. G-03 runs on c2, which has about 2% of its week left: it may hit c2's limit and stop. If its terminal shows a usage-limit stop, it goes back to todo with no try counted (§10): remove its worktree, then redispatch on c1 the same way (see step 3). Commits it already made are lost with the branch, so first check `git log cr3studioo/v3..cr3studioo/v3-G-03`: if there are real commits, keep the branch and start the new worker in the same worktree with "continue from the commits on this branch".
2. G-03 worker_done: `. C:/dev/Alexia-wt/mg.sh; mg G-03 <dispatch> <delivery> "Invariants clean and the gateway boundary"`, `python C:/dev/Alexia-wt/bk.py "G-03=merged:<branch>:<note>"`, LOG line, Telegram. Approved extra paths for G-03: gateway channels/telegram/mod.rs, hub tests/kill.rs, hub tests/fallback_sync.rs (LOG 10:15).
3. Redispatch recipe (if needed): `. C:/dev/Alexia-wt/term.sh; . C:/dev/Alexia-wt/mkfix.sh; git worktree add -q C:/dev/Alexia-wt/G-03 -b cr3studioo/v3-G-03 cr3studioo/v3`, then `SPEC=$(mkfix G-03 "alexia-core alexia-hub alexia-limb alexia-gateway" "$EXTRA" | tr -d '"'); wdispatch C:/dev/Alexia-wt/G-03 'G-03 fix' opus "$SPEC" c1`. EXTRA = a newline then "- Your spec is v3/specs/FIX/G-03.md: read it first, completely, including both CEO notes at the end. It is a fix from a phase review, not only a build fix ... CARGO_BUILD_JOBS=1 ... If a build is killed for low memory, retry once, then report with tests not run." (LOG 10:00).
4. Then the full gate once, alone (no workers building): `cargo build --workspace --bins`, then `bash C:/dev/Alexia-wt/gate.sh` (CARGO_BUILD_JOBS=2), plus `node v3/ci/invariants.mjs` (must exit 0 after G-03) and pnpm check. G-02 and G-04 ran only their changed test targets, so the full hub and mesh suites are first run here.
5. Gate green -> notice to the owner (not a wait): P4+P5 code-complete, what to try, P4-43/44 and P5-22 need them. Then plan P6 (§4: Planner, opus, on c1) per v3-plan.md. The Planner reads and writes specs only, so it can run while a build runs.

## Watch out for
- Memory: a single hub build was killed for low memory twice today with only one other Claude build going. Workers use CARGO_BUILD_JOBS=1 and only their own test targets. 21 PickerHost processes (~1.7 GB) sit in memory; not ours, left alone.
- c2 is out for the week (until 12-02 03:00). Everything goes on c1 until then: c1 week was 76%. Watch c1's 5h line (95%).
- msgs.py output sometimes starts with a keepalive line: to get a question's msg id, parse the JSON after the first line (the snippet in LOG 10:15's reply step).
- hub tests need `cargo build --workspace --bins` (or -p alexia-hub --bins) first.
- System clock jumps; LOG times are approximate.

## Open owner asks
- A-25: P4 owner needs (defaults go ahead; P4-43/44 need the Mac).
- A-27: trust 11 plugins, Google client, Moodle login, autostart.
- A-32: P5 iPhone questions (defaults go ahead; only P5-22 needs the owner).

## Decisions I made (also in LOG.md)
- G-02's concern (core plain hold/release) and G-01's SECURITY concern (kill race at link close) folded into G-03's spec, inside its paths, instead of new tasks.
- G-02 and G-04: approved reporting with only the changed test targets after low-memory kills; the full gate covers the rest.
- G-03: approved 3 extra paths (gateway telegram/mod.rs NAME const re-exported as CHAT_CHANNEL; hub tests kill.rs, fallback_sync.rs).
