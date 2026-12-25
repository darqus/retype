#!/usr/bin/env bash
# Isolated Wayland evdev/uinput end-to-end test.
#
# The daemon captures ONLY a fake uinput test keyboard (filtered via
# RETYPE_EVDEV_DEVICES), reads its layout group from a private runtime file,
# and injects through its own virtual uinput keyboard. A consumer thread in the
# test models a non-owned compositor. The user's physical keyboards and GNOME
# session are never touched.
#
# usage: scripts/wayland-e2e.sh [daemon binary]
set -euo pipefail

repo_root=$(cd "$(dirname "$0")/.." && pwd)
cd "$repo_root"
target_dir=$(cargo metadata --format-version 1 --no-deps --manifest-path "$repo_root/Cargo.toml" |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')

# Safety guard: uinput virtual keyboards are REAL kernel input devices and are
# read by the host compositor (libinput). Running this on an interactive desktop
# types test keys into whatever window has focus. Refuse on a graphical session
# unless explicitly overridden or isolated by a udev LIBINPUT_IGNORE_DEVICE rule.
if [ "${CI:-}" != "true" ] && [ "${RETYPE_WAYLAND_E2E_ISOLATED:-}" != "1" ]; then
    if [ -n "${WAYLAND_DISPLAY:-}" ] || [ -n "${DISPLAY:-}" ] || [ "${XDG_SESSION_TYPE:-}" = "wayland" ] || [ "${XDG_SESSION_TYPE:-}" = "x11" ]; then
        echo "refusing to run uinput E2E on a graphical session: uinput devices reach the focused desktop app." >&2
        echo "Run on a headless CI runner, or set up LIBINPUT_IGNORE_DEVICE isolation first." >&2
        exit 3
    fi
fi

if [ ! -w /dev/uinput ]; then
    echo "Wayland E2E skipped: /dev/uinput is not writable by $(id -un)" >&2
    exit 0
fi

if [ $# -ge 1 ]; then
    daemon=$1
    export RETYPE_E2E_DAEMON="$daemon"
else
    cargo build -p retype-app -p retype-testbed
    daemon="$target_dir/debug/retype"
    export RETYPE_E2E_DAEMON="$daemon"
fi

# On an ephemeral CI runner, newly created uinput event nodes may default to
# root:input 0660. Keep them readable by this test user during the run only.
chmod_loop_pid=""
if [ "${CI:-}" = "true" ] && [ "$(id -u)" != "0" ]; then
    (
        while true; do
            sudo -n chmod a+rw /dev/input/event* 2>/dev/null || true
            sleep 0.1
        done
    ) &
    chmod_loop_pid=$!
fi

cleanup() {
    if [ -n "${chmod_loop_pid:-}" ]; then
        kill "$chmod_loop_pid" 2>/dev/null || true
        wait "$chmod_loop_pid" 2>/dev/null || true
    fi
}
trap cleanup EXIT

timeout 300 cargo test -p retype-testbed --test wayland_uinput_e2e -- --ignored --test-threads=1 --nocapture

# Optional seeded human-typing simulator suites (no keys reach GNOME: same
# udev + gnome-shell fd checks run before any uinput event).
# HUMAN_SIM=fast  -> 9-scenario gate; HUMAN_SIM=multi -> 100-scenario multi-word
# matrix; HUMAN_SIM=full -> 375-scenario matrix.
case "${HUMAN_SIM:-}" in
    "") ;;
    fast)
        timeout 900 cargo test -p retype-testbed --test human_sim_matrix human_sim_matrix_layout_switch_fast_gate -- --ignored --test-threads=1 --nocapture
        ;;
    multi)
        timeout 3600 cargo test -p retype-testbed --test human_sim_matrix human_sim_multi_word_matrix -- --ignored --test-threads=1 --nocapture
        ;;
    full)
        timeout 7200 cargo test -p retype-testbed --test human_sim_matrix human_sim_full_matrix -- --ignored --test-threads=1 --nocapture
        ;;
esac
