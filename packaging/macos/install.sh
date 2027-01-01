#!/usr/bin/env bash
# Install Retype.app into /Applications (or ~/Applications without write access).
#
# Usage: packaging/macos/install.sh [path/to/Retype.app]
#   RETYPE_AUTOSTART=1  also enable the LaunchAgent at login
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
source_app="${1:-$root/dist/Retype.app}"
if [ ! -d "$source_app" ]; then
    echo "missing app bundle: $source_app (run packaging/macos/make-app.sh first)" >&2
    exit 1
fi
source_abs="$(cd "$(dirname "$source_app")" && pwd -P)/$(basename "$source_app")"

if [ -w /Applications ]; then
    dest="/Applications/Retype.app"
else
    mkdir -p "$HOME/Applications"
    dest="$HOME/Applications/Retype.app"
fi
dest_dir="$(dirname "$dest")"
dest_abs="$(cd "$dest_dir" && pwd -P)/$(basename "$dest")"
if [ "$source_abs" = "$dest_abs" ]; then
    echo "already installed: $dest_abs"
else
    if [ -x "$dest/Contents/MacOS/retype-mac" ]; then
        "$dest/Contents/MacOS/retype-mac" --quit >/dev/null 2>&1 || true
        sleep 0.5
    fi
    rm -rf "$dest"
    cp -R "$source_app" "$dest"
    echo "installed: $dest"
fi

if [ "${RETYPE_AUTOSTART:-0}" = "1" ]; then
    "$dest/Contents/MacOS/retype-mac" --autostart-enable
fi
