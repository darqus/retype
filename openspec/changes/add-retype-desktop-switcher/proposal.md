# Change: add-retype-desktop-switcher

> **Status:** backlog reference. The active MVP scope is
> [`../add-retype-mvp/`](../add-retype-mvp/).

## Why

People regularly type whole words in the wrong keyboard layout. Existing
switchers are Windows/macOS-only, closed source, or platform-specific. Retype
should provide the same everyday benefit on Windows, macOS, and Linux with a
Rust core that is testable, privacy-first, and explicit about platform
limitations.

## What Changes

- Add a data-driven layout registry and bidirectional layout conversion for
  the configured layout pair.
- Add automatic layout switching based on language plausibility of the typed
  token, with user rules, exceptions, cancel/undo, and secure-input protection.
- Add safe text replacement (delete + retype) and clipboard-based conversion
  of selected text.
- Add global, configurable hotkeys for conversion, transliteration, case
  inversion, number-to-words, toggling auto-switch, and auxiliary actions.
- Add per-application context: exclusions, optional per-app layout memory,
  elevation and permission handling.
- Add a tray indicator, an optional floating indicator, and a settings UI.
- Add P1 features: auto-correction, sounds, clipboard history, and an
  encrypted diary.
- Define a platform support matrix and explicit degraded behavior on Wayland.
- Define privacy, security, performance, and reliability requirements.

## Impact

- Affected specs: `layout-core`, `auto-switch`, `text-replacement`,
  `autocorrect`, `app-integration`, `hotkeys`, `indicator-and-menu`,
  `settings-and-sounds`, `text-history`, `platform-support`,
  `privacy-security`, `performance-reliability`.
- Affected code: new Rust workspace; no existing code is modified.
- User impact: new application.
- Compatibility: Windows 10+, macOS 12+, Linux X11; Wayland limited.
- Data: local configuration only; diary and clipboard persistence are
  opt-in and protected.
