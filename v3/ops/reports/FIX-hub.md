# FIX-hub: alexia-hub builds, passes clippy and its tests

Branch `cr3studioo/v3-FIX-hub`. Commits f82dcf73, 52fd44fe.

## Status

Done. Clippy is clean, all 185 tests pass, and fmt passes.

## What was fixed

- `src/carry.rs`: clipboard `at` and `FRESH_MS` are `i64`, to match `alexia_store::now_ms()`.
  The `Event::Active` match now goes through the `Arc<Event>` that `Bus::subscribe` yields.
- `src/devices.rs`: `std::slice::from_ref(&row.endpoint)` replaces `&[row.endpoint.clone()]`
  (clippy). rustfmt also reflowed one line.
- `src/phone_feed.rs`: the `RunEnded` `if` is folded into a match guard (clippy).
  `after_hello` now reads the live runs before it pushes Status. Before, a phone that saw the
  Status could get a run twice: once from the hello's automatic `after_hello`, once from the
  bus. This made `after_hello_sends_status_and_live_runs` fail under load.
- `src/main.rs`: "No channel is set up" is printed when no channels are *configured*, as P1-17
  says. Before the fix, the mesh face and the phone channel counted, so the line never printed.
  This fixed `cli_p1::run_without_channel_says_so_and_stops` and
  `telegram_e2e::hub_with_no_channel_still_boots`.
- `tests/carry.rs`: the fake device's `copy(.., at: i64, ..)` matches `now_ms()`.
- `tests/cli_p2.rs`: the "not signed in" case checked `!logged("registered")`. That also
  matched alexia_connect's "host service registered" line. It now checks
  `!logged("subscription:claude-code registered")`, which is the same behaviour.
- `tests/phone_day.rs`: rustfmt only.

## Commands (CARGO_TARGET_DIR=D:/alexia-target/FIX-hub, CARGO_BUILD_JOBS=1)

- `cargo build --workspace --bins`: pass. Prerequisite: the tests spawn the alexia-mcp and
  workspace fixture binaries.
- `cargo clippy -p alexia-hub --all-targets -- -D warnings`: pass
- `cargo test -p alexia-hub --no-fail-fast`: pass. 16 targets, 185 tests, 0 failed.
- `cargo fmt --all --check`: pass

## Still failing / notes

- Nothing is failing.
- Without a prior `cargo build --workspace --bins`, about 18 tests fail with "run `cargo build
  ... --bins` first". This is by design.
- The first test run was killed by the host when memory ran low. The run with
  CARGO_BUILD_JOBS=1 finished.
