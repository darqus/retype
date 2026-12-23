# Testing Retype

The shared crates are tested on every platform. The OS backends need a real
desktop, so this document is the manual matrix for Windows and macOS.

## Automated

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
```

Cross-target type checks (no runtime):

```sh
rustup target add x86_64-pc-windows-gnu aarch64-apple-darwin
cargo check -p retype-app-windows --target x86_64-pc-windows-gnu
cargo check -p retype-app-macos --target aarch64-apple-darwin
```

CI runs Linux tests plus native Windows and macOS checks.

## Windows

Build `retype-win`, then:

1. `retype-win --diagnose`
   - layouts are listed
   - active layout is correct
   - `secure input` is `inactive` in a normal window
   - `foreground elevated` is `false` for Notepad
2. Run `retype-win` and open Notepad.
3. Wrong-layout switch:
   - type `ghbdtn` and press Space
   - expected: the text becomes `привет` and the layout becomes Russian
4. Reverse direction:
   - type `руддщ` and press Space
   - expected: `hello`, layout English
5. Correct text must not change:
   - type `привет` in the Russian layout
6. Punctuation:
   - type `ghbdtn,`
   - expected: `привет,`
7. Password field:
   - focus a password box in any app
   - type `ghbdtn`
   - expected: no switch
8. Tray:
   - icon is visible
   - Toggle auto-switch changes behavior
   - Quit exits the process
9. Hotkeys:
   - `Ctrl+Alt+Win+K` toggles auto-switch
   - `Ctrl+Alt+Win+Z` undoes the last switch
10. Elevated target:
    - open an elevated Notepad
    - expected: a warning that Retype must run elevated

## macOS

Build `retype-mac`, then:

1. Grant Accessibility and Input Monitoring in System Settings.
2. `retype-mac --diagnose`
   - `accessibility: true`
   - `input monitoring: true`
   - `post events: true`
   - layouts are listed
3. Run `retype-mac` and open TextEdit.
4. Repeat the wrong-layout, reverse, correct-text, and punctuation cases
   from the Windows list.
5. Secure input:
   - trigger a password prompt (for example, lock the screen or use a
     password field in a native app)
   - expected: no switch and `secure input: active` while it lasts
6. Hotkeys:
   - `Ctrl+Alt+Cmd+K` toggles auto-switch
   - `Ctrl+Alt+Cmd+Z` undoes the last switch
7. Autostart:
   - `retype-mac --autostart-enable`
   - `retype-mac --autostart-status`

## Linux

- X11: the daemon is the reference implementation.
- Wayland: `retype --diagnose` reports the display server, input-access state,
  and whether the privileged backend is available. Without input access it
  reports limited global input and the daemon warns. XWayland covers X11
  clients only.
- `retype input-access status` explains whether input devices and uinput are
  accessible. `retype input-access request` asks for them through polkit; this
  is keylogger-level access and must be an explicit user choice.
- `retype input-access revoke` removes the rule. The standalone equivalent is
  `packaging/linux/retype-input-access.sh install|uninstall|status`, which also
  supports `--dry-run`.
- After granting access (re-login only if it is still denied), run
  `retype wayland` or start the agent without `x11`. This backend reads
  keyboards through evdev and injects through uinput; converted text uses
  layout-switch or clipboard paste. It can observe every keystroke, so test it
  only on a machine you control.
- The optional GNOME Shell extension in
  `packaging/gnome-shell/retype-layout@retype` publishes the exact per-window
  layout and focused application; without it the native Wayland foreground
  application falls back to the XWayland window as a best effort.
- If the build uses a custom cargo target directory, `scripts/target-dir.sh`
  prints it; the test and packaging scripts resolve it through
  `cargo metadata`.

## Linux performance

Measured in an isolated Xvfb session with the release build (no tray, no
indicator), on the development machine:

| Metric | Result |
| --- | --- |
| Startup to ready (5 runs) | 96–107 ms |
| Idle CPU over 10 s | 0.00% |
| Idle RSS | ~21 MB, unchanged |
| 60 s synthetic typing soak | 30 conversions, 0 failures, RSS +136 kB, daemon alive |
| 120 s soak (`scripts/soak.sh 120`) | 232 phrases, every typed space received, RSS stable at ~29 MB, daemon alive |
| 12 repeated isolated X11 e2e runs | 12/12 ok: `ghbdtn rfr ltkf& ` became `привет как дела? ` every time (`scripts/stress.sh`) |
| Replacement transaction (60 samples, release) | p50 0.49 ms, p95 2.3 ms, p99 2.4 ms, max 2.6 ms |

The numbers are indicative, not a release gate: the full 24-hour soak and
burst-input test are still open. `scripts/soak.sh [seconds] [daemon]` keeps one
daemon under synthetic typing on a private Xvfb display, checks that no token
was lost, and reports the RSS range; run it with a long duration for the soak.

`xvfb-run -a cargo test -p retype-linux --lib -- --ignored` runs the live X11
tests on a private display instead of the user's session.

`scripts/lock-check.sh` follows logind's `LockedHint` against a fake session
service on a private bus, checking that a property change reaches the daemon's
secure-input flag.

`scripts/portal-check.sh` runs the ignored GlobalShortcuts test on a private
session bus with an in-process fake portal: it creates a session, binds
shortcuts, and checks that an `Activated` signal arrives by id.

`scripts/atspi-check.sh` starts a private session bus with its own
accessibility bus and registry daemon, then runs the ignored AT-SPI test: it
registers the indicator's accessible object, reads its name, role, and extents
through the registry, and checks that a name change emits a `PropertyChange`
event. Nothing connects to the user's bus.

## Visible test UI

Open a visible X11/XWayland test interface with two terminal windows:

```sh
cargo build -p retype-app -p retype-testbed
target/debug/retype-testbed ui --daemon target/debug/retype
```

The first window, **Retype test: automated cases**, runs a fixed list:

- `ghbdtn `
- `руддщ `
- `привет `
- `ltkf& `
- `ghbdtn rfr ltkf& `

The second window, **Retype test: manual**, receives direct keyboard input for
free-form testing. The command starts Retype on the same X11/XWayland display,
uses the `us,ru` layout pair, and focuses the manual window after the automated
cases finish.

Useful options:

```sh
target/debug/retype-testbed ui --delay 250 --interval 1800
target/debug/retype-testbed ui --manual-only
```

Press Enter in the launching terminal or close both test windows to stop the
test UI. This mode is intentionally visible and host-session-aware; use the
isolated sandbox command instead when no real keyboard/test window interaction
is wanted.

## Dictionaries and typo correction

The detector and typo corrector use bundled language models plus the first
available system Hunspell/plain dictionary. A user-defined file can override
the system fallback for a language (legacy `dictionary-en/ru` and generic
`dictionary-<lang>` keys are both supported):

```ini
dictionary-en = /path/to/en_US.dic
dictionary-ru = /path/to/ru_RU.dic
# dictionary-uk = /path/to/uk_UA.dic
autocorrect = true
```

Dictionary files may use Hunspell `.dic` format or plain text with one word per
line. An unreadable custom file leaves the built-in models active. No
dictionary is downloaded by the application.

Bundled models currently ship for `en`, `ru`, and `uk`. For other languages,
place a model at `~/.config/retype/models/<lang>.txt` and a layout in
`~/.config/retype/layouts/<id>.conf`, then configure the pair and verify:

```sh
target/debug/retype verify --config /path/to/config.conf
```

## Wrong-layout phrase

Start with English layout active and run:

```sh
target/debug/retype-testbed sandbox x11 --daemon target/debug/retype \
  'ghbdtn rfr ltkf& '
