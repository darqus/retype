## Purpose

Define bounded field checks and accurate platform diagnostics.

## ADDED Requirements

### Requirement: Field queries are opt-in and never on the default path

Retype SHALL NOT query AT-SPI field text from the daemon by default, because
the target application serves those D-Bus calls in its own main loop and a
slow or hung accessibility tree stalls its keyboard. Development runs may
enable the worker explicitly with `RETYPE_FIELD_TEXT=1`.

#### Scenario: Default daemon
- **GIVEN** Retype starts without `RETYPE_FIELD_TEXT`
- **WHEN** the user types in a terminal or any other application
- **THEN** the daemon makes no AT-SPI field queries
- **AND** the application's keyboard input cannot be stalled by a field query

#### Scenario: Development opt-in
- **GIVEN** `RETYPE_FIELD_TEXT=1` is set
- **WHEN** the daemon starts
- **THEN** the bounded field-text worker edits remain available for diagnostics

Retype SHALL run accessibility field queries on a worker thread and SHALL
bound every wait on that worker. Repeated failed reads SHALL back off instead
of querying every token, and the cached tree object SHALL be rescanned only
when focus changes or the cache expires.

#### Scenario: Unavailable field
- **GIVEN** the focused application does not expose readable field text
- **WHEN** Retype checks several consecutive boundaries
- **THEN** each check has a bounded wait
- **AND** after repeated empty reads the checks back off

#### Scenario: Focus change
- **GIVEN** a tree scan cached an object for one application
- **WHEN** focus moves to another application
- **THEN** the next query scans instead of reusing the cached object

### Requirement: Wayland diagnosis reports granted input access

`retype --diagnose` SHALL report global input as available when Wayland
evdev/uinput access is granted.

#### Scenario: Wayland with input access
- **GIVEN** the session is Wayland and input devices and uinput are readable
- **WHEN** the user runs `retype --diagnose`
- **THEN** it reports global input available
- **AND** lists input access as available

### Requirement: Test and packaging scripts resolve the cargo target directory

Scripts SHALL locate built binaries through `cargo metadata` instead of
assuming a repository-local `target/` directory.

#### Scenario: Shared target directory
- **GIVEN** cargo is configured with a target directory outside the repository
- **WHEN** a test or packaging script is run without explicit binary paths
- **THEN** it finds the binaries in that target directory
