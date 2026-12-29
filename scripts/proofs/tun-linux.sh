#!/usr/bin/env bash
# Proof: the core captures traffic with TUN on Linux.
#
# Everything happens inside a container that has no network of its own, so neither the
# host's routes nor its DNS can be touched. Start it from the host with no arguments.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
if [[ "${1:-}" != "--inside" ]]; then
  exec docker run --rm --init --network none --cap-add NET_ADMIN --cap-add SYS_ADMIN \
    --security-opt apparmor=unconfined --device /dev/net/tun \
    -v "$root:/work:ro" karvon-dev /work/scripts/proofs/tun-linux.sh --inside
fi

core="$(ls /work/src-tauri/binaries/karvon-proxy-*-linux-gnu)"
dir="$(mktemp -d)"
socket="$dir/control.sock"

# A second network namespace plays "the internet": 203.0.113.1 with a web server.
mkdir -p /run/netns && ip netns add internet
ip link add uplink type veth peer name far netns internet
ip addr add 203.0.113.2/24 dev uplink && ip link set uplink up && ip link set lo up
ip -n internet addr add 203.0.113.1/24 dev far
ip -n internet addr add 198.51.100.7/32 dev far
ip -n internet link set far up && ip -n internet link set lo up
ip route add default via 203.0.113.1
echo "hello through tun" >"$dir/index.html"
ip netns exec internet python3 -m http.server 80 --directory "$dir" >/dev/null 2>&1 &

echo "== without TUN"
for _ in $(seq 20); do curl -sf -m 2 http://198.51.100.7/ && break || sleep 0.2; done

cat >"$dir/config.yaml" <<'YAML'
mixed-port: 7890
mode: rule
log-level: info
ipv6: false
dns:
  enable: false
tun:
  enable: true
  device-id: dev://karvon0
  auto-route: true
  auto-detect-interface: true
rules:
  - MATCH,DIRECT
YAML
"$core" -d "$dir" -c "$dir/config.yaml" --test-config

start_core() {
  "$core" -d "$dir" -c "$dir/config.yaml" --controller-ipc "$socket" >"$dir/core.log" 2>&1 &
  core_pid=$!
  for _ in $(seq 50); do ip link show karvon0 >/dev/null 2>&1 && [[ -S "$socket" ]] && break || sleep 0.2; done
  sleep 1
}
api() { curl -s -m 3 --unix-socket "$socket" "http://core$1"; }
fail() { echo "FAIL: $1"; tail -40 "$dir/core.log"; exit 1; }
network_state() { ip rule; ip route show table all | grep -v 'table local'; ip -br link; }

network_state >"$dir/before"
start_core
echo "== with TUN"
ip -br addr show karvon0
echo "socket mode: $(stat -c %a "$socket")"
network_state | diff "$dir/before" - | grep '^>' || true
# An idle connection stays open while we ask the core about it.
exec 3<>/dev/tcp/198.51.100.7/80
sleep 0.5
api /connections | jq -c '.connections[] | {type: .metadata.type, to: .metadata.destinationIP, port: .metadata.destinationPort, chains}'
captured="$(api /connections | jq '[.connections[] | select(.metadata.type == "Tun" and .metadata.destinationIP == "198.51.100.7")] | length')"
exec 3>&-
[[ "$captured" -ge 1 ]] || fail "the core saw no TUN connection"
curl -sf -m 5 http://198.51.100.7/ >/dev/null || fail "no answer through TUN"
echo "PASS: traffic went through TUN"

for signal in TERM KILL; do
  [[ "$signal" == KILL ]] && start_core
  kill "-$signal" "$core_pid"
  wait "$core_pid" 2>/dev/null || true
  sleep 0.5
  curl -sf -m 5 http://198.51.100.7/ >/dev/null || fail "network broken after SIG$signal"
  if network_state | diff "$dir/before" - >"$dir/leftovers"; then
    echo "PASS: after SIG$signal the network works and nothing is left behind"
  else
    echo "PASS: after SIG$signal the network works, but these are left behind:"
    cat "$dir/leftovers"
  fi
done
