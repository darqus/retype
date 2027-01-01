#!/usr/bin/env bash
# Uninstall Retype on macOS: stop the agent, remove the LaunchAgent, and
# optionally remove the application and all user data.
#
# Usage: packaging/macos/uninstall.sh [options]
#   --purge-data   also remove settings, clipboard history, diary, and caches
#   --keep-app     keep Retype.app (only remove autostart/agent state)
#   --app=<path>   override the application path (default: /Applications/Retype.app
#                    or ~/Applications/Retype.app)
set -euo pipefail

purge_data=0
keep_app=0
app="${RETYPE_APP:-}"

for arg in "$@"; do
    case "$arg" in
        --purge-data) purge_data=1 ;;
        --keep-app) keep_app=1 ;;
        --app=*) app="${arg#--app=}" ;;
        -h | --help)
            sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "unknown option: $arg" >&2
            exit 2
            ;;
    esac
done

if [ -z "$app" ]; then
    if [ -d "/Applications/Retype.app" ]; then
        app="/Applications/Retype.app"
    elif [ -d "$HOME/Applications/Retype.app" ]; then
        app="$HOME/Applications/Retype.app"
    else
        app="/Applications/Retype.app"
    fi
fi

if [ -x "$app/Contents/MacOS/retype-mac" ]; then
    "$app/Contents/MacOS/retype-mac" --quit >/dev/null 2>&1 || true
fi
for _ in $(seq 1 30); do
    if ! pgrep -x retype-mac >/dev/null 2>&1; then
        break
    fi
    sleep 0.1
done
pkill -x retype-mac >/dev/null 2>&1 || true

plist="$HOME/Library/LaunchAgents/com.retype.agent.plist"
if [ -f "$plist" ]; then
    launchctl bootout "gui/$(id -u)/com.retype.agent" >/dev/null 2>&1 ||
        launchctl unload "$plist" >/dev/null 2>&1 || true
    rm -f "$plist"
fi

if [ "$purge_data" -eq 1 ]; then
    rm -rf "$HOME/Library/Application Support/Retype"
    rm -rf "$HOME/Library/Caches/retype"
    rm -rf "$HOME/.cache/retype"
    rm -f "$HOME/Library/Preferences/com.retype.agent.plist"
    rm -rf "$HOME/Library/Saved Application State/com.retype.agent.savedState"
fi

if [ "$keep_app" -eq 0 ] && [ -d "$app" ]; then
    if ! rm -rf "$app" 2>/dev/null; then
        echo "could not remove $app; run with sudo or remove it in Finder" >&2
        exit 1
    fi
fi

echo "Retype uninstalled."
if [ "$purge_data" -eq 0 ]; then
    echo "User data was kept. Re-run with --purge-data to remove it."
fi
