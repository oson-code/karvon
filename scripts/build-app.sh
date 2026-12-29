#!/usr/bin/env bash
# Builds the engine and the installers for the system you run this on, without Docker.
# The result is in target/release/bundle.
#
#   scripts/build-app.sh
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

missing=""
for tool in git jq cmake protoc cargo npm; do
  command -v "$tool" >/dev/null || missing="$missing $tool"
done
if [[ -n "$missing" ]]; then
  echo "Missing tools:$missing" >&2
  echo "README.md lists what to install, under \"Build on a Mac\"." >&2
  exit 1
fi

scripts/build-core.sh
scripts/build-plugins.sh --fast
npm ci
# TODO(verify T-008): the app has never been started on macOS
#   What:      the app builds and passes its tests on GitHub's Mac, but nobody has opened it on one.
#   Why:       the menu bar icon, the Dock icon and the signature only show their real behaviour on a Mac.
#   Done when: the built app opens, the menu bar icon is readable on light and dark bars, and a click
#              on the Dock icon brings back the closed window.
#   Who:       the project owner, who has a Mac.
npx tauri build

echo
echo "Installers:"
find target/release/bundle -maxdepth 2 \
  \( -name '*.app' -o -name '*.dmg' -o -name '*-setup.exe' -o -name '*.deb' -o -name '*.rpm' -o -name '*.AppImage' \)
