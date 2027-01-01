#!/usr/bin/env bash
# Build and sign Retype.app. Run on macOS.
#
# Environment:
#   RETYPE_UNIVERSAL=auto|0|1   build a universal arm64+x86_64 binary when 1
#                                 (auto builds universal when both targets are installed)
#   RETYPE_CODESIGN_IDENTITY    Developer ID identity; unset or "-" uses an ad-hoc signature
#   RETYPE_VERSION               override the version from Cargo.toml
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
app="$root/dist/Retype.app"
target_dir=$(cargo metadata --format-version 1 --no-deps --manifest-path "$root/Cargo.toml" 2>/dev/null |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null ||
    echo "${CARGO_TARGET_DIR:-$root/target}")
VERSION="${RETYPE_VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)}"
universal="${RETYPE_UNIVERSAL:-auto}"
build_both=0

if [ "$universal" = "1" ] || [ "$universal" = "true" ]; then
    build_both=1
elif [ "$universal" = "auto" ]; then
    installed="$(rustup target list --installed 2>/dev/null || true)"
    if printf '%s\n' "$installed" | grep -qx 'aarch64-apple-darwin' &&
        printf '%s\n' "$installed" | grep -qx 'x86_64-apple-darwin'; then
        build_both=1
    fi
fi

binary=""
if [ "$build_both" = "1" ]; then
    for target in aarch64-apple-darwin x86_64-apple-darwin; do
        rustup target list --installed 2>/dev/null | grep -qx "$target" || {
            echo "error: missing Rust target $target (run: rustup target add $target)" >&2
            exit 1
        }
        cargo build --release -p retype-app-macos --target "$target" --manifest-path "$root/Cargo.toml"
    done
    command -v lipo >/dev/null 2>&1 || {
        echo "error: lipo is required for a universal build (install Xcode command line tools)" >&2
        exit 1
    }
    mkdir -p "$target_dir/release"
    binary="$target_dir/release/retype-mac-universal"
    lipo -create \
        "$target_dir/aarch64-apple-darwin/release/retype-mac" \
        "$target_dir/x86_64-apple-darwin/release/retype-mac" \
        -output "$binary"
else
    cargo build --release -p retype-app-macos --manifest-path "$root/Cargo.toml"
    binary="$target_dir/release/retype-mac"
fi

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary" "$app/Contents/MacOS/retype-mac"
cp "$root/packaging/macos/Info.plist" "$app/Contents/Info.plist"
cp "$root/packaging/macos/retype.icns" "$app/Contents/Resources/retype.icns"
PlistBuddy="/usr/libexec/PlistBuddy"
if [ -x "$PlistBuddy" ]; then
    "$PlistBuddy" -c "Set :CFBundleShortVersionString $VERSION" "$app/Contents/Info.plist"
    "$PlistBuddy" -c "Set :CFBundleVersion $VERSION" "$app/Contents/Info.plist"
fi
chmod +x "$app/Contents/MacOS/retype-mac"

identity="${RETYPE_CODESIGN_IDENTITY:-}"
if command -v codesign >/dev/null 2>&1; then
    if [ -n "$identity" ] && [ "$identity" != "-" ]; then
        codesign --force --options runtime --timestamp --sign "$identity" "$app"
        codesign --verify --deep --strict --verbose=2 "$app"
    else
        codesign --force --deep --sign - "$app"
    fi
fi

echo "$app"
