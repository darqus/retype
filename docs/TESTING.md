# Testing Retype

The shared crates are tested on every platform. The OS backends need a real
desktop, so this document is the manual matrix for Windows and macOS.

## Automated

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
```

On Windows, `retype-linux`, `retype-wayland`, and `retype-app` compile as empty
stubs (their Linux dependencies are under `cfg(target_os = "linux")`), so the
workspace-wide commands run there too; Windows-specific live checks follow.

The shared desktop settings/history/diary crate (`retype-desktop`) is tested on
every target; its 46 unit tests (45 on Windows, where the Unix file-permission
test is not compiled) cover settings pages and platform filtering,
history/diary storage, encryption, filtering, learning prompts, CLI helpers,
and viewer state without opening a real window.

Cross-target type checks (no runtime):

```sh
rustup target add x86_64-pc-windows-gnu aarch64-apple-darwin
cargo check -p retype-app-windows --target x86_64-pc-windows-gnu
cargo check -p retype-app-macos --target aarch64-apple-darwin
cargo clippy -p retype-app-windows -p retype-windows -p retype-sound --target x86_64-pc-windows-gnu --all-targets -- -D warnings
cargo clippy -p retype-app-macos -p retype-macos -p retype-sound --target aarch64-apple-darwin --all-targets -- -D warnings
```

Native Windows runtime check (interactive desktop required):

```powershell
cargo test -p retype-windows --test windows_runtime -- --ignored --test-threads=1
```

CI runs Linux tests plus native Windows and macOS checks. The pure macOS key
and input-source mapping tables (`retype-macos::keys`) and Windows backend key
tables (`retype-windows::keys`) are also tested on the Linux host.

## Windows

Build `retype-win` and run the automated checks:

```powershell
cargo test -p retype-core -p retype-agent -p retype-config -p retype-desktop -p retype-startup -p retype-update -p retype-windows -p retype-sound -p retype-app-windows
```

Linux hosts can cross-build and run the Windows-target tests under Wine with
the `x86_64-pc-windows-gnu` target, `x86_64-w64-mingw32-gcc` as linker, and
`wine` as the cargo target runner. Wine 10 on Linux has been used to exercise
(highest coverage first, real hardware still required):

- `retype-win --diagnose`, `--version`, `--help`, and the CLI commands
  (`convert`, `detect`, `translit`, `case`, `number`, `config`, `rules`,
  `snippets`, `update keygen/export/import`, `sound list/set/reset`,
  autostart enable/status/disable).
- `WH_KEYBOARD_LL` capture through `retype-windows`: lowercase and Russian
  layout characters, Shift and punctuation (`Shift+1` → `!`), Caps Lock, and
  modifier flags.
- `SendInput` replacement primitives: Unicode typing, Backspace bursts, caret
  movement, and partial-failure rollback against a Win32 Edit control.
- Secure/read-only field checks (`ES_PASSWORD`/`ES_READONLY`), platform
  context lookup, and clipboard-backed selection copy/restore.
- Tray creation and the agent loop starting without crashing.
- All 45 `retype-desktop` tests (settings, platform filtering, clipboard
  history, diary, encryption, viewers, learning, CLI helpers) on the Windows
  target, plus opening the shared `--settings`, `history view`, and
  `diary view` egui windows under Xvfb+Wine without errors.

Real Windows desktop runtime (native `x86_64-pc-windows-gnu` build, verified
2027-01-01) added the following checks on top of the Wine coverage:

- `cargo test -p retype-app-windows --test windows_e2e -- --ignored --test-threads=1`
  (the new ignored end-to-end agent test): starts the real `retype-win` agent with
  `RETYPE_ALLOW_INJECTED=1`, sends virtual keys for `руддщ ` (Russian layout) and
  then `hf,jnftn ` (English layout) through the real `WH_KEYBOARD_LL` hook into a
  real Win32 Edit control, and verifies the field becomes `hello ` (English) and
  then `работает ` (Russian) with the matching layout switches. It also checks
  end-of-word early conversion without Space: `[jhjij` becomes `хорошо` and
  `hf,jnftn` becomes `работает`. Injected events are accepted only when they carry
  `TEST_INJECTED_MAGIC`; Retype's own injected replacement input is still ignored.
- `cargo test -p retype-windows --test windows_runtime -- --ignored --test-threads=1`
  (the new ignored integration test): a real Win32 top-level window with an
  `EDIT` control on its own UI thread; foreground context, editable state,
  `ES_PASSWORD`/`ES_READONLY` detection, Unicode `привет` injection,
  Backspace, caret movement, `WM_INPUTLANGCHANGEREQUEST` EN↔RU switching, a full
  `ReplacementExecutor` run (`ghbdtn` → `привет` with layout switch), snippet
  cursor placement, clipboard round trip, `copy_selection` and typing over a
  selection. Passed 5/5 repeated runs.
- CLI on a real Windows desktop: `--version`, `--help`, `--diagnose`,
  `convert`, `detect`, `translit`, `case`, `number`, `config list/get/set/
  export/import/reset` (with confirmation prompts), `rules`, `snippets`,
  `layouts list`, `suggestions list`, `words list`, `verify`, `sound
  list/preview/set/reset`, `history list/convert/copy`, `diary
  list/search/export`, `clipboard convert/case/translit`, `data status`,
  `update keygen/check`, and `--autostart-enable/status/disable`.
- Live agent: single-instance guard, `reload`, `restart`, `layout ru|en|next`,
  hotkey registration and dispatch (`RegisterHotKey` + a real chord), hotkey
  change applied by `reload`, tray `WM_COPYDATA` commands (`quit`,
  `history-view`, `open-settings`, `restart-elevated`), and elevated restart
  preserving a custom `--config`.
- Shared UI: `--settings`, `history view`, `diary view`, and the `search`
  prompt open their egui windows and close cleanly.
- Clipboard history and clipboard diary capture the first copied text right
  after agent start (no key press required).
- Tray/menu: the tray icon shows the active layout code (`EN`/`RU`) and updates on
  layout changes, all 14 menu items get the branded monochrome outline SVG icon
  bitmaps, the first item shows `Auto-switch: on/off` (and Russian labels with
  `ui-language = ru`), and the tooltip mirrors layout and state;
  `WindowsKeyCapture::replace_hotkeys` reports the actually registered chords.
- Settings/viewers follow the system light/dark theme and accent color; the settings
  window opened from the tray and rendered the Russian UI with `ui-language = ru`.

Wine exposes only the active X11 keyboard layout group, and synthetic
`SendInput` events are intentionally ignored by the low-level hook
(`LLKHF_INJECTED`), so physical-keyboard automatic switching through the hook
still needs the manual matrix below. Manual matrix on Windows:

1. `retype-win --diagnose`
   - layouts are listed
   - active layout is correct
   - `secure input` is `inactive` in a normal window
   - `foreground elevated` is `false` for Notepad
   - `current elevated` reflects the process
2. Run `retype-win` and open Notepad.
3. Wrong-layout switch:
   - type `ghbdtn` and press Space
   - expected: the text becomes `привет` and the layout becomes Russian
4. Reverse direction:
   - type `руддщ` and press Space
   - expected: `hello`, layout English
5. Correct text must not change:
   - type `привет` in the Russian layout
6. Punctuation and Shift:
   - type `ghbdtn,` and `Ghbdtn!`
   - expected: `привет,` and `Привет!`
7. Pause key with no chord bound cycles the keyboard layout; Escape or the
   configured undo hotkey undoes the last switch.
8. Clicking elsewhere mid-word:
   - type `ghb`, click another field, type `dtn `
   - expected: no backspaces at the new caret position (the click resets the token)
9. Password field:
   - focus a password box in any app
   - type `ghbdtn`
   - expected: no switch
10. Tray:
    - icon is visible
    - Toggle auto-switch changes behavior
    - Settings opens the egui settings window
    - Clipboard history and Diary open their egui windows
    - Restart as administrator opens UAC and keeps the current agent running on
      cancel
    - Quit exits the process
    - Shared desktop CLI:
      - `retype-win --settings`, `history list|view`,
        `diary list|view`, and `data status` work
      - `retype-win verify` prints `verified <N> words, 0 failures`
      - `retype-win layouts list`, `suggestions list`, `words list` work
      - `retype-win sound import switch <wav>` and `retype-win config reset`
        work
11. Live control of the running agent:
    - with the agent running in the background, `retype-win reload` exits 0 and
      the agent logs `retype: configuration reloaded`
    - changing a non-restart setting and running `retype-win reload` applies it
    - changing a hotkey and running `retype-win reload` applies it without a
      restart (no `cannot update hotkeys` warning)
    - `retype-win layout next` and `retype-win layout <id>` switch layout
    - `retype-win restart` starts a new agent; a later `retype-win reload` still
      exits 0
    - saving in `retype-win --settings` applies the config; the restart prompt
      starts a new agent
    - child windows (`--settings`, `history view`, `diary view`) and update
      checks use the same custom `--config <path>` as the agent
- Learning and config safety:
    - configure `learn-suggestions = true` and repeatedly undo a switch; check
      `retype-win suggestions list` grows and a hint is printed
    - configure `learn-words = true` and type an unknown word repeatedly; the
      confirmation window appears without blocking typing and adds the word on
      Yes
    - `retype-win config import <file>` and `config reset` ask for confirmation;
      `config export <file>` creates a file with mode 0600 on Unix
    - with `clipboard-result = true`, `convert-clipboard` opens the result
      window; `open-search` hotkey opens the search prompt
- Platform-specific settings and live history:
    - on Windows/macOS, `--settings` hides floating-indicator, injection
      mode, paste shortcut, compositor layout shortcut, unreachable-paste, and
      selection-layout; `indicator` / `injection` search returns nothing
    - with `clipboard-history = true` and `clipboard-persist = false`, copy
      something, open Clipboard history from tray/menu/settings, and verify the
      entry is shown and no `history.txt` is left behind after closing
    - during selection-tool use the intermediate Ctrl+C text is not added to
      history
    - `sound list` shows `windows/*` on Windows or `macos/*` on macOS, and
      `sound preview system:windows/...` / `system:macos/...` plays it
    - `retype-win --version` / `retype-mac --version` prints version and build
      hash
12. Hotkeys (none are bound by default):
    - configure e.g. `retype-win config set hotkey-toggle-auto-switch ctrl-alt-super-k`
    - pressing the chord toggles auto-switch and does not type the chord key
    - configure `undo-conversion` and `convert-last-word`; check they do not
      corrupt the pending token
13. Selection tools:
    - select text in Notepad, use a configured `case-selection` or
      `transliterate-selection` hotkey; check the selection is replaced and
      no modifier chord leaks into the text
    - use `save-selection` with an enabled diary and check the text appears in
      `retype-win diary list`
14. Elevated target:
    - open an elevated Notepad
    - expected: a warning that Retype must run elevated
15. Sound:
    - `retype-win sound preview click` plays the click (or system beep)
    - automatic switch plays the configured `switch` sound

## macOS

Build `retype-mac` and run the macOS-target tests on a Mac:

```sh
cargo test -p retype-core -p retype-agent -p retype-config -p retype-desktop -p retype-startup -p retype-update -p retype-macos -p retype-sound -p retype-app-macos
```

The macOS shell shares the Windows/CLI feature set, but real-hardware runtime
testing is still required.

Build and bundle checks that can run on a macOS runner/VM without granting TCC
permissions:

```sh
bash -n packaging/macos/*.sh
RETYPE_UNIVERSAL=1 packaging/macos/make-app.sh
dist/Retype.app/Contents/MacOS/retype-mac --version
lipo -info dist/Retype.app/Contents/MacOS/retype-mac
codesign --verify --deep --strict --verbose=2 dist/Retype.app
packaging/macos/package-dmg.sh
```

For a Developer ID build, set `RETYPE_CODESIGN_IDENTITY` and verify with
`spctl -a -vv dist/Retype.app` after notarization/stapling.

Uninstall check:

```sh
packaging/macos/install.sh dist/Retype.app
# start it, then:
packaging/macos/uninstall.sh --purge-data
# verify ~/Library/LaunchAgents/com.retype.agent.plist and
# ~/Library/Application Support/Retype are gone
```

Manual runtime matrix:

1. Grant Accessibility and Input Monitoring in System Settings.
2. `retype-mac --diagnose`
   - `accessibility: true`
   - `input monitoring: true`
   - `post events: true`
   - `secure input: inactive` in a normal window
   - `focused editable: true` in TextEdit
   - layouts are listed with language tags
3. Run `retype-mac` and open TextEdit.
4. Repeat the wrong-layout, reverse, correct-text, punctuation, Shift, Caps
   Lock, click-elsewhere, and password cases from the Windows list.
   - Space/Enter/Tab/Backspace/Escape must map to their special keys, not
     punctuation characters.
   - A mouse click must reset the pending token.
5. Secure input:
   - focus a secure text field or trigger a password prompt
   - expected: no switch and `secure input: active` while it lasts
6. Modifier taps and hotkeys:
   - configure e.g. `retype-mac config set hotkey-toggle-auto-switch ctrl-alt-super-k`
   - pressing the chord toggles auto-switch; the chord key does not reach the
     app and Shift does not trigger a bare-Shift layout switch
   - test `undo-conversion`, `convert-last-word`, and a selection tool hotkey;
     modifiers must be released before injected text
   - check `Shift`/`Ctrl`/`Alt`/`Cmd`/Caps Lock events arrive through
     `flagsChanged`
7. Menu bar:
   - Toggle auto-switch, Undo last switch, Convert last word, Switch layout,
     Check for updates, Quit Retype
8. CLI/autostart/sound:
   - `retype-mac sound preview click`
   - `retype-mac config set update-check true` / `config export` / `config import`
   - `retype-mac --autostart-enable` and `--autostart-status`
9. Shared desktop UI/CLI:
   - `retype-mac --settings` opens the settings window
   - `retype-mac history list` / `history view` work
   - `retype-mac diary list` / `diary view` work
   - `retype-mac data status` lists the config/data/cache directories
   - `retype-mac verify`, `layouts list`, `suggestions list`, `words list`,
     `sound import`, `config reset` work
10. Live control of the running agent:
    - `retype-mac reload` logs `retype: configuration reloaded`
    - changing a hotkey and running `retype-mac reload` updates it in place
    - `retype-mac layout next` / `retype-mac layout <id>` switches layout
    - `retype-mac restart` starts a fresh agent
    - child windows and update checks inherit a custom `--config <path>`
    - learning suggestions/word offers, config import/reset confirmation,
      private config export, `open-search`, and `clipboard-result` behave as
      in the Windows checklist
11. `retype-mac --version`, `--help`, and `--config <path> ...` work as on
    Windows.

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
indicator), on the development machine (latest stability batch numbers are
recorded in `docs/SPEC_STATUS.md` under Soak and stress verification):

| Metric | Result |
| --- | --- |
| Startup to ready (5 runs) | 96–107 ms |
| Idle CPU over 10 s | 0.00% |
| Idle RSS | ~21 MB, unchanged |
| 60 s synthetic typing soak | 30 conversions, 0 failures, RSS +136 kB, daemon alive |
| 120 s soak (`scripts/soak.sh 120`) | 232 phrases, every typed space received, RSS stable at ~29 MB, daemon alive |
| 12 repeated isolated X11 e2e runs | 12/12 ok: `ghbdtn rfr ltkf& ` became `привет как дела? ` every time (`scripts/stress.sh`) |
| Replacement transaction (60 samples, release) | p50 0.49 ms, p95 2.3 ms, p99 2.4 ms, max 2.6 ms |

Latest stability-batch checks (2026-12-24, release build unless noted) passed:
live X11 tests 8/8, e2e matrix 33/33, stress 20/20, slow-typing 14 cases,
settings-smoke, snippet-e2e, focus-e2e (debug and release), Wayland uinput E2E,
a 60 s 1 ms burst soak (4842/4842 spaces, RSS 48.7–48.8 MB), a 30 s 0 ms
exact-text soak with auto-switch off (21505 bytes exact, RSS 48.5–48.7 MB),
and a 30 s 1 ms layout-switch soak (1191/1191 spaces, flat RSS).

The numbers are indicative, not a release gate: the full 24-hour physical-typing
soak and Windows/macOS hardware runtime matrices are still open. Windows-target
unit tests and Wine runtime checks cover the pure/Rust-core and Win32 backend
primitives, not a full EN↔RU switch on a real desktop. `scripts/soak.sh [seconds] [daemon]` keeps one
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

Additional isolated gates (all run in CI on `linux-e2e`):

- `scripts/e2e-matrix.sh [daemon] [testbed]` runs the 33-case X11 corner-case
  matrix inside a private session bus with a private `mktemp` work directory,
  per-case `timeout` writing to a log file (so child processes cannot hold a
  shell pipe open after timeout), and checks both text length and expected
  content.
- `scripts/focus-e2e.sh [daemon] [testbed]` opens two X11 windows on a private
  Xvfb server, types in window A, moves focus to window B before Space release,
  and checks that window B receives zero Retype backspaces or paste and window A
  keeps the raw typed text; then returns focus and checks conversion recovers.
- `scripts/wayland-e2e.sh [daemon]` runs the ignored integration test
  `retype-testbed/tests/wayland_uinput_e2e.rs` on the real Wayland evdev/uinput
  daemon. **Safety limit:** uinput virtual keyboards are global kernel input
  devices, so a host compositor reads them too and would type test keys into the
  focused desktop app. The script refuses to run on a graphical session and
  is intended only for headless CI (`CI=true`) or a desktop isolated by a udev
  `LIBINPUT_IGNORE_DEVICE=1` rule on the test device names with
  `RETYPE_WAYLAND_E2E_ISOLATED=1` explicitly set. To isolate on a local desktop temporarily (needs one polkit authorization), run
`scripts/wayland-e2e-udev.sh install [minutes]` — it installs a temporary udev rule only for
`"Retype E2E*"` device names (`LIBINPUT_IGNORE_DEVICE=1`) plus an auto-removal
systemd timer (45 minutes by default, 1–240 minutes when requested). Then run
`RETYPE_WAYLAND_E2E_ISOLATED=1 scripts/wayland-e2e.sh` and clean up with
`scripts/wayland-e2e-udev.sh remove`. Before emitting any key the test itself
verifies `LIBINPUT_IGNORE_DEVICE=1` on each test `event*` node and scans open file
descriptors to confirm no `gnome-shell` process opened it. With that isolation in
place it creates a fake physical uinput keyboard,
  `RETYPE_EVDEV_DEVICES` so Retype captures ONLY that device (never the user's
  keyboards), and runs a consumer thread that polls both the fake physical
  keyboard and Retype's virtual keyboard like a non-owned compositor, mapping
  `us,ru` groups and maintaining `$XDG_RUNTIME_DIR/retype-layout` on the
  `Super+Space` layout chord. It checks EN→RU (`ghbdtn ` → `привет `) and RU→EN
  (`руддщ ` → `hello `) conversions, Shift autorepeat not corrupting modifier
  state, a focus change inside the 120 ms deferred window dropping the run
  without touching the new window, clean SIGTERM shutdown with socket removal,
  and exact text fidelity for a ~1 ms burst with auto-switch off. Requires
  `/dev/uinput` write access (script skips with a message when absent; on CI it
  ensures node permissions during the test window).
  With the same udev isolation installed, `HUMAN_SIM=fast|multi|full
  scripts/wayland-e2e.sh` additionally runs `human_sim_matrix.rs`: a seeded
  human-typing model (random hold times, intervals, key rollover, merged Shift
  holds, hesitations) across compositor group lags (Shell file updated before
  XKB group applies by 0–85 ms). `fast` is a 9-scenario gate, `multi` runs 100
  multi-word scenarios across five tempos, and `full` runs 375 scenarios.
  Every test keyboard is named `Retype E2E*`: production daemons ignore that
  prefix unless `RETYPE_EVDEV_DEVICES` explicitly allowlists the device, and
  each device is verified `LIBINPUT_IGNORE_DEVICE=1` and unopened by
  `gnome-shell` before any key is emitted. Optional simulator env knobs:
  `HUMAN_SIM_FILTER`, `HUMAN_SIM_DEBUG=1`, and `HUMAN_SIM_CONSUMER_STALL_MS=<ms>`
  (sleeps the consumer thread between cycles to model compositor frame stalls
  and surface evdev pacing/replay races that a tight-loop reader never triggers).
- `scripts/settings-smoke.sh <daemon>` opens settings on a private Xvfb server
  with isolated `HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_RUNTIME_DIR`,
  and `--config`, presses Escape, and exits non-zero if the binary fails, the
  window never appears, or the window does not close cleanly.
- `scripts/soak.sh` now fails when readiness is not reached, searches daemon
  logs for both `panicked` and `internal error at`, checks child zombie
  processes and an RSS bound, unsets `XDG_SESSION_ID` (so locking the real
  session does not interfere), and supports `RETYPE_SOAK_INJECTION=paste|layout-switch`
  (default `paste`) plus `RETYPE_SOAK_DELAY` and `RETYPE_SOAK_AUTO_SWITCH`.

All default test scripts build (or accept explicit binary paths for) matching
debug binaries and do not leave raw `RETYPE_DEBUG` key logging on by default.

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

Bundled models currently ship for `en`, `ru`, and `uk`. The `en` and `ru` model
files also carry 20,000 common words each in an `[extra-words]` section, which
only contributes plausible trigrams (the words are not treated as dictionary
entries). This keeps wrong-layout detection working on Windows, where no
Hunspell dictionaries are installed. For other languages,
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
