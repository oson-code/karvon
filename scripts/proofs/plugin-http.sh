#!/usr/bin/env bash
# Proof: the core loads our HTTP plugin and sends traffic through it. Fully offline.
# Run inside the dev container: scripts/dev.sh scripts/proofs/plugin-http.sh
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
core="$(ls "$root"/src-tauri/binaries/karvon-proxy-*-linux-gnu)"
dir="$(mktemp -d)"
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT

mkdir -p "$dir/plugins" "$dir/www"
cp "$root/.cache/plugins/wasm32-wasip2/release/karvon_plugin_http.wasm" "$dir/plugins/http.wasm"
head -c 20000000 /dev/urandom >"$dir/www/blob"
python3 -m http.server 8080 --bind 127.0.0.1 --directory "$dir/www" >/dev/null 2>&1 &
python3 "$root/scripts/proofs/connect-proxy.py" 3128 user secret >"$dir/proxy.log" &
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=proxy.test -addext subjectAltName=DNS:proxy.test \
  -keyout "$dir/key.pem" -out "$dir/cert.pem" 2>/dev/null
python3 "$root/scripts/proofs/connect-proxy.py" 3129 user secret "$dir/cert.pem" "$dir/key.pem" >"$dir/tls.log" 2>/dev/null &

cat >"$dir/config.yaml" <<'YAML'
mixed-port: 7890
mode: rule
log-level: info
dns:
  enable: false
plugins:
  http:
    path: plugins/http.wasm
proxies:
  - { name: good, type: http, server: 127.0.0.1, port: 3128, username: user, password: secret }
  - { name: wrong-password, type: http, server: 127.0.0.1, port: 3128, username: user, password: nope }
  - { name: tls, type: http, server: 127.0.0.1, port: 3129, username: user, password: secret, tls: true, sni: proxy.test, skip-cert-verify: true }
  - { name: tls-untrusted, type: http, server: 127.0.0.1, port: 3129, username: user, password: secret, tls: true, sni: proxy.test }
proxy-groups:
  - { name: pick, type: select, proxies: [good, wrong-password, tls, tls-untrusted] }
rules:
  - MATCH,pick
YAML
"$core" -d "$dir" -c "$dir/config.yaml" --test-config
"$core" -d "$dir" -c "$dir/config.yaml" --controller-ipc "$dir/control.sock" >"$dir/core.log" 2>&1 &
for _ in $(seq 100); do [[ -S "$dir/control.sock" ]] && break || sleep 0.1; done
sleep 0.5

fetch() { curl -sf -m 20 --noproxy '' -x http://127.0.0.1:7890 http://127.0.0.1:8080/blob -o "$1" -w '%{speed_download}'; }
fail() { echo "FAIL: $1"; tail -30 "$dir/core.log"; exit 1; }

speed="$(fetch "$dir/received")" || fail "no answer through the plugin"
cmp "$dir/www/blob" "$dir/received" || fail "data was corrupted"
grep -q 'CONNECT 127.0.0.1:8080' "$dir/proxy.log" || fail "traffic did not use the proxy server"
echo "PASS: 20 MB through the plugin, intact, $((${speed%.*} / 1000000)) MB/s"

choose() {
  curl -sf -m 5 --unix-socket "$dir/control.sock" -X PUT http://core/proxies/pick -d "{\"name\":\"$1\"}" \
    -H 'content-type: application/json' -o /dev/null
}
choose tls
fetch "$dir/over-tls" >/dev/null || fail "no answer through the TLS proxy"
cmp "$dir/www/blob" "$dir/over-tls" || fail "data was corrupted over TLS"
grep -q 'CONNECT 127.0.0.1:8080' "$dir/tls.log" || fail "traffic did not use the TLS proxy"
echo "PASS: a TLS proxy works"

choose tls-untrusted
if fetch "$dir/refused" >/dev/null; then fail "an untrusted certificate was accepted"; fi
echo "PASS: an untrusted certificate is refused"

choose wrong-password
if fetch "$dir/refused" >/dev/null; then fail "a wrong password was accepted"; fi
echo "PASS: a wrong password is refused"
grep -m1 -o '407[^"]*' "$dir/core.log" | sed 's/^/core log: /' || echo "note: the core log does not show the reason"
