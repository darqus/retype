## Purpose

Define how the tray badge and the floating indicator reflect the real keyboard
layout of the X11 session.

## ADDED Requirements

### Requirement: Indicators follow the system layout

Retype SHALL refresh the tray badge and the floating indicator whenever the XKB
group changes, regardless of which client changed it.

#### Scenario: External layout switch
- **GIVEN** the tray badge shows `EN` and the system layout is English
- **WHEN** the user switches to Russian with the desktop shortcut
- **THEN** the tray badge shows `RU`
- **AND** the floating indicator shows `RU`
- **AND** both update without typing a boundary key

#### Scenario: Indicator click
- **GIVEN** the user clicks the floating indicator
- **WHEN** Retype switches to the next layout
- **THEN** the tray badge and the indicator show the new layout

#### Scenario: Startup
- **GIVEN** Retype starts while the Russian layout is active
- **WHEN** the tray and indicator are created
- **THEN** both show `RU`
