# Design: Retype MVP

## Shape

```
retype-core      pure logic: layouts, conversion, buffer, detector, rules
retype-platform  traits: capture, inject, layout, app context, clipboard,
                 hotkeys, tray, permissions, autostart
retype-linux     X11 backend first; Wayland capability detection
retype-windows   Windows backend (phase 2)
retype-macos     macOS backend (phase 3)
retype-app       desktop agent, tray, settings
retype-cli       small diagnostic and conversion CLI
```

`retype-core` has no OS dependencies and no third-party crates. It is the part
that can be tested anywhere.

## Event pipeline

1. Platform captures a key event.
2. Injected events are dropped.
3. Secure input or a hard exclusion stops processing.
4. The token buffer updates: character, Backspace, boundary, cursor move,
   focus change.
5. Rules and exclusions are evaluated.
6. The detector scores the typed token and its converted candidate.
7. The action planner returns: nothing, switch, replace, or undo.
8. The executor performs the replacement as a bounded transaction.
9. The tray indicator updates asynchronously.

The hook callback does only bounded in-memory work. Disk, UI, and sound work
go to worker threads.

## Detection

- Convert the token with the layout pair.
- Score each form with a small language model: alphabet, forbidden prefixes,
  forbidden bigrams, consonant/vowel runs, and a word list.
- Switch only when the typed form is implausible and the candidate is
  plausible, with a margin.
- Decide early only with strong evidence; otherwise wait for a boundary.
- Never switch tokens with digits, internal symbols, mixed scripts, or
  password-like case patterns.

Models and layouts are data files, so quality can improve without touching the
state machine.

## Replacement transaction

1. Check the target is editable and not secure.
2. Activate the target layout; abort if it fails.
3. Delete the token by grapheme clusters.
4. Type the replacement.
5. On failure, try to restore the text and layout.
6. Replay user input that arrived during the transaction.

The transaction has a hard timeout and never blocks the OS input queue.

## Platform order

- **Linux/X11:** XRecord/XInput2 capture, XTEST injection, XKB group control,
  StatusNotifier tray, `.desktop` autostart.
- **Windows:** low-level keyboard hook, `SendInput`, UI Automation, tray,
  elevated-target detection.
- **macOS:** event tap, Accessibility APIs, menu bar item, login item, secure
  input checks. Requires Accessibility and Input Monitoring permissions.

Wayland is detected and reported honestly. If global capture is not possible,
the app runs in a documented degraded mode.

## Verification

- Unit and property tests in the core.
- Golden RU/EN examples.
- A dependency-free benchmark example.
- Platform integration tests behind feature flags.
- A 24-hour synthetic typing soak before release.
