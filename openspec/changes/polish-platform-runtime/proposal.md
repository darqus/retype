# Change: polish-platform-runtime

## Why

`complete-platform-parity` wired shared settings/history/diary and live
control, but several runtime details still differ from the Linux daemon:

- Suggestions after repeated undos and repeated unknown words were never
  surfaced in the Windows/macOS loops (`Agent::take_suggestion` and
  `Agent::take_learnable_word` were only called on Linux).
- `reload` applied agent/dictionary/sound settings to the old agent but could
  not replace registered hotkeys or reload the detector models, and the
  settings window could not accurately claim all settings applied live.
- `open-search` and `clipboard-result` were Linux-only, `config import/reset`
  did not ask for confirmation, `config export` did not create a private file,
  and the Windows tray command window disappeared if the tray icon itself could
  not be created.

## What Changes

- Add `retype-desktop::learn` with shared rule-suggestion handling and
  non-blocking repeated-word confirmation dialogs; wire it into the Windows and
  macOS agent loops.
- Allow hotkey replacement without reinstalling capture:
  - Windows: `WindowsKeyCapture::replace_hotkeys` posts a hook-thread message
    that unregisters/registers `RegisterHotKey` ids.
  - macOS: `MacosKeyCapture::replace_hotkeys` swaps the binding list under the
    existing event tap.
- Make `reload` rebuild the `Agent` (fresh detector/dictionaries), keep the
  real active layout, and replace hotkeys when the config changed them.
- Keep the Windows tray hidden command window alive even when
  `Shell_NotifyIconW` fails, so reload/restart still work without an icon.
- Add `open-search` hotkey handling and `clipboard-result` egui result windows on
  Windows/macOS; `search` with no text opens the shared search prompt window.
- Add shared `retype-desktop::cli::confirm` and `write_private`; Windows/macOS
  `config import`/`config reset` ask for confirmation (or accept `--yes`) and
  `config export` writes with 0600 on Unix.
- Extend the Windows/macOS tests and docs; Wine re-verifies live reload with a
  hotkey change.

## In Scope

1. Learning feedback (suggestions + word offer) in Windows/macOS shells.
2. Full live reload of agent, detector, and hotkeys on Windows/macOS.
3. Tray command window availability independent of a visible icon.
4. `open-search`, `clipboard-result`, config confirm/private export.
5. Tests, docs, and OpenSpec evidence.

## Out of Scope

- Real Windows/macOS hardware verification (no hardware in this environment).
- UI/UX redesign of the shared settings window to hide Linux-only sections.
- Bonus signing/notarization and GUI `--settings` platform-section pruning.
