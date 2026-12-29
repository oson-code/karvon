#!/usr/bin/env bash
# Renders the tray icons, the app logo and a preview sheet from icons/src/build.py.
# Run inside the dev container: scripts/dev.sh scripts/render-icons.sh
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
svg="$root/.cache/icons/svg"
tray="$root/src-tauri/icons/tray"
states=(off proxy tun problem)
mkdir -p "$tray"
python3 -I "$root/icons/src/build.py" "$svg"

# render <state> <colour> <size> <output>
render() {
  local source="$svg/tray-$1.svg"
  if (($3 < 20)) && [[ -f "$svg/tray-$1-small.svg" ]]; then source="$svg/tray-$1-small.svg"; fi
  sed "s/#000000/$2/g" "$source" | rsvg-convert -w "$3" -h "$3" -o "$4"
}

colour_for() {
  case "$1" in
    off) echo "#8A9699" ;;
    proxy) echo "#1FA2A6" ;;
    tun) echo "#3FA34D" ;;
    problem) echo "#E5533D" ;;
  esac
}

for state in "${states[@]}"; do
  render "$state" "#000000" 44 "$tray/$state-template.png" # macOS, 22 pt at 2x
  render "$state" "$(colour_for "$state")" 64 "$tray/$state-colour.png"
  for theme in light dark; do # named after the panel they are drawn on
    ink="#1B1F20"
    [[ "$theme" == dark ]] && ink="#FFFFFF"
    layers=()
    for size in 16 20 24 32 48 64; do
      layer="$root/.cache/icons/$state-$theme-$size.png"
      render "$state" "$ink" "$size" "$layer"
      layers+=("$layer")
    done
    cp "${layers[-1]}" "$tray/$state-$theme.png"
    convert "${layers[@]}" "$tray/$state-$theme.ico"
  done
done
rsvg-convert -w 1024 -h 1024 "$svg/logo.svg" -o "$root/icons/logo.png"

# Preview sheet: every state, at real and enlarged sizes, on light and dark panels.
rows=()
for theme in light dark; do
  background="#ECEEEF"
  [[ "$theme" == dark ]] && background="#202425"
  for ink in "$theme" colour; do
    cells=()
    for state in "${states[@]}"; do
      for size in 16 22 32 96; do
        cell="$root/.cache/icons/cell-$theme-$ink-$state-$size.png"
        fill="#1B1F20"
        [[ "$theme" == dark ]] && fill="#FFFFFF"
        [[ "$ink" == colour ]] && fill="$(colour_for "$state")"
        render "$state" "$fill" "$size" "$cell"
        convert "$cell" -background "$background" -gravity center -extent "$((size + 18))x120" "$cell"
        cells+=("$cell")
      done
    done
    row="$root/.cache/icons/row-$theme-$ink.png"
    convert "${cells[@]}" +append "$row"
    rows+=("$row")
  done
done
convert "$root/icons/logo.png" -resize 300x300 -background white -gravity center -extent 1000x330 "$root/.cache/icons/logo-row.png"
convert "$root/.cache/icons/logo-row.png" "${rows[@]}" -background white -gravity center -append "$root/icons/preview.png"
echo "rendered $(find "$tray" -type f | wc -l) tray files and icons/preview.png"
