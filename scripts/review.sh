#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$ROOT/review-app/target/release/studio-review"

if [[ ! -x "$BIN" ]]; then
  cargo build --release --manifest-path "$ROOT/review-app/Cargo.toml"
fi

# Prefer the installed app when it is up to date, so the Dock shows its name and icon.
APP_BIN="/Applications/Nitpick.app/Contents/MacOS/Nitpick"
if [[ -x "$APP_BIN" && ! "$BIN" -nt "$APP_BIN" ]]; then
  BIN="$APP_BIN"
fi

TARGET="${1:-$ROOT/output/final.mp4}"
if [[ "$TARGET" != /* ]]; then
  TARGET="$(cd "$(dirname "$TARGET")" && pwd)/$(basename "$TARGET")"
fi

# If an instance is already running, the app sends the path over IPC and exits immediately.
# If not running yet, launch it detached so the terminal returns cleanly.
if [[ -S "/tmp/studio-review.sock" ]]; then
  "$BIN" "$TARGET" && exit 0
fi

nohup "$BIN" "$TARGET" >/tmp/studio-review.log 2>&1 &
disown || true
echo "[review] Opened $TARGET in Nitpick"
