#!/usr/bin/env bash
# Builds the privileged helper and places it where Tauri expects a bundled binary:
# src-tauri/binaries/karvon-service-<target triple>[.exe]
#
# `tauri build` runs this by itself. Before `tauri dev`, run it once.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

host="$(rustc --print host-tuple)"
target="${TAURI_ENV_TARGET_TRIPLE:-$host}"
built="${CARGO_TARGET_DIR:-target}"
exe=""
[[ "$target" == *windows* ]] && exe=".exe"
options=(--locked -p karvon-service)
# Without --target, it shares its dependencies with the app.
if [[ "$target" != "$host" ]]; then
  options+=(--target "$target")
  built="$built/$target"
fi
if [[ "${TAURI_ENV_DEBUG:-false}" == true ]]; then
  built="$built/debug"
else
  options+=(--release)
  built="$built/release"
fi
cargo build "${options[@]}"

out=src-tauri/binaries
mkdir -p "$out"
# Replaced in one step, so that a helper that is being installed keeps its own file.
cp "$built/karvon-service$exe" "$out/new-helper"
mv -f "$out/new-helper" "$out/karvon-service-$target$exe"
echo "built $out/karvon-service-$target$exe"
