# Tasks: finish-platform-desktop

## 1. Settings UI

- [x] 1.1 Add pure `platform_supports_on` and current-platform
      `platform_supports` in `retype-desktop::settings`.
- [x] 1.2 Hide Linux/X11/Wayland-only keys in General, Layouts, Sounds pages
      and in settings search on Windows/macOS.
- [x] 1.3 Add unit tests for platform filtering.

## 2. Clipboard history and capture pause

- [x] 2.1 Honor `RETYPE_HISTORY_FILE` in `text_history::history_path`.
- [x] 2.2 Add `text_history::open_history_viewer` with a private temporary
      snapshot and cleanup for non-persisted history.
- [x] 2.3 Intercept `clipboard-history`/`history-view` in Windows/macOS agents
      and route settings' Open clip history button through the running agent.
- [x] 2.4 Add global `pause_capture(ms)` and check it in clipboard capture,
      clipboard-events, and clipboard-diary threads.
- [x] 2.5 Pause capture around replacements, selection tools,
      search-selection, and clipboard conversions.

## 3. Input and system integration

- [x] 3.1 Confirm the Windows layout switch by polling `active_layout`
      (200 ms bound) before replacement.
- [x] 3.2 Add tray/menu bar items for Convert clipboard, Open search, Reload
      configuration, and Restart Retype.
- [x] 3.3 Discover native system sounds as `macos/*` and `windows/*`.
- [x] 3.4 Show the build hash in Windows/macOS `--version` and `--diagnose`.

## 4. Verification

- [x] 4.1 Linux formatting, Clippy, and workspace tests.
- [x] 4.2 Windows-target Clippy and tests under Wine 10.
- [x] 4.3 macOS cross-check and strict Clippy.
- [x] 4.4 Live Windows IPC smoke (`reload`, `layout`, `restart`) under Wine.
- [ ] 4.5 Real Windows/macOS hardware runtime matrix.
