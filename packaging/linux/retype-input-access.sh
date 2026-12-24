#!/usr/bin/env bash
# Grant or revoke the input access Retype needs on Wayland.
set -euo pipefail

# Must sort before 71-seat.rules and 73-seat-late.rules, which assign the
# device to a seat and apply the uaccess ACL.
RULE_PATH="/etc/udev/rules.d/70-retype-input.rules"
LEGACY_RULE_PATH="/etc/udev/rules.d/99-retype-input.rules"
TMP_RULE=""
trap 'if [ -n "$TMP_RULE" ]; then rm -f "$TMP_RULE"; fi' EXIT

usage() {
    cat <<'EOF'
Usage: retype-input-access.sh [install|uninstall|status] [--yes] [--dry-run]

  install    Grant the active user access to input devices and /dev/uinput
             (uses polkit, or root when already root).
  uninstall  Remove the rule and revoke the access.
  status     Show the current access state (default).

Options:
  --yes      Do not ask for confirmation.
  --dry-run  Print what would run and change nothing.

The rule grants keylogger-level access to the logged-in user. Remove it with
`uninstall` when you stop using Retype.
EOF
}

MODE="${1:-status}"
if [ "$#" -gt 0 ]; then
    shift
fi

ASSUME_YES=0
DRY_RUN=0
for arg in "$@"; do
    case "$arg" in
        --yes | -y) ASSUME_YES=1 ;;
        --dry-run) DRY_RUN=1 ;;
        -h | --help) usage; exit 0 ;;
        *)
            echo "unknown option: $arg" >&2
            usage
            exit 2
            ;;
    esac
done

input_state() {
    local state="missing"
    for dev in /dev/input/event*; do
        [ -e "$dev" ] || continue
        if [ -r "$dev" ]; then
            echo ok
            return
        fi
        state="permission denied"
    done
    echo "$state"
}

uinput_state() {
    if [ -w /dev/uinput ]; then
        echo ok
    elif [ -e /dev/uinput ]; then
        echo "permission denied"
    else
        echo missing
    fi
}

status() {
    local input uinput
    input="$(input_state)"
    uinput="$(uinput_state)"
    printf 'input devices: %s\n' "$input"
    printf 'uinput: %s\n' "$uinput"
    if [ "$input" = ok ] && [ "$uinput" = ok ]; then
        echo "wayland input access: available"
    else
        echo "wayland input access: unavailable"
        echo "Without it Retype cannot capture keys or inject text in native Wayland apps."
        echo "X11/XWayland clients still work through the X11 backend."
        echo "Run: $0 install"
        return 1
    fi
}

confirm() {
    if [ "$ASSUME_YES" -eq 1 ]; then
        return 0
    fi
    local answer
    read -r -p "$1 [y/N] " answer || return 1
    case "$answer" in
        y | Y | yes | YES) return 0 ;;
        *) return 1 ;;
    esac
}

run_root() {
    local command="$1"
    if [ "$DRY_RUN" -eq 1 ]; then
        echo "would run: $command"
        return 0
    fi
    if [ "$(id -u)" -eq 0 ]; then
        sh -c "$command"
        return
    fi
    if ! command -v pkexec >/dev/null 2>&1; then
        echo "pkexec is not available; run this as root:" >&2
        echo "  $command" >&2
        return 1
    fi
    pkexec sh -c "$command"
}

require_tools() {
    if [ "$DRY_RUN" -eq 0 ] && ! command -v udevadm >/dev/null 2>&1; then
        echo "udevadm is required" >&2
        exit 1
    fi
}

install_rule() {
    TMP_RULE="$(mktemp)"
    cat >"$TMP_RULE" <<'RULE'
# Retype: allow the active seat user to read input devices and write uinput.
# Installed by retype-input-access.sh. Remove this file to revoke.
KERNEL=="uinput", SUBSYSTEM=="misc", MODE="0660", TAG+="uaccess"
SUBSYSTEM=="input", KERNEL=="event*", TAG+="uaccess"
RULE
    if ! confirm "Grant keylogger-level input access to your user?"; then
        echo "cancelled"
        return 0
    fi
    require_tools
    run_root "rm -f '$LEGACY_RULE_PATH' && install -m 0644 '$TMP_RULE' '$RULE_PATH' && udevadm control --reload-rules && udevadm trigger"
    if [ "$DRY_RUN" -eq 1 ]; then
        echo "dry run; nothing changed"
    else
        echo "installed: $RULE_PATH"
        echo "Access applies to the active session; re-login if it is still denied."
    fi
}

uninstall_rule() {
    if ! confirm "Remove the Retype udev rule and revoke input access?"; then
        echo "cancelled"
        return 0
    fi
    require_tools
    run_root "rm -f '$RULE_PATH' '$LEGACY_RULE_PATH' && udevadm control --reload-rules && udevadm trigger"
    if command -v setfacl >/dev/null 2>&1; then
        run_root "setfacl -b /dev/uinput /dev/input/event* 2>/dev/null || true"
    else
        echo "note: setfacl not found; existing device ACLs are left for udev/re-login to reset"
    fi
    if [ "$DRY_RUN" -eq 1 ]; then
        echo "dry run; nothing changed"
    else
        echo "removed: $RULE_PATH"
    fi
}

case "$MODE" in
    status) status ;;
    install) install_rule ;;
    uninstall | revoke) uninstall_rule ;;
    -h | --help | help) usage ;;
    *)
        echo "unknown command: $MODE" >&2
        usage
        exit 2
        ;;
esac
