## Purpose

Define privacy safeguards for field queries and diagnostic logs.

## ADDED Requirements

### Requirement: Password text is not fetched into the daemon

Retype SHALL detect a password or read-only field from its role/state before
requesting its text over AT-SPI.

#### Scenario: Password role check
- **GIVEN** a focused object has the `PasswordText` role
- **WHEN** the field worker reads its metadata
- **THEN** it returns a password snapshot with no text
- **AND** no `get_text` call is made for that object

### Requirement: Debug logs are private by default

Retype SHALL create its development debug log with user-only permissions.
Because raw keycodes in debug logs can reconstruct typed input, the threat
model and diagnostics SHALL describe them as sensitive even though characters
are not logged unless `RETYPE_DEBUG_TEXT` is set.

#### Scenario: Debug log creation
- **GIVEN** the developer sync script starts a debug daemon
- **WHEN** it creates the log file
- **THEN** the file mode is `0600`
