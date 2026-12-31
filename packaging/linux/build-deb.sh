#!/usr/bin/env bash
# Build a .deb package for this architecture.
#
# RETYPE_BINARY  use an existing binary instead of building one
# RETYPE_VERSION override the version taken from Cargo.toml
# RETYPE_ARCH    override the Debian architecture
# RETYPE_OUT     output directory (default: target/deb)
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
target_dir=$(cargo metadata --format-version 1 --no-deps --manifest-path "$ROOT/Cargo.toml" 2>/dev/null |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null ||
    echo "${CARGO_TARGET_DIR:-$ROOT/target}")
VERSION="${RETYPE_VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)}"
ARCH="${RETYPE_ARCH:-$(dpkg --print-architecture)}"
OUT="${RETYPE_OUT:-$target_dir/deb}"
STAGE="$OUT/retype_${VERSION}_${ARCH}"

if [ -n "${RETYPE_BINARY:-}" ]; then
    binary="$RETYPE_BINARY"
else
    cargo build --release -p retype-app --manifest-path "$ROOT/Cargo.toml"
    binary="$target_dir/release/retype"
fi

# Refuse a mismatched or non-ELF binary before packaging it under $ARCH.
expected_machine=""
case "$ARCH" in
    amd64) expected_machine="X86-64" ;;
    arm64) expected_machine="AArch64" ;;
    armhf|armel) expected_machine="ARM" ;;
    i386) expected_machine="Intel 80386" ;;
esac
if [ -n "$expected_machine" ] && command -v readelf >/dev/null 2>&1; then
    machine=$(readelf -h "$binary" 2>/dev/null | sed -n 's/^ *Machine: *//p')
    case "$machine" in
        *"$expected_machine"*) ;;
        *)
            echo "refusing to package: $binary machine '$machine' does not match $ARCH ($expected_machine)" >&2
            exit 1
            ;;
    esac
fi

rm -rf "$STAGE"
install -Dm755 "$binary" "$STAGE/usr/bin/retype"
install -Dm644 "$ROOT/packaging/linux/retype.desktop" \
    "$STAGE/usr/share/applications/retype.desktop"
sed -i 's|^Exec=.*|Exec=/usr/bin/retype|' "$STAGE/usr/share/applications/retype.desktop"
install -Dm644 "$ROOT/packaging/linux/retype.svg" \
    "$STAGE/usr/share/icons/hicolor/scalable/apps/retype.svg"
install -d "$STAGE/usr/share/man/man1"
gzip -9nc "$ROOT/packaging/linux/retype.1" >"$STAGE/usr/share/man/man1/retype.1.gz"
chmod 644 "$STAGE/usr/share/man/man1/retype.1.gz"
# The package installs the binary in /usr/bin, not the user's home.
sed 's|^ExecStart=.*|ExecStart=/usr/bin/retype|' \
    "$ROOT/packaging/linux/retype.service" \
    | install -Dm644 /dev/stdin "$STAGE/usr/lib/systemd/user/retype.service"

mkdir -p "$STAGE/DEBIAN"
cat >"$STAGE/DEBIAN/control" <<EOF
Package: retype
Version: $VERSION
Section: utils
Priority: optional
Architecture: $ARCH
Maintainer: Retype maintainers <retype@example.invalid>
Depends: libc6, libgcc-s1, curl
Description: keyboard layout switcher
 Fixes words typed in the wrong layout and switches the keyboard layout.
 Works on X11, and on Wayland through explicit evdev/uinput input access.
EOF

dpkg-deb --build --root-owner-group "$STAGE" "$OUT/retype_${VERSION}_${ARCH}.deb"
echo "built: $OUT/retype_${VERSION}_${ARCH}.deb"
