#!/usr/bin/env bash
# Tests, lints and builds the engine plugins, and places them where Tauri picks them up:
# src-tauri/plugins/<protocol>.wasm. They run on every system, so one build serves all.
#
#   scripts/build-plugins.sh          everything
#   scripts/build-plugins.sh --fast   build only
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export CARGO_TARGET_DIR="$root/.cache/plugins"
out="$root/src-tauri/plugins"
cd "$root/plugins"

if [[ "${1:-}" != "--fast" ]]; then
  cargo fmt --all --check
  cargo test --quiet
  cargo clippy --quiet --target wasm32-wasip2 -- -D warnings
fi
cargo build --quiet --release --target wasm32-wasip2

rm -rf "$out"
mkdir -p "$out"
for source in */src/plugin.rs; do
  name="${source%%/*}"
  cp "$CARGO_TARGET_DIR/wasm32-wasip2/release/karvon_plugin_$name.wasm" "$out/$name.wasm"
done
ls -l "$out"