```

Expected result:

```text
привет как дела?
```

The replacement must occur at the first word or near its end, emit the switch
sound, and continue converting the following words. `&` is handled as an
immediate terminating punctuation, so layout switching must not be triggered
by the Shift key used to type it.

Layout switching is configurable:

```ini
layout-switch = super-space
# or:
short-press-switch = capslock
```

The project does not assume one modifier scheme for all platforms. On macOS,
Caps Lock can be assigned to layout switching; normal Caps Lock text correction
remains a separate feature.

## Isolated Linux sandbox

The testbed can run the complete X11 loop inside a Bubblewrap namespace:

```sh
cargo build -p retype-app -p retype-testbed
target/debug/retype-testbed sandbox x11 'ghbdtn '
```

The sandbox uses a private `/tmp`, `/dev`, process namespace, mount namespace,
and separate Xvfb display. It does not expose host Wayland sockets, host X11
displays, `/dev/input`, or `/dev/uinput` to the test processes.

Bubblewrap is required:

```sh
sudo apt install bubblewrap
```

Use `--daemon` when the test binary is outside the testbed directory:

```sh
target/debug/retype-testbed sandbox x11 --daemon target/debug/retype 'ghbdtn '
```

## Reporting

Include the OS version, session type, the `--diagnose` output, the exact keys
typed, and what happened. Do not include passwords or private text.
