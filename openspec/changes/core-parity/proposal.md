# Change: core-parity

## Why

The MVP core is useful, but it is not yet a full functional analogue of Punto
Switcher. The remaining P0 gaps are split across shared rules, replacement
transactions, layout ownership, undo/cancel behavior, and platform verification.

## What Changes

- Add exact, prefix, contains, and case-sensitive rules to persisted
  configuration and every desktop shell.
- Preserve exact-match exceptions over broad deny rules.
- Add bounded input-queue overflow behavior to replacement transactions.
- Separate layout-read, layout-write, preparation, deletion, typing, and
  rollback outcomes with explicit recoverability.
- Add queue-depth, transaction-duration, and long-token acceptance tests.
- Add a burst-input test that can run repeatedly in X11.
- Describe Windows/macOS runtime evidence as blocked or passed, never inferred
  from cross-compilation.

## In Scope

1. Configurable conversion/deny rules and rule precedence.
2. Automatic switch, manual switch, undo, and cancel state invariants.
3. Safe replacement ordering and bounded replay.
4. Secure-input unknown/fail-closed behavior.
5. Reproducible property, unit, live-X11, and cross-target checks.

## Out of Scope

- New cloud services or telemetry.
- Yandex-specific search/translation integrations.
- A new settings UI implementation in this change.
- Claiming Windows/macOS runtime parity without real-machine evidence.
