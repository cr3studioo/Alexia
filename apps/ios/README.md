# Alexia for iPhone

The phone app, its widgets and its share sheet. It talks to Alexia on your PC.

## Build it (on a Mac)

1. `brew install xcodegen`
2. `scripts/build-core.sh` — builds the Rust core the app links (`AlexiaCore.xcframework`).
3. In this folder: `xcodegen`. This makes `Alexia.xcodeproj`. It is not kept in git.
4. `scripts/ipa.sh` — builds an unsigned `.ipa`.
5. Install the `.ipa` with SideStore. SideStore signs it with your own Apple ID; nothing
   about signing lives in this folder.

## Check the Swift logic without a phone

`cd AlexiaKit && swift test`. This runs on the Mac alone, no simulator.

## Layout

- `Alexia/`, `AlexiaWidgets/`, `AlexiaShare/` — the three bundles, each with its `Info.plist` and entitlements.
- `Shared/` — code compiled into all three.
- `AlexiaKit/` — everything testable without a phone, including `Wire.swift`, which must match
  `v3/crates/alexia-mesh/src/phone.rs` line for line.
