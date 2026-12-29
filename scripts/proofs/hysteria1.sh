#!/usr/bin/env bash
# Proof: the engine's Hysteria 1 outbound works with the official v1.3.5 server.
# Run inside the dev container: scripts/dev.sh scripts/proofs/hysteria1.sh
# The servers are downloaded once into .cache/ref; the rest is offline.
#
# The outbound comes from patches/clash-rs. To test an engine other than the one in
# src-tauri/binaries, set KARVON_CORE to its path inside the container (/work is the project).
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
core="${KARVON_CORE:-$(ls "$root"/src-tauri/binaries/karvon-proxy-*-linux-gnu)}"
dir="$(mktemp -d)"
trap 'kill $(jobs -p) 2>/dev/null || true; rm -rf "$dir"' EXIT

pass() { echo "PASS: $1"; }
fail() { echo "FAIL: $1"; tail -30 "$dir/core.log" 2>/dev/null || true; exit 1; }

# download <url> <sha256> <file>
download() {
  if [[ ! -f "$3" ]]; then
    mkdir -p "$(dirname "$3")"
    curl -sfL --retry 3 "$1" -o "$3.part"
    mv "$3.part" "$3"
  fi
  echo "$2  $3" | sha256sum --check --status || fail "$3 is not the pinned release"
  chmod +x "$3"
}
releases=https://github.com/apernet/hysteria/releases/download
hysteria1="$root/.cache/ref/hysteria1-bin/hysteria-linux-amd64"
hysteria2="$root/.cache/ref/hysteria2-bin/hysteria-linux-amd64"
download "$releases/v1.3.5/hysteria-linux-amd64" \
  41dc8bc3fff6fc1f031666eb294f10b481b80b66229d7c6aca88398d0fba839d "$hysteria1"
download "$releases/app%2Fv2.14.1/hysteria-linux-amd64" \
  365d2ad2c8c3c5318930ed85f9ed2c204154af4159da327d44253f66fc200115 "$hysteria2"

openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=hy.test -addext subjectAltName=DNS:hy.test \
  -keyout "$dir/key.pem" -out "$dir/cert.pem" 2>/dev/null
fingerprint="$(openssl x509 -in "$dir/cert.pem" -outform der | sha256sum | cut -d' ' -f1)"
mkdir "$dir/www"
head -c 20000000 /dev/urandom >"$dir/www/blob"
head -c 200000000 /dev/urandom >"$dir/www/large"

# Serves files, and answers an upload with its SHA-256.
cat >"$dir/web.py" <<'PY'
import functools, hashlib, http.server, sys

class Handler(http.server.SimpleHTTPRequestHandler):
    def do_PUT(self):
        digest, left = hashlib.sha256(), int(self.headers["content-length"])
        while left and (data := self.rfile.read(min(left, 1 << 20))):
            digest.update(data)
            left -= len(data)
        self.send_response(200)
        self.end_headers()
        self.wfile.write(digest.hexdigest().encode())

handler = functools.partial(Handler, directory=sys.argv[1])
http.server.ThreadingHTTPServer(("127.0.0.1", 8080), handler).serve_forever()
PY
python3 "$dir/web.py" "$dir/www" >/dev/null 2>&1 &

# Makes a server reachable on more ports, as its firewall rules would, and 10 ms away: without a delay
# the smallest window is already faster than the rate under test. Prints the port that each new client
# address uses.
cat >"$dir/ports.py" <<'PY'
import asyncio, sys

class Back(asyncio.DatagramProtocol):
    def __init__(self, front, client):
        self.front, self.client = front, client
    def datagram_received(self, data, _):
        loop.call_later(0.01, self.front.sendto, data, self.client)

class Front(asyncio.DatagramProtocol):
    def __init__(self, port):
        self.port, self.backs = port, {}
    def connection_made(self, transport):
        self.transport = transport
    def datagram_received(self, data, client):
        if client not in self.backs:
            print(self.port, flush=True)
            self.backs[client] = asyncio.ensure_future(loop.create_datagram_endpoint(
                lambda: Back(self.transport, client), remote_addr=("127.0.0.1", server)))
        self.backs[client].add_done_callback(
            lambda back: loop.call_later(0.01, back.result()[0].sendto, data))

server, first, last = map(int, sys.argv[1:])
loop = asyncio.new_event_loop()
for port in range(first, last + 1):
    loop.run_until_complete(loop.create_datagram_endpoint(
        lambda port=port: Front(port), local_addr=("127.0.0.1", port)))
loop.run_forever()
PY
python3 "$dir/ports.py" 4434 4440 4444 >"$dir/ports.log" 2>"$dir/ports.err" &

# Echoes UDP packets of several sizes through the engine's SOCKS5 port.
cat >"$dir/udp.py" <<'PY'
import os, socket, struct, threading

echo = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
echo.bind(("127.0.0.1", 0))
def serve():
    while True:
        echo.sendto(*echo.recvfrom(65535))
threading.Thread(target=serve, daemon=True).start()

