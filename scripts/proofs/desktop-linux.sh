#!/usr/bin/env bash
# Proof: the app works on a Linux desktop, used the way a person would: with the mouse, the keyboard
# and the tray icon. Runs a panel and a window manager on a virtual screen, in a container without
# network. The subscription and the server behind it are local.
#
# Build the app first: scripts/dev.sh npx tauri build --debug --no-bundle
# Screenshots go to .cache/desktop/. Start it from the host with no arguments.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
if [[ "${1:-}" != "--inside" ]]; then
  mkdir -p "$root/.cache/desktop"
  # D-Bus refuses users without an entry in this file, and the image only knows user 1000.
  users="$root/.cache/desktop-users"
  echo "tester:x:$(id -u):$(id -g)::/tmp:/bin/bash" >"$users"
  exec docker run --rm --init --network none --user "$(id -u):$(id -g)" --shm-size 512m \
    -e KARVON_APP -v "$root:/work" -v "$users:/etc/passwd:ro" karvon-desktop-test /work/scripts/proofs/desktop-linux.sh --inside
fi
if [[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]]; then exec dbus-run-session -- "$0" --inside; fi

shots=/work/.cache/desktop
rm -f "$shots"/*.png
HOME="$(mktemp -d)" && export HOME DISPLAY=:99 XDG_CURRENT_DESKTOP=XFCE LIBGL_ALWAYS_SOFTWARE=1 NO_AT_BRIDGE=1
export XDG_RUNTIME_DIR="$HOME/run" && mkdir -m 700 "$XDG_RUNTIME_DIR"
settings="$HOME/.config/xfce4/xfconf/xfce-perchannel-xml"
mkdir -p "$settings"
cat >"$settings/xfce4-panel.xml" <<'XML'
<?xml version="1.0" encoding="UTF-8"?>
<channel name="xfce4-panel" version="1.0">
  <property name="configver" type="int" value="2"/>
  <property name="panels" type="array"><value type="int" value="1"/>
    <property name="panel-1" type="empty">
      <property name="position" type="string" value="p=6;x=0;y=0"/>
      <property name="length" type="uint" value="100"/>
      <property name="position-locked" type="bool" value="true"/>
      <property name="size" type="uint" value="32"/>
      <property name="plugin-ids" type="array"><value type="int" value="1"/></property>
    </property>
  </property>
  <property name="plugins" type="empty"><property name="plugin-1" type="string" value="systray"/></property>
</channel>
XML

export GSETTINGS_BACKEND=keyfile XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share"

karvon="${KARVON_APP:-/work/target/debug/karvon}"
data="$XDG_DATA_HOME/io.github.oson-code.karvon"

shot() { import -window root "$shots/$1.png"; }
visible() { xdotool search --onlyvisible --name '^Karvon$' >/dev/null 2>&1; }
hidden() { ! visible; }
wait_for() { for _ in $(seq 60); do "$@" && return 0 || sleep 0.25; done; return 1; }
fail() { echo "FAIL: $1"; shot failure; tail -20 "$HOME/app.log"; exit 1; }
check() { local text="$1"; shift; wait_for "$@" || fail "$text"; echo "PASS: $text"; }

tray_items() {
  dbus-send --session --print-reply --dest=org.kde.StatusNotifierWatcher /StatusNotifierWatcher \
    org.freedesktop.DBus.Properties.Get string:org.kde.StatusNotifierWatcher \
    string:RegisteredStatusNotifierItems 2>/dev/null | grep -c 'string "'
}
tray_says() { # reads the menu the way the panel does
  local item menu
  item="$(gdbus call --session --dest org.kde.StatusNotifierWatcher --object-path /StatusNotifierWatcher \
    --method org.freedesktop.DBus.Properties.Get org.kde.StatusNotifierWatcher RegisteredStatusNotifierItems)"
  item="$(grep -oE ":[0-9.]+/[^']+" <<<"$item")"
  menu="$(gdbus call --session --dest "${item%%/*}" --object-path "/${item#*/}/Menu" \
    --method com.canonical.dbusmenu.GetLayout 0 -- -1 '[]')"
  [[ "$menu" == *"'$1'"* ]]
}
has_tray_item() { [[ "$(tray_items)" -ge 1 ]]; }
has_no_tray() { ! dbus-send --session --print-reply --dest=org.kde.StatusNotifierWatcher \
  /StatusNotifierWatcher org.freedesktop.DBus.Peer.Ping >/dev/null 2>&1; }
