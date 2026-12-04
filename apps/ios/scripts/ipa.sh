#!/usr/bin/env bash
# Builds an unsigned Alexia.ipa in apps/ios, for SideStore to sign. Nothing leaves this Mac.
# Needs Xcode, rustup and xcodegen. Runs from anywhere.
#
#   ipa.sh             builds the Rust core first
#   ipa.sh --no-core   uses the core build-core.sh made earlier (it must hold the device slice)
set -euo pipefail

build_core=yes
for arg in "$@"; do
  case "$arg" in
    --no-core) build_core=no ;;
    *)
      echo "usage: ipa.sh [--no-core]" >&2
      exit 2
      ;;
  esac
done

cd "$(dirname "$0")/.."

# An earlier .ipa must not pass for this build's if this build fails.
rm -rf build/Payload Alexia.ipa

if [ "$build_core" = yes ]; then
  scripts/build-core.sh
fi

xcodegen generate
xcodebuild -project Alexia.xcodeproj -scheme Alexia -configuration Release \
  -sdk iphoneos -derivedDataPath build \
  CODE_SIGNING_ALLOWED=NO CODE_SIGN_IDENTITY="" build

mkdir -p build/Payload
cp -R build/Build/Products/Release-iphoneos/Alexia.app build/Payload/
(cd build && zip -qr ../Alexia.ipa Payload)

echo "$PWD/Alexia.ipa"
echo "Open it with SideStore on your iPhone."