control = socket.create_connection(("127.0.0.1", 7890), 5)
control.sendall(b"\5\1\0")
assert control.recv(2) == b"\5\0"
control.sendall(b"\5\3\0\1" + bytes(6))
answer = control.recv(10)
assert answer[:4] == b"\5\0\0\1", answer
relay = ("127.0.0.1", struct.unpack("!H", answer[8:10])[0])
client = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
client.settimeout(5)
header = b"\0\0\0\1" + socket.inet_aton("127.0.0.1") + struct.pack("!H", echo.getsockname()[1])
for size in [1, 1200, 1500, 4000] * 25:
    data = os.urandom(size)
    client.sendto(header + data, relay)
    assert client.recv(65535) == header + data, size
PY

# serve <name> <port> <password> [<more JSON>]: a Hysteria 1 server
serve() {
  echo "{\"listen\": \"127.0.0.1:$2\", \"cert\": \"$dir/cert.pem\", \"key\": \"$dir/key.pem\",
    \"auth\": {\"mode\": \"passwords\", \"config\": [\"$3\"]}${4:+, $4}}" >"$dir/$1.json"
  HYSTERIA_LOG_LEVEL=debug "$hysteria1" --no-check -c "$dir/$1.json" server >>"$dir/$1.log" 2>&1 &
}
serve plain 4431 secret
serve xplus 4432 "other secret" '"obfs": "salt"'
serve wechat 4433 secret '"obfs": "salt", "protocol": "wechat-video"'
serve limited 4434 secret '"up_mbps": 40, "down_mbps": 40, "alpn": "custom"'
serve restarted 4435 secret
restarted=$!
cat >"$dir/hysteria2.yaml" <<YAML
listen: 127.0.0.1:4436
tls: { cert: $dir/cert.pem, key: $dir/key.pem }
auth: { type: password, password: secret }
YAML
"$hysteria2" server --disable-update-check -c "$dir/hysteria2.yaml" >"$dir/hysteria2.log" 2>&1 &

tls="sni: hy.test, skip-cert-verify: true"
common="type: hysteria, server: 127.0.0.1, up: 1000 Mbps, down: 1000"
cat >"$dir/config.yaml" <<YAML
mixed-port: 7890
mode: rule
log-level: info
dns:
  enable: false
proxies:
  - { name: plain, $common, port: 4431, auth-str: secret, $tls }
  - { name: xplus, $common, port: 4432, auth: $(printf 'other secret' | base64), obfs: salt, $tls }
  - { name: wechat, $common, port: 4433, auth-str: secret, obfs: salt, protocol: wechat-video, $tls }
  - { name: fast-open, $common, port: 4431, auth-str: secret, fast-open: true, $tls }
  - { name: chained, $common, port: 4431, auth-str: secret, dialer-proxy: xplus, $tls }
  - { name: hopping, $common, port: 4440, ports: 4441-4444, hop-interval: 1, auth-str: secret, alpn: [custom], $tls }
  - { name: restarted, $common, port: 4435, auth-str: secret, $tls }
  - { name: pinned, $common, port: 4431, auth-str: secret, sni: hy.test, fingerprint: "$fingerprint" }
  - { name: wrong-pin, $common, port: 4431, auth-str: secret, sni: hy.test, fingerprint: "${fingerprint//[0-7]/8}" }
  - { name: untrusted, $common, port: 4431, auth-str: secret, sni: hy.test }
  - { name: wrong-password, $common, port: 4431, auth-str: nope, $tls }
  - { name: wrong-obfs, $common, port: 4432, auth-str: other secret, obfs: nope, $tls }
  - { name: faketcp, $common, port: 4431, auth-str: secret, protocol: faketcp, $tls }
  - { name: speed1, type: hysteria, server: 127.0.0.1, port: 4431, auth-str: secret, up: 10 Gbps, down: 10 Gbps, $tls }
  - { name: speed2, type: hysteria2, server: 127.0.0.1, port: 4436, password: secret, up: 10 Gbps, down: 10 Gbps, $tls }
proxy-groups:
  - name: pick
    type: select
    proxies: [plain, xplus, wechat, fast-open, chained, hopping, restarted, pinned, wrong-pin, untrusted, wrong-password,
      wrong-obfs, faketcp, speed1, speed2]
rules:
  - MATCH,pick
YAML
"$core" -d "$dir" -c "$dir/config.yaml" --test-config >"$dir/test.log" 2>&1 \
  || { cat "$dir/test.log"; fail "$core does not accept the config, does it have the Hysteria 1 patch?"; }

"$core" -d "$dir" -c "$dir/config.yaml" --controller-ipc "$dir/control.sock" >"$dir/core.log" 2>&1 &
for _ in $(seq 100); do [[ -S "$dir/control.sock" ]] && break || sleep 0.1; done
sleep 0.5

