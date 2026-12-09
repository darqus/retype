# Change: add-retype-mvp

## Why

Typing a whole word in the wrong keyboard layout is a daily annoyance. Retype
should fix it quickly, safely, and on every desktop OS. The first version must
be small enough to build and verify, but useful enough to use every day.

## What Changes

- Add a pure Rust core: layout conversion, token buffering, plausibility
  detection, and user rules.
- Add a desktop agent: automatic switching, manual conversion, undo, global
  hotkeys, per-application exclusions, tray indicator, and persisted settings.
- Add a platform layer. Linux/X11 is the first backend because it is the
  current development environment; Windows and macOS follow behind the same
  interface.
- Keep privacy non-negotiable: no network by default, no telemetry, and no
  handling of secure input.

## MVP scope

### In

- Russian/English layout pair (data-driven layouts).
- Automatic switching with a conservative detector.
- Manual conversion of the selection or the last word.
- Undo and cancel.
- Rules, exceptions, and per-application exclusions.
- Secure-input and password protection.
- Global hotkeys, tray indicator, settings persistence, autostart.
- Linux/X11 backend, then Windows, then macOS.
- Performance and reliability budgets.

### Out (later)

- Diary, clipboard history, auto-correction, transliteration, number-to-words,
  floating indicator, sounds.
- Full Wayland support (explicitly degraded).
- Additional languages and layouts beyond the data-driven foundation.

## Success criteria

- A user typing in the wrong layout gets the word fixed with one visible
  action and can undo it.
- Correctly typed, ambiguous, password-like, and secure-field text is never
  modified.
- The keyboard hook stays within its latency budget and never loses keys.
- The same core passes tests on all three platforms.

## Impact

- Affected specs: one MVP capability in `specs/core/spec.md`.
- Affected code: new Rust workspace; no existing code.
- Data: local configuration only.
- The detailed `add-retype-desktop-switcher` change is kept as a backlog
  reference, not as the active scope.
