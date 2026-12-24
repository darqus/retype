#!/usr/bin/env bash
# Regression test: a deferred X11 replacement must never run in another window
# after focus moves during the deferred window.
#
# usage: scripts/focus-e2e.sh [daemon binary] [testbed binary]
set -euo pipefail

repo_root=$(cd "$(dirname "$0")/.." && pwd)
target_dir=$(cargo metadata --format-version 1 --no-deps --manifest-path "$repo_root/Cargo.toml" 2>/dev/null |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null ||
    echo "${CARGO_TARGET_DIR:-$repo_root/target}")
daemon=${1:-$target_dir/debug/retype}
testbed=${2:-$target_dir/debug/retype-testbed}
[ -x "$daemon" ] || { echo "daemon not executable: $daemon" >&2; exit 2; }
[ -x "$testbed" ] || { echo "testbed not executable: $testbed" >&2; exit 2; }

if [ -z "${RETYPE_FOCUS_SESSION:-}" ]; then
    work=$(mktemp -d "${TMPDIR:-/tmp}/retype-focus-e2e.XXXXXX")
    mkdir -p "$work/run" "$work/config/retype" "$work/data"
    chmod 700 "$work" "$work/run"
    unset DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS AT_SPI_BUS
    export RETYPE_FOCUS_SESSION=1
    exec env XDG_RUNTIME_DIR="$work/run" RETYPE_FOCUS_WORK="$work" \
        dbus-run-session -- "$0" "$@"
fi

work=${RETYPE_FOCUS_WORK:?}
mkdir -p "$work/config/retype" "$work/data"
cat >"$work/config/retype/config.conf" <<'EOF'
version = 1
indicator = false
sound = false
auto-switch = true
injection = paste
EOF

a11y=$(gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
    --method org.a11y.Bus.GetAddress 2>/dev/null | sed "s/^('//; s/',)$//")
registryd=""
for candidate in /usr/libexec/at-spi2-registryd /usr/lib/at-spi2-core/at-spi2-registryd; do
    if [ -x "$candidate" ]; then registryd=$candidate; break; fi
done
registry_pid=""
if [ -n "$a11y" ] && [ -n "$registryd" ]; then
    AT_SPI_BUS_ADDRESS="$a11y" "$registryd" >/dev/null 2>&1 &
    registry_pid=$!
fi
export AT_SPI_BUS_ADDRESS="$a11y"

display=:93
while [ -e "/tmp/.X11-unix/X${display#:}" ]; do
    display=":$((${display#:} + 1))"
done
Xvfb "$display" -noreset -screen 0 1024x768x24 >"$work/xvfb.log" 2>&1 &
xvfb_pid=$!

daemon_pid=""
xterm_a=""
xterm_b=""
cleanup() {
    kill "$daemon_pid" "$xterm_a" "$xterm_b" "$xvfb_pid" ${registry_pid:-} 2>/dev/null || true
    wait 2>/dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT INT TERM

sleep 1
export DISPLAY=$display
setxkbmap -layout us,ru

env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET -u XDG_SESSION_ID \
    XDG_SESSION_TYPE=x11 \
    XDG_CONFIG_HOME="$work/config" \
    XDG_DATA_HOME="$work/data" \
    XDG_RUNTIME_DIR="$work/run" \
    "$daemon" x11 >"$work/daemon.log" 2>&1 &
daemon_pid=$!
for _ in $(seq 1 100); do
    grep -q '^ready' "$work/daemon.log" 2>/dev/null && break
    sleep 0.1
done
grep -q '^ready' "$work/daemon.log" || { cat "$work/daemon.log" >&2; exit 1; }

# Spawn windows on the same display with separate xterm titles.
xterm -title "retype-win-a" -e sh -c "stty -icanon min 1 -echo; cat > '$work/out_a'" &
xterm_a=$!
xterm -title "retype-win-b" -e sh -c "stty -icanon min 1 -echo; cat > '$work/out_b'" &
xterm_b=$!

win_a=""
win_b=""
for _ in $(seq 1 50); do
    win_a=$(xdotool search --name "retype-win-a" 2>/dev/null | head -1 || true)
    win_b=$(xdotool search --name "retype-win-b" 2>/dev/null | head -1 || true)
    [ -n "$win_a" ] && [ -n "$win_b" ] && break
    sleep 0.1
done
[ -n "$win_a" ] && [ -n "$win_b" ] || { echo "test windows missing" >&2; exit 1; }

# Focus A, type the word, hold Space down, move focus to B, release Space.
# The token belongs to window A; window B must never be touched by Retype.
xdotool windowfocus "$win_a"
sleep 0.2
"$testbed" xtype "ghbdtn" 15 >/dev/null 2>&1
sleep 0.1
xdotool keydown space
sleep 0.03
xdotool windowfocus "$win_b"
sleep 0.02
xdotool keyup space
sleep 1.2

# Window A may only contain what the user typed ("ghbdtn "), never an injected paste.
text_a=$(cat "$work/out_a" 2>/dev/null || true)
text_b=$(cat "$work/out_b" 2>/dev/null || true)
if [ "$text_b" != "" ]; then
    echo "FAILED: window B received Retype injection after focus change: [$text_b]" >&2
    exit 1
fi
if [ "$text_a" != "ghbdtn " ]; then
    echo "FAILED: window A text was unexpectedly altered: [$text_a] (wanted [ghbdtn ])" >&2
    exit 1
fi

# And normal conversion still works once focus is back in A.
xdotool windowfocus "$win_a"
sleep 0.2
"$testbed" xtype "ghbdtn " 30 >/dev/null 2>&1
sleep 1.0
text_a=$(cat "$work/out_a" 2>/dev/null || true)
case "$text_a" in
    *"привет"*) ;;
    *) echo "FAILED: conversion did not recover in window A: [$text_a]" >&2; cat "$work/daemon.log" >&2; exit 1 ;;
esac

echo "ok: focus change protected window B and conversion recovered"
