## Purpose

Define how Retype identifies the foreground application, respects exclusions,
remembers layout per application, protects secure input, and handles platform
permissions and elevated windows.

> **Status:** Partial. Foreground identity, exclusions, AT-SPI/ES_PASSWORD/secure-input checks, and elevated-target detection on Windows are implemented. Per-app layout memory is implemented with `per-app-layout`; full permission UI is not.

## ADDED Requirements

### Requirement: Foreground application identity

Retype SHALL identify the foreground application by executable path, process
name, and window title, and SHALL update that identity when focus changes.

#### Scenario: Focus change
- **GIVEN** Retype is running and a text editor is focused
- **WHEN** the user switches to a browser window
- **THEN** Retype resolves the browser as the foreground application
- **AND** it resets the token buffer

#### Scenario: Title change without focus change
- **GIVEN** the foreground window is a browser tab
- **WHEN** the page title changes
- **THEN** title-based exclusion rules are re-evaluated
- **AND** the token buffer is not analyzed across the title change

### Requirement: Exclusions by executable

Retype SHALL support exclusions matched by executable path or process name.

#### Scenario: Excluded executable
- **GIVEN** `keeper.exe` is in the exclusion list
- **WHEN** `keeper.exe` becomes the foreground application
- **THEN** automatic switching and auto-correction are disabled there

#### Scenario: Path matching
- **GIVEN** an exclusion entry containing a full executable path
- **WHEN** the same executable runs from that path
- **THEN** the exclusion applies
- **AND** another executable with the same file name from a different path is not excluded by that entry

### Requirement: Exclusions by window title

Retype SHALL support exclusions matched against the window title, either fully
or as a case-sensitive substring.

#### Scenario: Substring match
- **GIVEN** an exclusion entry with title fragment `Банк`
- **WHEN** a window titled `Интернет-Банк — оплата` is focused
- **THEN** the exclusion applies

#### Scenario: Case sensitivity
- **GIVEN** an exclusion entry with title fragment `Vault`
- **WHEN** a window titled `vault` is focused
- **THEN** the exclusion does not apply

### Requirement: Exclusions by folder

Retype SHALL support excluding every application launched from a configured
directory.

#### Scenario: Folder exclusion
- **GIVEN** the directory `C:\Games` is excluded
- **WHEN** an executable inside that directory is focused
- **THEN** the exclusion applies

### Requirement: Soft and hard exclusion modes

Retype SHALL distinguish between disabling automatic features in an excluded
application and disabling all interaction with it.

#### Scenario: Default soft exclusion
- **GIVEN** an application is excluded
- **WHEN** the user presses a manual conversion hotkey there
- **THEN** the manual conversion still works

#### Scenario: Hard exclusion
- **GIVEN** the user enables "do not interact with excluded applications"
- **WHEN** an excluded application is focused
- **THEN** no capture, hotkeys, conversion, or storage occurs there

### Requirement: Per-application layout memory

Retype SHALL optionally remember the last layout used in each application
while that application is running and restore it when the application regains
focus.

#### Scenario: Restore layout
- **GIVEN** layout memory is enabled
- **AND** the browser was last used in English
- **AND** the user switched to Russian in a text editor
- **WHEN** the browser regains focus
- **THEN** the layout returns to English

#### Scenario: Memory is scoped to the running application
- **GIVEN** an application was closed
- **WHEN** it is started again
- **THEN** no stale layout is restored

#### Scenario: Memory disabled
- **GIVEN** layout memory is disabled
- **WHEN** focus changes between applications
- **THEN** Retype does not change the layout on focus change

### Requirement: Secure input detection

Retype SHALL detect secure input using OS signals and focused-field traits, and
SHALL suspend all observation and storage while it is active.

#### Scenario: OS secure input
- **GIVEN** the OS reports secure input (for example, a password prompt)
- **WHEN** the user types
- **THEN** Retype does not buffer, convert, log, or store the text
- **AND** the tray indicator shows the secure state

#### Scenario: Password field
- **GIVEN** the focused editable field is classified as a password field
- **WHEN** the user types
- **THEN** Retype behaves as under OS secure input for that field

#### Scenario: Secure input ends
- **GIVEN** secure input was active
- **WHEN** the user moves to a normal field
- **THEN** Retype resumes with an empty buffer
- **AND** no text from the secure field is retained

### Requirement: Password-like content protection

Retype SHALL treat tokens that combine letters, digits, mixed case, and symbols
as credentials and SHALL NOT auto-switch or store them.

#### Scenario: Password-shaped token
- **GIVEN** the token `Qwerty123!`
- **WHEN** it is typed in a non-secure field
- **THEN** no auto-switch occurs
- **AND** the token is not written to the diary or clipboard history

### Requirement: Elevated target handling on Windows

Retype SHALL detect when the focused window runs at a higher integrity level
than Retype and SHALL NOT attempt input injection into it.

#### Scenario: Elevated target
- **GIVEN** Retype runs as a normal user process
- **AND** the focused application runs elevated
- **WHEN** the user types
- **THEN** Retype does not attempt to capture or inject into that window
- **AND** it offers an explanation and the option to restart Retype elevated

#### Scenario: Elevated Retype
- **GIVEN** Retype runs elevated
- **WHEN** a normal or elevated window is focused
- **THEN** interaction is permitted subject to the other exclusions

### Requirement: Permission state on macOS

Retype SHALL check Accessibility and Input Monitoring permission and SHALL
guide the user when either is missing.

#### Scenario: Accessibility missing
- **GIVEN** Accessibility permission is not granted
- **WHEN** Retype starts
- **THEN** it reports that automatic features are unavailable
- **AND** it offers to open the relevant System Settings pane
- **AND** it does not pretend that switching works

#### Scenario: Permission granted later
- **GIVEN** the user grants the permission while Retype is running
- **WHEN** Retype re-checks the permission
- **THEN** automatic features become available without reinstalling

### Requirement: Permission state on Linux

Retype SHALL detect the display server and available input access, and SHALL
report which features are available.

#### Scenario: X11
- **GIVEN** an X11 session
- **WHEN** Retype starts
- **THEN** it enables the features supported by the X11 backend

#### Scenario: Wayland without input access
- **GIVEN** a Wayland session without evdev/uinput access or compositor shortcuts
- **WHEN** Retype starts
- **THEN** it runs in degraded mode
- **AND** it lists the unavailable features and how to enable more
- **AND** it does not silently fail to switch layouts

### Requirement: Exclusion list management

Retype SHALL let the user add, edit, enable, disable, and delete exclusion
entries from the settings UI.

#### Scenario: Editing an entry
- **GIVEN** an exclusion entry exists
- **WHEN** the user disables it
- **THEN** it no longer applies
- **AND** the entry remains in the list for later re-enabling

#### Scenario: Invalid entry
- **GIVEN** the user enters an empty pattern
- **WHEN** they try to save it
- **THEN** the entry is rejected with a validation message
