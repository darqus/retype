# Change: finish-platform-desktop

## Why

The shared settings/history/diary layer and live reload are in place, but the
Windows/macOS shells still had platform-polish gaps:

- The shared egui settings window showed Linux/X11/Wayland-only controls
  (floating indicator, paste injection, compositor layout shortcut, selection
  layout) on Windows and macOS.
- Clipboard history lived only in the agent process when
  `clipboard-persist = false`, so `history view` opened from the tray/menu or
  settings showed an empty window. Clipboard capture also was not paused during
  selection-tool replacements.
- Windows layout switching did not confirm the asynchronous
  `WM_INPUTLANGCHANGEREQUEST` before a replacement started deleting text.
- Tray/menu bar lacked several actions already available in Linux (convert
  clipboard, open search, reload, restart), and `--version` did not show the
  build revision.
- System sound themes were XDG-only, so `system:` entries were empty on
  Windows and macOS.

## What Changes

- Add `platform_supports`/`platform_supports_on` in `retype-desktop::settings`
  and hide Linux-only settings on Windows/macOS, including in settings search.
- Add a live-history path:
  - `history_path()` honors `RETYPE_HISTORY_FILE` for viewer child processes;
  - `open_history_viewer(history, persist)` writes a private temporary snapshot
    when persistence is off, spawns the viewer with that env, and removes the
    temp file when the viewer exits;
  - settings' “Open clipboard history” asks the running agent through IPC on
    Windows/macOS so in-memory history is shown.
- Add a global clipboard capture pause (`pause_capture`) and pause capture
  around replacements, selection tools, search-selection, and clipboard
  conversion.
- Confirm the Windows layout switch by polling `active_layout` (200 ms bound)
  and return an error if the target layout did not activate.
- Add tray/menu bar items: Convert clipboard, Open search, Reload
  configuration, Restart Retype (plus the earlier Settings/History/Diary and
  layout/convert/undo/toggle items).
- Add native system-sound discovery:
  - macOS: `/System/Library/Sounds` as `macos/<name>`;
  - Windows: `%WINDIR%\Media` as `windows/<name>`.
- Include the build hash in Windows/macOS `--version` and `--diagnose`.

## In Scope

1. Platform-aware settings UI filtering.
2. Live in-memory clipboard history viewer and capture pause.
3. Windows layout-switch confirmation.
4. Tray/menu bar action expansion.
5. Native system sound discovery and build-hash reporting.
6. Tests, docs, and OpenSpec evidence.

## Out of Scope

- Real Windows/macOS hardware runtime matrices.
- Rewriting macOS Unicode injection to a clipboard-paste fallback (requires
  hardware validation).
- Replacing Windows UIA node lookup with `UiaNodeFromFocus`.
- Tray/menu dynamic checkmarks and nested layout/snippets submenus.
- Signed/notarized installers.
