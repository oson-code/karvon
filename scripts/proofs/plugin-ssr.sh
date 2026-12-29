#!/usr/bin/env bash
# Proof: the core loads our SSR plugin and sends TCP and UDP through the original Python
# shadowsocksr server, with every protocol, every obfs and every cipher.
# Run inside the dev container: scripts/dev.sh scripts/proofs/plugin-ssr.sh
#
# The plugin comes from scripts/build-plugins.sh; set SSR_WASM to test another build.
#
# The first run downloads two sources into .cache/ref and builds libsodium there, which takes
# about 20 seconds; later runs work offline. To build it again, delete .cache/ref/libsodium/lib.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
core="$(ls "$root"/src-tauri/binaries/karvon-proxy-*-linux-gnu)"
plugin="${SSR_WASM:-$root/src-tauri/plugins/ssr.wasm}"
ref="$root/.cache/ref"
dir="$(mktemp -d)"
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
fail() { echo "FAIL: $1"; tail -n 30 "$dir/core.log" "$dir/server.log" 2>/dev/null | cut -c -300; exit 1; }

# --- the reference server -----------------------------------------------------------------------

# Version 3.4.0 (Apache-2.0), from the copy that was kept when the author deleted the project.
server_commit=52a69e744991baa979525abb8ddd61ea1c622c29
server_source="$ref/ssr-python/$server_commit.tar.gz"
sodium_source="$ref/libsodium/libsodium-1.0.20.tar.gz"
sodium="$ref/libsodium/lib/$(uname -m)/libsodium.so"

download() { # url file sha256
  if [[ ! -f "$2" ]]; then
    mkdir -p "$(dirname "$2")"
    curl -fsSL -m 120 "$1" -o "$2.part" && mv "$2.part" "$2"
  fi
  echo "$3  $2" | sha256sum --check --quiet || fail "$2 is not the file this proof was written for"
}
download "https://github.com/shadowsocksr-backup/shadowsocksr/archive/$server_commit.tar.gz" \
  "$server_source" 105124f4fd5fc18caa3a56cb70cae3e1eb8ff856429383554ca771a5654ec365
download https://github.com/jedisct1/libsodium/releases/download/1.0.20-RELEASE/libsodium-1.0.20.tar.gz \
  "$sodium_source" ebb65ef6ca439333c2bb41a0c1990587288da07f6c7fd07cb3a18cc18d30ce19

mkdir -p "$dir/server" "$dir/plugins"
tar xzf "$server_source" -C "$dir/server" --strip-components 1
if [[ ! -f "$sodium" ]]; then
  echo "building libsodium, which the server needs for its chacha20 ciphers"
  mkdir -p "$dir/sodium" "$(dirname "$sodium")"
  tar xzf "$sodium_source" -C "$dir/sodium" --strip-components 1
  (cd "$dir/sodium" && ./configure --quiet --disable-static --prefix="$dir/sodium/out" && make -s -j4 install) \
    >"$dir/sodium.log" 2>&1 || { tail -n 30 "$dir/sodium.log"; fail "libsodium did not build"; }
  cp "$dir/sodium/out/lib/libsodium.so" "$sodium.part" && mv "$sodium.part" "$sodium"
fi

# The server is from 2017. This starts it on a current Python and OpenSSL, without changing it.
cat >"$dir/start-server.py" <<'PY'
import collections, collections.abc, ctypes, sys

source, sodium_path, config = sys.argv[1:]
sys.path.insert(0, source)
collections.MutableMapping = collections.abc.MutableMapping  # moved in Python 3.10

# OpenSSL 3 keeps RC4 in a provider that has to be asked for.
libcrypto = ctypes.CDLL("libcrypto.so.3")
libcrypto.OSSL_PROVIDER_load.restype = ctypes.c_void_p
libcrypto.OSSL_PROVIDER_load.argtypes = (ctypes.c_void_p, ctypes.c_char_p)
for provider in (b"default", b"legacy"):
    assert libcrypto.OSSL_PROVIDER_load(None, provider), provider

from shadowsocks.crypto import sodium, util

