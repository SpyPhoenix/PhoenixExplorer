#!/bin/sh
set -e
cd "$(dirname "$0")"
cargo build --release
install -Dm755 target/release/phoenix-explorer "$HOME/.local/bin/phoenix-explorer"
install -Dm644 assets/PhoenixExplorerLogo.png "$HOME/.local/share/icons/hicolor/512x512/apps/phoenix-explorer.png"
mkdir -p "$HOME/.local/share/applications"
sed "s|^Exec=.*|Exec=$HOME/.local/bin/phoenix-explorer %f|" phoenix-explorer.desktop > "$HOME/.local/share/applications/phoenix-explorer.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" || true
echo "Installed. Launch Phoenix Explorer from your app menu or run: phoenix-explorer"
