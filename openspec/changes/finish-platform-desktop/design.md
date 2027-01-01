# Design: finish-platform-desktop

## Settings filtering

`platform_supports_on(key, os)` is a pure function tested on every host. For
`windows` and `macos` it hides:

- `indicator`, `indicator-bright`, `indicator-flags`, `indicator-x`,
  `indicator-y`, `indicator-pinned`, `floating-indicator`;
- `injection`, `paste-shortcut`, `layout-switch`, `unreachable-paste`;
- `selection-layout`.

The settings search (`matching_settings`) applies the same filter, and the
General/Layouts/Sounds pages skip unsupported keys.

## Live clipboard history

When `clipboard-persist = false`, the agent still needs to show its in-memory
history to a separate egui viewer process:

1. `text_history::open_history_viewer(history, persist)` snapshots
   `ClipboardHistory::to_text()`.
2. If not persisted, it writes the snapshot to a private temp file with
   `write_private` and spawns the viewer with `RETYPE_HISTORY_FILE` pointing at
   it.
3. `history_path()` prefers `RETYPE_HISTORY_FILE`; a reaper thread removes the
   temp file when the viewer exits.
4. When persisted, the viewer reads the normal file.
5. The agent intercepts `clipboard-history`/`history-view` actions so tray,
   menu, hotkey, and settings buttons all use the live snapshot.
6. `pause_capture(ms)` sets a global deadline checked by the clipboard capture,
   clipboard-events, and clipboard-diary threads; shells pause capture around
   replacement, selection tools, search-selection, and clipboard conversion.

## Windows layout confirmation

`WindowsPlatform::set_layout` posts `WM_INPUTLANGCHANGEREQUEST`, then polls
`active_layout()` for up to 200 ms (2 ms interval). It returns an error if the
target thread did not activate the requested HKL, so `ReplacementExecutor`
aborts before deleting any text.

## Native system sounds

`retype-sound` exposes OS sound files as `system:macos/<name>` on macOS and
`system:windows/<name>` on Windows. Playback already uses `afplay` on macOS and
`PlaySoundW` on Windows; Linux behavior is unchanged.

## Tray and menu bar actions

- Windows tray adds Convert clipboard, Open search, Reload configuration, and
  Restart Retype.
- macOS menu bar adds the same plus the existing toggle/undo/convert/switch/
  settings/history/diary/update/quit actions.
- All actions are delivered through the existing `InputEvent::Hotkey` channel
  and handled by the shells' `handle_hotkey` / control loop.
