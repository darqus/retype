# Design: Retype desktop layout switcher

## Context

Retype is a keyboard-layout switcher. It must observe keystrokes globally,
decide whether the current word was typed in the wrong layout, rewrite that
word, and switch the OS layout. These operations are OS-specific and
security-sensitive. The core decision logic must remain pure and testable.

## Goals

- One platform-independent core for buffering, detection, rules, conversion,
  auto-correction, and history models.
- Thin platform adapters for key capture, key injection, layout control,
  foreground-app identity, clipboard, tray, hotkeys, permissions, and
  autostart.
- No text leaves the machine. No text is logged by default.
- A failed replacement must never leave the user worse off than before it
  started.

## Non-goals

- Supporting mobile, web, or remote sessions.
- Implementing an IME or a full keyboard-layout editor.
- Cloud dictionaries or online language detection.

## Architecture

```
┌──────────────────────────────────────────────────────────────┐
│ UI: tray menu, floating indicator, settings window            │
├──────────────────────────────────────────────────────────────┤
│ Core (no OS access):                                         │
│  token buffer → rules/exclusions → detector → action planner │
│  conversion engine · autocorrect · history models            │
├──────────────────────────────────────────────────────────────┤
│ Platform trait:                                               │
│  key capture · key injection · layout get/set · app context   │
│  clipboard · hotkeys · tray · permissions · autostart        │
├──────────────────────────────────────────────────────────────┤
│ Backends: Windows | macOS | Linux/X11 | Linux/Wayland          │
└──────────────────────────────────────────────────────────────┘
```

Suggested Rust workspace:

- `crates/retype-core` - pure logic, no OS dependencies.
- `crates/retype-platform` - traits and shared platform types.
- `crates/retype-windows`, `retype-macos`, `retype-linux` - backends.
- `crates/retype-ui` - tray, indicator, settings.
- `crates/retype-cli` / `retype-app` - binary, configuration, lifecycle.
- `assets/` - dictionaries, transliteration tables, sounds, icons.

The core crate must not depend on a GUI toolkit and must run under
`cargo test` on all three operating systems.

## Event pipeline

1. Platform hook receives a key event with a monotonic timestamp.
2. Injected events are recognized and dropped (re-entrancy guard).
3. Secure-input or hard-excluded context short-circuits the pipeline.
4. The token buffer is updated (character, Backspace, boundary, cursor move,
   focus change, IME composition).
5. Rules and exclusions are evaluated in priority order.
6. The detector scores the token and its converted candidates.
7. An action is planned (`None`, `Switch { target_layout }`,
   `Replace { text }`, `Autocorrect { text }`, `Undo`).
8. The executor performs the action as a transaction.
9. Feedback (tray, sound) is emitted asynchronously.

The hook callback must do bounded work only. Any disk or UI work is queued to
a worker thread.

## Detection strategy

- Maintain language models (character n-grams plus a word-frequency list)
  for every supported language.
- Score the typed token and each candidate produced by the layout registry.
- Switch only when the typed token is implausible and a candidate is
  plausible, or when the candidate wins by a configured margin.
- Decide early only with strong evidence; otherwise wait for a word boundary.
- Never switch tokens that look like passwords, URLs, e-mail addresses,
  code identifiers, or that mix digits, symbols, and case.
- The models and thresholds are configuration data, so behavior can be tuned
  without changing the state machine.

The exact model format is an implementation detail. Behavior is specified in
`auto-switch/spec.md`.

## Replacement transaction

A replacement is a best-effort transaction:

1. Verify the target is editable and not secure.
2. Verify the target layout is available and switch it.
3. Delete the typed token with Backspace, counting grapheme clusters.
4. Type the converted token.
5. If a step fails, attempt rollback (restore layout, retype original).

Input arriving during the transaction is queued and replayed afterwards.
The transaction has a hard timeout. The implementation never waits
indefinitely on the OS input queue.

## Platform notes

- **Windows:** low-level keyboard hook, `SendInput`, UI Automation for the
  focused element, window/process identity, `RegisterHotKey`, Shell_NotifyIcon.
  Elevated target windows require an elevated Retype; detect and explain.
- **macOS:** `CGEventTap` for capture and injection (requires Accessibility
  and Input Monitoring), Text Input Source APIs for layout, Accessibility
  APIs for the focused element, `NSStatusItem` for the menu bar, login item
  for autostart. `IsSecureEventInputEnabled` and focused-field traits gate
  secure input.
- **Linux X11:** XRecord or XInput2 for capture, XTEST for injection, XKB for
  layout group control, StatusNotifier/AppIndicator or a tray fallback,
  `.desktop` autostart.
- **Linux Wayland:** global capture is not generally permitted. Provide:
  - a privileged `evdev`/`uinput` backend when the user grants device access;
  - compositor/portal global shortcuts where available;
  - a degraded mode with indicator and clipboard/selection actions only.
  The settings UI must state exactly which features are unavailable.

## Data model

- `config.toml` - versioned user settings.
- `rules.toml` - user switching rules and exceptions.
- `replacements.toml` - auto-correction snippets.
- `exclusions.toml` - per-app exclusions.
- `clipboard` - memory only by default; optional encrypted persistence.
- `diary` - encrypted store, unlocked with the user's password.
- `dictionaries/` - bundled language models and layout definitions.

All user files live in the platform config directory and are written
atomically. Diary and optional clipboard persistence use authenticated
encryption with a key derived from the user's password.

## Security and privacy

- No network access by default; updates are opt-in.
- No telemetry.
- Never store text from secure input.
- Memory-only clipboard history by default.
- Logs contain event categories, never typed text.
- Files are created with user-only permissions.

## Testing

- Core unit tests with synthetic key streams (RU/EN, mixed case, digits,
  punctuation, backspace, cursor moves).
- Property tests: conversion round-trip where the mapping is bijective;
  replacement never loses grapheme clusters.
- Golden tests: "ghbdtn" → "привет", "пщщв ьщктштп" → "good morning",
  "Цштвщцы" → "Windows".
- Platform integration tests behind feature flags and CI runners.
- Fuzzing of layout tables, rules, and clipboard payloads.
- Manual test matrices for permission flows and secure input.

## Risks and open questions

- Wayland support is inherently limited; the product must communicate this.
- Some applications (terminals, IDEs, Electron apps, games) handle synthetic
  input differently; per-app exclusions are the escape hatch.
- macOS secure input can be global and may block all capture.
- Language detection quality depends on bundled dictionaries and their
  licensing.
- Password-field detection is heuristic on some toolkits; conservative
  behavior is required.
