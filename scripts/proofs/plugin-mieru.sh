#!/usr/bin/env bash
# Proof: the core loads our Mieru plugin and sends traffic through the official server, `mita`.
# Run inside the dev container: scripts/dev.sh scripts/proofs/plugin-mieru.sh
# Set KARVON_PLUGIN_MIERU to test another build than the one in src-tauri/plugins.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
core="$(ls "$root"/src-tauri/binaries/karvon-proxy-*-linux-gnu)"
plugin="${KARVON_PLUGIN_MIERU:-$root/src-tauri/plugins/mieru.wasm}"
servers="$root/.cache/ref/mieru-release"
dir="$(mktemp -d)"
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT

case "$(uname -m)" in
  x86_64) arch=amd64 sum=a6bc657c41135d576bb1d07cdfdcdf806c4185ee0256a0cff12c30adc384b2d5 ;;
  aarch64) arch=arm64 sum=3bf1de725a6375a39fe63295cbda96a82d34312deb057658012fab1fa2639300 ;;
  *) echo "FAIL: no official server for $(uname -m)"; exit 1 ;;
esac
# Downloads once. The checksum is checked every time, before anything runs.
archive="mita_3.41.0_linux_$arch.tar.gz"
mkdir -p "$servers" "$dir/server" "$dir/plugins" "$dir/www"
[[ -f "$servers/$archive" ]] || curl -sfL -m 120 -o "$servers/$archive" \
  "https://github.com/enfein/mieru/releases/download/v3.41.0/$archive"
echo "$sum  $servers/$archive" | sha256sum --check --quiet
tar -xzf "$servers/$archive" -C "$dir/server"
mita="$(find "$dir/server" -type f -name mita)"

cat >"$dir/peer.py" <<'PYTHON'
"""The far end of the tunnel (serve), a client for UDP (udp), and a bad network (disturb)."""
import hashlib, heapq, http.server, os, random, select, socket, struct, sys, threading, time

HTTP_PORTS, UDP_PORT = (8080, 8081, 8082), 5300


class Web(http.server.SimpleHTTPRequestHandler):
    def do_PUT(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        answer = hashlib.sha256(body).hexdigest().encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(answer)))
        self.end_headers()
        self.wfile.write(answer)


def serve():
    for port in HTTP_PORTS:
        server = http.server.ThreadingHTTPServer(("127.0.0.1", port), Web)
        threading.Thread(target=server.serve_forever, daemon=True).start()
    echo = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    echo.bind(("127.0.0.1", UDP_PORT))
    while True:
        data, client = echo.recvfrom(65535)
        echo.sendto(data[::-1], client)


def udp(count, size):
    """Sends packets through the core's SOCKS5 port. Each has to come back reversed."""
    control = socket.create_connection(("127.0.0.1", 7890), timeout=15)
    control.sendall(b"\5\1\0")
    assert control.recv(2) == b"\5\0"
    control.sendall(b"\5\3\0\1" + bytes(6))
    reply = control.recv(10)
    assert reply[1] == 0, "the core refused UDP"
    relay = ("127.0.0.1", struct.unpack(">H", reply[8:10])[0])
    client = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    client.settimeout(10)
    header = b"\0\0\0\1" + socket.inet_aton("127.0.0.1") + struct.pack(">H", UDP_PORT)
    for _ in range(count):
        data = os.urandom(size)
        client.sendto(header + data, relay)
        assert client.recv(65535) == header + data[::-1], "a packet was changed"


def disturb(listen, target, lost, doubled, delay_ms, jitter_ms):
    """Passes UDP packets on, but loses, repeats and reorders some. The first two are percents."""
    dice, waiting, count = random.Random(1), [], 0
    front = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    front.bind(("127.0.0.1", listen))
    backs, clients = {}, {}
    while True:
        due = max(0, waiting[0][0] - time.monotonic()) if waiting else 1
        for ready in select.select([front, *clients], [], [], due)[0]:
            data, sender = ready.recvfrom(65535)
            if ready is front:
                if sender not in backs:
                    backs[sender] = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
                    backs[sender].connect(("127.0.0.1", target))
                    clients[backs[sender]] = sender
                out, to = backs[sender], ("127.0.0.1", target)
            else:
                out, to = front, clients[ready]
            for _ in range(2 if dice.random() * 100 < doubled else 1):
                if dice.random() * 100 >= lost:
                    count += 1
                    at = time.monotonic() + (delay_ms + dice.random() * jitter_ms) / 1000
                    heapq.heappush(waiting, (at, count, out, to, data))
        while waiting and waiting[0][0] <= time.monotonic():
            _, _, out, to, data = heapq.heappop(waiting)
            out.sendto(data, to)


