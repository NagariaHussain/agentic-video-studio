#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$ROOT/review-app/target/release/studio-review"

if [[ ! -x "$BIN" ]]; then
  cargo build --release --manifest-path "$ROOT/review-app/Cargo.toml"
fi

TARGET="${1:-$ROOT/output/final.mp4}"
if [[ "$TARGET" != /* ]]; then
  TARGET="$(cd "$(dirname "$TARGET")" && pwd)/$(basename "$TARGET")"
fi

# If an instance is already running, studio-review sends the path over IPC and exits immediately.
# If not running yet, launch it detached so the terminal returns cleanly.
if [[ -S "/tmp/studio-review.sock" ]]; then
  "$BIN" "$TARGET" && exit 0
fi

nohup "$BIN" "$TARGET" >/tmp/studio-review.log 2>&1 &
disown || true
echo "[review] Opened $TARGET in Studio Review"
