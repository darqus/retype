#!/usr/bin/env bash
# Verify snippet expansion end-to-end in an isolated X11 session.
#
# usage: scripts/snippet-e2e.sh [daemon binary]
set -u

repo_root=$(cd "$(dirname "$0")/.." && pwd)
target_dir=$(cargo metadata --format-version 1 --no-deps --manifest-path "$repo_root/Cargo.toml" 2>/dev/null |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null ||
    echo "${CARGO_TARGET_DIR:-$repo_root/target}")
daemon=${1:-$target_dir/release/retype}

work=${TMPDIR:-/tmp}/opencode/snippet-e2e
if [ -z "${RETYPE_SNIPPET_SESSION:-}" ]; then
    rm -rf "$work"
    mkdir -p "$work/run" "$work/config/retype"
    chmod 700 "$work" "$work/run" "$work/config"
    unset DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS AT_SPI_BUS
    export RETYPE_SNIPPET_SESSION=1
    exec env XDG_RUNTIME_DIR="$work/run" dbus-run-session -- "$0" "$@"
fi

mkdir -p "$work/config/retype" "$work/data"
a11y=$(gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
    --method org.a11y.Bus.GetAddress 2>/dev/null | sed "s/^('//; s/',)$//")
registryd=""
for candidate in /usr/libexec/at-spi2-registryd \
    /usr/lib/at-spi2-core/at-spi2-registryd; do
    if [ -x "$candidate" ]; then
        registryd=$candidate
        break
    fi
done
registry_pid=""
if [ -n "$a11y" ] && [ -n "$registryd" ]; then
    AT_SPI_BUS_ADDRESS="$a11y" "$registryd" >/dev/null 2>&1 &
    registry_pid=$!
fi

cat >"$work/config/retype/config.conf" <<'EOF'
auto-switch = true
sound = false
indicator = false
snippet = btw => by the way
EOF

display=:90
while [ -e "/tmp/.X11-unix/X${display#:}" ]; do
    display=":$((${display#:} + 1))"
done
if DISPLAY=$display xdotool getdisplaygeometry >/dev/null 2>&1; then
    echo "refusing to run: display $display is already in use" >&2
    exit 1
fi
Xvfb "$display" -noreset -screen 0 1024x768x24 >"$work/xvfb.log" 2>&1 &
xvfb=$!
sleep 1
export DISPLAY=$display
if ! xdotool getdisplaygeometry >/dev/null 2>&1; then
    echo "refusing to run: no X server on $display" >&2
    exit 1
fi

cleanup() {
    kill "$daemon_pid" "$xterm_pid" "$xvfb" ${registry_pid:-} 2>/dev/null
    wait 2>/dev/null
}
trap cleanup EXIT INT TERM

setxkbmap -layout us,ru
: >"$work/received.txt"
xterm -title "snippet target" \
    -xrm "XTerm*VT100*translations: #override Ctrl Shift <Key>V: insert-selection(CLIPBOARD)" \
    -e sh -c "cat > '$work/received.txt'" &
xterm_pid=$!
sleep 1
window=$(xdotool search --name "snippet target" | head -1)
xdotool windowmap "$window"
for _ in $(seq 1 50); do
    if xdotool windowfocus "$window" 2>/dev/null; then
        break
    fi
    sleep 0.1
done

env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET -u XDG_SESSION_ID \
    XDG_SESSION_TYPE=x11 \
    XDG_CONFIG_HOME="$work/config" \
    XDG_DATA_HOME="$work/data" \
    XDG_RUNTIME_DIR="$work/run" \
    "$daemon" x11 >"$work/daemon.log" 2>&1 &
daemon_pid=$!
# Keys typed before the daemon selects raw key events are never delivered.
for _ in $(seq 1 100); do
    grep -q '^ready' "$work/daemon.log" 2>/dev/null && break
    sleep 0.1
done

xdotool type --delay 30 'btw '
# Let the deferred expansion settle: on X11 a pending replacement is
# discarded when Enter arrives first, because the key cannot be suppressed.
sleep 0.3
# xterm's `cat` is line-buffered; send Enter to flush the captured text.
xdotool key Return
sleep 1

received=$(tr -d '\n' <"$work/received.txt")
echo "received: [$received]"
if [ "$received" != "by the way " ]; then
    echo "FAILED: expected [by the way ], got [$received]" >&2
    tail -10 "$work/daemon.log"
    exit 1
fi

if ! kill -0 "$daemon_pid" 2>/dev/null; then
    echo "FAILED: the daemon exited" >&2
    exit 1
fi
if grep -q "panicked" "$work/daemon.log"; then
    echo "FAILED: the daemon panicked" >&2
    exit 1
fi
echo "ok"
