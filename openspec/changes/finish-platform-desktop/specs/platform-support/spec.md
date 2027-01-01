# platform-support

## Requirements

### Requirement: Platform-appropriate settings UI

The shared egui settings window SHALL hide settings that only apply to the
Linux/X11/Wayland daemon when running on Windows or macOS, and settings search
SHALL not return hidden keys.

#### Scenario: Linux-only controls hidden on Windows/macOS

- **GIVEN** the settings window running on Windows or macOS
- **WHEN** the General, Layouts and input, or Sounds and indicator page is
  shown
- **THEN** floating-indicator settings, layout/paste injection settings,
  compositor layout switch shortcut, unreachable-paste, and selection-layout
  are not shown
- **AND** searching for `indicator` or `injection` returns no hidden setting
- **AND** on Linux these settings remain visible and unchanged

### Requirement: Live in-memory clipboard history viewer

When clipboard history is enabled with `clipboard-persist = false`, opening
the history viewer from the tray, menu bar, hotkey, or settings SHALL show the
running agent's in-memory history without persisting it permanently.

#### Scenario: Non-persisted history viewer

- **GIVEN** a running agent with `clipboard-history = true` and
  `clipboard-persist = false`
- **WHEN** the user opens Clipboard history
- **THEN** a private temporary snapshot is written, the viewer is started with
  `RETYPE_HISTORY_FILE` pointing to it, and the snapshot is removed when the
  viewer exits

#### Scenario: Persisted history viewer

- **GIVEN** `clipboard-persist = true`
- **WHEN** the user opens Clipboard history
- **THEN** the viewer reads the normal persisted `history.txt`

### Requirement: Clipboard capture pauses during Retype edits

Clipboard capture, clipboard events, and clipboard-diary threads SHALL skip
observing clipboard changes while `text_history::pause_capture` is active.
Windows/macOS shells SHALL pause capture around replacements, selection tools,
search-selection, and clipboard conversion.

#### Scenario: Selection conversion does not pollute history

- **GIVEN** clipboard history is enabled
- **WHEN** a selection tool uses Ctrl+C / AX selection and injects text
- **THEN** the intermediate selection text is not recorded in clipboard
  history during the pause window

### Requirement: Windows layout switch is confirmed before replacement

`WindowsPlatform::set_layout` SHALL wait up to a bounded interval for the
foreground thread's active layout to become the requested layout and SHALL
return an error if it does not.

#### Scenario: App ignores layout change request

- **GIVEN** the foreground window does not process
  `WM_INPUTLANGCHANGEREQUEST`
- **WHEN** auto-switch tries to set a layout
- **THEN** `set_layout` returns an error after the timeout and
  `ReplacementExecutor` aborts before deleting text

### Requirement: Complete tray/menu actions

The Windows tray and macOS menu bar SHALL offer Toggle auto-switch, Undo last
switch, Convert last word, Convert clipboard, Switch layout, Open search,
Settings, Clipboard history, Diary, Reload configuration, Restart Retype,
Check for updates, and Quit Retype (macOS uses menu items; Windows also keeps
Restart as administrator).

#### Scenario: Convert clipboard from tray

- **GIVEN** text in the clipboard
- **WHEN** the user chooses Convert clipboard in the tray/menu
- **THEN** the clipboard text is converted with the active layout pair and
  (when `clipboard-result = true`) shown in the result window

### Requirement: Native system sounds

`retype-sound` SHALL expose native OS sounds as `system:macos/<name>` on macOS
(`/System/Library/Sounds`) and `system:windows/<name>` on Windows
(`%WINDIR%\Media`), in addition to XDG sound themes on Unix.

#### Scenario: Windows/macOS sound listing

- **GIVEN** a Windows or macOS system with the standard sound directories
- **WHEN** the settings UI or `sound list` enumerates system sounds
- **THEN** the OS sounds are listed under `windows/` or `macos/` and can be
  previewed and selected

### Requirement: Build revision in CLI output

`retype-win --version`/`--diagnose` and `retype-mac --version`/`--diagnose`
SHALL print the version and build revision, matching the Linux CLI's build
information.

#### Scenario: Version includes build

- **GIVEN** a Windows or macOS build
- **WHEN** `--version` runs
- **THEN** the output contains `(<version>) (build <hash>)`

### Requirement: Honest hardware verification boundary

Wine and cross-compilation results SHALL be reported separately from real
Windows/macOS hardware verification; tasks 4.5 stays open until the manual
matrix runs on hardware.

#### Scenario: No hardware available

- **GIVEN** only Linux with Wine and a cross toolchain
- **WHEN** verification is reported
- **THEN** Windows Wine tests and macOS cross-checks are listed explicitly and
  the real-hardware matrix remains unchecked
