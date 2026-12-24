#!/usr/bin/env bash
# Rebuild, install, and restart the running daemon on the fresh binary.
#
# Guard for the workflow rule: never test a daemon that predates the last
# edit. The binary is installed to ~/.local/bin/retype. When the systemd user
# unit is active (or already installed in ~/.config/systemd/user), or --systemd
# is passed, the daemon is restarted under systemd supervision so a crash is
# recovered. Otherwise a running legacy daemon is restarted directly.
# With no daemon running and no --systemd, it stays stopped.
#
# usage: scripts/dev-sync.sh [--no-restart] [--systemd]
set -euo pipefail
cd "$(dirname "$0")/.."

systemd_mode=0
restart=1
for arg in "$@"; do
    case "$arg" in
        --no-restart) restart=0 ;;
        --systemd) systemd_mode=1 ;;
        *)
            echo "unknown argument: $arg" >&2
            exit 2
            ;;
    esac
done

cargo build --release -p retype-app
target_dir=$(cargo metadata --format-version 1 --no-deps |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
binary="$target_dir/release/retype"
installed="$HOME/.local/bin/retype"
install -Dm755 "$binary" "$installed"
"$binary" --version

unit_dir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
unit_file="$unit_dir/retype.service"
unit_src="packaging/linux/retype.service"

systemd_available() {
    command -v systemctl >/dev/null 2>&1 &&
        systemctl --user show-environment >/dev/null 2>&1
}

unit_present() {
    [ -f "$unit_file" ] || systemctl --user cat retype.service >/dev/null 2>&1
}

unit_active() {
    systemctl --user is-active --quiet retype.service 2>/dev/null
}

# Print PIDs whose executable is exactly one of our binaries (never regex cmdline).
daemon_pids() {
    python3 - "$installed" "$binary" <<'EOF'
import os, sys
targets = set()
for p in sys.argv[1:]:
    try:
        targets.add(os.path.realpath(p))
    except OSError:
        pass
me = os.getpid()
for name in os.listdir('/proc'):
    if not name.isdigit() or int(name) == me:
        continue
    try:
        raw = os.readlink(f'/proc/{name}/exe')
    except OSError:
        continue
    if raw.endswith(' (deleted)'):
        raw = raw[:-len(' (deleted)')]
    exe = os.path.realpath(raw)
    if exe in targets:
        print(name)
EOF
}

stop_pids() {
    local pids=("$@")
    [ "${#pids[@]}" -gt 0 ] || return 0
    kill "${pids[@]}" 2>/dev/null || true
    for _ in $(seq 1 50); do
        local alive=0
        for pid in "${pids[@]}"; do
            if [ -d "/proc/$pid" ]; then
                # A zombie is already dead; the parent/systemd reaps it.
                local state
                state=$(ps -o stat= -p "$pid" 2>/dev/null | tr -d ' ' || true)
                case "$state" in Z*|"") ;; *) alive=1 ;; esac
            fi
        done
        [ "$alive" -eq 0 ] && return 0
        sleep 0.1
    done
    kill -KILL "${pids[@]}" 2>/dev/null || true
}

verify_pid_hash() {
    local pid="$1"
    local running built
    [ -r "/proc/$pid/exe" ] || return 1
    running=$(sha256sum "/proc/$pid/exe" | cut -d' ' -f1)
    built=$(sha256sum "$binary" | cut -d' ' -f1)
    [ "$running" = "$built" ]
}

restart_under_systemd() {
    if ! systemd_available; then
        echo "systemd user session is not available" >&2
        return 1
    fi
    if [ "$unit_src" -nt "$unit_file" ] || [ ! -f "$unit_file" ]; then
        install -Dm644 "$unit_src" "$unit_file"
    fi
    systemctl --user daemon-reload

    # Stop legacy instances outside retype.service so they cannot hold the
    # instance socket when the supervised daemon starts.
    local legacy=()
    for pid in $(daemon_pids); do
        if ! grep -q 'retype\.service' "/proc/$pid/cgroup" 2>/dev/null; then
            legacy+=("$pid")
        fi
    done
    if [ "${#legacy[@]}" -gt 0 ]; then
        stop_pids "${legacy[@]}"
    fi

    # `restart` also starts an inactive unit without changing its enablement
    # (login autostart choice stays untouched).
    systemctl --user restart retype.service

    local pid=""
    for _ in $(seq 1 100); do
        if unit_active; then
            pid=$(systemctl --user show -p MainPID --value retype.service 2>/dev/null || true)
            if [ -n "$pid" ] && [ "$pid" != "0" ] && verify_pid_hash "$pid"; then
                break
            fi
        fi
        sleep 0.1
        pid=""
    done
    if [ -z "$pid" ] || ! verify_pid_hash "$pid"; then
        echo "FAILED: retype.service did not come up on $binary" >&2
        systemctl --user status retype.service --no-pager >&2 || true
        return 1
    fi
    sleep 1
    if ! unit_active || [ ! -d "/proc/$pid" ] || ! verify_pid_hash "$pid"; then
        echo "FAILED: retype.service exited right after restart" >&2
        journalctl --user -u retype.service -n 30 --no-pager >&2 || true
        return 1
    fi
    "$binary" --version
    echo "running under systemd pid=$pid, binary verified"
}

restart_direct() {
    # Collect all matching daemon processes (canonical executable path).
    local pids=()
    while IFS= read -r pid; do
        [ -n "$pid" ] && pids+=("$pid")
    done < <(daemon_pids)
    if [ "${#pids[@]}" -eq 0 ]; then
        echo "installed; no daemon running, launch it from the application panel"
        return 0
    fi
    stop_pids "${pids[@]}"

    local runtime="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
    local log_dir="${RETYPE_LOG_DIR:-$runtime/retype}"
    install -dm700 "$log_dir"
    local log="${RETYPE_LOG:-$log_dir/retype.log}"
    # Keep one previous log for diagnostics without growing logs forever.
    if [ -f "$log" ]; then
        mv -f "$log" "$log.1" 2>/dev/null || true
    fi

    local pid
    # Python opens the log with O_NOFOLLOW and 0600, avoiding shell rm/touch races.
    pid=$(python3 - "$installed" "$log" <<'EOF'
import os, subprocess, sys
binary, log_path = sys.argv[1], sys.argv[2]
flags = os.O_WRONLY | os.O_CREAT | os.O_TRUNC | getattr(os, 'O_NOFOLLOW', 0)
fd = os.open(log_path, flags, 0o600)
try:
    env = dict(os.environ)
    # Do not force RETYPE_DEBUG: raw key logging is opt-in only.
    proc = subprocess.Popen(
        [binary], stdin=subprocess.DEVNULL, stdout=fd, stderr=fd,
        start_new_session=True, env=env,
    )
    print(proc.pid)
finally:
    os.close(fd)
EOF
)
    sleep 1
    if [ ! -d "/proc/$pid" ] || ! verify_pid_hash "$pid"; then
        echo "FAILED: restarted daemon ($pid) is not running $binary" >&2
        tail -30 "$log" >&2 || true
        return 1
    fi
    "$binary" --version
    echo "running pid=$pid, binary verified, log=$log"
}

if [ "$restart" -eq 0 ]; then
    exit 0
fi

if [ "$systemd_mode" -eq 1 ]; then
    restart_under_systemd
elif systemd_available && unit_present && unit_active; then
    restart_under_systemd
elif systemd_available && unit_present; then
    # Unit is installed and a legacy daemon is running: bring it under the
    # supervisor without changing boot enablement.
    restart_under_systemd
else
    restart_direct
fi
