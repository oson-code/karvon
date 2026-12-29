#!/usr/bin/env bash
# Proof: the app turns TUN on through its helper, and the network survives whatever happens then.
#
# Runs the app without its window on a computer with systemd, which is a container without network:
# a second network namespace plays the internet. Neither the host's routes nor its DNS can be
# touched. Build first, then start it from the host with no arguments:
#   scripts/dev.sh cargo build -p karvon-service -p karvon-core --bins --example session
#   docker build -t karvon-tun-test docker/tun-test
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
if [[ "${1:-}" != "--inside" ]]; then
  built="${KARVON_BUILT:-$root/target/debug}"
  engine="$(ls "$root"/src-tauri/binaries/karvon-proxy-*-linux-gnu)"
  computer="$(docker run -d --rm --network none --memory 2g --cpus 4 \
    --cap-add NET_ADMIN --cap-add SYS_ADMIN --cap-add SYS_PTRACE --device /dev/net/tun \
    --security-opt apparmor=unconfined --security-opt seccomp=unconfined \
    --cgroupns private --tmpfs /run:exec --tmpfs /tmp \
    --sysctl net.ipv6.conf.all.disable_ipv6=0 --sysctl net.ipv6.conf.default.disable_ipv6=0 \
    -v "$engine:/opt/karvon/karvon-proxy:ro" -v "$built/karvon-service:/opt/karvon/karvon-service:ro" \
    -v "$built/examples/session:/opt/karvon/session:ro" -v "$root/src-tauri/plugins:/opt/karvon/plugins:ro" \
    -v "$root/scripts/proofs:/proofs:ro" \
    -v "$root/src-tauri/linux/before-remove.sh:/opt/karvon/before-remove:ro" karvon-tun-test)"
  trap 'docker stop -t 2 "$computer" >/dev/null' EXIT
  docker exec "$computer" /proofs/tun-app-linux.sh --inside
  exit
fi

passed() { echo "PASS: $1"; }
fail() {
  echo "FAIL: $1"
  journalctl -u karvon --no-pager -n 25 -o cat 2>/dev/null || true
  tail -5 /tmp/app.log 2>/dev/null || true
  cat /tmp/leftovers 2>/dev/null || true
  exit 1
}
check() { local text="$1"; shift; "$@" || fail "$text"; passed "$text"; }
soon() { for _ in $(seq 80); do "$@" && return 0 || sleep 0.1; done; return 1; }
not() { ! "$@"; }

until [[ "$(systemctl is-system-running 2>/dev/null)" =~ running|degraded ]]; do sleep 0.2; done
systemctl start systemd-resolved polkit

# --- the internet: a name server and two web servers, with IPv4 and IPv6 -------------------------

mkdir -p /run/netns /tmp/www && ip netns add internet
ip link add uplink type veth peer name far netns internet
ip addr add 203.0.113.2/24 dev uplink && ip addr add 2001:db8:1::2/64 dev uplink nodad
ip link set uplink up
for address in 203.0.113.1/24 198.51.100.7/32 198.51.100.8/32; do
  ip -n internet addr add "$address" dev far
done
for address in 2001:db8:1::1/64 2001:db8:7::7/128 2001:db8:7::8/128; do
  ip -n internet addr add "$address" dev far nodad
done
ip -n internet link set far up && ip -n internet link set lo up
ip route add default via 203.0.113.1 && ip route add default via 2001:db8:1::1
echo hello >/tmp/www/index.html
ip netns exec internet python3 -m http.server 80 --bind :: --directory /tmp/www >/dev/null 2>&1 &
ip netns exec internet dnsmasq --no-daemon --no-resolv --no-hosts --bind-interfaces --interface far \
  --address /site.test/198.51.100.7 --address /blocked.test/198.51.100.7 --local-ttl 300 >/dev/null 2>&1 &
resolvectl dns uplink 203.0.113.1 && resolvectl default-route uplink yes

# Another VPN, set up like Tailscale: rules and a table of its own, and names that only it knows.
ip netns add office
ip link add vpn0 type veth peer name far netns office
ip addr add 100.64.0.2/32 dev vpn0 && ip link set vpn0 up
ip -n office addr add 100.64.0.1/10 dev far && ip -n office link set far up
ip route add 100.64.0.0/10 dev vpn0 src 100.64.0.2 table 52 && ip rule add priority 5270 table 52
ip netns exec office python3 -m http.server 80 --directory /tmp/www >/dev/null 2>&1 &
ip netns exec office dnsmasq --no-daemon --no-resolv --no-hosts --bind-interfaces --interface far \
  --address /office.test/100.64.0.1 >/dev/null 2>&1 &