proxy_mode_is() { [[ "$(gsettings get org.gnome.system.proxy mode)" == "'$1'" ]]; }
engine_runs() { pgrep -f "karvon-proxy.*$data" >/dev/null; }
engine_gone() { ! engine_runs; }
app_gone() { ! kill -0 "$app" 2>/dev/null; }
loads() { [[ "$(curl -s -m 2 -x http://127.0.0.1:7890 http://127.0.0.1:8000/hello)" == "hello" ]]; }
does_not_load() { ! loads; }
is_chosen() { grep -qa "$1" "$data/engine/cache.db"; }
saved() { grep -q "$1" "$data/$2"; }
start_app() { "$karvon" >>"$HOME/app.log" 2>&1 & app=$!; }

# Positions are fixed because the sizes of the screen, the panel and the window are.
click() { xdotool mousemove "$1" "$2" click "${3:-1}"; sleep 0.7; }
keys() { for key in "$@"; do xdotool key "$key"; sleep 0.25; done; }
# Status line and separators cannot be selected, so the first "Down" is the system proxy.
open_tray_menu() { click 1148 13 3; }

# --- a subscription, a page to load, and a server to load it through -------------------------------
mkdir -p "$HOME/web" "$HOME/server"
echo -n hello >"$HOME/web/hello"
cat >"$HOME/web/sub" <<'YAML'
proxies:
  - {name: Broken, type: socks5, server: 127.0.0.1, port: 9}
  - {name: Tashkent & Samarkand, type: socks5, server: 127.0.0.1, port: 17000}
  - {name: Old, type: made-up, server: 127.0.0.1, port: 9}
proxy-groups:
  - {name: Main, type: select, proxies: [Broken, Tashkent & Samarkand, Auto]}
  - {name: Auto, type: url-test, proxies: [Broken, Tashkent & Samarkand], url: 'http://127.0.0.1:8000/hello', interval: 300}
rules: ['MATCH,Main']
YAML
# A language that only this user has. It has few texts, so the others are shown in English.
mkdir -p "$data/locales"
echo '{"language": "Testish", "menu": {"settings": "TEST"}, "tray": {"quit": "TEST-QUIT"}}' >"$data/locales/tst.json"
echo '{"mixed-port": 17000, "mode": "direct"}' >"$HOME/server/config.yaml"
(cd "$HOME/web" && exec python3 -I -m http.server 8000 --bind 127.0.0.1 >/dev/null 2>&1) &
"$(dirname "$karvon")/karvon-proxy" --directory "$HOME/server" --config "$HOME/server/config.yaml" >/dev/null 2>&1 &

# Stands in for the program that asks for a password. The user always says no.
mkdir "$HOME/bin" && export PATH="$HOME/bin:$PATH"
printf '#!/bin/sh\necho "$*" >>"$HOME/asked"\nexit 126\n' >"$HOME/bin/pkexec" && chmod +x "$HOME/bin/pkexec"

Xvfb :99 -screen 0 1280x860x24 >/dev/null 2>&1 &
wait_for xdotool getdisplaygeometry >/dev/null 2>&1
openbox >/dev/null 2>&1 &
xfce4-panel --disable-wm-check >/dev/null 2>&1 &
panel=$!
sleep 2
start_app
check "the window opens" visible
check "the tray icon is registered with the panel" has_tray_item
sleep 2
shot 01-first-start

# --- the first profile -----------------------------------------------------------------------------
click 744 347 # "Add a profile"
click 560 170 # the field for the link
xdotool type --delay 5 'http://127.0.0.1:8000/sub'
xdotool key Return
check "a subscription is added and the engine starts" engine_runs
check "nothing loads through a server that does not work" does_not_load
sleep 1
shot 02-profiles

click 200 200 # "Servers"
sleep 1
shot 03-servers
click 635 184 # "Tashkent & Samarkand"
check "a page loads through the server chosen in the window" loads
shot 04-server-chosen
click 200 156 # "Home"
shot 05-home

# --- the tray, with the window closed --------------------------------------------------------------
wmctrl -c Karvon
check "closing hides the window" hidden
engine_runs || fail "closing the window ended the engine"

