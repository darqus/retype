#!/usr/bin/env bash
# Corner-case matrix for the isolated X11 end-to-end path.
#
# Every run types a phrase into its own Xvfb/xterm/daemon and checks the
# window content. Invariants checked for every case:
#   - the received text has the same length as the typed one (no loss),
#   - "exact" cases must match the expected text,
#   - "contains" cases must contain the expected fragment.
#
# Known limitation: this matrix is a smoke test, not a gate. xdotool toggles
# the XKB group while typing characters that are not in the current group, and
# a paste replacement is asynchronous, so a fast synthetic burst can interleave
# with the replacement. Failures move between runs; the same case often passes
# on a rerun. Treat it as a source of leads, then reproduce a case in
# isolation before believing it.
#
# usage: scripts/e2e-matrix.sh [daemon binary] [testbed binary]
set -u
repo_root=$(cd "$(dirname "$0")/.." && pwd)
target_dir=$(cargo metadata --format-version 1 --no-deps --manifest-path "$repo_root/Cargo.toml" 2>/dev/null |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null ||
    echo "${CARGO_TARGET_DIR:-$repo_root/target}")
daemon=${1:-$target_dir/debug/retype}
testbed=${2:-$target_dir/debug/retype-testbed}

# Run inside a private session and accessibility bus: the daemon fails closed
# without an AT-SPI bus, and the user's buses and layout must stay untouched.
work=${TMPDIR:-/tmp}/opencode/e2e-matrix
if [ -z "${RETYPE_MATRIX_SESSION:-}" ]; then
    rm -rf "$work"
    mkdir -p "$work/run"
    chmod 700 "$work" "$work/run"
    unset DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS AT_SPI_BUS
    export RETYPE_MATRIX_SESSION=1
    exec env XDG_RUNTIME_DIR="$work/run" dbus-run-session -- "$0" "$@"
fi

a11y=$(gdbus call --session --dest org.a11y.Bus \
    --object-path /org/a11y/bus --method org.a11y.Bus.GetAddress 2>/dev/null |
    sed "s/^('//; s/',)$//")
registryd=""
for candidate in /usr/libexec/at-spi2-registryd /usr/lib/at-spi2-core/at-spi2-registryd; do
    if [ -x "$candidate" ]; then
        registryd=$candidate
        break
    fi
done
registry_pid=""
if [ -n "$a11y" ] && [ -n "$registryd" ]; then
    AT_SPI_BUS_ADDRESS="$a11y" "$registryd" >/dev/null 2>&1 &
    registry_pid=$!
fi
trap '[ -n "$registry_pid" ] && kill "$registry_pid" 2>/dev/null' EXIT
export AT_SPI_BUS_ADDRESS="$a11y"

pass=0
fail=0
failures=()

# kind|expected|delay|mode|text
cases=(
    'exact|hello world this is fine |10|paste|hello world this is fine '
    'exact|привет мир как дела |10|paste|привет мир как дела '
    'exact|Intl |10|paste|Intl '
    'exact|test@example.com |10|paste|test@example.com '
    'exact|https://example.com/path |10|paste|https://example.com/path '
    'exact|abc123 def456 |10|paste|abc123 def456 '
    'contains|привет|1|paste|ghbdtn '
    'contains|привет|10|early|ghbdtn '
    'contains|привет|200|paste|ghbdtn '
    'contains|привет|50|early|ghbdtn '
    'contains|Привет, как дела, |10|paste|Ghbdtn, rfr ltkf? '
    'contains|Привет, как дела, |50|early|Ghbdtn, rfr ltkf? '
    'contains|привет как дела|1|paste|ghbdtn rfr ltkf?'
    'contains|привет как дела|1|early|ghbdtn rfr ltkf?'
    'contains|дела|10|paste|ltkf? '
    'contains|привет!|10|paste|ghbdtn! '
    'contains|как дела привет|1|paste|rfr ltkf ghbdtn '
    'contains|hello|10|paste|руддщ '
    'contains|Windows|10|paste|Цштвщцы '
    'contains|привет|10|paste|(ghbdtn) '
    'contains|ПРИВЕТ|10|paste|GHBDTN '
    'exact|Ghbdtn |10|paste|gHBDTN '
    'exact|Привет |10|paste|GHbdtn '
    'exact|СПб |10|paste|СПб '
    'exact|МГц |10|paste|МГц '
    # The apostrophe is not reachable in the Russian layout: the replacement
    # aborts safely (without `unreachable-paste`) and the text stays as typed.
    'exact|'"'"'ghbdtn'"'"' |10|paste|'"'"'ghbdtn'"'"' '
    'exact|привет  мир |10|paste|привет  мир '
    'exact|ghbdtn123 |10|paste|ghbdtn123 '
    'contains|привет|1|early|ghbdtn '
    'contains|привет|200|early|ghbdtn '
    'contains|привет|1|paste|ghbdtn, ok '
    'contains|дела|100|paste|ltkf '
    'exact|ghbdtnghbdtnghbdtnghbdtnghbdtnghbdtnghbdtnghbdtnghbdtnghbdtnghbdtnghbdtn |10|paste|ghbdtnghbdtnghbdtnghbdtnghbdtnghbdtnghbdtnghbdtnghbdtnghbdtnghbdtnghbdtn '
)

for case in "${cases[@]}"; do
    IFS='|' read -r kind expected delay mode text <<<"$case"
    args=(x11 --daemon "$daemon" --delay "$delay")
    [ "$mode" = early ] && args+=(--early)
    args+=("$text")
    received=$("$testbed" "${args[@]}" 2>/dev/null | sed -n 's/^received: //p' | tail -1)
    ok=1
    # Length: the layout mapping is one character per key, so a shorter or
    # longer result means text was lost or duplicated.
    typed_len=${#text}
    received_len=${#received}
    [ "$typed_len" -ne "$received_len" ] && ok=0
    if [ "$kind" = exact ]; then
        [ "$received" != "$expected" ] && ok=0
    else
        case "$received" in
            *"$expected"*) ;;
            *) ok=0 ;;
        esac
    fi
    if [ "$ok" -eq 1 ]; then
        pass=$((pass + 1))
        printf 'ok   %-6s %3s ms %-5s [%s] -> [%s]\n' "$kind" "$delay" "$mode" "$text" "$received"
    else
        fail=$((fail + 1))
        failures+=("$case -> [$received]")
        printf 'FAIL %-6s %3s ms %-5s [%s] -> [%s] (wanted %s %s)\n' \
            "$kind" "$delay" "$mode" "$text" "$received" "$kind" "$expected"
    fi
done

echo "cases=$((pass + fail)) passed=$pass failed=$fail"
for failure in "${failures[@]}"; do
    echo "  $failure"
done
[ "$fail" -eq 0 ]