resolvectl dns vpn0 100.64.0.1 && resolvectl domain vpn0 office.test && resolvectl default-route vpn0 no
echo "nameserver 127.0.0.53" >/etc/resolv.conf

loads() { [[ "$(curl -s --noproxy '*' -m 3 "http://$1/")" == hello ]]; }
address_of() { getent ahostsv4 "$1" | awk '{print $1; exit}'; }
is_real() { [[ "$(address_of "$1")" == 198.51.100.7 ]]; }
is_from_engine() { [[ "$(address_of "$1")" == 198.18.* ]]; }
# Asks a server directly, like programs that do not use the system for it.
answer_from() {
  python3 - "$1" "$2" <<'PY'
import socket, sys
question = b"".join(bytes([len(p)]) + p.encode() for p in sys.argv[2].split(".")) + b"\0\0\1\0\1"
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.settimeout(3)
s.sendto(b"\0\7\1\0\0\1\0\0\0\0\0\0" + question, (sys.argv[1], 53))
print(".".join(map(str, s.recv(512)[-4:])))
PY
}
network() { # without the addresses that a card gives itself some time after it starts
  { ip rule; ip -6 rule; ip route show table all; ip -6 route show table all; ip -br link; } | grep -v 'fe80::'
}
# The other VPN keeps its traffic and its names.
has_office() { [[ "$(address_of pc.office.test)" == 100.64.0.1 ]] && loads pc.office.test; }
has_no_tun() {
  loads site.test && loads blocked.test && is_real site.test && loads 198.51.100.8 \
    && loads '[2001:db8:7::8]' && diff <(network) /tmp/before >/tmp/leftovers
}
is_normal() { has_office && has_no_tun; }
is_tun() { is_tun_without_ipv6 && loads '[2001:db8:7::7]' && not loads '[2001:db8:7::8]'; }
is_tun_without_ipv6() {
  loads site.test && is_from_engine site.test && not loads blocked.test \
    && loads 198.51.100.7 && not loads 198.51.100.8
}

# --- the app -------------------------------------------------------------------------------------

cat >/tmp/profile.yaml <<'YAML'
proxies:
  - {name: n1, type: socks5, server: 192.0.2.1, port: 1}
  - {name: n2, type: socks5, server: 192.0.2.2, port: 1}
proxy-groups:
  - {name: Zone, type: select, proxies: [n1, n2]}
ipv6: true
rules:
  - DOMAIN,blocked.test,REJECT
  - IP-CIDR,198.51.100.8/32,REJECT,no-resolve
  - IP-CIDR6,2001:db8:7::8/128,REJECT,no-resolve
  - DOMAIN,chosen.test,Zone
  - MATCH,DIRECT
YAML
as() { local user="$1"; shift; setpriv --reuid "$user" --regid "$user" --clear-groups env HOME="/home/$user" "$@"; }
start_app() { # takes environment variables
  coproc APP { as tester "$@" /opt/karvon/session /opt/karvon /opt/karvon/plugins /home/tester/data 2>/tmp/app.log; }
  app_in="${APP[1]}" app_out="${APP[0]}"
}
ask() { echo "$*" >&"$app_in"; read -r -t 40 answer <&"$app_out" || answer="no answer"; }
does() { ask "$@"; [[ "$answer" == ok ]] || { echo "  $*: $answer"; return 1; }; }
refuses() { local code="$1"; shift; ask "$@"; [[ "$answer" == "error $code: "* ]] || { echo "  $*: $answer"; return 1; }; }
tun_is() { ask status; [[ "$(jq -r '.tun + " " + .engine.state' <<<"$answer")" == "$1 running" ]]; }
engine_is() { ask status; [[ "$(jq -r '.engine | "\(.state) \(.problem.code)"' <<<"$answer")" == "$1" ]]; }
chosen_is() { ask chosen Zone; [[ "$answer" == "$1" ]]; }
engine_of() { pgrep -f "karvon-proxy.*$1" || true; }

network >/tmp/before
check "the network works at first" soon is_normal
start_app
check "the app starts" does import /tmp/profile.yaml
check "a server is chosen" does select Zone n2
check "without the helper, TUN says that it is missing" refuses helper-missing tun on
check "nobody can install it without an administrator" refuses helper-setup helper install
check "nothing was installed" not test -e /etc/systemd/system/karvon.service

# The administrator's password, which nobody can type here.
cat >/etc/polkit-1/rules.d/10-test.rules <<'JS'
var allowed = ["org.freedesktop.policykit.exec"];
polkit.addRule(function(action, subject) {
  if (allowed.indexOf(action.id) >= 0 && subject.user == "tester") return polkit.Result.YES;
});
JS
sleep 1
check "an administrator installs it" does helper install
check "only root can change its programs" test -z "$(find /usr/local/libexec/karvon ! -user root -o -perm /022)"
check "the user cannot read its files" not as tester test -r /var/lib/karvon
check "it changes nothing by itself" is_normal

check "TUN turns on" does tun on
check "every program goes through the engine, with IPv4 and IPv6" is_tun
check "the other VPN keeps working" has_office
check "programs that ask a name server themselves, too" test "$(answer_from 203.0.113.1 site.test)" != 198.51.100.7
check "the app shows it" tun_is on
check "the server is still the chosen one" chosen_is n2
does mode direct
check "the mode changes" loads blocked.test
does mode rule
check "and back" not loads blocked.test

hello() { # connects as a user, sends a request if there is one, and shows the answers
  as "$1" python3 - "${2:-}" <<'PY'
import socket, struct, sys
s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect("/run/karvon/helper.sock")
def read():
    size = s.recv(4)
    return s.recv(struct.unpack(">I", size)[0], socket.MSG_WAITALL).decode() if size else "closed"
print(read())
if sys.argv[1]:
    s.sendall(struct.pack(">I", len(sys.argv[1])) + sys.argv[1].encode())
print(read())
PY
}
check "another user is turned away" test "$(hello stranger)" == $'"stranger"\nclosed'
upgrade='{"ask": {"method": "POST", "path": "/upgrade", "body": ""}}'
check "the engine cannot be replaced" grep -q '"status":403' <<<"$(hello tester "$upgrade")"

check "TUN turns off" does tun off
check "the network is as before" soon is_normal
check "the server is still the chosen one" chosen_is n2

does tun on
kill -KILL "$(engine_of /var/lib/karvon)"
check "after the engine is killed, TUN comes back" soon is_tun
check "the app shows it" soon tun_is on
kill -KILL "$(systemctl show -P MainPID karvon)"
check "after the helper is killed, TUN comes back" soon is_tun
kill -KILL "$(pgrep -f '^/opt/karvon/session')"
check "after the app is killed, the network is as before" soon is_normal
check "no engine is left" test -z "$(engine_of /var/lib/karvon)"

install -d -m 700 -o tester -g tester /run/user/1000
start_app APPIMAGE=/home/tester/Karvon.AppImage XDG_RUNTIME_DIR=/run/user/1000
soon does tun on || fail "TUN turns on after a crash of the app"
check "TUN works after a crash of the app" is_tun
mv /usr/bin/pkexec /usr/bin/no-pkexec
check "without pkexec, nobody can install it either" refuses helper-setup helper install
sed -i 's/policykit.exec"/policykit.exec", "org.freedesktop.systemd1.manage-units"/' /etc/polkit-1/rules.d/10-test.rules
sleep 1
check "an AppImage can replace the helper, and without pkexec" does helper install
check "its unpacked files are gone" test -z "$(ls /run/user/1000)"
check "the network is as before" soon is_normal
does tun on
systemctl stop karvon
check "without the helper, the app goes back to normal" soon is_normal
check "it says why" soon engine_is "failed helper-missing"
systemctl start karvon
check "the app works without TUN again" does retry

# --- a computer without systemd-resolved ---------------------------------------------------------

echo "nameserver 203.0.113.1" >/etc/resolv.conf
systemctl stop 'systemd-resolved*.socket' systemd-resolved
soon does tun on || fail "TUN turns on without systemd-resolved"
check "TUN works without systemd-resolved" is_tun
does tun off
check "the network is as before" soon has_no_tun

mv /dev/net/tun /dev/net/no-tun
check "without a TUN device, it does not turn on" refuses engine tun on
check "and the app keeps working" soon tun_is off
mv /dev/net/no-tun /dev/net/tun

mount -o remount,rw /proc/sys && sysctl -qw net.ipv6.conf.all.disable_ipv6=1 && network >/tmp/before
does tun on
check "TUN works without IPv6" is_tun_without_ipv6
does tun off
is_plain() { loads site.test && loads blocked.test && diff <(network) /tmp/before >/tmp/leftovers; }
check "the network is as before" soon is_plain

check "the helper leaves systemd-resolved alone" not systemctl is-active --quiet systemd-resolved
traces() { ls -d /usr/local/libexec/karvon /var/lib/karvon /run/karvon /etc/systemd/system/karvon.service 2>/dev/null; }
check "the helper can be removed" does helper remove
check "nothing of it is left" test -z "$(traces)"
does helper install
sh /opt/karvon/before-remove upgrade
check "an update of the package keeps it" does tun on
sh /opt/karvon/before-remove remove
check "removing the package removes it, even while it is used" test -z "$(traces)"
check "the network is as before" soon is_plain
