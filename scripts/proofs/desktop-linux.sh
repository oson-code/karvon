#!/usr/bin/env bash
# Proof: the window, the tray icon and its menu work on a Linux desktop.
# Runs a panel and window manager on a virtual screen, in a container without network.
# Screenshots go to .cache/desktop/. Start it from the host with no arguments.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
if [[ "${1:-}" != "--inside" ]]; then
  mkdir -p "$root/.cache/desktop"
  exec docker run --rm --init --network none --user "$(id -u):$(id -g)" --shm-size 512m \
    -e KARVON_APP -v "$root:/work" karvon-desktop-test /work/scripts/proofs/desktop-linux.sh --inside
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

shot() { import -window root "$shots/$1.png"; }
visible() { xdotool search --onlyvisible --name '^Karvon$' >/dev/null 2>&1; }
wait_for() { for _ in $(seq 60); do "$@" && return 0 || sleep 0.25; done; return 1; }
fail() { echo "FAIL: $1"; shot failure; tail -20 "$HOME/app.log"; exit 1; }
tray_items() {
  dbus-send --session --print-reply --dest=org.kde.StatusNotifierWatcher /StatusNotifierWatcher \
    org.freedesktop.DBus.Properties.Get string:org.kde.StatusNotifierWatcher \
    string:RegisteredStatusNotifierItems 2>/dev/null | grep -c 'string "'
}
has_tray_item() { [[ "$(tray_items)" -ge 1 ]]; }

Xvfb :99 -screen 0 1280x860x24 >/dev/null 2>&1 &
wait_for xdotool getdisplaygeometry >/dev/null 2>&1
openbox >/dev/null 2>&1 &
xfce4-panel --disable-wm-check >/dev/null 2>&1 &
sleep 2
"${KARVON_APP:-/work/target/debug/karvon}" >"$HOME/app.log" 2>&1 &
app=$!

wait_for visible || fail "the window did not open"
echo "PASS: the window opens"
wait_for has_tray_item || fail "the tray icon was not registered"
echo "PASS: the tray icon is registered with the panel"
sleep 3
shot 1-window

wmctrl -c Karvon
sleep 1
if visible; then fail "closing did not hide the window"; fi
kill -0 "$app" || fail "closing the window ended the app"
echo "PASS: closing hides the window and keeps the app running"
shot 2-closed

# Positions are fixed because the screen, panel and window sizes are.
click() { xdotool mousemove "$1" "$2" click "${3:-1}"; sleep 1; }
open_tray_menu() { click 1148 13 3; }

open_tray_menu
shot 3-tray-menu
xdotool key Down Return # the first enabled item is "Open"; the status line is not selectable
wait_for visible || fail "the tray menu did not reopen the window"
echo "PASS: the tray menu reopens the window"

sleep 1
click 515 262 # language list: English, Russian, Uzbek
xdotool key Down Down Return
sleep 1
shot 4-uzbek
open_tray_menu
shot 5-tray-menu-uzbek
xdotool key Up Return # the last item is "Quit"
for _ in $(seq 20); do kill -0 "$app" 2>/dev/null || break; sleep 0.25; done
if kill -0 "$app" 2>/dev/null; then fail "Quit did not end the app"; fi
echo "PASS: Quit ends the app"
