#!/usr/bin/env bash
# Proof: on a Mac, TUN takes the traffic of every program, and the network survives whatever
# happens then.
#
# It changes the network of the Mac it runs on, and needs sudo without a password, so it is meant
# for GitHub's machines. Runs the app without its window. Build first:
#   cargo build -p karvon-service -p karvon-core --bins --example session
# It goes on after a failure, because such a machine is hard to come by.
set -uo pipefail

[[ "${CI:-}" == true ]] || { echo "This changes the network. Set CI=true if you mean it." >&2; exit 1; }
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
built="${KARVON_BUILT:-$root/target/debug}"
dir="$(mktemp -d)"
programs="$dir/programs"
mkdir "$programs"
cp "$root/src-tauri/binaries/karvon-proxy-$(rustc --print host-tuple)" "$programs/karvon-proxy"
cp "$built/karvon-service" "$programs/"
helper=/Library/PrivilegedHelperTools/karvon
label=io.github.oson-code.karvon.helper

failures=0
passed() { echo "PASS: $1"; }
failed() {
  echo "FAIL: $1"
  failures=$((failures + 1))
  echo "--- the network"; routes; scutil --dns | head -40; ifconfig utun1989 2>&1
  echo "--- the helper"; sudo launchctl print "system/$label" 2>&1 | grep -E "state|pid|exit|runs" | head
  echo "--- the app"; echo "${answer:-}" | cut -c1-600; tail -5 "$dir/app.log"
  echo "---"
}
check() { local text="$1"; shift; if "$@"; then passed "$text"; else failed "$text"; fi; }
soon() { # within half a minute
  local end=$((SECONDS + 30))
  while ((SECONDS < end)); do "$@" && return 0; sleep 0.2; done
  return 1
}
not() { ! "$@"; }

loads() { curl -s --noproxy '*' -m 6 -o /dev/null "http://$1/"; }
address_of() { dscacheutil -q host -a name "$1" | awk '/^ip_address:/ {print $2; exit}'; }
is_from_engine() { [[ "$(address_of "$1")" == 198.18.* ]]; }
is_real() { [[ "$(address_of "$1")" =~ ^[0-9.]+$ ]] && not is_from_engine "$1"; }
# Only what someone set; macOS adds and removes the routes to neighbours all the time.
routes() { netstat -rn | awk '$3 ~ /S/ {print $1, $2, $3, $4}' | sort; }
servers() { scutil --dns | grep -E "nameserver|domain" | sort | uniq -c; }
network() { routes; servers; }
is_normal() {
  loads example.com && loads example.org && is_real example.com && loads 1.0.0.1 \
    && diff <(network) "$dir/before" >"$dir/leftovers"
}
is_tun() {
  is_from_engine example.com && loads example.com && not loads example.org \
    && loads 1.1.1.1 && not loads 1.0.0.1
}

cat >"$dir/profile.yaml" <<'YAML'
proxies:
  - {name: n1, type: socks5, server: 192.0.2.1, port: 1}
  - {name: n2, type: socks5, server: 192.0.2.2, port: 1}
proxy-groups:
  - {name: Zone, type: select, proxies: [n1, n2]}
rules:
  - DOMAIN,example.org,REJECT
  - IP-CIDR,1.0.0.1/32,REJECT,no-resolve
  - DOMAIN,chosen.test,Zone
  - MATCH,DIRECT
YAML

mkfifo "$dir/in" "$dir/out"
exec 3<>"$dir/in" 4<>"$dir/out"
start_app() {
  "$built/examples/session" "$programs" "$root/src-tauri/plugins" "$dir/data" \
    <"$dir/in" >"$dir/out" 2>"$dir/app.log" 3>&- 4>&- &
  app=$!
}
ask() { echo "$*" >&3; answer="no answer"; read -r -t 40 answer <&4; }
does() { ask "$@"; [[ "$answer" == ok ]]; }
refuses() { local code="$1"; shift; ask "$@"; [[ "$answer" == "error $code: "* ]]; }
tun_is() { ask status; [[ "$(jq -r '.tun + " " + .engine.state' <<<"$answer")" == "$1 running" ]]; }
chosen_is() { ask chosen Zone; [[ "$answer" == "$1" ]]; }
engine_of_helper() { sudo pgrep -f "karvon-proxy.*/Library/Application Support/Karvon"; }
helper_pid() { sudo launchctl print "system/$label" | awk '$1 == "pid" {print $3; exit}'; }
install_helper() { sudo "$programs/karvon-service" install --owner "$(id -u)" --plugins "$root/src-tauri/plugins"; }

network >"$dir/before"
check "the network works at first" is_normal
start_app
check "the app starts" does import "$dir/profile.yaml"
check "a server is chosen" does select Zone n2
check "without the helper, TUN says that it is missing" refuses helper-missing tun on
check "an administrator installs it" install_helper
sleep 1
check "only root can change its programs" test -z "$(sudo find "$helper" ! -user root -o -perm +022)"
check "the user cannot read its files" not ls "/Library/Application Support/Karvon"
check "it changes nothing by itself" is_normal

check "TUN turns on" does tun on
check "every program goes through the engine" is_tun
check "the app shows it" tun_is on
check "the server is still the chosen one" chosen_is n2
if route -n get -inet6 2606:4700:4700::1111 2>/dev/null | grep -q interface; then
  check "IPv6 does not go around it" not curl -s -m 5 -o /dev/null 'http://[2606:4700:4700::1111]/'
fi
check "TUN turns off" does tun off
check "the network is as before" soon is_normal

check "TUN turns on again" does tun on
sudo kill -KILL "$(engine_of_helper)"
check "after the engine is killed, TUN comes back" soon is_tun
sudo kill -KILL "$(helper_pid)"
check "after the helper is killed, TUN comes back" soon is_tun
kill -KILL "$app"
check "after the app is killed, the network is as before" soon is_normal
check "no engine is left" not engine_of_helper

start_app
check "TUN turns on after a crash of the app" soon does tun on
check "TUN works after a crash of the app" is_tun
check "the helper can be replaced" install_helper
check "the network is as before" soon is_normal
check "TUN works with the new helper" soon does tun on
check "the helper can be removed while it is used" sudo "$programs/karvon-service" uninstall
check "nothing of it is left" not ls -d "$helper" "/Library/Application Support/Karvon" \
  "/Library/LaunchDaemons/$label.plist" 2>/dev/null
check "the network is as before" soon is_normal
kill -KILL "$app" 2>/dev/null

[[ "$failures" == 0 ]] || { echo "$failures checks failed"; exit 1; }
echo "PASS: all"
