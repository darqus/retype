#!/usr/bin/env bash
# Install or remove temporary udev isolation for Wayland uinput E2E tests.
#
# Why this exists: uinput virtual keyboards are global kernel input devices and
# a desktop compositor (libinput) reads them like real keyboards. This rule sets
# LIBINPUT_IGNORE_DEVICE=1 on ONLY test devices named "Retype E2E*", so GNOME or
# any Wayland compositor never opens them, while raw evdev readers still do.
#
# An automatic cleanup timer removes the rule after 45 minutes by default (or
# the optional [minutes] argument) even if tests or the caller crash. Removal
# on normal test completion is manual (`remove`).
#
# usage: scripts/wayland-e2e-udev.sh install [minutes] | remove
set -euo pipefail

mode=${1:-}
rule_path=/etc/udev/rules.d/69-retype-e2e-ignore.rules
timer_unit=retype-e2e-udev-cleanup

case "$mode" in
    install)
        minutes=${2:-45}
        if ! [[ "$minutes" =~ ^[0-9]+$ ]] || [ "$minutes" -lt 1 ] || [ "$minutes" -gt 240 ]; then
            echo "minutes must be an integer in 1..=240" >&2
            exit 2
        fi
        pkexec bash -c '
set -euo pipefail
cat > /etc/udev/rules.d/69-retype-e2e-ignore.rules <<EOF
# Temporary Retype E2E test isolation: never attach Retype E2E test keyboards to libinput/GNOME.
SUBSYSTEM=="input", KERNEL=="event*", ATTRS{name}=="Retype E2E*", ENV{LIBINPUT_IGNORE_DEVICE}="1", ENV{ID_INPUT}=""
EOF
chmod 644 /etc/udev/rules.d/69-retype-e2e-ignore.rules
udevadm control --reload-rules
systemd-run --unit='"$timer_unit"' --collect --on-active='"$minutes"'min --timer-property=AccuracySec=5s \
    /bin/bash -c "rm -f /etc/udev/rules.d/69-retype-e2e-ignore.rules && udevadm control --reload-rules" >/dev/null
echo "temporary udev isolation installed (auto-removes in '"$minutes"' min)"
'
        echo "Run tests with: RETYPE_WAYLAND_E2E_ISOLATED=1 scripts/wayland-e2e.sh"
        echo "Remove afterwards with: scripts/wayland-e2e-udev.sh remove"
        ;;
    remove)
        pkexec bash -c '
set -euo pipefail
systemctl stop '"$timer_unit"'.timer >/dev/null 2>&1 || true
rm -f /etc/udev/rules.d/69-retype-e2e-ignore.rules
udevadm control --reload-rules
echo "temporary udev isolation removed"
'
        ;;
    *)
        echo "usage: $0 install [minutes] | remove" >&2
        exit 2
        ;;
esac
