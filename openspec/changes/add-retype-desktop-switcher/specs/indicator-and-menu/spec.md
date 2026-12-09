## Purpose

Define the tray indicator, its menu, and the optional floating layout indicator
so the user can always see and change the current layout and application state.

> **Status:** Partial. Linux tray/floating indicator, Windows tray, and macOS menu bar exist. Flag style, pinning, full accessibility/localization, and menu parity are not complete.

## ADDED Requirements

### Requirement: Tray indicator

Retype SHALL show a persistent indicator in the system tray or menu bar while running.

#### Scenario: Indicator shows the active layout
- **GIVEN** the active layout is Russian
- **WHEN** the indicator is rendered
- **THEN** it shows the Russian label (`Ru`) or the Russian flag, according to settings

#### Scenario: Layout changes externally
- **GIVEN** the user changes the layout with the OS shortcut
- **WHEN** the indicator updates
- **THEN** it reflects the new layout within 100 ms

#### Scenario: Automatic switching disabled
- **GIVEN** the user disables automatic switching
- **WHEN** the indicator is rendered
- **THEN** it is displayed in a dimmed or gray state
- **AND** it still shows the active layout

#### Scenario: Secure input active
- **GIVEN** secure input is active
- **WHEN** the indicator is rendered
- **THEN** it shows a distinct secure state
- **AND** it does not display any text from the secure field

### Requirement: Indicator click behavior

Retype SHALL switch the layout when the indicator is clicked, unless the platform reserves that gesture for the menu.

#### Scenario: Floating indicator click
- **GIVEN** the floating indicator is visible
- **WHEN** the user clicks it once
- **THEN** the layout switches to the other layout of the pair

#### Scenario: Tray indicator menu
- **GIVEN** the tray indicator is visible
- **WHEN** the user clicks it
- **THEN** the application menu opens
- **AND** a layout submenu lists the installed layouts

### Requirement: Application menu

Retype SHALL provide a menu containing the primary actions and state toggles.

#### Scenario: Menu contents
- **GIVEN** the user opens the tray menu
- **THEN** the menu includes:
  - automatic switching toggle
  - sound effects toggle
  - layout selection
  - convert clipboard
  - clipboard history
  - diary
  - settings
  - about
  - exit

#### Scenario: Toggle from the menu
- **GIVEN** automatic switching is enabled
- **WHEN** the user selects the toggle
- **THEN** it is disabled
- **AND** the indicator updates immediately

#### Scenario: Exit
- **GIVEN** Retype is running
- **WHEN** the user selects Exit
- **THEN** all hooks are removed
- **AND** the process terminates cleanly

### Requirement: Floating indicator

Retype SHALL optionally show a floating layout indicator that can be positioned anywhere on screen.

#### Scenario: Enable
- **GIVEN** the floating indicator is disabled
- **WHEN** the user enables it in settings
- **THEN** it appears at the last saved position or a default position

#### Scenario: Drag
- **GIVEN** the floating indicator is unlocked
- **WHEN** the user drags it
- **THEN** it moves with the pointer
- **AND** the new position is saved per display configuration

#### Scenario: Pin
- **GIVEN** the floating indicator is visible
- **WHEN** the user chooses "pin indicator" from its context menu
- **THEN** it stays above other windows
- **AND** the setting persists across restarts

#### Scenario: Display disconnected
- **GIVEN** the indicator was positioned on a display that is no longer connected
- **WHEN** Retype starts
- **THEN** the indicator is placed on the primary display
- **AND** the stale position is not reused blindly

### Requirement: Indicator appearance

Retype SHALL support a text label and a country-flag style, and SHALL respect display scaling.

#### Scenario: Flag style
- **GIVEN** the user enables country flags
- **WHEN** the layout is English
- **THEN** the indicator shows the English flag representation
- **AND** the layout name remains available as a tooltip

#### Scenario: High DPI
- **GIVEN** a display with 200% scaling
- **WHEN** the indicator is rendered
- **THEN** it is drawn sharply at the correct logical size

#### Scenario: Always bright
- **GIVEN** automatic switching is disabled
- **AND** the user enables "always show flags at full brightness"
- **WHEN** the indicator is rendered
- **THEN** the flag is not dimmed
- **AND** the disabled state is still exposed in the tooltip or menu

### Requirement: Indicator accessibility and localization

Retype SHALL expose the indicator state to assistive technology and SHALL localize its UI strings.

#### Scenario: Screen reader
- **GIVEN** a screen reader is active
- **WHEN** the indicator state changes
- **THEN** an accessible name reports the layout and the automatic-switch state

#### Scenario: Language selection
- **GIVEN** the UI language is English
- **WHEN** menus are opened
- **THEN** labels are shown in English
- **AND** the Russian localization is available when selected

### Requirement: Menu reflects real state

Retype SHALL derive menu checkmarks and labels from the current application state rather than from cached assumptions.

#### Scenario: State changed elsewhere
- **GIVEN** automatic switching was toggled by hotkey
- **WHEN** the menu is opened
- **THEN** the menu shows the current state