find_library = util.find_library
util.find_library = lambda names, symbol, label: (
    ctypes.CDLL(sodium_path) if label == "libsodium" else find_library(names, symbol, label))


class XChaCha20(sodium.SodiumCrypto):
    """The one cipher mihomo has and this server lacks. libsodium does the work."""

    def __init__(self, name, key, iv, op):
        super().__init__("chacha20", key, iv, op)
        self.cipher = sodium.libsodium.crypto_stream_xchacha20_xor_ic
        self.cipher.argtypes = sodium.libsodium.crypto_stream_chacha20_xor_ic.argtypes


sodium.ciphers["xchacha20"] = (32, 24, XChaCha20)

# On Python 3, the UDP side looks for its protocol as bytes among strings, and without this loses
# the users that the TCP side has.
from shadowsocks import obfs

multi_user = obfs.mu_protocol()
obfs.mu_protocol = lambda: multi_user + [name.encode() for name in multi_user]

sys.argv = ["server", "-c", config]
from shadowsocks import server

server.main()
PY

# --- where the traffic goes ---------------------------------------------------------------------

# On each port: GET returns the test file, POST returns the hash of what it got, UDP echoes.
cat >"$dir/targets.py" <<'PY'
import hashlib, http.server, socket, socketserver, sys, threading

blob = open(sys.argv[1], "rb").read()


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.answer(blob)

    def do_POST(self):
        body = self.rfile.read(int(self.headers["content-length"]))
        self.answer(hashlib.sha256(body).hexdigest().encode())

    def answer(self, body):
        self.send_response(200)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        print("tcp", self.server.server_port, flush=True)


class Echo(socketserver.BaseRequestHandler):
    def handle(self):
        data, sock = self.request
        print("udp", self.server.server_address[1], flush=True)
        sock.sendto(data, self.client_address)


for port in map(int, sys.argv[2:]):
    for server in (http.server.ThreadingHTTPServer(("", port), Handler),
                   socketserver.UDPServer(("", port), Echo)):
        server.max_packet_size = 65535
        threading.Thread(target=server.serve_forever).start()
PY

# Sends packets of several sizes to `host:port` through the core's SOCKS5 port.
cat >"$dir/udp.py" <<'PY'
import os, socket, struct, sys

host, port, wait = sys.argv[1], int(sys.argv[2]), float(sys.argv[3])
control = socket.create_connection(("127.0.0.1", 7890), 5)
control.sendall(b"\5\1\0")
assert control.recv(2) == b"\5\0"
control.sendall(b"\5\3\0\1" + bytes(6))
reply = control.recv(10)
assert reply[:2] == b"\5\0", reply
relay = ("127.0.0.1", struct.unpack(">H", reply[8:10])[0])
sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
sock.settimeout(wait)
try:
    address = b"\1" + socket.inet_aton(host)
except OSError:
    address = b"\3" + bytes([len(host)]) + host.encode()
header = b"\0\0\0" + address + struct.pack(">H", port)
for size in (1, 100, 1200, 1400, 4000):
    data = os.urandom(size)
    for attempt in range(3):
        sock.sendto(header + data, relay)
        try:
            if sock.recv(65535).endswith(data):
                break
        except socket.timeout:
            pass
    else:
        sys.exit(f"no echo of {size} bytes")
PY

# Asks for the test file, sending the first bytes of the request one at a time.
cat >"$dir/slow-start.py" <<'PY'
import socket, struct, sys, time

sock = socket.create_connection(("127.0.0.1", 7890), 10)
sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
sock.sendall(b"\5\1\0")
assert sock.recv(2) == b"\5\0"
sock.sendall(b"\5\1\0\1" + bytes([127, 0, 0, 1]) + struct.pack(">H", int(sys.argv[1])))
assert sock.recv(10)[:2] == b"\5\0"
for byte in b"GET / HT":
    sock.sendall(bytes([byte]))
    time.sleep(0.01)
sock.sendall(b"TP/1.0\r\n\r\n")
assert sock.recv(8) == b"HTTP/1.0"
PY

