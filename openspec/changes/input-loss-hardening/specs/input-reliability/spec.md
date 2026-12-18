# Input Loss Hardening

## Purpose

Guarantee that a replacement transaction never loses, duplicates, or reorders
a key the user typed, even while text is being deleted and retyped.

### Requirement: No key loss during replacement

While a replacement is in progress, every user key SHALL be delivered to the
target application exactly once, in order, or be replayed by Retype exactly
once after the transaction.

#### Scenario: Key arrives between Backspaces and paste
- **GIVEN** a replacement that deletes the typed token and pastes the converted one
- **WHEN** the user presses another key in the middle of the transaction
- **THEN** the final field text contains both the converted token and the new key
- **AND** no character of either is missing

#### Scenario: Key held at the boundary
- **GIVEN** the key that ended the token is still held
- **WHEN** the replacement would start
- **THEN** it waits for the release instead of injecting a swallowed press

### Requirement: Bounded waiting

Waiting for input to serialize SHALL be bounded: queue overflow SHALL abandon
the replacement safely rather than delay input unboundedly, and a watchdog
SHALL recover a stale grab or ownership state.

### Requirement: Verifiable evidence

The change SHALL include a reproduction that fails before the fix and passes
after, and the 24-hour soak SHALL end with spaces typed equal to spaces
received and bounded RSS.
