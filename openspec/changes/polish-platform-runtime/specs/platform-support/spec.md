# platform-support

## Requirements

### Requirement: Learning feedback on every platform

The Windows and macOS agent loops SHALL process the shared agent's learning
outputs: after a repeated undo they SHALL record and report a rule suggestion,
and after a word is typed often enough they SHALL offer to learn it through a
non-blocking confirmation window.

#### Scenario: Repeated undo suggests a rule

- **GIVEN** `learn-suggestions = true`
- **WHEN** the same token's switch is undone the configured number of times on
  Windows or macOS
- **THEN** the token is saved in the shared suggestions list and the agent
  prints a `suggestions accept <token>` hint using the platform binary name

#### Scenario: Repeated word offers dictionary learning

- **GIVEN** `learn-words = true`
- **WHEN** an unknown word reaches the learning threshold on Windows or macOS
- **THEN** a `--ui-confirm` egui dialog is spawned without blocking key input;
  on Yes the word is saved through `retype_config::words::add` and applied to
  the running agent with `Agent::learn_word`

### Requirement: Live reload updates detector and hotkeys

`reload` on Windows and macOS SHALL rebuild the agent with the current
dictionary/layout configuration, restore the real active layout, and update
registered global hotkeys when the hotkey configuration changed, without
requiring a process restart.

#### Scenario: Hotkey changed from CLI or settings

- **GIVEN** a running agent with `hotkey-toggle-auto-switch = ctrl-alt-k`
- **WHEN** the config is changed to `ctrl-alt-j` and `retype-win reload` (or
  `retype-mac reload`) runs
- **THEN** the old registration is removed, the new one is installed, the
  agent logs `retype: configuration reloaded`, and no restart is required

#### Scenario: Dictionary/layout changed

- **GIVEN** a running agent
- **WHEN** `layout-a`, `layout-b`, or a dictionary setting changes and `reload`
  runs
- **THEN** the agent is recreated with a fresh detector for the new config and
  keeps the currently active layout language

### Requirement: Windows control survives a missing tray icon

If `Shell_NotifyIconW(NIM_ADD)` fails on Windows, the hidden tray window SHALL
remain alive so `reload`/`restart`/`layout` control commands still reach the
agent, while the tray start API still reports the icon failure.

#### Scenario: No tray icon

- **GIVEN** the tray icon cannot be added
- **WHEN** the agent has started
- **THEN** `retype-win reload` still returns success and the agent reloads its
  configuration

### Requirement: Search and clipboard result parity

The Windows and macOS shells SHALL support the `open-search` hotkey, open the
shared search prompt when `search` is run without text, and show the shared
result window after converting the clipboard when `clipboard-result = true`.

#### Scenario: Open search without text

- **GIVEN** a graphical display is available
- **WHEN** `retype-win search` or `retype-mac search` runs without text
- **THEN** the shared egui search prompt opens

#### Scenario: Clipboard result window

- **GIVEN** `clipboard-result = true`
- **WHEN** the `convert-clipboard` hotkey converts clipboard text
- **THEN** the shared `--ui-text` egui window shows the converted text

### Requirement: Safe config import/export/reset CLI

The Windows and macOS shells SHALL ask for confirmation before `config import`
and `config reset` (with `--yes`/`yes` to skip), and SHALL write `config export`
with user-only permissions on Unix platforms.

#### Scenario: Confirmation is required

- **GIVEN** the user runs `retype-win config reset` and answers `n`
- **THEN** the config file is unchanged and the command prints `cancelled`

#### Scenario: Private export

- **GIVEN** Unix
- **WHEN** `config export <file>` runs
- **THEN** the exported file has mode `0600`

### Requirement: Honest hardware verification boundary

Wine and cross-compilation results SHALL be reported separately from real
Windows/macOS hardware verification.

#### Scenario: No hardware available

- **GIVEN** only Linux with Wine and a cross toolchain
- **WHEN** verification is reported
- **THEN** Windows Wine tests and macOS cross-checks are listed explicitly and
  the real-hardware matrix remains unchecked
