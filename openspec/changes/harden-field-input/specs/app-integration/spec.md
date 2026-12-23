## Purpose

Define terminal identification for paste shortcuts without accessibility
event listeners.

## ADDED Requirements

### Requirement: Modifier autorepeat is not a tap

The Wayland input backend SHALL NOT treat an evdev modifier autorepeat
(`value = 2`) as a release or as a Shift tap, so holding Shift while typing
punctuation cannot trigger Shift-switch layout switching.

#### Scenario: Holding Right Shift in Russian
- **GIVEN** the Russian layout is active
- **WHEN** the user holds Right Shift long enough to autorepeat and then
  presses `7` to type `?`
- **THEN** no layout switch occurs
- **AND** the field receives `?`, not `&`

### Requirement: Terminal paste shortcuts work without AT-SPI listeners

Retype SHALL identify terminal applications from the foreground application
context and use the terminal paste shortcut (`Ctrl+Shift+V`) for them,
without registering accessibility event listeners.

#### Scenario: gnome-terminal focused
- **GIVEN** the focused application is `gnome-terminal-server` (or its GNOME
  application id)
- **WHEN** Retype pastes a converted snippet or replacement into it
- **THEN** it uses `Ctrl+Shift+V`

#### Scenario: Ordinary application focused
- **GIVEN** the focused application is not a known terminal
- **WHEN** Retype pastes text
- **THEN** it uses the configured paste shortcut

#### Scenario: Focus switches away from a terminal
- **GIVEN** a terminal was focused
- **WHEN** focus moves to an ordinary application
- **THEN** the terminal state is cleared
- **AND** the ordinary paste shortcut is used
