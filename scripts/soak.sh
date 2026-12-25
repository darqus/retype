#!/usr/bin/env bash
# Keep one daemon running under synthetic typing and report memory growth.
#
# Each typed token ends with a space; conversions replace text but never
# merge tokens, so the received space count must match the typed one. The
# daemon must stay alive and its RSS must stay bounded.
#
# usage: scripts/soak.sh [seconds] [daemon binary] [testbed binary]
#
# With a testbed binary the text is typed through its uinput keyboard: unlike
# `xdotool type`, that never remaps a keycode to fit a character into the
# current layout, so a layout switch cannot turn the typing itself into a
# source of mismatched spaces.
set -u
seconds=${1:-60}
repo_root=$(cd "$(dirname "$0")/.." && pwd)
target_dir=$(cargo metadata --format-version 1 --no-deps --manifest-path "$repo_root/Cargo.toml" 2>/dev/null |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null ||
    echo "${CARGO_TARGET_DIR:-$repo_root/target}")
daemon=${2:-$target_dir/release/retype}
testbed=${3:-}
# Delay between keys; a small value is a much harsher burst.
delay=${RETYPE_SOAK_DELAY:-50}
# With auto-switch off the window text must match the typed text exactly,
# which checks every character, not only the space count.
auto=${RETYPE_SOAK_AUTO_SWITCH:-true}
case "$seconds" in
    ""|*[!0-9]*) echo "seconds must be a positive integer" >&2; exit 2 ;;
esac
if [ "$seconds" -lt 1 ]; then
    echo "seconds must be >= 1" >&2
    exit 2
fi
export LC_ALL=C.UTF-8

# Re-run inside a private session bus: the daemon needs an accessibility bus
# (secure-input state), and the user's buses must stay untouched.
if [ -z "${RETYPE_SOAK_SESSION:-}" ]; then
    work=$(mktemp -d "${TMPDIR:-/tmp}/retype-soak.XXXXXX")
    mkdir -p "$work/run"
    chmod 700 "$work" "$work/run"
    unset DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS AT_SPI_BUS
    export RETYPE_SOAK_SESSION=1
    exec env XDG_RUNTIME_DIR="$work/run" RETYPE_SOAK_WORK="$work" dbus-run-session -- "$0" "$@"
fi
work=${RETYPE_SOAK_WORK:?}
mkdir -p "$work/run"
chmod 700 "$work" "$work/run"

mkdir -p "$work/config/retype" "$work/data"
# The registry daemon must run by hand: the private bus has no systemd to
# activate it. Without it the daemon treats secure-input state as unknown and
# refuses to replace text.
a11y=$(gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
    --method org.a11y.Bus.GetAddress 2>/dev/null | sed "s/^('//; s/',)$//")
# The registry daemon lives in different directories per distribution.
registryd=""
for candidate in /usr/libexec/at-spi2-registryd \
    /usr/lib/at-spi2-core/at-spi2-registryd; do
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
# Paste injection keeps the X keymap stable, so xdotool always types the
# phrase it was given even while conversions happen.
injection_mode=${RETYPE_SOAK_INJECTION:-paste}
printf 'indicator = false\nsound = false\nauto-switch = %s\ninjection = %s\n' "$auto" "$injection_mode" \
    >"$work/config/retype/config.conf"

display=:90
while [ -e "/tmp/.X11-unix/X${display#:}" ]; do
    display=":$((${display#:} + 1))"
done
if DISPLAY=$display xdotool getdisplaygeometry >/dev/null 2>&1; then
    echo "refusing to run: display $display is already in use" >&2
    exit 1
fi
Xvfb "$display" -noreset -screen 0 1024x768x24 >"$work/xvfb.log" 2>&1 &
xvfb=$!
sleep 1
# Every child, including the typing tool, must stay on the private server.
export DISPLAY=$display
if ! xdotool getdisplaygeometry >/dev/null 2>&1; then
    echo "refusing to run: no X server on $display" >&2
    exit 1
fi

cleanup() {
    rc=$?
    kill "$daemon_pid" "$xterm_pid" "$xvfb" ${registry_pid:-} 2>/dev/null || true
    wait 2>/dev/null || true
    if [ "$rc" -eq 0 ]; then
        rm -rf "$work"
    else
        echo "soak artifacts: $work" >&2
    fi
}
daemon_pid=""
xterm_pid=""
trap cleanup EXIT INT TERM

setxkbmap -layout us,ru
env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET -u XDG_SESSION_ID \
    XDG_SESSION_TYPE=x11 \
    XDG_CONFIG_HOME="$work/config" \
    XDG_DATA_HOME="$work/data" \
    XDG_RUNTIME_DIR="$work/run" \
    "$daemon" x11 >"$work/daemon.log" 2>&1 &
daemon_pid=$!
# Wait for the daemon's own readiness line: keys typed before it selects raw
# key events are never delivered to it.
for _ in $(seq 1 100); do
    grep -q '^ready' "$work/daemon.log" 2>/dev/null && break
    sleep 0.1
done
if ! grep -q '^ready' "$work/daemon.log"; then
    echo "FAILED: daemon never became ready" >&2
    cat "$work/daemon.log" >&2
    exit 1
fi
: >"$work/typed.txt"
xterm -title "soak target" \
    -xrm "XTerm*VT100*translations: #override Ctrl Shift <Key>V: insert-selection(CLIPBOARD)" \
    -e sh -c "cat > '$work/typed.txt'" &