# --- the nodes ----------------------------------------------------------------------------------

# cipher, protocol, obfs, whether the client asks for the target by `ip` or `name`, user
# (this server has named users for auth_aes128_* and auth_chain_a only)
nodes=(
  "aes-256-cfb    auth_chain_b      tls1.2_ticket_auth      ip    -"
  "chacha20-ietf  auth_chain_a      tls1.2_ticket_fastauth  name  -"
  "rc4-md5        auth_aes128_md5   random_head             ip    -"
  "aes-128-ctr    auth_aes128_sha1  http_post               name  -"
  "xchacha20      auth_sha1_v4      http_simple             ip    -"
  "chacha20       origin            tls1.2_ticket_auth      name  -"
  "none           origin            plain                   ip    -"
  "none           origin            http_simple             ip    -"
  "none           auth_chain_a      plain                   name  1234:userpass"
  "aes-128-cfb    auth_aes128_md5   http_simple             ip    1234:userpass"
  "aes-192-cfb    auth_aes128_sha1  tls1.2_ticket_auth      ip    1234:userpass"
  "aes-192-ctr    auth_chain_b      random_head             name  -"
  "aes-256-ctr    auth_sha1_v4      tls1.2_ticket_fastauth  name  -"
  "dummy          auth_chain_b      http_post               ip    -"
)

# Node N listens on 8400+N and is used for port 9000+N; port 9100+N goes there with a wrong
# password, and 9200+N, for nodes with a user, with a wrong user password.
ports=()
proxies=""
rules=""
server_ports=""
add_proxy() { # name server-port password user target-port
  ports+=("$5")
  # The name of the server is resolved by the core, also for UDP.
  proxies+="  - { name: $1, type: ssr, server: localhost, port: $2, password: $3, cipher: $cipher, protocol: $protocol, obfs: $obfs, obfs-param: cdn.example, protocol-param: '$4', udp: true }"$'\n'
  rules+="  - DST-PORT,$5,$1"$'\n'
}
for index in "${!nodes[@]}"; do
  read -r cipher protocol obfs _ user <<<"${nodes[$index]}"
  # Servers call it `none`; `dummy` is a second name in mihomo.
  server_cipher="${cipher/dummy/none}"
  users=""
  if [[ "$user" != - ]]; then
    users="64#$user"
    add_proxy "wrong-user-$index" $((8400 + index)) secret "${user%:*}:nope" $((9200 + index))
  else
    user=""
  fi
  add_proxy "node-$index" $((8400 + index)) secret "$user" $((9000 + index))
  add_proxy "wrong-$index" $((8400 + index)) nope "" $((9100 + index))
  server_ports+="${server_ports:+,}\"$((8400 + index))\": {\"password\": \"secret\", \"method\": \"$server_cipher\",
    \"protocol\": \"$protocol\", \"protocol_param\": \"$users\", \"obfs\": \"$obfs\", \"obfs_param\": \"\"}"
done
# The engine sets a proxy up on first use, so this one only fails then.
proxies+="  - { name: unsupported, type: ssr, server: localhost, port: 8406, password: secret, cipher: none, protocol: origin, obfs: plain, interface-name: eth0 }"$'\n'
rules+="  - DST-PORT,9300,unsupported"$'\n'

# The server refuses local targets unless `forbidden_ip` is empty.
cat >"$dir/server.json" <<JSON
{"server": "127.0.0.1", "port_password": {$server_ports}, "timeout": 60, "udp_timeout": 60,
 "method": "none", "forbidden_ip": "", "fast_open": false, "workers": 1}
JSON

cp "$plugin" "$dir/plugins/ssr.wasm"
cat >"$dir/config.yaml" <<YAML
mixed-port: 7890
mode: rule
log-level: info
dns:
  enable: false
plugins:
  ssr:
    path: plugins/ssr.wasm
proxies:
$proxies
rules:
$rules
  - MATCH,REJECT
YAML

