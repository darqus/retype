# Retype

A fast, privacy-first keyboard layout switcher for Windows, macOS, and Linux,
inspired by Punto Switcher. It notices that a word was typed in the wrong
layout and fixes it.

**Status:** the shared MVP core is complete; Linux/X11 and the privileged
Linux/Wayland evdev/uinput backend are runtime-exercised, and Windows/macOS
backends type-check and share the tested core.

- **Linux/X11:** working daemon (capture → detect → safe replacement →
  injected-event suppression), exclusions, hotkeys, tray, floating indicator,
  autostart, settings, best-effort secure input, Wayland detection.
- **Linux/Wayland:** opt-in evdev/uinput backend with observation-mode
  replacement (quiet-window preflight, bounded per-replacement keyboard grab
  with ordered replay of captured keys, abort-before-delete on pending input,
  paced uinput backspaces), layout-switch
  or paste injection, terminal detection from the foreground app, no AT-SPI
  listeners or field queries by default, and an optional GNOME Shell bridge for
  the exact per-window layout, window id, and focused application.
- **Windows:** keyboard hook, layout control, foreground identity, Unicode
  injection, Backspace, password-style detection, and a shared-Agent shell.
  Checked with `x86_64-pc-windows-gnu`.
- **macOS:** CGEventTap capture, TIS layout control, CGEvent injection, AX
  foreground context, secure-input detection, and a shared-Agent shell.
  Checked with `aarch64-apple-darwin`.

Windows and macOS runtime behavior has not been tested yet. Remaining work
includes real-machine runtime matrices, closing or explaining the rare
input-loss window seen in the xdotool-based 24-hour soak (memory stayed
stable, but 6 of 334365 typed spaces were lost; a 300 s physical-typing soak
was clean), signed packages, and the parity items tracked in
`openspec/changes/punto-parity/tasks.md`.

