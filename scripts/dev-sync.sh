#!/usr/bin/env bash
# Rebuild, install, and restart the running daemon on the fresh binary.
#
# Guard for the workflow rule: never test a daemon that predates the last
# edit. The binary is installed to ~/.local/bin/retype (the desktop entry
# runs `retype`), and a running daemon is restarted on it and verified by
# hash. With no daemon running, it stays stopped so the application panel can
# launch it.
#
# usage: scripts/dev-sync.sh [--no-restart]
set -eu
cd "$(dirname "$0")/.."

cargo build --release -p retype-app
target_dir=$(cargo metadata --format-version 1 --no-deps |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
binary="$target_dir/release/retype"
installed="$HOME/.local/bin/retype"
install -Dm755 "$binary" "$installed"
"$binary" --version

if [ "${1:-}" = "--no-restart" ]; then
    exit 0
fi

pid=$(pgrep -f "$installed" | head -1 || true)
if [ -z "${pid:-}" ]; then
    echo "installed; no daemon running, launch it from the application panel"
    exit 0
fi
kill "$pid"
for _ in $(seq 1 50); do
    kill -0 "$pid" 2>/dev/null || break
    sleep 0.1
done

log=${RETYPE_LOG:-/tmp/opencode/retype-live.log}
rm -f "$log"
# Debug logs contain raw keycodes, which are sensitive; keep them user-only.
(umask 077; touch "$log")
setsid nohup env RETYPE_DEBUG=1 "$installed" >>"$log" 2>&1 < /dev/null &
sleep 2
pid=$(pgrep -f "$installed" | head -1)
running=$(sha256sum "/proc/$pid/exe" | cut -d' ' -f1)
built=$(sha256sum "$binary" | cut -d' ' -f1)
if [ "$running" != "$built" ]; then
    echo "FAILED: the running daemon ($pid) is not $binary" >&2
    exit 1
fi
"$binary" --version
echo "running pid=$pid, binary verified"
