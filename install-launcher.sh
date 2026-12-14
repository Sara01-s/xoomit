#!/bin/sh
# Adds xoomit to app launchers (rofi, dmenu-desktop, GNOME, KDE...) for the
# current user: desktop entry + icons under ~/.local/share.
set -e
cd "$(dirname "$0")"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
bin="$(command -v xoomit || echo "$HOME/.cargo/bin/xoomit")"

mkdir -p "$data/applications"
# Absolute path: launchers started from i3 often lack ~/.cargo/bin in PATH.
sed "s|^Exec=.*|Exec=$bin|" xoomit.desktop > "$data/applications/xoomit.desktop"

for f in assets/icons/xoomit-*.png; do
    size="${f##*-}"; size="${size%.png}"
    mkdir -p "$data/icons/hicolor/${size}x${size}/apps"
    cp "$f" "$data/icons/hicolor/${size}x${size}/apps/xoomit.png"
done
mkdir -p "$data/icons/hicolor/scalable/apps"
cp assets/icons/xoomit.svg "$data/icons/hicolor/scalable/apps/xoomit.svg"

command -v update-desktop-database >/dev/null && update-desktop-database "$data/applications" || true
echo "Installed. Launch it from rofi with: rofi -show drun"
