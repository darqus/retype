# Tasks: add-retype-desktop-switcher

## 1. Workspace and core model

- [ ] 1.1 Create the Rust workspace and crate skeletons.
- [ ] 1.2 Define layout, key, token, and action types in `retype-core`.
- [ ] 1.3 Implement the data-driven layout registry (RU/EN first).
- [ ] 1.4 Implement bidirectional layout conversion with case preservation.
- [ ] 1.5 Add golden tests for known Punto examples.

## 2. Detection engine

- [ ] 2.1 Implement the token buffer state machine.
- [ ] 2.2 Define and load language-model data.
- [ ] 2.3 Implement plausibility scoring and switch thresholds.
- [ ] 2.4 Implement password/URL/identifier heuristics.
- [ ] 2.5 Implement user rules, exceptions, and precedence.
- [ ] 2.6 Add property and fuzz tests for detector inputs.

## 3. Platform abstraction

- [ ] 3.1 Define the platform traits (capture, inject, layout, app, clipboard,
      hotkeys, tray, permissions, autostart).
- [ ] 3.2 Implement the Windows backend.
- [ ] 3.3 Implement the macOS backend.
- [ ] 3.4 Implement the Linux/X11 backend.
- [ ] 3.5 Implement the Wayland capability detection and degraded modes.
- [ ] 3.6 Add a fake backend for deterministic integration tests.

## 4. Replacement executor

- [ ] 4.1 Implement the replacement transaction with timeout and rollback.
- [ ] 4.2 Implement the injected-event guard and input queue.
- [ ] 4.3 Implement selection conversion through the clipboard.
- [ ] 4.4 Test failure modes: read-only field, layout failure, backspace
      rejection, user input during replacement.

## 5. Application context and security

- [ ] 5.1 Resolve foreground application identity per platform.
- [ ] 5.2 Implement exclusions by executable, title, and folder.
- [ ] 5.3 Implement per-app layout memory.
- [ ] 5.4 Implement secure-input and password-field detection.
- [ ] 5.5 Implement elevated-target detection on Windows.
- [ ] 5.6 Implement permission checks and guidance on macOS/Linux.

## 6. Hotkeys and user interface

- [ ] 6.1 Implement global hotkey registration and conflict reporting.
- [ ] 6.2 Implement the tray indicator and menu.
- [ ] 6.3 Implement the floating indicator.
- [ ] 6.4 Implement the settings window and validation.
- [ ] 6.5 Implement sound events and master toggle.

## 7. Text tools

- [ ] 7.1 Implement transliteration tables and conversion.
- [ ] 7.2 Implement case inversion.
- [ ] 7.3 Implement number-to-words (Russian, cardinal and currency).
- [ ] 7.4 Implement auto-correction snippets and typo fixes.

## 8. History and diary

- [ ] 8.1 Implement the clipboard history ring buffer.
- [ ] 8.2 Implement optional encrypted clipboard persistence.
- [ ] 8.3 Implement the encrypted diary store and password unlock.
- [ ] 8.4 Implement the diary viewer (filter, search, copy, export, delete).
- [ ] 8.5 Add retention and size limits.

## 9. Settings and data

- [ ] 9.1 Define the versioned configuration schema and defaults.
- [ ] 9.2 Implement atomic load/save, validation, and migration.
- [ ] 9.3 Implement export/import and reset-to-defaults.
- [ ] 9.4 Implement autostart per platform.

## 10. Privacy, performance, and release

- [ ] 10.1 Add log redaction and a no-text-in-logs test.
- [ ] 10.2 Set file/directory permissions correctly.
- [ ] 10.3 Benchmark hook latency and idle resource usage.
- [ ] 10.4 Run a 24-hour soak test with synthetic typing.
- [ ] 10.5 Add CI for Windows, macOS, and Linux.
- [ ] 10.6 Package signed installers for each platform.
- [ ] 10.7 Verify every capability spec has automated or documented manual
      coverage.
