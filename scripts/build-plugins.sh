#!/usr/bin/env bash
# Tests, lints and builds the engine plugins to .cache/plugins/wasm32-wasip2/release/*.wasm
# Run inside the dev container: scripts/dev.sh scripts/build-plugins.sh
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export CARGO_TARGET_DIR="$root/.cache/plugins"
cd "$root/plugins"
cargo fmt --all --check
cargo test --quiet
cargo clippy --quiet --target wasm32-wasip2 -- -D warnings
cargo build --quiet --release --target wasm32-wasip2
