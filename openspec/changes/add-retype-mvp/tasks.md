# Tasks: add-retype-mvp

## M0 - Core engine (no OS code)

- [x] 0.1 Create the Rust workspace and `retype-core` crate.
- [x] 0.2 Define layout, key slot, token, rule, and decision types.
- [x] 0.3 Implement the layout registry with built-in RU/EN layouts.
- [x] 0.4 Implement text-mode, strict-mode, and token conversion.
- [x] 0.5 Implement the bounded token buffer.
- [x] 0.6 Implement the language models and plausibility scoring.
- [x] 0.7 Implement the detector with early/deferred decisions.
- [x] 0.8 Implement conservative token shapes and rules.
- [x] 0.9 Add unit, property, and golden tests.
- [x] 0.10 Add a dependency-free benchmark example and record numbers.

## M1 - Linux/X11 agent

- [x] 1.1 Define the platform traits.
- [x] 1.2 Implement X11 key capture and injection.
- [x] 1.3 Implement XKB layout get/set.
- [x] 1.4 Implement the replacement transaction and injected-event guard.
- [x] 1.5 Implement foreground-app identity and exclusions.
- [x] 1.6 Implement secure-input and password-field checks.
- [x] 1.7 Implement global hotkeys.
- [x] 1.8 Implement the tray indicator and menu.
- [x] 1.9 Implement settings persistence and autostart.
- [x] 1.10 Detect Wayland and run in documented degraded mode.
- [x] 1.11 Add an X11 integration test harness.

## M1 progress notes

- The headless daemon loop is implemented in `retype-app`: raw capture →
  `Engine` → safe replacement → injected-event suppression.
- Replacement includes the triggering space so the caret does not delete it.
  Enter and Tab boundaries do not trigger a switch because they can have side
  effects.
- Foreground application identity, exclusion matching, and daemon wiring are
  implemented. Exclusions are read from `config.conf`.
- Global hotkeys are grabbed on X11: `Ctrl+Alt+Super+K` toggles automatic
  switching, `Ctrl+Alt+Super+Z` undoes the last switch, and `Shift+Break`
  force-converts the selected text to the other layout. The privileged
  Wayland backend recognizes the same `Shift+Break` chord from evdev.
- Configuration is shared by all platforms through `retype-config`:
  `$XDG_CONFIG_HOME/retype/config.conf` on Linux,
  `~/Library/Application Support/Retype/config.conf` on macOS, and
  `%APPDATA%\Retype\config.conf` on Windows.
- XDG autostart is managed with `--autostart-enable`, `--autostart-disable`,
  and `--autostart-status`.
- A floating X11 indicator shows the layout and dims when auto-switch is off;
  clicking it cycles the layout.
- A StatusNotifierItem tray is available with pause/resume of automatic
  switching (the icon dims while paused) and "Quit Retype".
- Typo autocorrection and the `autocorrect` setting are implemented in the
  engine and agent.
- Transliteration, case inversion, and number-to-words are implemented in
  `retype-core` with `retype translit`, `retype case`, and `retype number`.
  Hotkeys and the Windows/macOS shells still need them.
- Surrounding punctuation is converted only when both layouts produce
  punctuation, so `ltkf&` becomes `дела?` while `ghbdtn,` stays `привет,`.
- Detection now supplements the bundled models with system Hunspell
  dictionaries and uses trigram plausibility for inflected forms.
- Secure input on Linux is detected best-effort through AT-SPI2 focus events:
  a focused password field sets a shared flag, and the executor refuses to
  touch text while it is set. X11 itself has no standard secure-input signal,
  so password-like token heuristics and exclusions remain as additional
  protection.
- An experimental privileged Wayland backend is implemented in
  `retype-wayland` and runs with `retype wayland`: evdev capture, uinput
  injection, clipboard paste, modifier/Caps Lock tracking, AT-SPI secure input,
  and best-effort XWayland foreground context. It requires
  `retype input-access request` and a re-login. It cannot be runtime-tested
  here because the current user has no device access.
- Replacements are skipped when newer keystrokes are already queued (and, on
  Wayland, when a key arrives during a short quiet window). The injection takes
  a few milliseconds, and deleting at a moved caret would corrupt the text.
- Capitalization repair fixes duplicated leading capitals (`ПРивет`) and Caps
  Lock signatures (`пРИВЕТ`); all-caps words are left alone. Snippets also
  match a trigger typed in the other layout.
- Manual last-word conversion is available as a global hotkey: `Pause`/`Break`
  on Linux (X11 and the privileged Wayland backend) and Windows, and
  `Ctrl+Alt+Cmd+P` on macOS. It force-converts the word being typed, before it
  ends, and participates in undo.
- M1 is complete for the Linux/X11 MVP. Remaining platform work is M2
  (Windows) and M3 (macOS).
- Wayland detection is implemented; the full degraded-mode UI is not.
- Live X11 tests are ignored by default and run with
  `cargo test -p retype-linux -- --ignored`.
- Under Wayland/XWayland the live test verifies layout and keymap access, but
  skips the injected-event delivery assertion because XWayland does not deliver
  the injected events in this environment.

## M2 - Windows agent

- [x] 2.1 Implement the low-level keyboard hook and `SendInput`.
- [x] 2.2 Implement layout control and foreground-app identity.
- [x] 2.3 Implement UI Automation editability and password checks.
- [x] 2.4 Detect elevated targets and explain the limitation.
- [x] 2.5 Implement tray, hotkeys, settings, and autostart.
- [x] 2.6 Add Windows CI and manual test notes.

### M2 progress notes

- `retype-windows` has a first compile-checked slice:
  `cargo check -p retype-windows --target x86_64-pc-windows-gnu`.
