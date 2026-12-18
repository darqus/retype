# Tasks: input-loss-hardening

## 1. Reproduce and characterize

- [ ] 1.1 Instrument replacements to record keys that arrive during a
      transaction (held key, queued event, or deferred push).
- [ ] 1.2 Build a fast burst reproduction (short xdotool delay, repeated
      phrases) and confirm space loss or an equivalent mismatch.
- [ ] 1.3 Identify the exact phase where a user key is deleted or overwritten
      (layout switch, backspaces, paste, caret move, restore).

## 2. Fix

- [ ] 2.1 Serialize user input against the replacement: keys that arrive
      during a transaction are delivered in order and exactly once.
- [ ] 2.2 Keep the bounded-buffer guarantees: no unbounded queue, no deadlock,
      watchdog recovery stays.
- [ ] 2.3 Preserve rollback semantics on failure (layout, text, and tail).

## 3. Tests

- [ ] 3.1 Unit tests for the fixed transaction state machine, including a key
      arriving between backspaces and paste.
- [ ] 3.2 Burst reproduction test that fails before the fix and passes after.
- [ ] 3.3 Workspace tests plus strict Clippy stay green.

## 4. Evidence

- [ ] 4.1 Short soak (minutes) clean on the fixed build.
- [ ] 4.2 24-hour soak clean: spaces typed = received, RSS bounded.
- [ ] 4.3 Update `docs/FEATURE_MATRIX.md` and `docs/SPEC_STATUS.md`.