command, *numbers = sys.argv[1:]
{"serve": serve, "udp": udp, "disturb": disturb}[command](*map(int, numbers))
PYTHON

# The second server hides its traffic: fragments, chosen nonces, padding and low entropy.
serve() { # name, port bindings, more settings
  cat >"$dir/$1.json" <<JSON
{ "portBindings": [$2], "loggingLevel": "INFO",
  "users": [{ "name": "user", "password": "secret", "allowPrivateIP": true, "allowLoopbackIP": true }]${3:-} }
JSON
  MITA_CONFIG_JSON_FILE="$dir/$1.json" MITA_UDS_PATH="$dir/$1.sock" MITA_INSECURE_UDS=1 \
    "$mita" run >"$dir/$1.log" 2>&1 &
}
serve plain '{"port":2999,"protocol":"TCP"},{"portRange":"3000-3002","protocol":"TCP"},{"port":2999,"protocol":"UDP"}'
serve hidden '{"port":3999,"protocol":"TCP"},{"port":3999,"protocol":"UDP"}' ',
  "trafficPattern": { "seed": 7, "unlockAll": true,
    "tcpFragment": { "enable": true, "maxSleepMs": 2 },
    "nonce": { "type": "NONCE_TYPE_PRINTABLE", "applyToAllUDPPacket": true, "minLen": 6, "maxLen": 8 },
    "lowEntropy": { "mode": "LOW_ENTROPY_MODE_40", "maskRotation": "LOW_ENTROPY_MASK_ROTATE_RIGHT_3" } }'

cp "$plugin" "$dir/plugins/mieru.wasm"
head -c 20000000 /dev/urandom >"$dir/www/large"
head -c 2000000 /dev/urandom >"$dir/www/small"
(cd "$dir/www" && exec python3 "$dir/peer.py" serve >/dev/null 2>&1) &
python3 "$dir/peer.py" disturb 2998 2999 2 2 10 3 &

# The pattern asks for fragments, fixed nonces, padding and low entropy.
cat >"$dir/config.yaml" <<'YAML'
mixed-port: 7890
mode: rule
log-level: info
dns:
  enable: false
plugins:
  mieru:
    path: plugins/mieru.wasm
x-common: &common { type: mieru, server: 127.0.0.1, port: 2999, udp: true, username: user, password: secret }
x-pattern: &pattern { port: 3999, traffic-pattern: "CAkQARoMCAEQMhgBIAYoDDADIhwIAxABGAYgCCoIMDAwMTAyMDMqCDA0MDUwNjA3KgUIQBCAATIECAQQcA==" }
proxies:
  - { <<: *common, name: tcp, transport: TCP, multiplexing: MULTIPLEXING_LOW }
  - { type: mieru, name: tcp-no-wait, server: 127.0.0.1, port-range: 3000-3002, transport: TCP, udp: true, username: user, password: secret, handshake-mode: HANDSHAKE_NO_WAIT }
  - { <<: [*pattern, *common], name: tcp-hidden, transport: TCP }
  - { <<: *common, name: tcp-wrong, transport: TCP, password: nope }
  - { <<: *common, name: udp, transport: UDP }
  - { <<: *common, name: udp-no-wait, transport: UDP, handshake-mode: HANDSHAKE_NO_WAIT }
  - { <<: [*pattern, *common], name: udp-hidden, transport: UDP }
  - { <<: *common, name: udp-disturbed, transport: UDP, port: 2998 }
  - { <<: *common, name: udp-wrong, transport: UDP, password: nope }
  - { <<: *common, name: unknown-pattern, transport: TCP, traffic-pattern: "OAE=" }
  - { <<: *common, name: unknown-handshake, transport: TCP, handshake-mode: SOMETHING }
