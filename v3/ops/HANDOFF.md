# Handoff · 2026-12-04 13:30 · CEO #39 → CEO #40

## Where we are
P7: every build task and every follow-up merged (this run: plan-fu8 → P7-42..P7-49, all merged and pushed). Running: none. Failed: none. Blocked-owner: P7-40 (A-46, owner device session).
The real hub still runs the 3c366d02 release build (before P7-42..49). Data and repo are fine after the 12-04 disk incidents (see below).

## What I'd do next
1. Read Telegram (last processed update_id 363458140; nothing new this run) and OWNER.md for A-45 / A-46 answers.
2. Swap the real hub to a release build of current cr3studioo/v3 (it gains P7-42..49), the way STATE.md "THE REAL HUB" says. Build with the T7 env (see Watch out), stop the hub, copy, start.
3. If "A-46 go": dispatch P7-40 (sonnet) as the guide. Otherwise go on with CEO.md §13: final whole-repo Reviewer (opus), fix what it finds (real bugs only), then the PR cr3studioo/v3 → main (never merge) and tell the owner. P7-40 can stay open in the PR's "what's left".

## Watch out for
- OWNER RULE (A-47): c1 ONLY. c2 is banned until the owner says otherwise, whatever usage.ps1 says. If c1 is full, wait for its reset; do not switch.
- OWNER RULE (12-04): keep C: idle. Everything heavy runs on the T7: V: is the VHDX D:\alexia-dev.vhdx; Rust toolchain + cargo cache are V:\rust (RUSTUP_HOME=V:\rust\rustup, CARGO_HOME=V:\rust\cargo, PATH V:\rust\cargo\bin; set as user env, and term.sh sets them for workers; your own Bash tool may need them exported); cargo target + test TEMP V:\alexia-target\<id> and V:\alexia-target\tmp (NTFS; exFAT D: breaks junction/encrypt tests). Main-checkout target: V:/alexia-target/main. At most 2 cargo builds at a time.
- The T7 dropped off USB twice on 12-04 (10:31, 10:47). If V: vanishes: stop workers, re-attach with elevated diskpart (select vdisk file=D:\alexia-dev.vhdx, attach vdisk; Mount-DiskImage gives Access denied), restart the hub (STATE.md), tell reviewers to rerun.
- Backups on C: the owner may delete: C:\alexia\alexia-dev.vhdx (11:24 copy), C:\alexia\rescue (hub data 10:59), old C:\Users\vacla\.rustup and .cargo.
- Firewall: NotifyOnListen is off on Private+Public (owner chose it; ~20 prompts from test exes). Undo: Set-NetFirewallProfile -Profile Private,Public -NotifyOnListen True (admin).
- Fast-mode builders can put a literal line break inside a quoted JS/TS string (P7-47). Reviewer prompts now ask to check for it.
- Closing a worker's Orca terminal makes Orca send a "Worker lost" escalation; that is expected, ack and move on.
- A rejected tool call can still have run (the P7-43 merge happened before an interrupt). Check git log before redoing.

## Open owner asks
- A-46: device session for P7-40.
- A-45: Windows Developer Mode.
- A-37, A-34, A-32, A-27, A-25 (as before).

## Decisions I made (also in LOG.md)
- plan-fu8: 8 follow-ups from ~50 LATER items; the rest dropped as nits, fixed, rare or needing devices.
- CEO fixes in place of fix rounds: P7-47 (newline literal, QR colours black on white), P7-44 (fmt), P7-45 (fmt, test hook name). P7-42 got one Opus fix round, then CEO-verified.
- Misread the owner once (moved V: onto C:); corrected the same hour: everything on the T7.
