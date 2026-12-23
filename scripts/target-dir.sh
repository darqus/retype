#!/usr/bin/env bash
# Print the cargo target directory, honoring workspace/cargo configuration.
set -eu
cd "$(dirname "$0")/.."
if cargo metadata --format-version 1 --no-deps 2>/dev/null |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null; then
    exit 0
fi
echo "${CARGO_TARGET_DIR:-$PWD/target}"
