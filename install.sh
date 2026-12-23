#!/bin/sh
set -e
cd "$(dirname "$0")"
cargo build --release
install -Dm755 "${CARGO_TARGET_DIR:-target}/release/phoenix-explorer" "$HOME/.local/bin/phoenix-explorer"
install -Dm644 assets/PhoenixExplorerLogo.png "$HOME/.local/share/icons/hicolor/512x512/apps/phoenix-explorer.png"
mkdir -p "$HOME/.local/share/applications"
# Same desktop file as the one shipped in the repo, pointed at the local install.
sed "s|^Exec=.*|Exec=$HOME/.local/bin/phoenix-explorer %f|" phoenix-explorer.desktop > "$HOME/.local/share/applications/phoenix-explorer.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" || true
# Make Phoenix the file dialog for other apps (XDG desktop portal).
bin="$HOME/.local/bin/phoenix-explorer"
name=org.freedesktop.impl.portal.desktop.phoenix
mkdir -p "$HOME/.local/share/dbus-1/services"
printf '[D-BUS Service]\nName=%s\nExec=%s --portal\n' "$name" "$bin" > "$HOME/.local/share/dbus-1/services/$name.service"
# Root is only needed when this file is missing or has changed. Without a terminal (updating from the app), ask graphically.
portal=/usr/share/xdg-desktop-portal/portals/phoenix.portal
want=$(printf '[portal]\nDBusName=%s\nInterfaces=org.freedesktop.impl.portal.FileChooser;' "$name")
if [ "$(cat "$portal" 2>/dev/null)" != "$want" ]; then
  tmp=$(mktemp)
  printf '%s\n' "$want" > "$tmp"
  root=sudo
  [ -t 0 ] || root=pkexec
  echo "Root is needed to register the file dialog in /usr/share."
  $root install -Dm644 "$tmp" "$portal"
  rm -f "$tmp"
fi

desk=$(printf '%s' "${XDG_CURRENT_DESKTOP:-}" | cut -d: -f1 | tr '[:upper:]' '[:lower:]')
dir="${XDG_CONFIG_HOME:-$HOME/.config}/xdg-desktop-portal"
conf="$dir/${desk:+$desk-}portals.conf"
mkdir -p "$dir"
# Only one config file is read, so start from the one in use now to keep its other settings.
if [ ! -f "$conf" ]; then
  for f in "$dir/portals.conf" "/etc/xdg/xdg-desktop-portal/$desk-portals.conf" /etc/xdg/xdg-desktop-portal/portals.conf "/usr/share/xdg-desktop-portal/$desk-portals.conf" /usr/share/xdg-desktop-portal/portals.conf; do
    if [ -f "$f" ]; then cp "$f" "$conf"; break; fi
  done
fi
[ -f "$conf" ] || printf '[preferred]\ndefault=*\n' > "$conf"
sed -i '/^org\.freedesktop\.impl\.portal\.FileChooser=/d; /^\[preferred\]/a org.freedesktop.impl.portal.FileChooser=phoenix' "$conf"

# "Show in Folder" in browsers and other apps, and opening folders.
printf '[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec=%s --portal\n' "$bin" > "$HOME/.local/share/dbus-1/services/org.freedesktop.FileManager1.service"
xdg-mime default phoenix-explorer.desktop inode/directory
# Start at login, so Phoenix has the name before GNOME Files can take it.
mkdir -p "$HOME/.config/autostart"
printf '[Desktop Entry]\nType=Application\nName=Phoenix Explorer service\nExec=%s --portal\nNoDisplay=true\n' "$bin" > "$HOME/.config/autostart/phoenix-explorer-service.desktop"

pkill -f 'phoenix-explorer --portal' || true
systemctl --user reload dbus 2>/dev/null || true
systemctl --user restart xdg-desktop-portal 2>/dev/null || true
setsid -f "$bin" --portal >/dev/null 2>&1
command -v nautilus >/dev/null && nautilus -q >/dev/null 2>&1 || true
echo "Installed. Launch Phoenix Explorer from your app menu or run: phoenix-explorer"
