#!/usr/bin/env bash
# Proof: the core loads our Snell plugin and sends traffic through servers other people wrote.
# Run inside the dev container: scripts/dev.sh scripts/proofs/plugin-snell.sh
#
# Versions 4 and 5 run against the official server. No official build before version 4 can be
# downloaded any more, so versions 1 to 3 run against open-snell. The official server has no TLS
# disguise since version 4, but opensnell still offers it.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
core="$(ls "$root"/src-tauri/binaries/karvon-proxy-*-linux-gnu)"
plugin="$root/src-tauri/plugins/snell.wasm"
servers="$root/.cache/ref/snell-servers"
dir="$(mktemp -d)"
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT

# Downloads once. The checksum is checked every time, before anything runs.
download() { # file, address, SHA-256
  mkdir -p "$servers"
  [[ -f "$servers/$1" ]] || curl -sfL -m 120 "$2" -o "$servers/$1"
  echo "$3  $servers/$1" | sha256sum --check --quiet
}
download snell-server-v4.1.1-linux-amd64.zip https://dl.nssurge.com/snell/snell-server-v4.1.1-linux-amd64.zip \
  cc2271b79c7506888b34e651e8741b3aa7fc7d5f60aa65ef8bb096f3313a193b
download snell-server-v5.0.1-linux-amd64.zip https://dl.nssurge.com/snell/snell-server-v5.0.1-linux-amd64.zip \
  9bea1c2b9e35b73b31634856c04d18c393072b9e5dcde6a32781d8b8f908c539
download open-snell-server-v3.0.1-linux-amd64.zip \
  https://github.com/icpz/open-snell/releases/download/v3.0.1/snell-server-linux-amd64.zip \
  25a110906cb6aa036c2a3a923cb578f7bbfd5504cf64566d3f90924cb16510f6
download opensnell-server-v1.0.4-linux-amd64 \
  https://github.com/missuo/opensnell/releases/download/v1.0.4/snell-server-linux-amd64 \
  57e6867dd56b1a37cc362e6642b08d4aac97743ae6a86a9fd910813a6d24aee0
unzip -q "$servers/snell-server-v4.1.1-linux-amd64.zip" -d "$dir/official-4"
unzip -q "$servers/snell-server-v5.0.1-linux-amd64.zip" -d "$dir/official-5"
unzip -q "$servers/open-snell-server-v3.0.1-linux-amd64.zip" -d "$dir/open-3"
install -D "$servers/opensnell-server-v1.0.4-linux-amd64" "$dir/open-4/snell-server"

cat >"$dir/peer.py" <<'PYTHON'
"""The far end of the tunnel (serve), and clients for what curl cannot do (udp, half-close)."""
import hashlib, http.server, socket, socketserver, struct, sys, threading

HTTP_PORT, UDP_PORT, HALF_CLOSE_PORT = 8080, 8081, 8082


class Web(http.server.SimpleHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        answer = hashlib.sha256(body).hexdigest().encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(answer)))
        self.end_headers()
        self.wfile.write(answer)


class AnswerAtEnd(socketserver.StreamRequestHandler):
    def handle(self):
        self.wfile.write(b"received %d" % len(self.rfile.read()))


class Echo(socketserver.BaseRequestHandler):
    def handle(self):
        data, sock = self.request
        sock.sendto(data, self.client_address)


def serve():
    socketserver.UDPServer.max_packet_size = 65536
    socketserver.ThreadingTCPServer.allow_reuse_address = True
    for server in (
        http.server.ThreadingHTTPServer(("127.0.0.1", HTTP_PORT), Web),
        socketserver.ThreadingTCPServer(("127.0.0.1", HALF_CLOSE_PORT), AnswerAtEnd),
    ):
        threading.Thread(target=server.serve_forever, daemon=True).start()
    socketserver.UDPServer(("127.0.0.1", UDP_PORT), Echo).serve_forever()


