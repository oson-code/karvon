#!/usr/bin/env bash
# Proof: the system proxy is switched on and the old settings come back, with the real settings
# tools of GNOME and KDE. Run inside the dev container: scripts/dev.sh scripts/proofs/system-proxy.sh
#
# It works on settings of its own in a temporary folder, not on those of the person running it.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../.."
dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT

prove() { # name, the file its settings end up in, then variables
  local name="$1" settings="$2"
  shift 2
  mkdir -p "$dir/$name"
  env LC_ALL=C.UTF-8 KARVON_TEST_SYSTEM_PROXY=1 GSETTINGS_BACKEND=keyfile XDG_CONFIG_HOME="$dir/$name" "$@" \
    cargo test -q -p karvon-core --test it system_proxy::the_real_desktop_works
  # Without this, a test that quietly did nothing would look like a success.
  [[ -s "$dir/$name/$settings" ]] || { echo "FAIL: $name: no settings were written"; exit 1; }
  echo "PASS: $name"
}
prove GNOME glib-2.0/settings/keyfile XDG_CURRENT_DESKTOP=GNOME
prove KDE kioslaverc XDG_CURRENT_DESKTOP=KDE KDE_SESSION_VERSION=6
