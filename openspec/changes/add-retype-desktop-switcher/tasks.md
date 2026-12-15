# Tasks: add-retype-desktop-switcher

## 1. Workspace and core model

- [x] 1.1 Create the Rust workspace and crate skeletons.
- [x] 1.2 Define layout, key, token, and action types in `retype-core`.
- [x] 1.3 Implement the data-driven layout registry (RU/EN first).
- [x] 1.4 Implement bidirectional layout conversion with case preservation.
- [x] 1.5 Add golden tests for known Punto examples.

## 2. Detection engine

- [x] 2.1 Implement the token buffer state machine.
- [x] 2.2 Define and load language-model data.
- [x] 2.3 Implement plausibility scoring and switch thresholds.
- [x] 2.4 Implement password/URL/identifier heuristics.
- [x] 2.5 Implement user rules, exceptions, and precedence.
- [x] 2.6 Add property and fuzz tests for detector inputs.

## 3. Platform abstraction

- [x] 3.1 Define the platform traits (capture, inject, layout, app, clipboard,
      hotkeys, tray, permissions, autostart).
- [x] 3.2 Implement the Windows backend.
- [x] 3.3 Implement the macOS backend.
- [x] 3.4 Implement the Linux/X11 backend.
- [x] 3.5 Implement the Wayland capability detection and degraded modes.
- [x] 3.6 Add a fake backend for deterministic integration tests.

## 4. Replacement executor

- [x] 4.1 Implement the replacement transaction with timeout and rollback.
- [x] 4.2 Implement the injected-event guard and input queue.
- [x] 4.3 Implement selection conversion through the clipboard.
- [x] 4.4 Test failure modes: read-only field, layout failure, backspace
      rejection, user input during replacement.

## 5. Application context and security

- [x] 5.1 Resolve foreground application identity per platform.
- [x] 5.2 Implement exclusions by executable, title, and folder.
- [x] 5.3 Implement per-app layout memory.
- [x] 5.4 Implement secure-input and password-field detection.
- [x] 5.5 Implement elevated-target detection on Windows.
- [x] 5.6 Implement permission checks and guidance on macOS/Linux.

## 6. Hotkeys and user interface

- [x] 6.1 Implement global hotkey registration and conflict reporting.
- [x] 6.2 Implement the tray indicator and menu.
- [x] 6.3 Implement the floating indicator.
- [x] 6.4 Implement the settings window and validation.
- [x] 6.5 Implement sound events and master toggle.

## 7. Text tools

- [x] 7.1 Implement transliteration tables and conversion.
- [x] 7.2 Implement case inversion.
- [x] 7.3 Implement number-to-words (Russian, cardinal and currency).
- [x] 7.4 Implement auto-correction snippets and typo fixes.

## 8. History and diary

- [x] 8.1 Implement the clipboard history ring buffer.
- [x] 8.2 Implement optional encrypted clipboard persistence.
- [x] 8.3 Implement the encrypted diary store and password unlock.
- [x] 8.4 Implement the diary viewer (filter, search, copy, export, delete).
- [x] 8.5 Add retention and size limits.

## 9. Settings and data

- [x] 9.1 Define the versioned configuration schema and defaults.
- [x] 9.2 Implement atomic load/save, validation, and migration.
- [x] 9.3 Implement export/import and reset-to-defaults.
- [x] 9.4 Implement autostart per platform.

## 10. Privacy, performance, and release

- [x] 10.1 Add log redaction and a no-text-in-logs test.
- [x] 10.2 Set file/directory permissions correctly.
- [x] 10.3 Benchmark hook latency and idle resource usage.
- [ ] 10.4 Run a 24-hour soak test with synthetic typing.
- [x] 10.5 Add CI for Windows, macOS, and Linux.
- [ ] 10.6 Package signed installers for each platform.
- [x] 10.7 Verify every capability spec has automated or documented manual
      coverage.
## Status

Done except the 24-hour soak (10.4) and signed installers (10.6). The
Windows and macOS backends are implemented and type-checked but not
runtime-tested; `docs/SPEC_STATUS.md` tracks every requirement, including the
Windows ACL verification that is still open under 10.2.
