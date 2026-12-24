#!/usr/bin/env bash
# Install or remove Retype for the current user on Linux.
set -euo pipefail

ACTION="${1:-install}"
BIN_DIR="${BIN_DIR:-$HOME/.local/bin}"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"

install_files() {
    local binary
    local target_dir
    target_dir=$(cargo metadata --format-version 1 --no-deps --manifest-path "$ROOT/Cargo.toml" 2>/dev/null |
        python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null ||
        echo "${CARGO_TARGET_DIR:-$ROOT/target}")
    if [ -n "${RETYPE_BINARY:-}" ]; then
        binary="$RETYPE_BINARY"
    else
        cargo build --release -p retype-app --manifest-path "$ROOT/Cargo.toml"
        binary="$target_dir/release/retype"
    fi

    install -Dm755 "$binary" "$BIN_DIR/retype"
    install -Dm644 "$ROOT/packaging/linux/retype.desktop" \
        "$DATA_DIR/applications/retype.desktop"
    # Absolute paths avoid launching a different system `retype` from PATH.
    sed -i "s|^Exec=.*|Exec=$BIN_DIR/retype|" "$DATA_DIR/applications/retype.desktop"
    install -Dm644 "$ROOT/packaging/linux/retype.svg" \
        "$DATA_DIR/icons/hicolor/scalable/apps/retype.svg"
    install -Dm644 "$ROOT/packaging/linux/retype.1" \
        "$DATA_DIR/man/man1/retype.1"
    # A supervisor unit is installed but never enabled or started here.
    local unit_dst="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/retype.service"
    install -Dm644 "$ROOT/packaging/linux/retype.service" "$unit_dst"
    if [ "$BIN_DIR" != "$HOME/.local/bin" ]; then
        sed -i "s|^ExecStart=.*|ExecStart=$BIN_DIR/retype|" "$unit_dst"
    fi

    case ":$PATH:" in
        *":$BIN_DIR:"*)
            echo "PATH already contains $BIN_DIR"
            ;;
        *)
            local rc
            case "${SHELL:-}" in
                */zsh) rc="$HOME/.zshrc" ;;
                */bash) rc="$HOME/.bashrc" ;;
                *) rc="$HOME/.profile" ;;
            esac
            if ! grep -q "# Retype PATH" "$rc" 2>/dev/null; then
                {
                    echo ""
                    echo "# Retype PATH"
                    echo "case \":\$PATH:\" in"
                    echo "  *\":$BIN_DIR:\"*) ;;"
                    echo "  *) export PATH=\"$BIN_DIR:\$PATH\" ;;"
                    echo "esac"
                } >>"$rc"
                echo "Added $BIN_DIR to PATH in $rc"
            fi
            echo "Open a new shell or run: source $rc"
            ;;
    esac

    echo "Installed: $BIN_DIR/retype"
    echo "Next: retype --diagnose"
    echo "Optional supervisor: systemctl --user daemon-reload && systemctl --user enable --now retype.service"
    echo "For Wayland input access: retype input-access request"
}

uninstall_files() {
    local unit_dir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
    systemctl --user disable --now retype.service >/dev/null 2>&1 || true
    rm -f "$unit_dir/graphical-session.target.wants/retype.service"
    rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/retype.desktop"
    rm -f "$BIN_DIR/retype"
    rm -f "$DATA_DIR/applications/retype.desktop"
    rm -f "$DATA_DIR/icons/hicolor/scalable/apps/retype.svg"
    rm -f "$DATA_DIR/man/man1/retype.1"
    rm -f "$unit_dir/retype.service"
    systemctl --user daemon-reload >/dev/null 2>&1 || true
    echo "Removed the binary, desktop entry, icon, unit, and XDG autostart entry."
    echo "Kept configuration and input-access rules."
    echo "To revoke input access: retype input-access revoke --yes"
    echo "To remove configuration: rm -rf \"${XDG_CONFIG_HOME:-$HOME/.config}/retype\""
}

case "$ACTION" in
    install) install_files ;;
    uninstall | remove) uninstall_files ;;
    *)
        echo "usage: $0 [install|uninstall]" >&2
        exit 2
        ;;
esac
