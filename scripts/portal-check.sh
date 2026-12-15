#!/usr/bin/env bash
# Run the GlobalShortcuts portal test on a private session bus.
#
# The test starts its own fake portal service, so nothing connects to the
# user's bus or to xdg-desktop-portal.
#
# usage: scripts/portal-check.sh
set -u
work=${TMPDIR:-/tmp}/opencode/portal-check
rm -rf "$work"
mkdir -p "$work"
chmod 700 "$work"

unset DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS AT_SPI_BUS
XDG_RUNTIME_DIR="$work" dbus-run-session -- \
    cargo test -p retype-wayland --lib portal -- --ignored --nocapture
