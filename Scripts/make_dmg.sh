#!/bin/bash
# Build the distributable DMG: cargo build, app bundle (package_app.sh),
# staging folder with the app + an Applications symlink, diskutil image (UDZO),
# a SHA-256 sidecar, and a zip of the .app (ditto --keepParent) — the DMG is
# for first-time installs, the zip is what in-app auto-update swaps in.
# The version is read from the workspace Cargo.toml (the single source).
# The result is ad-hoc signed only (no Developer ID) — see README "Install".
# Usage: ./Scripts/make_dmg.sh [debug|release]   (default: release)
set -euo pipefail

CONFIG="${1:-release}"
APP_NAME="NodeClubTracker"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

VERSION="$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
[ -n "$VERSION" ] || { echo "error: could not read version from Cargo.toml" >&2; exit 1; }
DIST="$ROOT/dist"
DMG="$DIST/$APP_NAME-$VERSION.dmg"
ZIP="$DIST/$APP_NAME-$VERSION.zip"
STAGE="$DIST/.stage"

"$ROOT/Scripts/package_app.sh" "$CONFIG"

rm -rf "$STAGE"
mkdir -p "$STAGE"
cp -R "$ROOT/$APP_NAME.app" "$STAGE/"
ln -s /Applications "$STAGE/Applications"

mkdir -p "$DIST"
rm -f "$DMG"
diskutil image create from "$STAGE" --volumeName "$APP_NAME $VERSION" --format UDZO "$DMG" >/dev/null 2>&1
rm -rf "$STAGE"

# Updater artifact: the .app zipped with its parent folder kept, so extracting
# yields NodeClubTracker.app/ directly (ditto preserves the bundle structure).
rm -f "$ZIP"
( cd "$ROOT" && ditto -c -k --keepParent "$APP_NAME.app" "$ZIP" )

( cd "$DIST" && shasum -a 256 "$(basename "$DMG")" > "$(basename "$DMG").sha256" )

echo "created $DMG"
cat "$DMG.sha256"
echo "created $ZIP"
