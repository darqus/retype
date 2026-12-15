#!/usr/bin/env bash
# Repeat the isolated X11 end-to-end run and report failures.
#
# Each run starts its own Xvfb, daemon, and test window, types a mixed
# phrase, and checks what the window received. Repeating it catches flaky
# capture, replacement, or shutdown behavior.
#
# usage: scripts/stress.sh [runs] [daemon binary] [testbed binary]
set -u
# Keep the test off the user's session and accessibility buses.
unset DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS AT_SPI_BUS
runs=${1:-10}
daemon=${2:-target/release/retype}
testbed=${3:-target/debug/retype-testbed}
log=${TMPDIR:-/tmp}/opencode/stress-run.log
mkdir -p "$(dirname "$log")"

failures=0
for run in $(seq 1 "$runs"); do
    if "$testbed" x11 --daemon "$daemon" --delay 10 'ghbdtn rfr ltkf& ' >"$log" 2>&1; then
        printf 'run %d: ok (%s)\n' "$run" "$(tail -1 "$log")"
    else
        failures=$((failures + 1))
        printf 'run %d: FAILED\n' "$run"
        tail -5 "$log"
    fi
done
echo "runs=$runs failures=$failures"
[ "$failures" -eq 0 ]