def udp():
    """Sends packets through the core's SOCKS5 port and expects each of them back."""
    control = socket.create_connection(("127.0.0.1", 7890))
    control.sendall(b"\5\1\0")
    assert control.recv(2) == b"\5\0"
    control.sendall(b"\5\3\0\1" + bytes(6))
    port = struct.unpack("!H", control.recv(64)[-2:])[0]
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.settimeout(5)
    header = b"\0\0\0\1" + socket.inet_aton("127.0.0.1") + struct.pack("!H", UDP_PORT)
    # An empty packet makes the official server crash, so it must not get there. It is not returned.
    sock.sendto(header, ("127.0.0.1", port))
    for size in (1, 100, 1200, 1472, 4096, 9000):
        data = hashlib.shake_128(b"%d" % size).digest(size)
        sock.sendto(header + data, ("127.0.0.1", port))
        answer = sock.recv(65536)
        assert answer == header + data, f"{size} bytes came back as {len(answer) - len(header)}"


def half_close():
    """Ends the request, but still expects the answer."""
    sock = socket.create_connection(("127.0.0.1", 7890), timeout=10)
    sock.sendall(b"CONNECT 127.0.0.1:%d HTTP/1.1\r\n\r\n" % HALF_CLOSE_PORT)
    head = b""
    while b"\r\n\r\n" not in head:
        head += sock.recv(1)
    sock.sendall(b"x" * 100_000)
    sock.shutdown(socket.SHUT_WR)
    answer = sock.makefile("rb").read()
    assert answer == b"received 100000", answer


{"serve": serve, "udp": udp, "half-close": half_close}[sys.argv[1]]()
PYTHON
mkdir -p "$dir/www"
head -c 20000000 /dev/urandom >"$dir/www/blob"
(cd "$dir/www" && exec python3 -I "$dir/peer.py" serve >/dev/null 2>&1) &

# Starts a server and names its log after it.
start() { # name, program, port, obfs, flags for a log line per request
  printf '[snell-server]\nlisten = 127.0.0.1:%s\npsk = correct-psk\nobfs = %s\n' "$3" "$4" >"$dir/$1.conf"
  "$dir/$2/snell-server" -c "$dir/$1.conf" "${@:5}" >"$dir/$1.log" 2>&1 &
}
start open-3 open-3 7001 off -v=1
start open-3-http open-3 7002 http -v=1
start open-3-tls open-3 7003 tls -v=1
start official-4 official-4 7004 off -l verbose
start official-4-http official-4 7005 http -l verbose
start official-5 official-5 7006 off -l verbose
start open-4-tls open-4 7007 tls -v

mkdir -p "$dir/plugins"
cp "$plugin" "$dir/plugins/snell.wasm"
cat >"$dir/config.yaml" <<'YAML'
mixed-port: 7890
mode: rule
log-level: info
dns:
  enable: false
plugins:
  snell:
    path: plugins/snell.wasm
proxies:
  - { name: v1, type: snell, server: 127.0.0.1, port: 7001, psk: correct-psk }
  - { name: v2, type: snell, server: 127.0.0.1, port: 7001, psk: correct-psk, version: 2 }
  - { name: v3, type: snell, server: 127.0.0.1, port: 7001, psk: correct-psk, version: 3, udp: true }
  - { name: v3-http, type: snell, server: 127.0.0.1, port: 7002, psk: correct-psk, version: 3, udp: true, obfs-opts: { mode: http, host: example.com } }
  - { name: v3-tls, type: snell, server: 127.0.0.1, port: 7003, psk: correct-psk, version: 3, udp: true, obfs-opts: { mode: tls, host: example.com } }
  - { name: v4, type: snell, server: 127.0.0.1, port: 7004, psk: correct-psk, version: 4, udp: true }
  - { name: v4-http, type: snell, server: 127.0.0.1, port: 7005, psk: correct-psk, version: 4, udp: true, obfs-opts: { mode: http } }
  - { name: v4-tls, type: snell, server: 127.0.0.1, port: 7007, psk: correct-psk, version: 4, udp: true, obfs-opts: { mode: tls } }
  - { name: v5, type: snell, server: 127.0.0.1, port: 7006, psk: correct-psk, version: 5, udp: true, reuse: true }
  - { name: v3-wrong-psk, type: snell, server: 127.0.0.1, port: 7001, psk: wrong-psk, version: 3 }
  - { name: v4-wrong-psk, type: snell, server: 127.0.0.1, port: 7004, psk: wrong-psk, version: 4 }
  - { name: v4-as-v3, type: snell, server: 127.0.0.1, port: 7004, psk: correct-psk, version: 3 }
  - { name: v6, type: snell, server: 127.0.0.1, port: 7004, psk: correct-psk, version: 6 }
  - { name: shadow-tls, type: snell, server: 127.0.0.1, port: 7004, psk: correct-psk, version: 4, obfs-opts: { mode: shadow-tls } }
