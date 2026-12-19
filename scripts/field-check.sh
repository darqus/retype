#!/usr/bin/env bash
# Run the live AT-SPI field-text test against a focused GTK entry.
#
# Starts a private session bus, accessibility bus and registry daemon, an
# Xvfb display, and a zenity entry, types into it, then reads the text back
# through the same AT-SPI path the daemon uses. Nothing touches the user's
# session.
#
# usage: scripts/field-check.sh
set -u

if [ "${1:-}" != "--inside" ]; then
    work=${TMPDIR:-/tmp}/opencode/field-check
    rm -rf "$work"
    mkdir -p "$work/run"
    chmod 700 "$work" "$work/run"
    exec env -u DISPLAY -u WAYLAND_DISPLAY -u AT_SPI_BUS_ADDRESS -u AT_SPI_BUS \
        XDG_RUNTIME_DIR="$work/run" \
        dbus-run-session -- "$0" --inside
fi

addr=$(gdbus call --session --dest org.a11y.Bus \
    --object-path /org/a11y/bus --method org.a11y.Bus.GetAddress 2>/dev/null)
a11y=$(printf "%s" "$addr" | sed "s/^('//; s/',)$//")
if [ -z "$a11y" ]; then
    echo "no accessibility bus" >&2
    exit 1
fi
registryd=""
for candidate in /usr/libexec/at-spi2-registryd /usr/lib/at-spi2-core/at-spi2-registryd; do
    if [ -x "$candidate" ]; then
        registryd=$candidate
        break
    fi
done
AT_SPI_BUS_ADDRESS=$a11y "$registryd" >/dev/null 2>&1 &
registry=$!
for _ in $(seq 1 50); do
    if gdbus introspect --address "$a11y" --dest org.a11y.atspi.Registry \
        --object-path /org/a11y/atspi/accessible/root >/dev/null 2>&1; then
        break
    fi
    sleep 0.1
done

display=:95
while [ -e "/tmp/.X11-unix/X${display#:}" ]; do
    display=":$((${display#:} + 1))"
done
Xvfb "$display" -screen 0 800x600x24 >/dev/null 2>&1 &
xvfb=$!
sleep 1
export DISPLAY=$display
[ -e "${XDG_RUNTIME_DIR:-}" ] && true

gsettings set org.gnome.desktop.interface toolkit-accessibility true 2>/dev/null
GTK_A11Y=atspi zenity --entry --title="field check" --text="type here" >/dev/null 2>&1 &
entry=$!
sleep 1
window=$(xdotool search --name "field check" | head -1)
xdotool windowmap "$window" windowfocus "$window" 2>/dev/null
for _ in $(seq 1 50); do
    xdotool windowfocus "$window" 2>/dev/null && break
    sleep 0.1
done
sleep 0.5
xdotool type --delay 50 'hello '

XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-} AT_SPI_BUS_ADDRESS=$a11y \
    timeout 300 cargo test -p retype-app --bin retype live_reads_text_from_a_gtk_entry \
    -- --ignored --nocapture
status=$?
kill "$entry" "$xvfb" "$registry" 2>/dev/null
exit $status
