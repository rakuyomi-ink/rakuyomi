#!/usr/bin/env bash
# Builds an installable plugin from this repo's Lua code without compiling
# the Rust server: it takes the official release for the same version and
# swaps in this repo's Lua files.
#
# Use it while your changes are Lua-only. After changing anything under
# backend/, build the real thing with scripts/build-all.sh instead.
#
# Usage:
#   scripts/package-lua.sh [target] [version]
#     target   kindlehf (default), kindle, kindlea9, aarch64, desktop
#     version  release tag to build on, e.g. v1.45.6 or v1.45.6-manga.2
#              (default: the newest tag in this repo; a -manga suffix is
#              dropped, since the official build has none)
#
# Output:
#   build/package/<target>/rakuyomi.koplugin   copy this folder to koreader/plugins/
#   build/rakuyomi-<target>-<commit>.zip       the same folder, zipped for sharing
set -euo pipefail

UPSTREAM="${UPSTREAM:-BaconDroid/rakuyomi}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TARGET="${1:-kindlehf}"
VERSION="${2:-$(git -C "$ROOT" describe --tags --abbrev=0)}"
# This fork's tags add a suffix to the server version they build on
# (v1.45.6-manga.2 builds on v1.45.6): the official build has no suffix.
VERSION="${VERSION%%-manga*}"

SOURCE="$ROOT/frontend/rakuyomi.koplugin"
CACHE="$ROOT/build/upstream/$VERSION"
OUT="$ROOT/build/package/$TARGET"
COMMIT="$(git -C "$ROOT" rev-parse --short HEAD)"
# Mark builds made from uncommitted changes, so a shared zip is never
# mistaken for the commit it is named after.
if [ -n "$(git -C "$ROOT" status --porcelain -- frontend)" ]; then
  COMMIT="$COMMIT-dirty"
fi

echo "== Checking the Lua code (same check as CI)"
if command -v luacheck >/dev/null 2>&1; then
  (cd "$ROOT" && luacheck --no-color frontend/)
else
  echo "luacheck is not installed, skipping. CI will still run it."
fi

echo "== Getting the official $VERSION build for $TARGET"
ZIP="$CACHE/rakuyomi-$TARGET.zip"
if [ ! -f "$ZIP" ]; then
  mkdir -p "$CACHE"
  curl -fL --progress-bar -o "$ZIP" \
    "https://github.com/$UPSTREAM/releases/download/$VERSION/rakuyomi-$TARGET.zip"
fi

echo "== Swapping in this repo's Lua files"
rm -rf "$OUT"
mkdir -p "$OUT"
unzip -q "$ZIP" -d "$OUT"
PLUGIN="$OUT/rakuyomi.koplugin"
# Remove the release's Lua first, so a file deleted here is gone there too.
# Everything else stays: the server programs and the compiled translations.
find "$PLUGIN" -name '*.lua' -delete
(cd "$SOURCE" && find . -name '*.lua' -print0 | while IFS= read -r -d '' file; do
  mkdir -p "$PLUGIN/$(dirname "$file")"
  cp "$file" "$PLUGIN/$file"
done)

echo "== Zipping"
ARCHIVE="$ROOT/build/rakuyomi-$TARGET-$COMMIT.zip"
rm -f "$ARCHIVE"
(cd "$OUT" && zip -qr "$ARCHIVE" rakuyomi.koplugin)

echo
echo "Built on $VERSION for $TARGET from commit $COMMIT."
echo "Folder to copy to koreader/plugins/: $PLUGIN"
echo "Zip to share:                        $ARCHIVE"
