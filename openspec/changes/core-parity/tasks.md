# Tasks: core-parity

## 1. Rules and exceptions

- [x] 1.1 Add persisted rule entries with exact/prefix/contains matching.
- [x] 1.2 Add convert/deny actions and case-sensitive matching.
- [x] 1.3 Add priority and deterministic precedence tests.
- [x] 1.4 Wire rules into Linux, Windows, and macOS agents.
- [x] 1.5 Document rule CLI/config syntax.

## 2. State invariants

- [x] 2.1 Add overflow recovery for the token buffer after backspaces.
- [ ] 2.2 Prevent repeated/oscillating switches for an already converted token.
- [ ] 2.3 Preserve undo only across the matching last switch.
- [ ] 2.4 Reset pending state on focus, cursor, secure-input, and exclusion changes.

## 3. Replacement transaction

- [ ] 3.1 Read layout and secure state before clipboard or text mutation.
- [ ] 3.2 Restore layout after preparation/deletion/type failures.
- [x] 3.3 Bound queued input and abandon safely on queue overflow.
- [x] 3.4 Preserve key order for replay after replacement.
- [ ] 3.5 Add timeout/failure tests for layout, clipboard, Backspace, typing, and caret.

## 4. Verification

- [x] 4.1 Add property tests for layouts, token buffers, and random edits.
- [x] 4.2 Add repeated live X11 burst cases.
- [ ] 4.3 Run workspace tests and strict Clippy.
- [ ] 4.4 Type-check Windows/macOS targets.
- [ ] 4.5 Keep 24-hour soak and real-device runtime gates explicitly pending.
