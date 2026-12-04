#!/usr/bin/env bash
# Builds alexia-phone into v3/target/AlexiaCore.xcframework, which the app links.
# Needs a Mac with Xcode and rustup. Runs from anywhere.
#
#   build-core.sh              the device and the simulator
#   build-core.sh --sim-only   the simulator alone
set -euo pipefail

targets="aarch64-apple-ios aarch64-apple-ios-sim"
for arg in "$@"; do
  case "$arg" in
    --sim-only) targets="aarch64-apple-ios-sim" ;;
    *)
      echo "usage: build-core.sh [--sim-only]" >&2
      exit 2
      ;;
  esac
done

cd "$(dirname "$0")/../../../v3"

# The floor project.yml sets, so the C parts (OpenSSL, SQLCipher) are built for it too.
export IPHONEOS_DEPLOYMENT_TARGET=17.0
# project.yml looks under v3/target, wherever cargo is otherwise told to build.
export CARGO_TARGET_DIR="$PWD/target"

# $targets is split on spaces on purpose. Adding a target that is already there does nothing.
rustup target add $targets

libraries=()
for target in $targets; do
  cargo build -p alexia-phone --release --locked --target "$target"
  libraries+=(-library "target/$target/release/libalexia_phone.a" -headers crates/alexia-phone/include)
done

rm -rf target/AlexiaCore.xcframework
xcodebuild -create-xcframework "${libraries[@]}" -output target/AlexiaCore.xcframework
