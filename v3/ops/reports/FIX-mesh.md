# FIX-mesh: alexia-mesh, alexia-limb, alexia-phone

Status: done. Clippy is clean and every test passes in all three crates.
Branch: cr3studioo/v3-FIX-mesh

## Fixed (tests only, no src change needed)
- alexia-limb/tests/limb.rs: dropped outer `#[allow(dead_code)]` on `mod service` (src has inner one; clippy duplicated_attributes).
- alexia-limb/tests/service.rs: same, `mod service`.
- alexia-limb/tests/fallback.rs: same, `mod fallback` and `mod watch`.
- alexia-mesh/tests/security.rs: `never_called` no longer needs `T: Debug` (`Link` is not Debug); still panics if the callback fired.
- alexia-mesh/tests/phone.rs: removed unused `mut` on the phone link.

## Commands (v3/, CARGO_TARGET_DIR=D:/alexia-target/FIX-mesh)
- cargo clippy -p alexia-mesh -p alexia-limb -p alexia-phone --all-targets -- -D warnings: PASS
- cargo test -p alexia-mesh --no-fail-fast: PASS (53 tests)
- cargo test -p alexia-limb --no-fail-fast: PASS (32 tests; limb.rs takes ~6 min)
- cargo test -p alexia-phone --no-fail-fast: PASS (4 tests)
- cargo fmt -p (these three) --check: PASS
- cargo fmt --all --check: FAIL, but only in alexia-hub/tests/phone_day.rs (outside my scope)

## Notes
- The first combined test run was killed by the host for low system memory. Rerun one crate at a time with CARGO_BUILD_JOBS=1 (coordinator OK'd): all green.
- alexia-hub needs `cargo fmt` on tests/phone_day.rs (P5-21). Left for the hub owner.
