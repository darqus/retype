# Retype

A fast, privacy-first keyboard layout switcher for Windows, macOS, and Linux,
inspired by Punto Switcher. It notices that a word was typed in the wrong
layout and fixes it.

**Status:** M0 core complete; M1 Linux/X11 MVP complete. M2 Windows has a
compile-checked backend: low-level keyboard capture, layout control,
foreground app identity, Unicode injection, Backspace, and password-style
detection. The Linux daemon loop
(capture → detect → safe replacement → injected-event suppression) works,
with exclusions, global hotkeys, tray, floating indicator, XDG autostart,
settings persistence, AT-SPI secure-input detection, and Wayland detection.
Next: Windows keyboard hook and tray, then M3 macOS.

## Build and test

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run --release -p retype-core --example bench
```

Measured on Linux x86_64 (release): layout conversion ~164 ns/op, detection
~0.71 µs/op, full engine token ~1.11 µs/op. The hook budget is 5 ms p99.
Numbers vary with CPU frequency and load; re-run the benchmark before
comparing.

## Read this first

| Document | What it gives you |
| --- | --- |
| [`openspec/project.md`](openspec/project.md) | Product context, platforms, goals, non-goals |
| [`openspec/changes/add-retype-mvp/proposal.md`](openspec/changes/add-retype-mvp/proposal.md) | One-page MVP scope |
| [`openspec/changes/add-retype-mvp/specs/core/spec.md`](openspec/changes/add-retype-mvp/specs/core/spec.md) | The behavior contract |
| [`openspec/changes/add-retype-mvp/design.md`](openspec/changes/add-retype-mvp/design.md) | Architecture and platform plan |
| [`openspec/changes/add-retype-mvp/tasks.md`](openspec/changes/add-retype-mvp/tasks.md) | Milestones M0-M4 |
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
  session and says so. With XWayland it can still see X11 clients, but not
  native Wayland applications.
- A privileged `evdev`/`uinput` backend and compositor portal shortcuts are
  planned, not part of the MVP.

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
├── retype-platform     # platform traits and shared types
├── retype-linux        # X11 backend, Wayland detection
├── retype-windows      # Windows backend (hook, layout, injection)
├── retype-app          # Linux desktop agent, tray, settings
└── retype-app-windows  # thin Windows agent shell
```

The decision loop is shared: both the Linux daemon and the Windows shell drive
`retype_agent::Agent`. Platform crates only provide OS primitives.

## Working with the specs

The project uses [OpenSpec](https://openspec.dev/docs). If the CLI is installed:

```sh
openspec validate add-retype-mvp
openspec show add-retype-mvp
```

The MVP spec deliberately stays small. The larger `add-retype-desktop-switcher`
change keeps the detailed behavior for later features such as the diary,
clipboard history, auto-correction, and the floating indicator.
