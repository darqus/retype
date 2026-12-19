#!/usr/bin/env bash
# Open the settings window on a private Xvfb display, screenshot it, close it.
set -u
# Keep the test off the user's session and accessibility buses.
unset DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS AT_SPI_BUS
display=:97
while [ -e "/tmp/.X11-unix/X${display#:}" ]; do
    display=":$((${display#:} + 1))"
done
export DISPLAY=$display
log=/tmp/opencode/settings-smoke.log

Xvfb "$display" -screen 0 1280x800x24 >/dev/null 2>&1 &
xvfb=$!
sleep 1

env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET \
    RETYPE_SETTINGS_DIRECT=1 \
    XDG_SESSION_TYPE=x11 GDK_BACKEND=x11 \
    LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe \
    "$1" --settings >"$log" 2>&1 &
settings=$!
sleep 3

wid=$(xdotool search --name "Retype Settings" 2>/dev/null | head -1)
echo "settings window: ${wid:-none}"
if [ -n "${wid:-}" ]; then
    import -window "$wid" /tmp/opencode/settings.png 2>/dev/null \
        && echo "screenshot: /tmp/opencode/settings.png"
    xdotool key --window "$wid" Escape
fi
sleep 1
kill "$settings" "$xvfb" 2>/dev/null
wait 2>/dev/null
echo "--- program output:"
cat "$log"
