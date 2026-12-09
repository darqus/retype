## Purpose

Define how Retype tracks keyboard layout changes on Linux/X11 so its capture
state, detection state, and indicators always agree with the X server.

## ADDED Requirements

### Requirement: Observe XKB layout state changes

Retype SHALL observe XKB group changes on Linux/X11, including changes it did
not make, and SHALL keep its cached capture group current without waiting for
a token terminator.

#### Scenario: External layout switch
- **GIVEN** Retype is running on X11 with the English layout active
- **WHEN** the user switches to Russian with the desktop layout shortcut
- **THEN** Retype's cached group becomes the Russian group
- **AND** the agent's active layout becomes Russian
- **AND** the next key is translated with the Russian layout
- **AND** no space, Enter, Tab, or punctuation key is required first

#### Scenario: Retype's own switch
- **GIVEN** Retype converts a token and switches the layout to Russian
- **WHEN** the resulting state notification arrives
- **THEN** the cached group remains Russian
- **AND** the agent's active layout remains Russian

#### Scenario: Unknown group
- **GIVEN** the X server reports a group index with no matching installed layout
- **WHEN** the group changes
- **THEN** Retype keeps the reported index in its cache
- **AND** it does not change the agent's active language
- **AND** the floating indicator shows an unknown layout
- **AND** the tray keeps its last known label

### Requirement: Layout events stay out of the input stream

The X11 backend SHALL report layout changes as state events, not as key or
hotkey input, so consumers of `InputEvent` never see them.

#### Scenario: Platform input consumer
- **GIVEN** a consumer reads input through `KeyCapture`
- **WHEN** the layout changes
- **THEN** no `InputEvent` is produced for the change
- **AND** the next `InputEvent` is the next real key, hotkey, or indicator click
