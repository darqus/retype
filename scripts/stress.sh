#!/usr/bin/env bash
# Repeat the isolated X11 end-to-end run and report failures.
#
# Each run starts its own Xvfb, daemon, and test window, types a mixed
# phrase, and checks what the window received. Repeating it catches flaky
# capture, replacement, or shutdown behavior.
#
# The daemon needs a secure-input answer, so the runs happen inside a private
# session and accessibility bus (never the user's), and the received text is
# checked: an exit status alone would also pass when every replacement was
# refused.
#
# usage: scripts/stress.sh [runs] [daemon binary] [testbed binary]
set -u

work=${TMPDIR:-/tmp}/opencode/stress
if [ -z "${RETYPE_STRESS_SESSION:-}" ]; then
    rm -rf "$work"
    mkdir -p "$work/run"
    chmod 700 "$work" "$work/run"
    unset DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS AT_SPI_BUS
    export RETYPE_STRESS_SESSION=1
    exec env XDG_RUNTIME_DIR="$work/run" dbus-run-session -- "$0" "$@"
fi

# The registry daemon must run by hand: the private bus has no systemd.
a11y=$(gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
    --method org.a11y.Bus.GetAddress 2>/dev/null | sed "s/^('//; s/',)$//")
registryd=""
for candidate in /usr/libexec/at-spi2-registryd /usr/lib/at-spi2-core/at-spi2-registryd; do
    if [ -x "$candidate" ]; then
        registryd=$candidate
        break
    fi
done
registry_pid=""
if [ -n "$a11y" ] && [ -n "$registryd" ]; then
    AT_SPI_BUS_ADDRESS="$a11y" "$registryd" >/dev/null 2>&1 &
    registry_pid=$!
    export AT_SPI_BUS_ADDRESS="$a11y"
fi
trap '[ -n "$registry_pid" ] && kill "$registry_pid" 2>/dev/null' EXIT

runs=${1:-10}
repo_root=$(cd "$(dirname "$0")/.." && pwd)
target_dir=$(cargo metadata --format-version 1 --no-deps --manifest-path "$repo_root/Cargo.toml" 2>/dev/null |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null ||
    echo "${CARGO_TARGET_DIR:-$repo_root/target}")
daemon=${2:-$target_dir/release/retype}
testbed=${3:-$target_dir/debug/retype-testbed}
expected='привет как дела? '
log=$work/stress-run.log

failures=0
for run in $(seq 1 "$runs"); do
    "$testbed" x11 --daemon "$daemon" --delay 10 'ghbdtn rfr ltkf& ' >"$log" 2>&1
    received=$(sed -n 's/^received: //p' "$log" | tail -1)
    if [ "$received" = "$expected" ]; then
        printf 'run %d: ok (%s)\n' "$run" "$received"
    else
        failures=$((failures + 1))
        printf 'run %d: FAILED (wanted [%s], got [%s])\n' "$run" "$expected" "$received"
        tail -5 "$log"
    fi
done
echo "runs=$runs failures=$failures"
[ "$failures" -eq 0 ]
