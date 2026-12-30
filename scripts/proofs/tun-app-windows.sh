#!/usr/bin/env bash
# Proof: on Windows, TUN takes the traffic of every program, and the network survives whatever
# happens then.
#
# It changes the network of the computer it runs on and adds a user, and it needs administrator
# rights without a question, so it is meant for GitHub's machines. Runs the app without its window,
# in Git Bash. Build first:
#   cargo build -p karvon-service -p karvon-core --bins --example session
# It goes on after a failure, to show all of them at once.
set -uo pipefail

[[ "${CI:-}" == true ]] || { echo "This changes the network. Set CI=true if you mean it." >&2; exit 1; }
root="$(cygpath -m "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)")"
built="${KARVON_BUILT:-$root/target/debug}"
dir="$(cygpath -m "$(mktemp -d)")"
programs="$dir/the programs"
mkdir "$programs"
cp "$root/src-tauri/binaries/karvon-proxy-$(rustc --print host-tuple).exe" "$programs/karvon-proxy.exe"
cp "$built/karvon-service.exe" "$programs/"
cp -r "$root/src-tauri/plugins" "$programs/plugins"
helper="C:/Program Files/Karvon Helper"
public="C:/Users/Public"

failures=0
passed() { echo "PASS: $1"; }
failed() {
  echo "FAIL: $1"
  failures=$((failures + 1))
  echo "--- the network"; network; curl -sv -m 5 -o /dev/null http://example.com/ 2>&1 | head -8
  echo "--- the helper"; sc.exe query KarvonHelper; cat "$helper/data/error.txt" 2>/dev/null
  echo "--- the app"; echo "${answer:-}" | cut -c1-900; tail -5 "$dir/app.log"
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
address_of() { curl -s --noproxy '*' -m 6 -o /dev/null -w '%{remote_ip}' "http://$1/"; }
is_from_engine() { [[ "$(address_of "$1")" == 198.18.* ]]; }
is_real() { local address; address="$(address_of "$1")"; [[ -n "$address" && "$address" != 198.18.* ]]; }
network() {
  route.exe print -4 | awk 'NF == 5 && $1 ~ /^[0-9.]+$/ {print $1, $2, $3, $4}' | sort
  netsh.exe interface ipv4 show dnsservers | tr -d '\r' | grep -v '^$'
}
is_normal() {
  is_real example.com && loads example.org && loads 1.0.0.1 \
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

start_app() {
  coproc APP { exec "$built/examples/session.exe" "$programs" "$programs/plugins" "$dir/data" 2>"$dir/app.log"; }
}
ask() {
  answer="no answer"
  { echo "$*" >&"${APP[1]:-}" && read -r -t 40 answer <&"${APP[0]:-}"; } 2>/dev/null
  answer="${answer%$'\r'}"
}
does() { ask "$@"; [[ "$answer" == ok ]]; }
refuses() { local code="$1"; shift; ask "$@"; [[ "$answer" == "error $code: "* ]]; }
tun_is() { ask status; [[ "$(jq -r '.tun + " " + .engine.state' <<<"$answer" | tr -d '\r')" == "$1 running" ]]; }
chosen_is() { ask chosen Zone; [[ "$answer" == "$1" ]]; }
runs() { tasklist.exe //FI "IMAGENAME eq $1" 2>/dev/null | grep -qi "^$1"; }
kill_all() { taskkill.exe //F //IM "$1" >/dev/null 2>&1; }

# --- another user of this computer ----------------------------------------------------------------

# A longer one makes Windows ask a question.
password="K$(openssl rand -hex 5)!a"
net.exe user karvontest "$password" //add >/dev/null
stranger="$(powershell.exe -NoProfile -Command "(Get-LocalUser karvontest).SID.Value" | tr -d '\r')"
cat >"$public/knock.ps1" <<'PS'
$found = @(foreach ($pipe in [IO.Directory]::GetFiles('\\.\pipe\')) {
  if ($pipe -notmatch 'karvon') { continue }
  $name = $pipe.Substring(9)
  $kind = if ($name -match 'karvon-helper$') { 'helper' } else { 'engine' }
  $client = New-Object IO.Pipes.NamedPipeClientStream('.', $name, [IO.Pipes.PipeDirection]::InOut)
  try { $client.Connect(3000); "$kind open" }
  catch { "$kind $($_.Exception.GetBaseException().GetType().Name)" }
  finally { $client.Dispose() }
})
$folder = 'C:\Program Files\Karvon Helper'
try { $null = Get-ChildItem "$folder\data" -ErrorAction Stop; $found += @('data open') } catch {}
try { Set-Content "$folder\plugins\new.wasm" x -ErrorAction Stop; $found += @('programs open') } catch {}
(($found | Sort-Object) -join ', ') + '.' | Set-Content 'C:\Users\Public\knock.new'
Move-Item 'C:\Users\Public\knock.new' 'C:\Users\Public\knock.txt'
PS
# What that user can reach, such as "engine UnauthorizedAccessException, helper open."
knock() {
  rm -f "$public/knock.txt"
  PASSWORD="$password" powershell.exe -NoProfile -Command '
    $secret = ConvertTo-SecureString $env:PASSWORD -AsPlainText -Force
    $user = New-Object Management.Automation.PSCredential(".\karvontest", $secret)
    Start-Process powershell.exe -Credential $user -WorkingDirectory C:\ -ArgumentList `
      "-NoProfile -ExecutionPolicy Bypass -File C:\Users\Public\knock.ps1"'
  for _ in $(seq 100); do [[ -e "$public/knock.txt" ]] && break; sleep 0.2; done
  found="$(tr -d '\r' <"$public/knock.txt")"
}
reaches() { # a pattern; never an engine
  knock
  echo "      the other user: ${found:-no answer}"
  [[ "$found" == $1 && "$found" != *"engine open"* ]]
}
denied=UnauthorizedAccessException

# --- the proof ------------------------------------------------------------------------------------

network >"$dir/before"
check "the network works at first" is_normal
start_app
check "the app starts" does import "$dir/profile.yaml"
check "a server is chosen" does select Zone n2
check "without the helper, TUN says that it is missing" refuses helper-missing tun on
check "the app installs it" does helper install
check "it changes nothing by itself" is_normal

check "TUN turns on" does tun on
check "every program goes through the engine" is_tun
check "the app shows it" tun_is on
check "the server is still the chosen one" chosen_is n2
check "other users can reach neither the helper nor its engine" reaches "engine $denied, helper $denied."
check "TUN turns off" does tun off
check "the network is as before" soon is_normal

check "TUN turns on again" does tun on
kill_all karvon-proxy.exe
check "after the engine is killed, TUN comes back" soon is_tun
kill_all karvon-service.exe
check "after the helper is killed, TUN comes back" soon is_tun
kill_all session.exe
check "after the app is killed, the network is as before" soon is_normal
check "no engine is left" not runs karvon-proxy.exe

start_app
check "TUN turns on after a crash of the app" soon does tun on
check "TUN works after a crash of the app" is_tun
check "the helper can work for another user instead" \
  "$programs/karvon-service.exe" install --owner "$stranger" --plugins "$programs/plugins"
check "the network is as before" soon is_normal
check "then that user can use it without special rights" soon reaches "*helper open."
check "and the app cannot any more" refuses helper-foreign tun on
check "the app installs it for its own user again" does helper install
check "TUN works with the new helper" soon does tun on
check "every program goes through the engine" is_tun
check "the app removes the helper while it is used" does helper remove
check "nothing of it is left" not ls -d "$helper" 2>/dev/null
check "its service is gone" not sc.exe query KarvonHelper >/dev/null
check "the network is as before" soon is_normal

kill_all session.exe
net.exe user karvontest //delete >/dev/null
rm -f "$public"/knock.*
[[ "$failures" == 0 ]] || { echo "$failures checks failed"; exit 1; }
echo "PASS: all"
