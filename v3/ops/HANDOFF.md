# Handoff · 2026-11-29 21:20 · CEO #32 → CEO #33

## Where we are
P6 (Voice), 22 tasks: 20 merged (this run: P6-11, P6-12, P6-14, P6-20). running: P6-21 (Opus fixer on c2, paused at the weekly limit, continues by itself 12-02 03:00). todo: P6-22 (owner's devices).
Both accounts were full at 21:20 (c1 week 98% until 12-04 12:00; c2 week 100% until 12-02 03:00), so you start 12-02 03:05.

## What I'd do next
1. Bind the run, wait for P6-21's worker_done (ctx_87b6a4b0b4e9). If its terminal shows it is not continuing, send it `continue`. Its job: speech owner rule in alexia-core agent.rs (DEVICE_CHANNELS lacked speech, so the owner's spoken turns ran as a guest) and kill.rs is_owner, with tests, then make all voice_day.rs tests pass.
2. That fix touches core and owner checks: full Opus review, then `vm P6-21 alexia-hub ...` with VMTEST="--bins --test voice_day", and also run `cargo test -p alexia-core --lib` before merging (vm only tests the one package).
3. Phase end: full gate alone, whole-phase reviewer, P6 notice on Telegram, then plan P7.

## Watch out for
- usage.ps1's "Use next" picks a FULL account when both are full, and wterm uses it: check the line yourself before every dispatch. The P6-21 fixer landed on c2 at 99%.
- Fast-mode builders never compile: build each branch yourself first (fmt, clippy, tests) and fix one-liners in place. This run: a missing mcp-fixture bin (build `-p alexia-mcp --bins` first), a clippy type_complexity, test word "hello" (a plugin id; invariants flag it), a test seeding a primary chat without channel_session.
- Real bugs found by tests this run, fixed: speech ids had '.' which the mesh id_ok refuses (now '-'); notices are no longer spoken while in_call (nothing unprompted into a call).
- vm hides test output; on GATE-FAIL rerun the steps by hand to see why.
- The orca wait loop: break on "timedOut False", not on "delivery".
- The owner was angry at repeated "still waiting" messages. One ask, then silence; proceed on anything without risk.

## Open owner asks
- A-34: P6 voice choices (defaults go ahead).
- A-25, A-27, A-32: P4/P5 owner needs (trust plugins, Google client, Moodle, autostart).

## Decisions I made (also in LOG.md)
- P6-12: two fixer rounds past the 3-try ladder, because it was converging; LATER: speaking flag can blink off between sentences of a reply still being written.
- P6-14: notices not spoken while in_call (CEO one-liner in speech.rs).
- P6-21: speech/hub (this PC's mic) and live paired devices on speech are the owner; everything else fails closed.
