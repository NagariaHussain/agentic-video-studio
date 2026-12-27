#!/usr/bin/env bash
# Build Nitpick and install it as a macOS app. Usage: install_app.sh [destination folder]
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="${1:-/Applications}"
# Rendered from nitpick.svg: rsvg-convert -w 1024 -h 1024 nitpick.svg -o icon.png
ICON="$ROOT/review-app/assets/icon.png"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/review-app/Cargo.toml" | head -1)"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

cargo build --release --manifest-path "$ROOT/review-app/Cargo.toml"

APP="$STAGE/Nitpick.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$STAGE/icon.iconset"
cp "$ROOT/review-app/target/release/studio-review" "$APP/Contents/MacOS/Nitpick"

for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$ICON" --out "$STAGE/icon.iconset/icon_${size}x${size}.png" >/dev/null
  sips -z "$((size * 2))" "$((size * 2))" "$ICON" --out "$STAGE/icon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$STAGE/icon.iconset" -o "$APP/Contents/Resources/icon.icns"

# Finder starts apps in "/", so the bundle records which studio folder to use.
PLIST="$APP/Contents/Info.plist"
plutil -create xml1 "$PLIST"
plutil -insert CFBundleName -string "Nitpick" "$PLIST"
plutil -insert CFBundleDisplayName -string "Nitpick" "$PLIST"
plutil -insert CFBundleIdentifier -string "video.nitpick.app" "$PLIST"
plutil -insert CFBundleExecutable -string "Nitpick" "$PLIST"
plutil -insert CFBundleIconFile -string "icon" "$PLIST"
plutil -insert CFBundlePackageType -string "APPL" "$PLIST"
plutil -insert CFBundleShortVersionString -string "$VERSION" "$PLIST"
plutil -insert CFBundleVersion -string "$VERSION" "$PLIST"
plutil -insert LSApplicationCategoryType -string "public.app-category.video" "$PLIST"
plutil -insert NSHighResolutionCapable -bool true "$PLIST"
plutil -insert LSEnvironment -dictionary "$PLIST"
plutil -insert LSEnvironment.NITPICK_PROJECT_ROOT -string "$ROOT" "$PLIST"

codesign --force --sign - "$APP"

rm -rf "$DEST/Nitpick.app"
ditto "$APP" "$DEST/Nitpick.app"
echo "[install] $DEST/Nitpick.app"
