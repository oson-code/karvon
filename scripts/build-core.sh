#!/usr/bin/env bash
# Builds the pinned proxy core from core.lock.json and places it where Tauri expects a
# bundled binary: src-tauri/binaries/karvon-proxy-<target triple>[.exe]
#
#   scripts/build-core.sh          upstream release profile (what we ship)
#   scripts/build-core.sh --fast   quicker build for development
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
lock="$root/core.lock.json"
src="$root/.cache/core/src"
export CARGO_TARGET_DIR="$root/.cache/core/target"

repository="$(jq -r .repository "$lock")"
commit="$(jq -r .commit "$lock")"
features="$(jq -r '.features | join(",")' "$lock")"
target="${KARVON_TARGET:-$(rustc --print host-tuple)}"
exe=""
[[ "$target" == *windows* ]] && exe=".exe"

if [[ "${1:-}" == "--fast" ]]; then
  export CARGO_PROFILE_RELEASE_LTO=off
  export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
  export CARGO_PROFILE_RELEASE_OPT_LEVEL=1
fi

if [[ ! -d "$src/.git" ]]; then
  git init --quiet "$src"
  git -C "$src" remote add origin "$repository"
fi
if ! git -C "$src" cat-file -e "$commit^{commit}" 2>/dev/null; then
  git -C "$src" fetch --quiet --depth 1 origin "$commit"
fi

# Our own changes to the engine. They are applied again only when they change, because touching
# the sources would make cargo rebuild them.
shopt -s nullglob
patches=("$root"/patches/clash-rs/*.patch)
state="$commit $(cat ${patches[@]+"${patches[@]}"} </dev/null | git hash-object --stdin)"
if [[ "$(cat "$src/.git/karvon-state" 2>/dev/null)" != "$state" ]]; then
  git -C "$src" checkout --quiet --force "$commit"
  git -C "$src" clean --quiet --force -d
  for patch in ${patches[@]+"${patches[@]}"}; do git -C "$src" apply "$patch"; done
  echo "$state" >"$src/.git/karvon-state"
fi
# The commit hash is the integrity check: git refuses content that does not match it.
test "$(git -C "$src" rev-parse HEAD)" = "$commit"

[[ -z "${KARVON_TARGET:-}" ]] || (cd "$src" && rustup target add "$target")
(cd "$src" && cargo build --locked --release --target "$target" -p clash-rs \
  --no-default-features --features "$features")

out="$root/src-tauri/binaries"
mkdir -p "$out"
# Replaced in one step, so that an engine that is still running keeps its own file.
cp "$CARGO_TARGET_DIR/$target/release/clash-rs$exe" "$out/new-engine"
mv -f "$out/new-engine" "$out/karvon-proxy-$target$exe"
# Its licence has to travel with every package we publish.
cp "$src/LICENSE" "$out/clash-rs-LICENSE.txt"
echo "built $out/karvon-proxy-$target$exe"
