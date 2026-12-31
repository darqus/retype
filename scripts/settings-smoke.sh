#!/usr/bin/env bash
# Open the settings window on a private Xvfb display with an isolated config,
# close it with Escape, and require a clean exit (non-zero on any failure).
set -euo pipefail
umask 077

binary=${1:-}
if [ -z "$binary" ] || [ ! -x "$binary" ]; then
    echo "usage: $0 <retype binary>" >&2
    exit 2
fi

work=$(mktemp -d "${TMPDIR:-/tmp}/retype-settings-smoke.XXXXXX")
chmod 700 "$work"
mkdir -p "$work/run" "$work/home" "$work/config/retype" "$work/data"
chmod 700 "$work/run"

display=:97
while [ -e "/tmp/.X11-unix/X${display#:}" ]; do
    display=":$((${display#:} + 1))"
done

xvfb_pid=""
settings_pid=""
cleanup() {
    [ -n "$settings_pid" ] && kill "$settings_pid" 2>/dev/null || true
    [ -n "$xvfb_pid" ] && kill "$xvfb_pid" 2>/dev/null || true
    [ -n "$settings_pid" ] && wait "$settings_pid" 2>/dev/null || true
    [ -n "$xvfb_pid" ] && wait "$xvfb_pid" 2>/dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT INT TERM

Xvfb "$display" -screen 0 1280x800x24 >"$work/xvfb.log" 2>&1 &
xvfb_pid=$!
for _ in $(seq 1 50); do
    DISPLAY="$display" xdotool getdisplaygeometry >/dev/null 2>&1 && break
    sleep 0.1
done
export DISPLAY=$display

env -u DBUS_SESSION_BUS_ADDRESS -u AT_SPI_BUS_ADDRESS -u AT_SPI_BUS     -u WAYLAND_DISPLAY -u WAYLAND_SOCKET -u XDG_SESSION_ID     HOME="$work/home" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data"     XDG_CACHE_HOME="$work/cache" XDG_RUNTIME_DIR="$work/run"     RETYPE_SETTINGS_DIRECT=1 RETYPE_SETTINGS_SECTION=General     XDG_SESSION_TYPE=x11 GDK_BACKEND=x11     LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe     "$binary" --settings --config "$work/config/retype/config.conf" >"$work/settings.log" 2>&1 &
settings_pid=$!

wid=""
for _ in $(seq 1 60); do
    if ! kill -0 "$settings_pid" 2>/dev/null; then
        echo "FAIL: settings process exited early" >&2
        cat "$work/settings.log" >&2
        exit 1
    fi
    wid=$(xdotool search --name "Retype Settings" 2>/dev/null | head -1 || true)
    [ -n "$wid" ] && break
    sleep 0.2
done
if [ -z "$wid" ]; then
    echo "FAIL: settings window never appeared" >&2
    cat "$work/settings.log" >&2
    exit 1
fi

# Focus the window and send XTEST Escape: XSendEvent (`--window`) is ignored
# by winit/egui here, and bare Xvfb has no WM to give input focus.
# CI runners can be slow to map/focus the window, so retry the key delivery.
for attempt in $(seq 1 5); do
    xdotool windowactivate --sync "$wid" >/dev/null 2>&1 || true
    xdotool windowfocus "$wid" >/dev/null 2>&1 || true
    sleep 0.2
    xdotool key --clearmodifiers Escape >/dev/null 2>&1 || true
    for _ in $(seq 1 20); do
        kill -0 "$settings_pid" 2>/dev/null || break 2
        sleep 0.1
    done
done
if kill -0 "$settings_pid" 2>/dev/null; then
    echo "FAIL: settings window did not close on Escape" >&2
    echo "--- settings log ---" >&2
    cat "$work/settings.log" >&2 || true
    echo "--- xwininfo ---" >&2
    xwininfo -id "$wid" >&2 || true
    exit 1
fi
wait "$settings_pid" || { cat "$work/settings.log" >&2; exit 1; }
settings_pid=""
echo "ok: settings window opened and closed cleanly"
