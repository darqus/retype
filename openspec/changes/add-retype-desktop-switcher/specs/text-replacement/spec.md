## Purpose

Define how Retype physically rewrites text in the focused application: deleting
the typed token and typing the replacement, converting a selection through the
clipboard, and protecting the user from partial or corrupted edits.

> **Status:** Partial. Delete-and-retype, preflight checks, injected-event
> guards, timeout/rollback, and secure refusal are implemented. Selection
> conversion is implemented on Linux/X11 and the privileged Wayland backend;
> Windows/macOS runtime integration remains unverified.

## ADDED Requirements

### Requirement: Delete-and-retype replacement

Retype SHALL replace a typed token by sending one Backspace per grapheme
cluster and then typing the replacement text.

#### Scenario: Simple replacement
- **GIVEN** the focused field contains `ghbdtn` and the caret is after it
- **WHEN** Retype replaces it with `привет`
- **THEN** it sends six Backspace events
- **AND** it types `привет`

#### Scenario: Grapheme clusters
- **GIVEN** the token contains a combining character or an emoji sequence
- **WHEN** Retype counts what to delete
- **THEN** it counts grapheme clusters, not bytes or code points

#### Scenario: Multi-word replacement
- **GIVEN** a replacement text longer than the deleted token
- **WHEN** Retype performs the replacement
- **THEN** the whole replacement is typed in order

### Requirement: Preflight editability check

Retype SHALL verify, using the best information the platform provides, that the
focused target accepts text input before modifying it.

#### Scenario: Read-only field
- **GIVEN** the focused element is read-only
- **WHEN** a replacement is requested
- **THEN** no key events are sent
- **AND** Retype reports that the target is not editable

#### Scenario: Unknown editability
- **GIVEN** the platform cannot determine whether the target is editable
- **WHEN** a replacement is requested
- **THEN** Retype proceeds conservatively with the transaction and rollback rules
- **AND** it does not retry more than once

### Requirement: Injected-event guard

Retype SHALL recognize its own synthetic key events and SHALL NOT feed them back
into the detection pipeline.

#### Scenario: No feedback loop
- **GIVEN** Retype types the replacement `привет`
- **WHEN** its own key events are observed by the capture hook
- **THEN** they are discarded
- **AND** the token buffer is not analyzed again as user input

### Requirement: Input serialization during replacement

Retype SHALL serialize user input that arrives during a replacement and SHALL
replay it after the transaction completes.

#### Scenario: User types during replacement
- **GIVEN** a replacement is in progress
- **WHEN** the user presses a key
- **THEN** the key is queued
- **AND** it is delivered after the replacement finishes
- **AND** the order of user keys is preserved

### Requirement: Transaction timeout and rollback

Retype SHALL bound every replacement transaction in time and SHALL attempt to
restore the original state if a step fails.

#### Scenario: Layout switch fails
- **GIVEN** the target layout cannot be activated
- **WHEN** the transaction starts
- **THEN** no Backspace is sent
- **AND** the original text remains unchanged

#### Scenario: Deletion partially fails
- **GIVEN** the target accepted fewer Backspaces than sent
- **WHEN** Retype detects the mismatch or the transaction times out
- **THEN** it stops typing the replacement
- **AND** it attempts to restore the original text and layout
- **AND** it reports that the edit may need manual review

#### Scenario: Timeout
- **GIVEN** the OS input queue stops responding
- **WHEN** the configured transaction timeout expires
- **THEN** Retype abandons the transaction
- **AND** it does not block the keyboard hook indefinitely

### Requirement: Selection conversion through the clipboard

Retype SHALL convert selected text by copying the selection, transforming it,
and pasting the result, while preserving the previous clipboard content when
practical.

#### Scenario: Convert selection
- **GIVEN** the user selected `Ghbdtn`
- **WHEN** the user presses the convert-selection hotkey
- **THEN** Retype copies the selection
- **AND** replaces the selection with `Привет`
- **AND** restores the clipboard content that existed before the operation

#### Scenario: Clipboard restore on failure
- **GIVEN** the clipboard contained unrelated text
- **WHEN** the selection conversion fails
- **THEN** the original clipboard text is restored
- **AND** the selection is left unchanged

#### Scenario: Clipboard is unavailable
- **GIVEN** the platform denies clipboard access
- **WHEN** a selection conversion is requested
- **THEN** Retype reports the failure
- **AND** does not send a paste with stale content

#### Scenario: Selection exceeds the size limit
- **GIVEN** the selection is larger than the configured conversion limit
- **WHEN** conversion is requested
- **THEN** Retype refuses the operation
- **AND** explains the limit

### Requirement: Characters not reachable from the active layout

Retype SHALL type characters directly when the active layout can produce them
and SHALL use an explicit fallback for characters it cannot produce.

#### Scenario: Direct typing
- **GIVEN** the replacement contains only characters reachable in the active layout
- **WHEN** Retype types it
- **THEN** it uses ordinary key events

#### Scenario: Fallback requires consent
- **GIVEN** the replacement contains a character the active layout cannot produce
- **WHEN** Retype cannot type it directly
- **THEN** it uses the configured fallback (clipboard paste or Unicode input) only if the user enabled it
- **AND** otherwise it aborts the replacement without deleting text

### Requirement: Bounded replacement size

Retype SHALL refuse replacements longer than the configured maximum to avoid
runaway edits.

#### Scenario: Oversized token
- **GIVEN** a token longer than the maximum replacement length
- **WHEN** a replacement is requested
- **THEN** Retype refuses it
- **AND** leaves the text unchanged

### Requirement: Secure input refusal

Retype SHALL NOT read, replace, or inject text while secure input is active.

#### Scenario: Password field
- **GIVEN** the focused field is a password field or the OS reports secure input
- **WHEN** a conversion or auto-switch is requested
- **THEN** no capture, replacement, or storage occurs
- **AND** the indicator shows the secure state
