## Purpose

Define how Retype stores and validates user settings, where data lives on each
platform, how settings are imported and migrated, and how sound feedback is
configured and played.

> **Status:** Partial. Shared config loading, validation, atomic save, autostart,
> and a single switch sound exist. Schema migration, settings window, export/
> import, corrupt-file recovery UI, and per-event sound configuration remain incomplete.

## ADDED Requirements

### Requirement: Settings interface

Retype SHALL provide a settings window covering every user-configurable behavior grouped by feature.

#### Scenario: Sections
- **GIVEN** the settings window is open
- **THEN** it contains sections for General, Layouts, Rules, Exclusions, Hotkeys, Auto-correction, Clipboard, Diary, Sounds, Indicator, Updates, and Troubleshooting

#### Scenario: Search
- **GIVEN** the settings window is open
- **WHEN** the user types a setting name in the search field
- **THEN** matching settings are highlighted or filtered

#### Scenario: Keyboard navigation
- **GIVEN** the settings window is open
- **WHEN** the user navigates with Tab, arrows, Space, and Enter
- **THEN** every control is reachable and operable without a mouse

### Requirement: Versioned configuration

Retype SHALL store settings in a versioned configuration file and SHALL migrate older versions on load.

#### Scenario: Current version
- **GIVEN** a configuration file with the current schema version
- **WHEN** Retype starts
- **THEN** it loads the settings without migration

#### Scenario: Older version
- **GIVEN** a configuration file from an older release
- **WHEN** Retype starts
- **THEN** it migrates the settings to the current schema
- **AND** it preserves user values that still exist
- **AND** it applies documented defaults for new settings

#### Scenario: Newer version
- **GIVEN** a configuration file written by a newer release
- **WHEN** an older Retype starts
- **THEN** it refuses to overwrite the file
- **AND** it runs with defaults or exits with an explanation

### Requirement: Validation and defaults

Retype SHALL validate settings before applying them and SHALL fall back to documented defaults for invalid values.

#### Scenario: Invalid value
- **GIVEN** a configuration value outside its allowed range
- **WHEN** Retype loads it
- **THEN** the default is used
- **AND** a warning is shown in Troubleshooting

#### Scenario: Defaults are reproducible
- **GIVEN** no configuration file exists
- **WHEN** Retype starts
- **THEN** it uses the documented defaults
- **AND** it does not create a file until a setting changes

### Requirement: Atomic persistence

Retype SHALL write configuration and data files atomically and SHALL never leave a half-written file after a crash.

#### Scenario: Crash during save
- **GIVEN** Retype is writing a settings file
- **WHEN** the process is killed before completion
- **THEN** the previous valid file remains intact

#### Scenario: Concurrent instances
- **GIVEN** two Retype processes try to write settings
- **WHEN** the writes complete
- **THEN** the file is not corrupted
- **AND** the last complete write wins

### Requirement: Corrupt configuration recovery

Retype SHALL recover from a corrupt configuration file without losing the original bytes.

#### Scenario: Corrupt file
- **GIVEN** a configuration file that cannot be parsed
- **WHEN** Retype starts
- **THEN** it moves the file to a timestamped backup
- **AND** it starts with defaults
- **AND** it reports the recovery in the UI

### Requirement: Apply and save semantics

Retype SHALL apply settings immediately when safe and SHALL indicate when a restart is required.

#### Scenario: Immediate change
- **GIVEN** the user changes the indicator style
- **WHEN** they confirm the change
- **THEN** the indicator updates without restarting

#### Scenario: Restart required
- **GIVEN** the user changes a setting that requires a backend restart
- **WHEN** they confirm
- **THEN** the UI states that a restart is required
- **AND** it offers to restart Retype

#### Scenario: Cancel
- **GIVEN** the user changed several settings
- **WHEN** they press Cancel
- **THEN** the previous values are restored

### Requirement: Export, import, and reset

Retype SHALL let the user export and import settings and reset them to defaults.

#### Scenario: Export
- **GIVEN** the user requests an export
- **WHEN** they choose a destination
- **THEN** a portable settings file is written
- **AND** diary contents and passwords are not included

#### Scenario: Import
- **GIVEN** a valid exported file
- **WHEN** the user imports it
- **THEN** settings are validated and applied
- **AND** the user is asked before overwriting current values

#### Scenario: Reset
- **GIVEN** the user chooses "restore defaults"
- **WHEN** they confirm
- **THEN** every setting returns to its documented default
- **AND** user data such as diary and clipboard history is untouched

### Requirement: Platform data locations

Retype SHALL store configuration and data in the standard per-user location for each platform.

#### Scenario: Windows
- **GIVEN** Retype runs on Windows
- **THEN** configuration is stored under `%APPDATA%\Retype`

#### Scenario: macOS
- **GIVEN** Retype runs on macOS
- **THEN** configuration is stored under `~/Library/Application Support/Retype`

#### Scenario: Linux
- **GIVEN** Retype runs on Linux
- **THEN** configuration is stored under `$XDG_CONFIG_HOME/retype` (default `~/.config/retype`)
- **AND** data such as diary and history is stored under `$XDG_DATA_HOME/retype` (default `~/.local/share/retype`)

### Requirement: Autostart

Retype SHALL optionally start with the desktop session using the platform's standard mechanism.

#### Scenario: Enable autostart
- **GIVEN** autostart is disabled
- **WHEN** the user enables it
- **THEN** Retype registers itself for the current user on the next login
- **AND** it does not require administrator rights

#### Scenario: Disable autostart
- **GIVEN** autostart is enabled
- **WHEN** the user disables it
- **THEN** the registration is removed

### Requirement: Sound events

Retype SHALL support configurable sound feedback for individual events.

#### Scenario: Event list
- **GIVEN** sound settings are open
- **THEN** the following events are listed:
  - automatic layout switch
  - automatic switch cancelled
  - switched to Russian
  - switched to English
  - typo corrected
  - selected text converted
  - key press

#### Scenario: Per-event toggle
- **GIVEN** the switch sound is enabled and the key-press sound is disabled
- **WHEN** a switch occurs
- **THEN** the switch sound plays
- **AND** ordinary key presses are silent

#### Scenario: Master toggle
- **GIVEN** sound effects are enabled globally
- **WHEN** the user disables them from the tray menu
- **THEN** no Retype sound plays
- **AND** per-event settings are preserved

#### Scenario: Choose a sound
- **GIVEN** the sound settings are open
- **WHEN** the user selects a bundled sound or a custom WAV file
- **THEN** a preview can be played
- **AND** the choice is saved

#### Scenario: Invalid sound file
- **GIVEN** an unsupported or corrupt file
- **WHEN** the user selects it
- **THEN** it is rejected with an explanation
- **AND** the previous sound remains

#### Scenario: System beep fallback
- **GIVEN** the user selects the system speaker beep
- **WHEN** the event occurs
- **THEN** the platform beep is used
- **AND** no WAV file is required

### Requirement: Non-blocking sound playback

Retype SHALL play sounds asynchronously and SHALL NOT delay key processing.

#### Scenario: Slow audio device
- **GIVEN** the audio device is slow or unavailable
- **WHEN** an event sound is requested
- **THEN** the keyboard hook continues processing without waiting
- **AND** a failed sound does not affect text replacement
