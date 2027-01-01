<div align="center">
  <img src="packaging/linux/retype.svg" width="128" height="128" alt="Retype icon">

  # Retype

  **Fixes words typed in the wrong keyboard layout — automatically.**

  A fast, privacy-first keyboard layout switcher for Linux, Windows, and macOS,
  inspired by Punto Switcher. It detects the wrong layout, rewrites the word,
  and switches your keyboard for you.

  [![CI](https://github.com/darqus/retype/actions/workflows/ci.yml/badge.svg)](https://github.com/darqus/retype/actions/workflows/ci.yml)
  [![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
  [![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange.svg)](Cargo.toml)
  ![Platforms](https://img.shields.io/badge/platforms-Linux%20%C2%B7%20Windows%20%C2%B7%20macOS-2d2d30)

  [![English](https://img.shields.io/badge/Language-English-blue.svg)](README.md)
  [![Русский](https://img.shields.io/badge/Язык-Русский-red.svg)](README.ru.md)

  [Features](#features) · [Platforms](#platforms) · [Commands](#everyday-commands) · [Rules](#conversion-rules) · [Docs](#documentation)

</div>

---

Typed a few words in the wrong layout? Retype spots implausible text, rewrites
it in the target language, and switches your keyboard — without breaking your flow.

## Features

- **Automatic layout switching & correction:** dictionary and n-gram scoring for
  RU/EN (with groundwork for additional languages); rewrites the last word at
  word boundaries and switches the OS layout. Leading terminal command keys
  follow the layout too (`.ьщв` → `/mod`), while trailing punctuation stays prose.
- **Manual control & undo:** convert the last word or selection, undo the last
  switch, or pause auto-switching from a hotkey or the tray menu.
- **Typo & Caps Lock repair:** conservative double-capital (`WOrd` → `Word`)
  and Caps Lock (`hELLO` → `Hello`) correction, plus cross-layout snippets with
  a `|` cursor-position marker.
- **Per-application memory & exclusions:** restore the last layout per app and
  exclude applications by executable, window title, or folder.
- **Desktop integration:** tray/menu-bar indicator, single-window settings UI
  (`retype --settings`) on Linux, Windows, and macOS, configurable hotkeys,
  sound feedback, and autostart.
- **Text tools on board:** transliteration, case inversion, paste without
  formatting (`Ctrl+Alt+V`), clipboard layout conversion, opt-in clipboard
  history, and an opt-in diary.
- **Privacy first:** no network by default, no telemetry, and no typed text in
  logs. Clipboard history and diary are off until you enable them.

## Platforms

Choose your operating system below. Release assets, build instructions and
platform-specific notes live in the matching tab.

<details open>
<summary><b>🐧 Linux</b> — X11 &amp; Wayland</summary>

### Status

| Platform | Backend | Status |
| --- | --- | --- |
| **Linux / X11** | Native X11 backend | ✅ Working: capture → detect → safe replacement → injected-event suppression, exclusions, hotkeys, tray, floating indicator, autostart, settings, and best-effort secure-input handling |
| **Linux / Wayland** | Opt-in `evdev`/`uinput` backend; X11/XWayland & portal fallbacks | ✅ Runtime-exercised on GNOME: observation-mode replacement, bounded keyboard grabs with ordered replay, paste or layout-switch injection, terminal detection, and an optional GNOME Shell bridge for exact per-window layout and window identity |

### Install from a release

Download `retype_<version>_amd64.deb` from
[GitHub Releases](https://github.com/darqus/retype/releases/latest) and install it
with your package manager, for example:

```sh
sudo apt install ./retype_<version>_amd64.deb
```

### Build and install from source

Requires Rust **1.89+**. Build and install for the current user (binary to
`~/.local/bin/retype`, desktop entry, icon, man page, and a systemd user unit
that is installed but not enabled):

```sh
git clone https://github.com/darqus/retype.git
cd retype
packaging/linux/install.sh
```

To build a Debian package instead, run `packaging/linux/build-deb.sh` (or reuse
a release binary with
`RETYPE_BINARY=target/release/retype packaging/linux/build-deb.sh`).

### Start and diagnose

```sh
retype --diagnose          # session, layouts, config, and backend capabilities
retype                     # start the desktop agent
retype --settings          # open the settings window
retype --autostart-enable  # start Retype at login (optional)
```

### Wayland input access

For automatic switching in native Wayland apps, grant input access explicitly.
This installs a udev rule with keylogger-level access for the seat user, so
review it first:

```sh
retype input-access request
# or inspect/remove later:
retype input-access status
retype input-access revoke
```

### Linux and Wayland notes

- A native X11 session gets the full backend, including the floating indicator.
- `retype` chooses the privileged `evdev`/`uinput` backend on Wayland when input
  access is granted; otherwise it falls back to X11/XWayland (or `GlobalShortcuts`
  portals in `retype wayland`). Force a mode with `retype x11` or `retype wayland`.
- Replacements grab keyboards only for a bounded transaction (1.5 s watchdog);
  Retype never owns the input path for its lifetime.
- No AT-SPI listeners or field-text queries run by default. AT-SPI field checks
  can be enabled explicitly with `RETYPE_FIELD_TEXT=1`.
- The optional GNOME Shell extension in
  `packaging/gnome-shell/retype-layout@retype` shares the exact per-window layout
  and focused window identity with the daemon.
- For a supervised daemon, `packaging/linux/retype.service` is a systemd user
  unit (installed, never enabled automatically). Run
  `systemctl --user enable --now retype.service` to use it.
- During development, `scripts/dev-sync.sh` rebuilds, installs, and restarts the
  daemon (reusing an active systemd unit automatically) and verifies the running
  binary hash. It never enables `RETYPE_DEBUG` on its own.
- Optional `RETYPE_EVDEV_DEVICES=/dev/input/event3,/dev/input/event5` restricts
  Wayland capture (and hotplug) to specific devices.

### Limitations

- Wayland restricts global key capture by design. Without input permissions,
  Retype can bind hotkeys through the `GlobalShortcuts` portal and operate on
  XWayland clients, but cannot auto-switch native Wayland apps.
- A 24-hour `xdotool`-driven X11 soak stayed memory-stable but lost 6 of
  334,365 typed spaces; a 300-second physical-typing soak was clean. Closing that
  rare interleaving window is tracked in
  [`openspec/changes/punto-parity/tasks.md`](openspec/changes/punto-parity/tasks.md).

</details>

<details>
<summary><b>🪟 Windows</b> — Windows 10/11</summary>

### Status

| Platform | Backend | Status |
| --- | --- | --- |
| **Windows 10/11** | Keyboard hook, layout control, Unicode injection, shared agent | 🟡 Runtime-exercised on a real Windows desktop: CLI, config/rules/snippets, autostart registry, layout enumeration and switching, Unicode injection/backspace/caret, full `ghbdtn` → `привет` replacement on a Win32 Edit control, full agent E2E in both directions (`руддщ ` → `hello ` and `hf,jnftn ` → `работает `) through the real low-level hook with test-tagged synthetic input, clipboard history and diary capture, settings/history/diary/search windows, branded tray icon and menu with live auto-switch state, tray commands, `RegisterHotKey` chords, live `reload`/`restart`/`layout`, elevated restart preserving `--config`, and single-instance guarding. Physical-keyboard automatic switching through the low-level hook still awaits the manual hardware matrix |

### Install from a release

Download `retype-<version>-setup.exe` from
[GitHub Releases](https://github.com/darqus/retype/releases/latest) and run the
Inno Setup installer. The installer is unsigned; signing with `signtool` is a
release step that needs a certificate.

### Build from source

```powershell
cargo build --release -p retype-app-windows
# Binary: target\release\retype-win.exe
```

An Inno Setup script is provided at `packaging/windows/retype.iss`:

```powershell
iscc /DAppVersion=<version> packaging\windows\retype.iss
```

The binary supports `run`, `--diagnose`, `--config <path>`, text tools,
`config`, `rules`, `snippets`, `clipboard`, `history`, `diary`, `sound`,
`search`, `verify`, `layouts`, `suggestions`, `words`, `update`, `data`,
`--settings`, `reload`, `restart`, `layout`, autostart, and the tray/hotkey
agent. Settings saved in the shared window can be reloaded into a running agent
(including detector and hotkey changes); restarting the agent is also available
from the settings window.

The Windows shell is verified by the Windows-target test suite, Wine runtime
checks, and the ignored native desktop test:

```powershell
cargo test -p retype-windows --test windows_runtime -- --ignored --test-threads=1
```

### Limitations

- Physical-keyboard automatic switching still needs the manual matrix in
  [`docs/TESTING.md`](docs/TESTING.md).
- The installer is unsigned and signed packages remain a release step.

</details>

<details>
<summary><b>🍎 macOS</b> — macOS 12+</summary>

### Status

| Platform | Backend | Status |
| --- | --- | --- |
| **macOS 12+** | CGEventTap, TIS, CGEvent injection, AX context | 🟡 Cross-built with `aarch64-apple-darwin`; shares the tested Rust core and supports configured pairs/dictionaries, settings UI, clipboard history/diary, sounds, hotkeys, selection tools, menu actions, and the same CLI set as Windows. Not yet runtime-tested on real macOS hardware |

### Install from a release

Download the macOS DMG or zip from
[GitHub Releases](https://github.com/darqus/retype/releases/latest). New
releases publish `Retype-<version>-macos-universal.zip` and
`Retype-<version>-macos-universal.dmg` (Apple Silicon + Intel) plus
`update-macos-aarch64.txt` and `update-macos-x86_64.txt`. The older `v0.1.3`
release contains only the arm64 `Retype-0.1.3.zip`.

Open the DMG and drag `Retype.app` into Applications, or unzip the archive and
run:

```sh
./packaging/macos/install.sh /path/to/Retype.app
```

On first launch, grant **Accessibility**, **Input Monitoring**, and event
posting in System Settings → Privacy & Security. The app asks for them on
startup, and `retype-mac --diagnose` reports their state; the Settings →
Troubleshooting page also shows them on macOS. Release builds are Developer ID
signed and notarized when the `MACOS_*` repository secrets are configured;
otherwise they are ad-hoc signed and macOS may ask you to confirm the first
launch.

### Build from source

```sh
./packaging/macos/make-app.sh
# Produces dist/Retype.app (menu bar agent; universal arm64+x86_64 when both
# Rust targets are installed, or set RETYPE_UNIVERSAL=1)
```

`RETYPE_UNIVERSAL=1` builds both `aarch64-apple-darwin` and
`x86_64-apple-darwin` and joins them with `lipo`. `RETYPE_CODESIGN_IDENTITY`
selects a Developer ID certificate; without it the app is ad-hoc signed.
`packaging/macos/package-dmg.sh` creates the universal DMG and zip, and
`packaging/macos/notarize.sh` submits an app or DMG to Apple's notary service
and staples the ticket.

### Uninstall

```sh
./packaging/macos/uninstall.sh --purge-data
```

The script quits Retype, removes the `com.retype.agent` LaunchAgent, removes
`Retype.app`, and with `--purge-data` removes settings, clipboard history,
diary, and caches. Without `--purge-data`, user data is kept. Use `--keep-app`
to remove only the LaunchAgent/agent state.

### CLI and tests

The binary supports `run`, `--diagnose`, `--config <path>`, text tools,
`config`, `rules`, `snippets`, `clipboard`, `history`, `diary`, `sound`,
`search`, `verify`, `layouts`, `suggestions`, `words`, `update`, `data`,
`--settings`, `reload`, `restart`, `quit`, `layout`, autostart, and the menu
bar/hotkey agent.

The macOS shell is cross-built and cross-Clippy checked, and its pure
key/layout tables are tested on Linux:

```sh
cargo test -p retype-core -p retype-agent -p retype-config -p retype-desktop -p retype-startup -p retype-update -p retype-macos -p retype-sound -p retype-app-macos
```

### Limitations

- Not yet runtime-tested on real macOS hardware.
- Signing/notarization requires Apple Developer secrets; without them the build
  is ad-hoc signed.
- `v0.1.3` was published as an `arm64`-only ad-hoc signed zip; use the
  universal build from a later release for Intel Macs.

</details>

**Honest limitations:**

- Windows has been exercised on a real Windows desktop (including the shared
  UI windows and the replacement executor against a real Edit control), but
  physical-keyboard automatic switching through the low-level hook still needs
  the manual matrix in [`docs/TESTING.md`](docs/TESTING.md), and signed
  packages remain a release step. macOS still needs real-hardware runtime
  testing. All three platforms share the switching core, hotkeys, selection
  tools, tray/menu actions, autostart, updates, sounds, CLI, and the egui
  settings/history/diary windows (`retype-desktop`); the floating X11 layout
  indicator remains X11-only.
- A 24-hour `xdotool`-driven X11 soak stayed memory-stable but lost 6 of 334,365
  typed spaces; a 300-second physical-typing soak was clean. Closing that rare
  interleaving window is tracked in
  [`openspec/changes/punto-parity/tasks.md`](openspec/changes/punto-parity/tasks.md).
- Wayland restricts global key capture by design. Without input permissions,
  Retype can bind hotkeys through the `GlobalShortcuts` portal and operate on
  XWayland clients, but cannot auto-switch native Wayland apps.

## Everyday commands

Run `retype --help` for the full list.

```sh
retype --settings [section]          # settings UI (General, Hotkeys, Snippets, ...)
retype --diagnose                    # diagnose session, layouts, and input access
retype case "hELLO"                  # invert case -> "Hello"
retype snippets list                 # list configured text expansions
retype snippets add "brb => be right back|"
retype rules list                    # show conversion rules
retype config export settings.conf   # portable settings backup
```

## Updates

Update checks are **off by default** (`update-check = false`): no network request
is made at startup, from the tray/menu bar, from Settings → Updates, or by
`retype update check` / `retype update download`. A disabled check prints how to
enable it instead.

When enabled (`retype config set update-check true`), Retype checks the signed
manifest once at startup and on explicit request — there is no background timer.
On all three platforms the manifest is an Ed25519-signed text file:

```text
version = 0.2.0
url = https://github.com/darqus/retype/releases/latest/download/retype_0.2.0_amd64.deb
sha256 = <hex SHA-256 of the package>
signature = <hex Ed25519 signature of the lines above>
```

The default manifest URL is
`https://github.com/darqus/retype/releases/latest/download/update-<os>-<arch>.txt`
(for example `update-linux-x86_64.txt`); `update-url` overrides it with another
URL or a local path. The verification key is `update-key` when set, otherwise
the build-time `RETYPE_UPDATE_KEY`, otherwise the built-in project key.

```sh
retype update check                # check the signed manifest (opt-in network)
retype update download [dir]       # download + verify SHA-256, never install
retype update verify <manifest> <file>   # verify a manifest signature and file hash
retype update keygen <key-file>    # create an Ed25519 signing key (0600 on Unix)
retype update sign <manifest> <key-file>
```

Downloading happens only after an explicit click or command: **Download and
verify** in Settings → Updates, **Download update** in the Linux tray, **Check
for updates** in the Windows tray / macOS menu bar (which asks before
downloading), or `retype update download`. The package is fetched into the data
directory's `updates/` folder via `.part` temporary files, checked against the
manifest's `sha256`, and only then placed under its final name; Retype never
runs or installs it. Use the revealed folder (Linux `xdg-open`, Windows Explorer
`/select`, macOS Finder `-R`) and install the package manually with your package
manager or OS installer.

Network access uses the system `curl` (`curl.exe` on Windows) with connect/total
timeouts, `http`/`https`-only protocol restrictions, and size limits. The
manifest signature is checked before any download is offered.

## Conversion rules

Rules are persisted in `config.conf` and evaluated before detection:

```ini
rule = API => deny, exact, sensitive, priority=10
rule = env => convert, prefix, insensitive
rule = Password: => deny, contains
```

- **Match modes:** `exact`, `prefix`, `contains`.
- **Actions:** `convert` (always switch), `deny` (never switch).
- **Case & priority:** `sensitive` or `insensitive`, with optional `priority=N`.

The `no-switch = token` setting remains a backward-compatible exact,
case-insensitive deny rule. Rules can also be edited from the settings window or
via `retype rules add|remove|enable|disable`.

## Build and test

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run --release -p retype-core --example bench
```

Measured on Linux x86_64 (release, 12-core development machine): layout
conversion ~0.33 µs/op, detection ~1.1 µs/op, and a full engine token
(7 characters) ~43 µs. The hook budget is 5 ms p99. Numbers vary with CPU
frequency and load; re-run the benchmark before comparing.

<details>
<summary><strong>Cargo Scripts (VS Code panel &amp; CLI)</strong></summary>

The workspace exposes scripts in `[workspace.metadata.scripts]` for the VS Code
**Cargo Scripts** panel:

- `build`, `check`, `test`, `fmt`, `fmt-check`, `lint`, `lint-strict`
- `run`, `run-x11`, `settings`, `diagnose`
- `ui`, `ui-manual`, `sandbox`, `live-x11`
- `stress`, `soak`, `e2e-matrix`, `focus-e2e`, `wayland-e2e`, `snippet-e2e`
- `lock-check`, `atspi-check`, `portal-check`

Run them from a terminal with `cargo run-script <name>` after installing the
runner once:

```sh
cargo install cargo-run-script
```

</details>

## Documentation

The project uses [OpenSpec](https://openspec.dev/docs). With the CLI installed,
run `openspec validate add-retype-mvp` or `openspec show add-retype-mvp`.

| Document | What it covers |
| --- | --- |
| [`docs/FEATURE_MATRIX.md`](docs/FEATURE_MATRIX.md) | Punto Switcher features vs. current implementation |
| [`docs/PACKAGING.md`](docs/PACKAGING.md) | Packages, install scripts, and OS-specific metadata |
| [`docs/TESTING.md`](docs/TESTING.md) | Automated and manual test matrices for Windows/macOS and Linux |
| [`docs/THREAT_MODEL.md`](docs/THREAT_MODEL.md) | Security assumptions, protected paths, and residual risks |
| [`docs/SPEC_STATUS.md`](docs/SPEC_STATUS.md) | Line-by-line status of every tracked requirement |
| [`openspec/project.md`](openspec/project.md) | Product context, goals, and non-goals |
| [`openspec/changes/add-retype-mvp/specs/core/spec.md`](openspec/changes/add-retype-mvp/specs/core/spec.md) | The MVP behavior contract |

Russian translation: [`README.ru.md`](README.ru.md).

## Principles

- **Fast:** bounded work in the keyboard hook; no disk or UI on the hot path.
- **Safe:** never touch secure input; verify before deleting text; always
  possible to undo.
- **Private:** no network by default, no telemetry, no typed text in logs.
- **Cross-platform:** one pure Rust core; thin OS backends.
- **Honest:** on platforms such as Wayland, unsupported features are reported
  instead of silently failing.

## Workspace layout

```text
crates/
├── retype-core         # pure logic, no OS dependencies
├── retype-agent        # shared decisions: Agent, replacement, exclusions
├── retype-config       # shared settings and platform config paths
├── retype-startup      # shared autostart (desktop file, LaunchAgent, registry)
├── retype-update       # shared signed update checks, downloads, dialogs
├── retype-sound        # shared feedback sounds (Linux players / Windows PlaySound / macOS afplay)
├── retype-desktop      # shared egui settings, history/diary storage and viewers
├── retype-platform     # platform traits and shared types
├── retype-linux        # X11 backend, Wayland detection
├── retype-wayland      # privileged evdev/uinput backend, GlobalShortcuts
├── retype-windows      # Windows backend (hook, layout, injection)
├── retype-macos        # macOS backend (event tap, TIS, CGEvent, AX)
├── retype-app          # Linux desktop agent, tray, settings
├── retype-app-windows  # thin Windows agent shell
├── retype-app-macos    # thin macOS agent shell
└── retype-testbed      # developer harness for the input path
```

The decision loop is shared: the Linux daemon and the Windows and macOS shells
drive `retype_agent::Agent`. Dictionaries, learned words, and sound playback
are shared too (`retype-config` and `retype-sound`), and platform crates only
provide OS primitives.

## License

Retype is available under the [MIT License](LICENSE).
