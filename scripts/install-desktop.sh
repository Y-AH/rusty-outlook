#!/bin/sh
# Install the current checkout for this Linux user.
set -eu
cd "$(dirname "$0")/.."
data=${XDG_DATA_HOME:-"$HOME/.local/share"}
bin="$HOME/.local/bin"
cargo build --locked
install -s -Dm755 "${CARGO_TARGET_DIR:-target}/debug/rusty-outlook" "$bin/rusty-outlook"
install -Dm644 packaging/rusty-outlook.svg "$data/icons/hicolor/scalable/apps/rusty-outlook.svg"
entry="$data/applications/rusty-outlook.desktop"
install -Dm644 packaging/rusty-outlook.desktop "$entry"
# GNOME may have a different PATH from an interactive shell.
awk -v bin="$bin" '/^Exec=/ { print "Exec=\"" bin "/rusty-outlook\""; next } {print}' packaging/rusty-outlook.desktop > "$entry"
if command -v update-desktop-database >/dev/null; then
    update-desktop-database "$data/applications"
fi