open_tray_menu
shot 06-tray
keys Down Return
check "the tray turns the system proxy on" proxy_mode_is manual
[[ "$(gsettings get org.gnome.system.proxy.http port)" == 7890 ]] || fail "the system proxy has a wrong port"
sleep 0.5
open_tray_menu
shot 07-tray-proxy-on
keys Down Down Down Right
shot 08-tray-modes
keys Left Down Right Right
shot 09-tray-servers
keys Return # "Broken"
check "the tray chooses another server" does_not_load
open_tray_menu
keys Down Down Down Right Down Down Return
check "the tray changes the mode" loads
saved '"mode": "direct"' preferences.json || fail "the mode was not saved"

# TUN itself needs an administrator; scripts/proofs/tun-app-linux.sh covers it.
open_tray_menu
keys Down Down Return
check "TUN opens the window to explain the helper" visible
sleep 1
shot 15-helper-question
[[ ! -e "$HOME/asked" ]] || fail "the password was asked for without an explanation"
click 841 347 # "Install"
check "then the system asks for the password" grep -q "karvon-service install --owner $(id -u) --plugins /" "$HOME/asked" 2>/dev/null
sleep 1
shot 16-not-allowed
click 761 347 # "Cancel"
wmctrl -c Karvon
wait_for hidden || fail "the window did not close again"

"$karvon" >>"$HOME/app.log" 2>&1 &
second=$!
check "a second copy opens the window of the first" visible
wait "$second" || fail "the second copy did not end properly"
kill -0 "$app" || fail "the second copy ended the first"

old_engine="$(pgrep -f "karvon-proxy.*$data")"
kill -KILL "$old_engine"
engine_is_new() { local now; now="$(pgrep -f "karvon-proxy.*$data")" && [[ "$now" != "$old_engine" ]]; }
check "the engine is started again after a crash" engine_is_new
check "the connection works again" loads

# --- languages -------------------------------------------------------------------------------------
click 200 288 # "Settings"
click 515 129 # the list of languages: English, Russian, Uzbek, Testish
keys Down Down Down Return
shot 10-added-language
check "a language file added by the user is used" tray_says TEST-QUIT
tray_says "Open Karvon" || fail "a missing text is not shown in English"
click 515 129
keys Up Return
check "the tray follows the language" tray_says Chiqish
shot 11-uzbek
open_tray_menu
shot 12-tray-uzbek

# --- the end ---------------------------------------------------------------------------------------
keys Up Return # the last item is "Quit"
check "the tray quits the app" app_gone
engine_gone || fail "the engine still runs"
proxy_mode_is none || fail "the system proxy was not restored"
echo "PASS: quitting stops the engine and restores the system proxy"

turn_on_and_expect() { # what follows
  start_app
  wait_for visible || fail "the window did not open again"
  wait_for engine_runs || fail "the engine did not start with the saved profile"
  sleep 2
  click 1108 141 # the switch on the home page
  wait_for proxy_mode_is manual || fail "the switch did not turn the system proxy on"
}
turn_on_and_expect
echo "PASS: the window turns the system proxy on"
shot 13-home-proxy-on
kill -TERM "$app"
check "logging out ends the app" app_gone
proxy_mode_is none || fail "logging out left the system proxy on"
echo "PASS: logging out restores the system proxy"

turn_on_and_expect
kill -KILL "$app"
wait_for app_gone
proxy_mode_is manual || fail "this test needs the system proxy to be left on"
start_app
check "the next start repairs the system proxy after a crash" proxy_mode_is none
wait_for engine_runs || fail "the engine did not start after a crash"
[[ "$(pgrep -fc "karvon-proxy.*$data")" == 1 ]] || fail "an old engine is still there"
wait_for visible

# --- a desktop without a tray ----------------------------------------------------------------------
kill "$panel"
pkill -x xfce4-panel || true
wait_for has_no_tray || fail "the panel is still there"
sleep 1.5
wmctrl -c Karvon
sleep 1
shot 14-no-tray
visible || fail "the window was hidden although there is no tray"
echo "PASS: without a tray, closing asks first"
kill -TERM "$app"
wait_for app_gone || fail "the app did not end"
if grep -iE 'panicked|error' "$HOME/app.log"; then fail "the app reported problems"; fi
echo "PASS: all"
