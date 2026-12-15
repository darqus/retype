#!/usr/bin/env bash
# Run the logind lock-state test on a private bus.
#
# The test exports a fake org.freedesktop.login1 session and emits a
# LockedHint property change, so nothing touches the user's system bus or
# logind.
#
# usage: scripts/lock-check.sh
set -u
work=${TMPDIR:-/tmp}/opencode/lock-check
rm -rf "$work"
mkdir -p "$work"
chmod 700 "$work"

unset DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS AT_SPI_BUS
XDG_RUNTIME_DIR="$work" dbus-run-session -- bash -c '
    # The test resolves the "system" bus from this variable.
    DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS \
        cargo test -p retype-app -- --ignored locked_hint
'
