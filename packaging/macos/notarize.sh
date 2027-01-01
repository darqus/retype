#!/usr/bin/env bash
# Notarize a macOS app bundle or DMG and staple the ticket.
#
# Usage: packaging/macos/notarize.sh <Retype.app | Retype-*.dmg>
#
# Credentials (one of):
#   RETYPE_NOTARY_KEYCHAIN_PROFILE
#   RETYPE_NOTARY_APPLE_ID + RETYPE_NOTARY_TEAM_ID + RETYPE_NOTARY_PASSWORD
set -euo pipefail

if [ "$#" -ne 1 ]; then
    echo "usage: $0 <Retype.app | Retype-*.dmg>" >&2
    exit 2
fi
target="$1"
if [ ! -e "$target" ]; then
    echo "missing notarization target: $target" >&2
    exit 1
fi

tmp_dir=""
submit="$target"
if [ -d "$target" ]; then
    tmp_dir="$(mktemp -d)"
    trap 'rm -rf "$tmp_dir"' EXIT
    submit="$tmp_dir/$(basename "$target").zip"
    ditto -c -k --keepParent "$target" "$submit"
fi

args=(xcrun notarytool submit "$submit" --wait)
if [ -n "${RETYPE_NOTARY_KEYCHAIN_PROFILE:-}" ]; then
    args+=(--keychain-profile "$RETYPE_NOTARY_KEYCHAIN_PROFILE")
else
    : "${RETYPE_NOTARY_APPLE_ID:?set RETYPE_NOTARY_KEYCHAIN_PROFILE or RETYPE_NOTARY_APPLE_ID}"
    : "${RETYPE_NOTARY_TEAM_ID:?set RETYPE_NOTARY_TEAM_ID}"
    : "${RETYPE_NOTARY_PASSWORD:?set RETYPE_NOTARY_PASSWORD}"
    args+=(
        --apple-id "$RETYPE_NOTARY_APPLE_ID"
        --team-id "$RETYPE_NOTARY_TEAM_ID"
        --password "$RETYPE_NOTARY_PASSWORD"
    )
fi
"${args[@]}"

if [ -d "$target" ] || [[ "$target" == *.dmg ]]; then
    xcrun stapler staple "$target"
    xcrun stapler validate "$target"
fi
