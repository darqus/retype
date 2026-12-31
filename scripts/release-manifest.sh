#!/usr/bin/env bash
# Write and sign an update manifest for a release artifact.
#
# usage: scripts/release-manifest.sh <platform-arch> <version> <url> <file> <key-file> <output> <retype-binary>
#
# platform-arch  update target name, e.g. linux-x86_64 or windows-x86_64
# version          release version without a leading `v`, e.g. 0.1.0
# url              download URL of <file> (or a local path)
# file             the built package whose SHA-256 goes into the manifest
# key-file         private Ed25519 key produced by `retype update keygen`
# output           manifest path, conventionally update-<platform-arch>.txt
# retype-binary   binary of this release, used for `update sign`
set -euo pipefail

if [ "$#" -ne 7 ]; then
    echo "usage: $0 <platform-arch> <version> <url> <file> <key-file> <output> <retype-binary>" >&2
    exit 2
fi

platform="$1"
version="$2"
url="$3"
file="$4"
key_file="$5"
output="$6"
retype_bin="$7"

for f in "$file" "$key_file" "$retype_bin"; do
    if [ ! -e "$f" ]; then
        echo "missing file: $f" >&2
        exit 1
    fi
done

file_sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    elif command -v openssl >/dev/null 2>&1; then
        openssl dgst -sha256 "$1" | awk '{print $NF}'
    else
        echo "no SHA-256 tool found (need sha256sum, shasum, or openssl)" >&2
        exit 1
    fi
}

tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT
unsigned="$tmp_dir/unsigned.txt"

sha256="$(file_sha256 "$file")"
printf 'version = %s\nurl = %s\nsha256 = %s\n' "$version" "$url" "$sha256" >"$unsigned"

signed="$tmp_dir/signed.txt"
"$retype_bin" update sign "$unsigned" "$key_file" >"$signed"
mkdir -p "$(dirname "$output")"
mv "$signed" "$output"
echo "built: $output ($platform $version)"