proxy-groups:
  - name: pick
    type: select
    proxies: [tcp, tcp-no-wait, tcp-hidden, udp, udp-no-wait, udp-hidden, udp-disturbed, unknown-pattern, unknown-handshake]
rules:
  - DST-PORT,8081,tcp-wrong
  - DST-PORT,8082,udp-wrong
  - MATCH,pick
YAML
"$core" -d "$dir" -c "$dir/config.yaml" --test-config
"$core" -d "$dir" -c "$dir/config.yaml" --controller-ipc "$dir/control.sock" >"$dir/core.log" 2>&1 &
for _ in $(seq 100); do [[ -S "$dir/control.sock" ]] && break || sleep 0.1; done
sleep 0.5

fail() { echo "FAIL: $1"; tail -30 "$dir/core.log"; exit 1; }
through_core() { curl -sf -m 30 --noproxy '' -x http://127.0.0.1:7890 "$@"; }
choose() {
  curl -sf -m 5 --unix-socket "$dir/control.sock" -X PUT http://core/proxies/pick -d "{\"name\":\"$1\"}" \
    -H 'content-type: application/json' -o /dev/null
}
megabytes() { echo "$((${1%.*} / 1000000)) MB/s"; }

download() { # file; prints the speed
  through_core "http://127.0.0.1:8080/$1" -o "$dir/received" -w '%{speed_download}' &&
    cmp "$dir/www/$1" "$dir/received"
}
upload() { # file; prints the speed
  through_core -T "$dir/www/$1" -H 'Expect:' http://127.0.0.1:8080/ -o "$dir/answer" -w '%{speed_upload}' &&
    [[ "$(sha256sum <"$dir/www/$1")" == "$(cat "$dir/answer")  -" ]]
}
prove() { # proxy, file
  choose "$1"
  local down up
  down="$(download "$2")" || fail "$1: the download failed or was changed"
  up="$(upload "$2")" || fail "$1: the upload failed or was changed"
  python3 "$dir/peer.py" udp 20 1200 || fail "$1: a UDP packet was lost or changed"
  python3 "$dir/peer.py" udp 3 9000 || fail "$1: a large UDP packet was lost or changed"
  echo "PASS: $1: $2 file down at $(megabytes "$down") and up at $(megabytes "$up"), UDP packets"
}

prove tcp large
prove tcp-no-wait large
prove tcp-hidden large
prove udp large
prove udp-no-wait large
prove udp-hidden large
prove udp-disturbed small

choose udp
fetches=()
for n in $(seq 20); do
  { through_core http://127.0.0.1:8080/small | cmp "$dir/www/small"; } &
  fetches+=($!)
done
for fetch in "${fetches[@]}"; do wait "$fetch" || fail "one of 20 downloads at once failed"; done
echo "PASS: 20 downloads at once over UDP"

# Without the server the target has to be reachable, or the refusal would prove nothing.
for port in 8081 8082; do curl -sf -m 5 --noproxy '*' "http://127.0.0.1:$port/small" | cmp "$dir/www/small"; done
refused=()
for port in 8081 8082; do
  { ! through_core "http://127.0.0.1:$port/small" -o /dev/null; } &
  refused+=($!)
done
for attempt in "${refused[@]}"; do wait "$attempt" || fail "a wrong password was accepted"; done
[[ "$(grep -c 'did not answer in time. Check the username' "$dir/core.log")" == 2 ]] || fail "the reason was not logged"
echo "PASS: a wrong password is refused over TCP and UDP"

# The core starts a plugin when it is used for the first time.
refuses() { # proxy, expected reason
  choose "$1"
  if through_core http://127.0.0.1:8080/small -o /dev/null; then fail "$1: was not refused"; fi
  grep -q "$2" "$dir/core.log" || fail "$1: the reason was not logged"
}
refuses unknown-pattern 'traffic-pattern has a setting that is not supported'
refuses unknown-handshake 'handshake-mode must be'
echo "PASS: unknown settings are refused"
