#!/bin/bash
# Assemble NodeClubTracker.app from the Cargo build product.
#
# Version source: workspace Cargo.toml (`[workspace.package] version`) and
# `[workspace.metadata.nodeclub] build`. The build number is also compiled
# into the binary (NODECLUB_BUILD_NUMBER → build_info::build()) so the log
# lines match the bundle. Config/Info.plist is a stamped template.
#
# Usage: ./Scripts/package_app.sh [debug|release]
set -euo pipefail

CONFIG="${1:-debug}"
APP_NAME="NodeClubTracker"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

VERSION="$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
BUILD="$(sed -n 's/^build = "\([^"]*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
[ -n "$VERSION" ] && [ -n "$BUILD" ] || { echo "error: could not read version/build from Cargo.toml" >&2; exit 1; }

(cd "$ROOT" && NODECLUB_BUILD_NUMBER="$BUILD" cargo build --profile "$CONFIG" -p nodeclub-tracker)
BIN="$ROOT/target/$CONFIG/nodeclub-tracker"
[ -x "$BIN" ] || { echo "error: missing $BIN (run: cargo build --profile $CONFIG)" >&2; exit 1; }

APP="$ROOT/$APP_NAME.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/$APP_NAME"
sed -e "s/__VERSION__/$VERSION/g" -e "s/__BUILD__/$BUILD/g" \
    "$ROOT/Config/Info.plist" > "$APP/Contents/Info.plist"
# Explicit ad-hoc signature. Without it the bundle carries only the arm64
# linker signature (no resource seal), which strict `codesign --verify`
# rejects — and that seal is what the updater's install-time verification
# checks (see crates/nodeclub-tracker/src/updater.rs).
codesign --force --sign - "$APP"
touch "$APP"
echo "packaged $APP ($CONFIG, version $VERSION build $BUILD)"