proxy-groups:
  - { name: pick, type: select, proxies: [v1, v2, v3, v3-http, v3-tls, v4, v4-http, v4-tls, v5, v3-wrong-psk, v4-wrong-psk, v4-as-v3, v6, shadow-tls] }
rules:
  - MATCH,pick
YAML
"$core" -d "$dir" -c "$dir/config.yaml" --test-config
"$core" -d "$dir" -c "$dir/config.yaml" --controller-ipc "$dir/control.sock" >"$dir/core.log" 2>&1 &
for _ in $(seq 100); do [[ -S "$dir/control.sock" ]] && break || sleep 0.1; done
sleep 0.5

fail() { echo "FAIL: $1"; tail -30 "$dir/core.log"; exit 1; }
choose() {
  curl -sf -m 5 --unix-socket "$dir/control.sock" -X PUT http://core/proxies/pick -d "{\"name\":\"$1\"}" \
    -H 'content-type: application/json' -o /dev/null || fail "cannot choose $1"
}
through_core() { curl -sf -m 20 --noproxy '' -x http://127.0.0.1:7890 "$@"; }
lines() { wc -l <"$dir/$1.log"; }

uploaded="$(sha256sum <"$dir/www/blob" | cut -d' ' -f1)"
prove() { # proxy, server
  choose "$1"
  local before speed answer
  before="$(lines "$2")"
  speed="$(through_core http://127.0.0.1:8080/blob -o "$dir/received" -w '%{speed_download}')" || fail "$1: no answer"
  cmp "$dir/www/blob" "$dir/received" || fail "$1: the download was corrupted"
  answer="$(through_core --data-binary "@$dir/www/blob" -H 'Expect:' http://127.0.0.1:8080/)" || fail "$1: no answer to the upload"
  [[ "$answer" == "$uploaded" ]] || fail "$1: the upload was corrupted"
  (($(lines "$2") > before)) || fail "$1: traffic did not use the server"
  echo "PASS: $1: 20 MB down at $((${speed%.*} / 1000000)) MB/s and 20 MB up, intact, through $2"
}
prove_udp() { # proxy
  choose "$1"
  python3 -I "$dir/peer.py" udp || fail "$1: UDP does not work"
  echo "PASS: $1: UDP packets of 1 to 9000 bytes come back"
}
refuse() { # proxy, what it is, what the core has to log about it
  choose "$1"
  local before
  before="$(lines core)"
  if through_core http://127.0.0.1:8080/blob -o /dev/null; then fail "$2 was accepted"; fi
  sleep 0.2
  grep -q "$3" <(tail -n "+$((before + 1))" "$dir/core.log") || fail "the log does not say why $2 is refused"
  echo "PASS: $2 is refused: $3"
}

prove v1 open-3
prove v2 open-3
prove v3 open-3
prove v3-http open-3-http
prove v3-tls open-3-tls
prove v4 official-4
prove v4-http official-4-http
prove v4-tls open-4-tls
prove v5 official-5
for proxy in v3 v3-http v3-tls v4 v4-http v4-tls v5; do prove_udp "$proxy"; done

for proxy in v4 v5; do
  choose "$proxy"
  python3 -I "$dir/peer.py" half-close || fail "$proxy: the answer to a finished request is lost"
  echo "PASS: $proxy: a request may end before its answer starts"
done

if grep 'closed the connection without an answer' "$dir/core.log"; then fail "a false alarm in the log"; fi
refuse v3-wrong-psk "a wrong psk (version 3)" 'closed the connection without an answer'
refuse v4-wrong-psk "a wrong psk (version 4)" 'closed the connection without an answer'
refuse v4-as-v3 "the wrong version" 'closed the connection without an answer'
refuse v6 "version 6" 'Snell version 6 is not supported'
refuse shadow-tls "shadow-tls" 'obfs mode shadow-tls is not supported'
