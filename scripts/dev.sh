#!/usr/bin/env bash
# Runs a command inside the Karvon dev container, as the current user.
#   scripts/dev.sh cargo test --workspace
# Extra docker flags can be passed in KARVON_DOCKER_ARGS.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
image="karvon-dev"
mkdir -p "$root/.cache/home" "$root/.cache/cargo"

# An existing image is reused; run `scripts/dev.sh --build` after editing the Dockerfile.
if [[ "${1:-}" == "--build" ]] || ! docker image inspect "$image" >/dev/null 2>&1; then
  docker build -t "$image" -f "$root/docker/dev.Dockerfile" "$root/docker"
  [[ "${1:-}" == "--build" ]] && exit 0
fi

tty_args=()
[[ -t 0 && -t 1 ]] && tty_args=(-it)

# shellcheck disable=SC2086  # KARVON_DOCKER_ARGS is a list of flags
exec docker run --rm --init ${tty_args[@]+"${tty_args[@]}"} \
  --user "$(id -u):$(id -g)" \
  -e HOME=/work/.cache/home -e CARGO_HOME=/work/.cache/cargo \
  -v "$root:/work" ${KARVON_DOCKER_ARGS:-} \
  "$image" "$@"
