# Core Parity

## Purpose

Define the remaining P0 behavior needed for a stable, reproducible analogue of
Punto Switcher's core typing loop.

### Requirement: Persisted conversion rules

Retype SHALL persist exact, prefix, and contains rules and SHALL evaluate
convert/deny actions before the detector.

#### Scenario: Exact deny
- **GIVEN** an exact deny rule for `внж`
- **WHEN** the token `внж` is finalized
- **THEN** no layout switch or text replacement occurs

#### Scenario: Exact exception
- **GIVEN** a prefix deny rule and a case-insensitive exact allow rule
- **WHEN** the exact allow rule matches
- **THEN** the exact allow rule wins

#### Scenario: Case-sensitive rule
- **GIVEN** a case-sensitive deny rule for `Ы`
- **WHEN** the token is `ы`
- **THEN** the rule does not match

### Requirement: Deterministic rule precedence

Retype SHALL resolve matching rules deterministically by explicit priority,
match specificity, case sensitivity, and deny-on-tie.

### Requirement: Recoverable token editing

After a bounded token overflows, Backspace SHALL remove a character and SHALL
clear overflow as soon as the retained token is within the configured limit.

### Requirement: Layout text conversion safety

Text-mode conversion SHALL preserve source letters if no alphabetic target
exists at the physical slot. Strict conversion SHALL remain available for
explicit key-position operations.

### Requirement: Bounded replacement replay

Retype SHALL preserve user-key order during a replacement and SHALL never
silently drop queued keys.

#### Scenario: Queue overflow
- **GIVEN** the bounded input queue is full
- **WHEN** another key arrives
- **THEN** Retype stops the transaction
- **AND** the key remains under OS delivery
- **AND** no synthetic state claims the edit succeeded

### Requirement: Transaction outcome accuracy

Every replacement outcome SHALL distinguish secure refusal, unknown state,
layout read failure, layout switch failure, preparation failure, deletion
failure, typing failure, and success.

#### Scenario: Preparation failure
- **GIVEN** layout switching succeeds but clipboard/text preparation fails
- **WHEN** the transaction aborts
- **THEN** Retype restores the previous layout
- **AND** leaves the original text untouched

### Requirement: Verification boundaries

Linux X11 SHALL remain runtime-verified. Windows and macOS SHALL not be
described as runtime-stable based only on cross-compilation.
