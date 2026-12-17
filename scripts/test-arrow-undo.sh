#!/usr/bin/env bash
# Verify that pressing an arrow immediately after an automatic switch
# reverts the conversion in an isolated X11 session.
set -u
work=${TMPDIR:-/tmp}/opencode/arrow-undo-test
seconds=${1:-30}
daemon=${2:-target/release/retype}

if [ -z "${RETYPE_ARROW_UNDO_SESSION:-}" ]; then
    rm -rf "$work"
    mkdir -p "$work/run"
    chmod 700 "$work" "$work/run"
    unset DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS AT_SPI_BUS
    export RETYPE_ARROW_UNDO_SESSION=1
    exec env XDG_RUNTIME_DIR="$work/run" dbus-run-session -- "$0" "$@"
fi

mkdir -p "$work/config/retype" "$work/data"
a11y=$(gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
    --method org.a11y.Bus.GetAddress 2>/dev/null | sed "s/^('//; s/',)$//")
registryd=""
for candidate in /usr/libexec/at-spi2-registryd /usr/lib/at-spi2-core/at-spi2-registryd; do
    [ -x "$candidate" ] && { registryd=$candidate; break; }
done
registry_pid=""
if [ -n "$a11y" ] && [ -n "$registryd" ]; then
    AT_SPI_BUS_ADDRESS="$a11y" "$registryd" >/dev/null 2>&1 &
    registry_pid=$!
fi

printf 'indicator = false\nsound = false\nauto-switch = true\n' \
    >"$work/config/retype/config.conf"

display=:90
while [ -e "/tmp/.X11-unix/X${display#:}" ]; do
    display=":$((${display#:} + 1))"
done
Xvfb "$display" -noreset -screen 0 1024x768x24 >"$work/xvfb.log" 2>&1 &
xvfb=$!
sleep 1
export DISPLAY=$display

setxkbmap -layout us,ru
env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET \
    XDG_SESSION_TYPE=x11 \
    XDG_CONFIG_HOME="$work/config" \
    XDG_DATA_HOME="$work/data" \
    XDG_RUNTIME_DIR="$work/run" \
    "$daemon" x11 >"$work/daemon.log" 2>&1 &
daemon_pid=$!
sleep 2

xterm -title "arrow undo target" -e sh -c "cat > '$work/typed.txt'" &
xterm_pid=$!
sleep 1
window=$(xdotool search --name "arrow undo target" | head -1)
xdotool windowmap "$window"
for _ in $(seq 1 50); do
    xdotool windowfocus "$window" 2>/dev/null && break
    sleep 0.1
done

cleanup() {
    kill "$daemon_pid" "$xterm_pid" "$xvfb" ${registry_pid:-} 2>/dev/null
    wait 2>/dev/null
}
trap cleanup EXIT INT TERM

# Type a word that will be auto-switched, then press Left to undo.
xdotool type --delay 80 "ghbdtn "
sleep 0.3
xdotool key Left
sleep 0.3
xdotool key Return
sleep 0.5

result=$(cat "$work/typed.txt" 2>/dev/null || true)
if [ "$result" = "ghbdtn " ]; then
    echo "ok: arrow reverted the switch"
    exit 0
else
    echo "FAILED: expected 'ghbdtn ', got '${result}'"
    echo "--- daemon log ---"
    tail -20 "$work/daemon.log"
    exit 1
fi