choose() {
  curl -sf -m 5 --unix-socket "$dir/control.sock" -X PUT http://core/proxies/pick -d "{\"name\":\"$1\"}" \
    -H 'content-type: application/json' -o /dev/null
}
through() { curl -sf -m "${timeout:-20}" --noproxy '' -x http://127.0.0.1:7890 "$@"; }
# Both check the data and print bytes per second. get|put <file>
get() {
  local speed
  speed="$(through "http://127.0.0.1:8080/$1" -o "$dir/received" -w '%{speed_download}')" || return 1
  cmp "$dir/www/$1" "$dir/received" >&2 || return 1
  echo "${speed%.*}"
}
put() {
  local speed
  speed="$(through -T "$dir/www/$1" http://127.0.0.1:8080/upload -o "$dir/digest" -w '%{speed_upload}')" || return 1
  [[ "$(<"$dir/digest")" == "$(sha256sum <"$dir/www/$1" | cut -d' ' -f1)" ]] || return 1
  echo "${speed%.*}"
}
connections() { grep -c 'Client connected' "$dir/$1.log" || true; }

# Restarted now, so that the wait for the lost connection overlaps the other checks.
choose restarted
get blob >/dev/null || fail "no answer before the restart"
kill -9 "$restarted"
wait "$restarted" 2>/dev/null || true
restarted_at=$SECONDS
serve restarted 4435 secret

for name in plain xplus wechat fast-open; do
  choose "$name"
  get blob >/dev/null || fail "$name: download failed"
  put blob >/dev/null || fail "$name: upload failed"
  python3 "$dir/udp.py" || fail "$name: UDP failed"
  pass "$name: 20 MB down and up, intact, and UDP packets of 1 to 4000 bytes"
done
for name in plain xplus wechat; do
  grep -q 'TCP request' "$dir/$name.log" && grep -q 'UDP request' "$dir/$name.log" \
    || fail "traffic did not use the $name server"
done
# `plain` and `fast-open`
[[ "$(connections plain)" == 2 ]] || fail "streams do not share a connection"
pass "all streams of a proxy share one connection"

before="$(connections xplus)"
choose chained
get blob >/dev/null || fail "dialer-proxy: download failed"
python3 "$dir/udp.py" || fail "dialer-proxy: UDP failed"
[[ "$(connections plain)" == 3 && "$(connections xplus)" == "$before" ]] || fail "dialer-proxy: wrong route"
pass "dialer-proxy: reached the server through another proxy, TCP and UDP"

choose hopping
down="$(get blob)" || fail "port hopping: download failed"
up="$(put blob)" || fail "port hopping: upload failed"
hops="$(sort -u "$dir/ports.log" | wc -l)"
((hops >= 3)) || fail "port hopping: only $hops ports were used"
[[ "$(connections limited)" == 1 ]] || fail "port hopping: the connection was lost"
pass "port hopping: one connection used $hops ports"
# The server allows 40 Mbps, which is 5 MB/s, and the client asks for 1000.
for speed in "$down" "$up"; do
  ((speed > 3500000 && speed < 6500000)) || fail "the server's rate of 5 MB/s was not kept: $down down, $up up"
done
pass "the server's rate of 5 MB/s was kept: $((down / 1000)) kB/s down, $((up / 1000)) kB/s up"

choose pinned
get blob >/dev/null || fail "the right certificate fingerprint was refused"
for name in untrusted wrong-pin wrong-password wrong-obfs faketcp; do
  choose "$name"
  before="$(connections plain)"
  if timeout=2 get blob >/dev/null; then fail "$name was accepted"; fi
  [[ "$(connections plain)" == "$before" ]] || fail "$name: the server let the client in"
done
grep -q 'invalid peer certificate' "$dir/core.log" || fail "the log does not say why the certificate was refused"
grep -q 'cert hash mismatch' "$dir/core.log" || fail "the log does not say why the fingerprint was refused"
grep -q 'client rejected' "$dir/plain.log" || fail "the server did not see the wrong password"
grep -Eq 'hysteria server (refused the login|answered "Wrong password")' "$dir/core.log" \
  || fail "the log does not say why the login was refused"
grep -q 'protocol `faketcp` is not supported' "$dir/core.log" || fail "the log does not say that faketcp is unsupported"
pass "refused: an untrusted certificate, a wrong fingerprint, a wrong password, a wrong obfuscation password, faketcp"
if grep -Eq 'secret|nope' "$dir/core.log"; then fail "the log shows a password"; fi

for name in speed1 speed2; do
  choose "$name"
  get blob >/dev/null || fail "$name: no answer"
  down="$(get large)" || fail "$name: download failed"
  up="$(put large)" || fail "$name: upload failed"
  echo "speed: hysteria ${name#speed}: $((down / 1000000)) MB/s down, $((up / 1000000)) MB/s up (200 MB, 10 Gbps allowed)"
done

choose restarted
until timeout=3 get blob >/dev/null; do
  ((SECONDS - restarted_at < 45)) || fail "no recovery after the server restarted"
done
pass "a restarted server is reached again, after $((SECONDS - restarted_at)) s at most"
