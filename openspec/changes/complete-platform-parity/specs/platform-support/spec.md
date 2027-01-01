# platform-support

## Requirements

### Requirement: Live control of running Windows and macOS agents

Retype SHALL accept control commands in a running Windows or macOS agent so
settings changes, restarts, and layout switches can be applied without
manually killing the process first.

- **Windows:** the running tray window SHALL accept `WM_COPYDATA` commands from
  the same user session and forward them into the agent's input channel.
- **macOS:** the running agent SHALL accept commands over its existing
  per-session instance socket and forward them into the agent's input channel.
- The supported automation commands SHALL be `reload`, `restart`, and
  `switch-layout <next|layout-id|language>`.
- `reload` SHALL re-read the active configuration, reapply agent, sound,
  transliteration, and diary settings, and report when hotkey, layout, or
  dictionary changes still require a restart.
- `restart` SHALL start a fresh agent process after releasing the current
  single-instance guard.
- The settings window SHALL use these commands when saving and when the user
  confirms “Restart Retype to apply it now?”; when no control channel is
  available it SHALL keep the saved settings and report that a manual restart
  is needed.

#### Scenario: Reload saved settings

- **GIVEN** a running `retype-win` or `retype-mac` agent with a config file
- **WHEN** the user runs `retype-win reload` / `retype-mac reload` (or saves in
  the settings window)
- **THEN** the agent re-reads the file, applies the non-restart settings, and
  logs `retype: configuration reloaded`

#### Scenario: Restart from settings

- **GIVEN** a running agent
- **WHEN** the settings window sends `restart`
- **THEN** the old agent drops capture and the instance guard, starts a fresh
  agent with the same `--config`, and exits

#### Scenario: Switch layout by command

- **GIVEN** a running agent
- **WHEN** `switch-layout en` is sent
- **THEN** the agent selects the matching layout, or reports
  `retype: unknown layout \`en\`` when it is not installed

### Requirement: Custom config path propagation

Retype SHALL remember the `--config` path of the shell process and pass it to
spawned settings, history, diary, and search windows, and to update checks.

#### Scenario: Settings opened from tray with custom config

- **GIVEN** the agent was started with `--config C:\Users\me\custom.conf`
- **WHEN** the user opens settings or history from the tray
- **THEN** the child process receives `--config C:\Users\me\custom.conf`

#### Scenario: Startup update check honors custom config

- **GIVEN** `update-check = true` only in a custom config file
- **WHEN** the agent starts with `--config <that file>`
- **THEN** the startup update check reads that file rather than the default path

### Requirement: Agent mirror safety on failed replacement

On Windows and macOS, if a replacement is skipped or fails, the agent SHALL
discard its token mirror and restore the active layout from the real OS state
before processing the next key.

#### Scenario: Pending input aborts replacement

- **GIVEN** auto-switch decided to replace a token
- **WHEN** a new user key arrives before deletion starts (`InputPending` or
  another non-`Replaced` outcome)
- **THEN** no text is deleted, the agent is reset to the actual active layout,
  and the next token is evaluated from a clean mirror

### Requirement: Platform-neutral CLI parity on Windows and macOS

The Windows and macOS shells SHALL provide the platform-neutral CLI commands
supported by the shared desktop crate: `config` (including `export`, `import`,
`reset`), `rules`, `snippets`, `clipboard`, `history`, `diary`, `sound`
(including `import`), `search`, `verify`, `layouts`, `suggestions`, `words`,
`data`, `update`, autostart, `--settings`, `reload`, `restart`, and `layout`.

#### Scenario: Verify on Windows or macOS

- **GIVEN** the default config
- **WHEN** `retype-win verify` or `retype-mac verify` runs
- **THEN** it checks the configured pair and prints
  `verified <N> words, <M> failures` and exits zero only when `M == 0`

#### Scenario: Learned words and suggestions

- **GIVEN** a learned word or a pending suggestion
- **WHEN** `words list` / `suggestions list` runs
- **THEN** it prints the shared `retype_config::words` / `suggestions` data and
  accepts/removes entries through the same commands as Linux

### Requirement: Selection can be saved to the diary

The Windows and macOS shells SHALL support the `save-selection` hotkey: read
the current selection, refuse secure/uneditable contexts, apply the diary
settings, record the text, and persist the diary.

#### Scenario: Save selected text

- **GIVEN** the diary is enabled and text is selected in an editable field
- **WHEN** the configured `save-selection` hotkey is pressed
- **THEN** the selection is added as a diary record and saved

### Requirement: Tray/menu entries for shared windows

The Windows tray and macOS menu bar SHALL expose Settings, Clipboard history,
and Diary actions that open the shared egui windows for the active config, and
the shells SHALL start opt-in clipboard history capture and diary recording in
the background.

#### Scenario: Open settings from tray/menu

- **GIVEN** a running agent
- **WHEN** the user chooses Settings / Clipboard history / Diary in the tray or
  menu bar
- **THEN** the corresponding shared window opens in a child process using the
  same config path

### Requirement: Honest hardware verification boundary

The Windows/macOS shells SHALL be considered runtime-verified on hardware only
after the manual matrix in `docs/TESTING.md` passes on real Windows and macOS.
Cross-compilation, Wine tests, and host-run pure tests SHALL be reported as
such and not as hardware verification.

#### Scenario: No hardware available

- **GIVEN** only Linux with Wine and a cross-compilation toolchain
- **WHEN** the platform support is summarized
- **THEN** Windows Wine checks and macOS cross-checks are reported separately
  from real-hardware runtime verification, which remains open
