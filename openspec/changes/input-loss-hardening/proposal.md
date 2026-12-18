# Change: input-loss-hardening

## Why

The full 24-hour soak completed with stable memory (RSS 9168-22152 kB, no
upward trend) but lost 6 of 334365 typed spaces. A replacement transaction can
still interleave with keys the user types while it deletes and retypes text, so
a keystroke may be deleted by an injected Backspace or overwritten by the
pasted replacement.

## What Changes

- Characterize the interleaving: log when a replacement starts while a key is
  held or arrives during the transaction.
- Build a fast reproduction (burst typing with a short delay) that fails
  reliably enough to test a fix.
- Close the window without breaking injection: a user key must never be
  deleted or overwritten by the replacement, and must not be delayed
  unboundedly.
- Add regression tests at the replacement and daemon level.
- Re-run the 24-hour soak and record the evidence.

## In Scope

1. X11 replacement interleaving during continuous typing.
2. Wayland backend parity where the same deferred replacement logic is shared.
3. Tests: unit tests for the transaction state machine, a burst reproduction,
   and the soak evidence.

## Out of Scope

- New user-facing features.
- Windows/macOS runtime verification (needs real machines).
- Multi-language model gaps and dead-key composition (separate changes).
