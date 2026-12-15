#!/usr/bin/env bash
# Run the AT-SPI integration test on a private session and accessibility bus.
#
# Nothing touches the user's bus: the whole check runs inside dbus-run-session
# with a private XDG_RUNTIME_DIR, and the registry daemon is started by hand
# because the private bus has no systemd to activate it.
#
# usage: scripts/atspi-check.sh
set -u
work=${TMPDIR:-/tmp}/opencode/atspi-check
rm -rf "$work"
mkdir -p "$work"
chmod 700 "$work"

env -u AT_SPI_BUS_ADDRESS -u AT_SPI_BUS \
    XDG_RUNTIME_DIR="$work" \
    dbus-run-session -- bash -c '
    set -u
    addr=$(gdbus call --session --dest org.a11y.Bus \
        --object-path /org/a11y/bus --method org.a11y.Bus.GetAddress 2>/dev/null)
    a11y=$(printf "%s" "$addr" | sed "s/^('"'"'//; s/'"'"',)$//")
    if [ -z "$a11y" ]; then
        echo "no accessibility bus" >&2
        exit 1
    fi
    echo "accessibility bus: $a11y"
    AT_SPI_BUS_ADDRESS=$a11y /usr/libexec/at-spi2-registryd >/dev/null 2>&1 &
    registry=$!
    sleep 0.5
    cargo test -p retype-linux --lib atspi_indicator -- --ignored --nocapture
    status=$?
    kill $registry 2>/dev/null
    exit $status
'