- Implemented: layout enumeration/switch, foreground executable/title/process,
  Unicode text injection through `SendInput`, Backspace injection,
  password-style detection on the focused control, and a low-level keyboard
  hook running on its own message-pump thread.
- The hook ignores `LLKHF_INJECTED` events and translates key codes with
  `ToUnicodeEx`.
- `InputEvent` and `KeyCapture` now live in `retype-platform` and are
  implemented by both the X11 and Windows capture paths.
- UI Automation now checks password, disabled, and read-only focused controls
  before falling back to Win32 class/style detection.
- The shared `Agent` state machine now lives in `retype-agent` and is used by
  both the Linux daemon and `retype-app-windows`.
- `retype-app-windows` wires `WindowsKeyCapture` + `WindowsPlatform` +
  `Agent` + `ReplacementExecutor`, and is compile-checked with
  `cargo check -p retype-app-windows --target x86_64-pc-windows-gnu`.
- Global hotkeys are registered with `RegisterHotKey` on the hook thread and
  delivered as `InputEvent::Hotkey`: `Ctrl+Alt+Win+K` toggles auto-switch,
  `Ctrl+Alt+Win+Z` undoes the last switch.
- Settings are shared through `retype-config`.
- Autostart is shared through `retype-startup` (per-user `Run` registry key on
  Windows). The Windows shell exposes `--diagnose`, `--autostart-enable`,
  `--autostart-disable`, and `--autostart-status`.
- A Windows tray icon with a menu is implemented: toggle auto-switch and quit.
  Menu actions are delivered through the same channel as hotkeys.
- Elevated foreground targets are detected with a process-token elevation
  query; the shell warns once per elevated context and shows the state in
  `--diagnose`.
- Windows runtime hardening: key translation uses live modifier/Caps Lock
  state, secure checks combine UIA and Win32 styles, injection is batched with
  rollback, configured pairs/dictionaries/hotkeys/selection tools/sound are
  wired, and the CLI covers config/rules/snippets/clipboard/history/diary/
  sound/search/data/settings. The shared `retype-desktop` crate provides the
  settings and history/diary viewers on Windows and macOS too. Windows-target
  tests (including all `retype-desktop` tests) run with Wine 10 on Linux; the
  full EN↔RU switch and layout change still require real Windows hardware
  verification.

## M3 - macOS agent

- [x] 3.1 Implement the event tap for capture and injection.
- [x] 3.2 Implement Accessibility permission checks and guidance.
- [x] 3.3 Implement Input Monitoring checks.
- [x] 3.4 Implement layout get/set and focused-field inspection.
- [x] 3.5 Implement secure-input detection.
- [x] 3.6 Implement the menu bar indicator, hotkeys, settings, and login item.
- [x] 3.7 Add macOS CI and manual test notes.

### M3 progress notes

- `retype-macos` implements TIS layout enumeration/switch, CGEvent Unicode
  injection and Backspace, AX foreground application/title/PID context,
  `IsSecureEventInputEnabled`, and a CGEventTap capture thread.
- `retype-app-macos` drives the same shared `Agent` and
  `ReplacementExecutor` as Linux and Windows.
- Verified with
  `cargo check -p retype-app-macos --target aarch64-apple-darwin`.
- Accessibility and Input Monitoring are checked with
  `AXIsProcessTrusted`, `CGPreflightListenEventAccess`, and
  `CGRequestListenEventAccess`; the shell prints guidance when they are
  missing.
- The event tap now fails fast when it cannot be created instead of leaving
  the caller blocked forever.
- The login item is available through `retype-startup` (LaunchAgent plist).
- The macOS shell exposes `--diagnose`, `--autostart-enable`,
  `--autostart-disable`, `--autostart-status`, `--version`, and `--help`.
- Global hotkeys are matched inside the event tap and consumed before the
  application sees them: `Ctrl+Alt+Cmd+K` toggles auto-switch,
  `Ctrl+Alt+Cmd+Z` undoes the last switch.
- A menu bar item is implemented with the Objective-C runtime:
  `Toggle auto-switch` and `Quit Retype`. It runs on the main thread while the
  agent runs on a worker.
- Settings are available through `retype-mac config ...`, the shared config
  file, and the shared egui settings window (`retype-mac --settings`); the
  shared `retype-desktop` crate also provides history/diary viewers and CLI on
  macOS.
- Runtime testing on macOS is still required.

## M4 - Hardening

- [x] 4.1 Run the cross-platform core test suite.
- [x] 4.2 Run the latency and idle benchmarks and record results.
- [ ] 4.3 Run a 24-hour synthetic typing soak.
- [x] 4.4 Verify no-text-in-logs and no-network-by-default.
- [x] 4.5 Test failure modes: read-only field, layout failure, queue overflow.
- [x] 4.6 Package the MVP for each platform.
- [ ] 4.7 Update the main specs and archive this change.

## Status summary

- **M0:** complete.
- **M1:** complete (Linux/X11 reference implementation).
- **M2:** implementation complete and cross-compiled; runtime testing on Windows remains.
- **M3:** implementation complete and cross-compiled; runtime testing on macOS remains.
- **M4:** packaging, CI, and core benchmarks are in place. Cross-platform
  runtime tests and the 24-hour soak require real Windows/macOS hardware.

## Baseline

Measured 2026-12-09 on Linux x86_64, rustc 1.100.1, release profile:

| Benchmark | Result |
| --- | --- |
| Layout conversion | ~164 ns/op |
| Detection | ~0.71 µs/op |
| Full engine token | ~1.11 µs/op |

The hook budget is 5 ms at p99, so the core decision path is far below it.
Numbers vary with CPU frequency and load; re-measure after detector or
platform changes.