## Build and test

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run --release -p retype-core --example bench
```

## Conversion rules

Rules are persisted in `config.conf` and are evaluated before detection:

```ini
rule = внж => deny, exact, sensitive, priority=10
rule = ы => convert, prefix, insensitive
rule = Логин: => deny, contains
```

Match modes are `exact`, `prefix`, and `contains`. Actions are `convert` and
`deny`. The `no-switch = token` setting remains a backward-compatible exact,
case-insensitive deny rule.

## Cargo Scripts

The workspace is configured for the VS Code **Cargo Scripts** panel through
`[workspace.metadata.scripts]` in `Cargo.toml`. The available entries include:

- `build`, `check`, `test`, `fmt`, `fmt-check`, `lint`, `lint-strict`
- `run`, `run-x11`, `settings`, `diagnose`
- `ui`, `ui-manual`, `sandbox`, `live-x11`
- `stress`, `soak`, `e2e-matrix`, `focus-e2e`, `wayland-e2e`, `snippet-e2e`
- `lock-check`, `atspi-check`, `portal-check`

Run the same commands from a terminal with `cargo run-script <name>`. Install
the runner once with:

```sh
cargo install cargo-run-script
```

Measured on Linux x86_64 (release, 12-core development machine): layout
conversion ~0.33 µs/op, detection ~1.1 µs/op, and a full engine token
(7 characters) ~43 µs. The hook budget is 5 ms p99. Numbers vary with CPU
frequency and load; re-run the benchmark before comparing.

## Read this first

| Document | What it gives you |
| --- | --- |
| [`openspec/project.md`](openspec/project.md) | Product context, platforms, goals, non-goals |
| [`openspec/changes/add-retype-mvp/proposal.md`](openspec/changes/add-retype-mvp/proposal.md) | One-page MVP scope |
| [`openspec/changes/add-retype-mvp/specs/core/spec.md`](openspec/changes/add-retype-mvp/specs/core/spec.md) | The behavior contract |
| [`openspec/changes/add-retype-mvp/design.md`](openspec/changes/add-retype-mvp/design.md) | Architecture and platform plan |
| [`openspec/changes/add-retype-mvp/tasks.md`](openspec/changes/add-retype-mvp/tasks.md) | Milestones M0-M4 |
| [`docs/FEATURE_MATRIX.md`](docs/FEATURE_MATRIX.md) | Punto Switcher features vs. current implementation |
| [`docs/SPEC_STATUS.md`](docs/SPEC_STATUS.md) | Line-by-line status of every tracked requirement |
| [`docs/TESTING.md`](docs/TESTING.md) | Automated and manual test matrix for Windows/macOS |
| [`docs/THREAT_MODEL.md`](docs/THREAT_MODEL.md) | Protected and unprotected security assumptions |
| [`docs/PACKAGING.md`](docs/PACKAGING.md) | Package and install on Linux, Windows, and macOS |
| [`openspec/changes/add-retype-desktop-switcher/`](openspec/changes/add-retype-desktop-switcher/) | Detailed backlog reference (not active scope) |

## Principles

- **Fast:** bounded work in the keyboard hook; no disk or UI on the hot path.
- **Safe:** never touch secure input; verify before deleting text; always
  possible to undo.
- **Private:** no network by default, no telemetry, no typed text in logs.
- **Cross-platform:** one pure Rust core; thin OS backends.
- **Honest:** on platforms such as Wayland, unsupported features are reported
  instead of silently failing.

## Linux and Wayland

- A native X11 session gets the full backend.
- On Wayland, global key capture is restricted by design. Retype detects the
  session and reports the limitation.
- An experimental privileged `evdev`/`uinput` backend is available with
  `retype wayland` (or the default agent when input access is granted). It
  captures physical keyboards and injects through a virtual keyboard for
  native Wayland and XWayland applications alike. Explicit input access can
  be inspected, requested, or revoked with
  `retype input-access status|rules|request|revoke`, or with
  `packaging/linux/retype-input-access.sh install|uninstall|status`.
- Replacements grab the keyboards only for their bounded transaction (200 ms
  watchdog); the backend does not own the input path for its lifetime.
- The optional GNOME Shell extension in
  `packaging/gnome-shell/retype-layout@retype` shares the exact per-window
  layout and the focused window identity with the daemon.
- Without input access, `retype wayland` binds hotkeys through the
  compositor's `GlobalShortcuts` portal and automatic switching for native
  Wayland applications is unavailable; X11/XWayland clients can still use the
  X11 backend.
- `packaging/linux/install.sh` installs `~/.local/share/applications/retype.desktop`
  and the user unit `~/.config/systemd/user/retype.service` (not enabled for
  boot). Start it for the session with `systemctl --user start retype.service`
  or run `scripts/dev-sync.sh --systemd` to rebuild, restart under the unit, and
  verify the running binary hash. `scripts/dev-sync.sh` reuses an active unit
  automatically and never enables `RETYPE_DEBUG` by itself.
- Optional `RETYPE_EVDEV_DEVICES=/dev/input/event3,/dev/input/event5` restricts
  Wayland capture (and hotplug) to the listed devices — useful for dedicated
  macro keyboards and isolated tests.

## Platform plan

1. Linux/X11 (current development environment)
2. Windows 10/11
3. macOS 12+
4. Wayland in the modes the compositor actually allows

## Planned workspace

```
crates/
├── retype-core         # pure logic, no OS dependencies
├── retype-agent        # shared decisions: Agent, replacement, exclusions
├── retype-config       # shared settings and platform config paths
├── retype-startup      # shared autostart (desktop file, LaunchAgent, registry)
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

The decision loop is shared: the Linux daemon and the Windows and macOS
shells drive `retype_agent::Agent`. Platform crates only provide OS primitives.

## Working with the specs

The project uses [OpenSpec](https://openspec.dev/docs). If the CLI is installed:

```sh
openspec validate add-retype-mvp
openspec show add-retype-mvp
```

The MVP spec deliberately stays small. The larger `add-retype-desktop-switcher`
change keeps the detailed behavior for later features such as the diary,
clipboard history, auto-correction, and the floating indicator.