xterm_pid=$!
sleep 1
window=$(xdotool search --name "soak target" | head -1)
xdotool windowmap "$window"
for _ in $(seq 1 50); do
    xdotool windowfocus "$window" 2>/dev/null && break
    sleep 0.1
done

# Physical key sequences: the active layout decides what they produce, so
# they also cover a switched layout. Spaces are layout-independent.
phrases=(
    "ghbdtn rfr ltkf "
    "hello world this is fine "
    "ghbdtn vbh rfr ltkf "
    "rfr ltkf ghbdtn "
    "the quick brown fox "
    "hello world "
)
rss_min=0
rss_max=0
typed_spaces=0
: >"$work/expected.txt"
start=$(date +%s)
last_tick=$start
active_secs=0
index=0
last_sample=0
while :; do
    now=$(date +%s)
    # Count active typing time only: if the machine suspended, the wall-clock
    # jump between ticks is far larger than a normal typing tick (>10 s).
    chunk=$((now - last_tick))
    if [ "$chunk" -ge 0 ] && [ "$chunk" -le 10 ]; then
        active_secs=$((active_secs + chunk))
    fi
    last_tick=$now
    [ "$active_secs" -ge "$seconds" ] && break
    if ! kill -0 "$daemon_pid" 2>/dev/null; then
        echo "FAILED: the daemon exited after $((now - start)) s"
        tail -5 "$work/daemon.log"
        exit 1
    fi
    phrase=${phrases[$((index % ${#phrases[@]}))]}
    index=$((index + 1))
    printf '%s\n' "$phrase" >>"$work/expected.txt"
    # Never type into a window that lost the focus. In a synthetic Xvfb
    # session focus can drift briefly, so try to restore it a few times
    # before giving up.
    focus_ok=false
    for _ in $(seq 1 5); do
        if [ "$(xdotool getwindowfocus 2>/dev/null)" = "$window" ]; then
            focus_ok=true
            break
        fi
        xdotool windowmap "$window" windowfocus "$window" >/dev/null 2>&1 || true
        sleep 0.05
    done
    if [ "$focus_ok" != "true" ]; then
        echo "FAILED: the test window lost the focus" >&2
        exit 1
    fi
    if [ -n "$testbed" ] && [ -x "$testbed" ]; then
        # XTEST with physical keycodes; the newline both ends the token and
        # flushes the pty line buffer.
        timeout 60 "$testbed" xtype "${phrase}"$'\n' "$delay" >/dev/null 2>&1 || true
    else
        timeout 60 xdotool type --delay "$delay" "$phrase" >/dev/null 2>&1 || true
        # A newline flushes the pty's canonical line buffer to `cat`.
        timeout 10 xdotool key Return >/dev/null 2>&1 || true
    fi
    typed_spaces=$((typed_spaces + $(printf '%s' "$phrase" | tr -cd ' ' | wc -c)))
    rss=$(ps -o rss= -p "$daemon_pid" | tr -d ' ')
    if [ -n "$rss" ]; then
        if [ "$rss_min" -eq 0 ] || [ "$rss" -lt "$rss_min" ]; then rss_min=$rss; fi
        if [ "$rss" -gt "$rss_max" ]; then rss_max=$rss; fi
        # Keep a time series for long runs, so growth is visible afterwards.
        if [ $((now - start)) -ge $((last_sample + 60)) ]; then
            last_sample=$((now - start))
            echo "$last_sample $rss" >>"$work/rss.log"
        fi
    fi
done

sleep 1
echo "ran ${seconds}s: ${index} phrases, RSS ${rss_min}..${rss_max} kB"
if [ "$auto" = "false" ]; then
    if ! cmp -s "$work/expected.txt" "$work/typed.txt"; then
        echo "FAILED: the received text differs from the typed text"
        diff <(head -c 400 "$work/expected.txt") <(head -c 400 "$work/typed.txt") | head -10
        exit 1
    fi
    echo "exact text match: $(wc -c <"$work/typed.txt") bytes"
else
    # Conversions replace one grapheme with one character, so the character
    # count must match even when the layout changed: this catches a lost
    # letter that the space count would miss.
    expected_chars=$(wc -m <"$work/expected.txt")
    received_chars=$(wc -m <"$work/typed.txt")
    echo "characters typed=${expected_chars} received=${received_chars}"
    if [ "$expected_chars" -ne "$received_chars" ]; then
        echo "FAILED: character count differs"
        exit 1
    fi
    received_spaces=$(tr -cd ' ' <"$work/typed.txt" | wc -c)
    echo "spaces typed=${typed_spaces} received=${received_spaces}"
    if [ "$typed_spaces" -ne "$received_spaces" ]; then
        if [ "$received_spaces" -lt "$typed_spaces" ]; then
            echo "FAILED: input was lost"
        else
            echo "FAILED: input was duplicated"
        fi
        exit 1
    fi
fi
if ! kill -0 "$daemon_pid" 2>/dev/null; then
    echo "FAILED: the daemon is not running at the end"
    exit 1
fi
if grep -Eq "panicked|internal error at" "$work/daemon.log"; then
    echo "FAILED: the daemon panicked"
    grep -E "panicked|internal error at" "$work/daemon.log" | head -3
    exit 1
fi
if ps -o stat= --ppid "$daemon_pid" 2>/dev/null | grep -q '^Z'; then
    echo "FAILED: daemon has zombie child processes"
    exit 1
fi
if [ "$rss_max" -gt $((rss_min + 131072)) ] || [ "$rss_max" -gt 524288 ]; then
    echo "FAILED: RSS grew out of bounds (${rss_min}..${rss_max} kB)"
    exit 1
fi
echo "ok"
