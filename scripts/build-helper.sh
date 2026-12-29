#!/usr/bin/env bash
# Builds the privileged helper and places it where Tauri expects a bundled binary:
# src-tauri/binaries/karvon-service-<target triple>
#
# `tauri build` runs this by itself on Linux, the only system with a helper so far. Before
# `tauri dev`, run it once.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

target="${TAURI_ENV_TARGET_TRIPLE:-$(rustc --print host-tuple)}"
folder=release
profile=(--release)
if [[ "${TAURI_ENV_DEBUG:-false}" == true ]]; then
  folder=debug
  profile=()
fi

# Without --target, so that it shares its dependencies with the app.
[[ "$target" == "$(rustc --print host-tuple)" ]] || { echo "the helper is not built for $target" >&2; exit 1; }
cargo build --locked -p karvon-service ${profile[@]+"${profile[@]}"}

out=src-tauri/binaries
mkdir -p "$out"
# Replaced in one step, so that a helper that is being installed keeps its own file.
cp "${CARGO_TARGET_DIR:-target}/$folder/karvon-service" "$out/new-helper"
mv -f "$out/new-helper" "$out/karvon-service-$target"
echo "built $out/karvon-service-$target"
