# Change: add-rust-testbed

## Why

Live input debugging relied on throwaway shell and Python snippets that were
never part of the project: virtual keyboard helpers, clipboard probes, and a
pty model of the shell. They were written, used once, and deleted, so every
session started from scratch and nothing could be rerun.

The project is written in Rust; its developer tooling should be too.

## What Changes

- Add `retype-testbed`, a developer binary in the workspace.
- Commands:
  - `type <text> [delay-ms] [wait-file]` - type on a virtual keyboard.
  - `click <x> <y>` - click with a virtual absolute pointer (0..32767).
  - `vkbd <seconds>` - dump events emitted by the Retype virtual keyboard.
  - `pty <bytes>` - feed escaped bytes to an interactive bash in a pty and
    print what it renders, to model the target application without touching
    the user's session.
  - `x11 <text>` - start an isolated `Xvfb` server, an `xterm` and the daemon,
    type `text` with `xdotool`, and print exactly what the window received.
    This closes the loop without the user's desktop: no screen recordings
    needed and no keystrokes outside the test display.
  - `x11 --paste <text>` - stage `text` in the clipboard and paste it into the
    isolated window, exercising the clipboard path the Wayland backend uses
    for replacements.
  - `sandbox x11 [options] <text>` - run the isolated X11 loop inside
    Bubblewrap with private `/tmp` and `/dev`, excluding host displays and
    input devices.
- Unit tests for the escaped-byte parser and the X11 argument/socket helpers.

## Impact

- New crate: `crates/retype-testbed` (Linux only, no runtime dependency).
- No change to shipped binaries or their dependencies.