head -c 20000000 /dev/urandom >"$dir/blob"
hash="$(sha256sum <"$dir/blob" | cut -d' ' -f1)"
python3 -I "$dir/targets.py" "$dir/blob" "${ports[@]}" >"$dir/targets.log" 2>&1 &
python3 -I -W ignore "$dir/start-server.py" "$dir/server" "$sodium" "$dir/server.json" >"$dir/server.log" 2>&1 &
"$core" -d "$dir" -c "$dir/config.yaml" --test-config
"$core" -d "$dir" -c "$dir/config.yaml" --controller-ipc "$dir/control.sock" >"$dir/core.log" 2>&1 &
for _ in $(seq 100); do [[ -S "$dir/control.sock" ]] && break || sleep 0.1; done
sleep 1

# --- the proof ----------------------------------------------------------------------------------

through() { curl -sf -m "$1" --noproxy '' -x socks5h://127.0.0.1:7890 "${@:2}"; }

for index in "${!nodes[@]}"; do
  read -r cipher protocol obfs host user <<<"${nodes[$index]}"
  name="$cipher, $protocol, $obfs$([[ "$user" == - ]] || echo ", named user")"
  port=$((9000 + index))
  # `localhost` will not do as a name, because the server looks it up as IPv6.
  [[ "$host" == ip ]] && host=127.0.0.1 || host="$(hostname)"
  speed="$(through 20 "http://$host:$port/" -o "$dir/received" -w '%{speed_download}')" || fail "no answer: $name"
  cmp "$dir/blob" "$dir/received" || fail "the download was corrupted: $name"
  read -r sent up <<<"$(through 20 "http://$host:$port/" --data-binary "@$dir/blob" -H 'expect:' -w ' %{speed_upload}')" || true
  [[ "$sent" == "$hash" ]] || fail "the upload failed or was corrupted: $name"
  python3 -I "$dir/udp.py" "$host" "$port" 1 || fail "UDP: $name"
  echo "PASS: 20 MB down at $((${speed%.*} / 1000000)) MB/s and up at $((${up%.*} / 1000000)) MB/s, UDP: $name"
done

for _ in $(seq 20); do
  through 30 http://127.0.0.1:9000/ | cmp - "$dir/blob" >"$dir/parallel" 2>&1 || echo broken >>"$dir/broken" &
  pending+=($!)
done
wait "${pending[@]}"
[[ ! -e "$dir/broken" ]] || fail "parallel connections were corrupted"
echo "PASS: 20 connections at once"

# The server refuses an HTTP request with less than 13 bytes in it, so the plugin has to wait for
# more when the client starts slowly.
for index in "${!nodes[@]}"; do
  python3 -I "$dir/slow-start.py" $((9000 + index)) || fail "a client that starts slowly: ${nodes[$index]}"
done
echo "PASS: clients that send their first bytes one by one"

# Nothing may arrive at the ports that belong to the wrong passwords.
pending=()
for port in "${ports[@]}"; do
  ((port >= 9100)) || continue
  read -r cipher protocol _ <<<"${nodes[$((port % 100))]}"
  # Without encryption and sign-in, the password does nothing.
  [[ "$cipher $protocol" == "none origin" ]] && continue
  through 5 "http://127.0.0.1:$port/" -o /dev/null && echo "$port tcp" >>"$dir/accepted" &
  pending+=($!)
  python3 -I "$dir/udp.py" 127.0.0.1 "$port" 1 2>/dev/null && echo "$port udp" >>"$dir/accepted" &
  pending+=($!)
done
wait "${pending[@]}" || true
[[ ! -e "$dir/accepted" ]] || fail "a wrong password was accepted: $(tr '\n' ' ' <"$dir/accepted")"
if grep -E '^(tcp|udp) 9[12]' "$dir/targets.log"; then fail "a wrong password got through to a target"; fi
echo "PASS: ${#pending[@]} attempts with wrong passwords are refused"

through 5 http://127.0.0.1:9300/ -o /dev/null && fail "an option without effect was accepted"
grep -q '127.0.0.1:9300.*`interface-name`' "$dir/core.log" || fail "the log does not say what is wrong with the options"
echo "PASS: an option we cannot honour stops the connection, and the log says why"
