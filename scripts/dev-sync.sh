#!/usr/bin/env bash
# Rebuild the release binary and restart the running daemon on it.
#
# Guard for the workflow rule: never test a daemon that predates the last
# edit. Verifies by hash that the process runs the just-built binary.
#
# usage: scripts/dev-sync.sh [--no-restart]
set -eu
cd "$(dirname "$0")/.."

cargo build --release -p retype-app
binary=target/release/retype
log=${RETYPE_LOG:-/tmp/opencode/retype-live.log}

if [ "${1:-}" = "--no-restart" ]; then
    "$binary" version
    exit 0
fi

pid=$(pgrep -f "$HOME/.local/bin/retype" | head -1 || true)
if [ -n "${pid:-}" ]; then
    kill "$pid"
    for _ in $(seq 1 50); do
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.1
    done
fi

rm -f "$log"
setsid nohup env RETYPE_DEBUG=1 "$HOME/.local/bin/retype" >>"$log" 2>&1 < /dev/null &
sleep 2
pid=$(pgrep -f "$HOME/.local/bin/retype" | head -1)
running=$(sha256sum "/proc/$pid/exe" | cut -d' ' -f1)
built=$(sha256sum "$binary" | cut -d' ' -f1)
if [ "$running" != "$built" ]; then
    echo "FAILED: the running daemon ($pid) is not $binary" >&2
    exit 1
fi
"$binary" version
echo "running pid=$pid, binary verified"
