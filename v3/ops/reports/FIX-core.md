# FIX-core: alexia-core, alexia-gateway

Status: done. Branch `cr3studioo/v3-FIX-core`. Both crates are clippy-clean and all their tests pass.

## Fixed
- core `src/run.rs`: `Tooling::target(name, args)` (default: the name), the real id a call runs (P4-13).
- core `src/tools.rs`: `McpTooling` implements `target` through its router (was a separate inherent method).
- core `src/agent.rs` (gate): permissions, proactive, local-only and guest rules judge `tools.target(..)`, not the merged name.
- core `src/agent.rs` (`guest_turn`): SECURITY P4-34. A non-primary chat counts as the owner's only when it is positively recognised (a live paired device on `device`/`phone`, or listed in `_core/<channel>_owners`). An unknown chat or a store error is a guest.
- core `src/chat.rs`: SECURITY P4-34. A guest's chat-lane turn gets the guest prompt (plus the task marker) and no profile, personality or recall. Capture was already skipped.
- core `tests/device_tools.rs` `permission_sees_real_target`: the tools now carry `alexia/provides`. The spec bases the preference on the first provides entry, else the local copy.
- core `tests/guest_turns.rs`: new `chat_lane_guest_reads_no_profile` and `unknown_chat_is_a_guest_in_both_lanes`.
- core `src/agent.rs` unit tests: `decide` covers unknown chat → guest, and an owner-list read error → guest.
- core `tests/capture_everywhere.rs`: the "other chat is locked" tests mark chat 7 as a paired owner chat (`telegram_owners`). An unknown chat is now a guest.
- core `tests/agent.rs`, `tests/helpers.rs`: the owner's Telegram chat is seen first (primary), as the gateway does.
- gateway `tests/one_conversation.rs` `guests_keep_their_own`: the guest code is a 64-hex sha256, built at runtime.
- gateway `tests/telegram_channel.rs` `owner_message_becomes_inbound_with_receipt_time`: checks `reply <= at <= next returned` instead of ±5 ms. The code is right; the 23 ms gap was load.

## Commands (v3/, CARGO_TARGET_DIR=D:/alexia-target/FIX-core)
- `cargo clippy -p alexia-core --all-targets -- -D warnings`: pass
- `cargo clippy -p alexia-gateway --all-targets -- -D warnings`: pass
- `cargo test -p alexia-core --no-fail-fast`: pass (38 targets)
- `cargo test -p alexia-gateway --no-fail-fast`: pass (15 targets)
- `cargo fmt --all --check`: FAIL, only in `alexia-hub/tests/phone_day.rs` (P5-21, not my crate). My crates are formatted.

## Still open / concerns
- `alexia-hub/tests/phone_day.rs` needs `cargo fmt` (one-line fix for the hub owner).
- Behaviour change: a Telegram/other channel chat that is neither primary, a guest, a paired device nor in
  `_core/<channel>_owners` now runs as a guest. Hub/api tests were not run here. Any test that sends an
  owner turn from an unseen or unlisted chat will now see guest behaviour.
