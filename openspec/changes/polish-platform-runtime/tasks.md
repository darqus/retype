# Tasks: polish-platform-runtime

## 1. Learning feedback

- [x] 1.1 Add `retype-desktop::learn` with `offer_suggestion`, `WordOffer`,
      and `handle_learning`.
- [x] 1.2 Wire `handle_learning` into the Windows and macOS agent loops.
- [x] 1.3 Add tests for localized word-offer prompts.

## 2. Live reload of detector and hotkeys

- [x] 2.1 Add `WindowsKeyCapture::replace_hotkeys` with hook-thread message
      handling and unregister/register helpers.
- [x] 2.2 Add `MacosKeyCapture::replace_hotkeys`.
- [x] 2.3 Rebuild the agent with a fresh detector in `reload_runtime_config`
      on both shells and restore the active layout.
- [x] 2.4 Replace configured hotkeys on reload when the hotkey config changed.
- [x] 2.5 Keep the Windows tray command window alive when the tray icon cannot
      be created.

## 3. Remaining Linux-parity actions

- [x] 3.1 Add `open-search` hotkey and search prompt fallback when the CLI
      has no text.
- [x] 3.2 Add `clipboard-result` result windows on Windows/macOS.
- [x] 3.3 Use shared confirmation/private-file helpers for config import,
      reset, and export.
- [x] 3.4 Add `--help` entries and documentation updates.

## 4. Verification

- [x] 4.1 Linux formatting, Clippy, and workspace tests.
- [x] 4.2 Windows-target Clippy and tests under Wine 10.
- [x] 4.3 Wine live reload with a hotkey config change (two reloads, both
      `retype: configuration reloaded`).
- [x] 4.4 macOS cross-check and strict Clippy.
- [ ] 4.5 Real Windows/macOS hardware runtime matrix.
