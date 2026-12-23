## Purpose

Define how Retype checks the focused field and preserves completed
conversions on the Wayland input path.

## ADDED Requirements

### Requirement: Sensitive fields are never read or reconciled

Retype SHALL refuse to read text from a focused field that reports itself as
a password field or read-only. Reconciliation SHALL also ignore such a
snapshot.

#### Scenario: Password field
- **GIVEN** the focused field reports the `PasswordText` role
- **WHEN** Retype checks the field before a replacement or at a word boundary
- **THEN** it does not request the field text
- **AND** it skips reconciliation and replacement

#### Scenario: Read-only field
- **GIVEN** the focused field reports read-only and not editable
- **WHEN** Retype checks the field
- **THEN** it does not request the field text
- **AND** a replacement is skipped

### Requirement: Focus changes invalidate cached field objects

Retype SHALL NOT reuse an accessibility object cached for another focused
application.

#### Scenario: Focus moves to another application
- **GIVEN** a field object was cached for application A
- **WHEN** focus moves to application B
- **THEN** the cache generation changes
- **AND** the next field query finds application B's object

### Requirement: Completed conversions survive fast typing

Retype SHALL retain a completed deferred conversion while the user keeps
typing plain text, instead of dropping it on the next character.

#### Scenario: Next word before the idle pause
- **GIVEN** a Wayland deferred run has a completed conversion
- **WHEN** the user types the next character before the idle pause
- **THEN** the run remains pending
- **AND** the new character is preserved in its unconverted tail
- **AND** the run is injected with paste once input is quiet

#### Scenario: Editing invalidates the run
- **GIVEN** a completed conversion is pending
- **WHEN** the user presses Backspace, an arrow key, or a modified chord
- **THEN** the pending run is dropped without touching the new text

#### Scenario: Bounded run
- **GIVEN** a sealed run reaches its maximum span
- **WHEN** the user keeps typing without a pause
- **THEN** the pending run is dropped instead of growing without bound
