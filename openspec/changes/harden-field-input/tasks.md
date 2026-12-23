# Tasks: harden-field-input

- [x] Remove the dead focused slot; derive terminal state from the foreground
  application and update it in both daemon loops.
- [x] Add focus-generation invalidation to the field-text cache and wire it
  into focus changes.
- [x] Skip text reads for password/read-only snapshots; refuse them in
  reconciliation as well.
- [x] Keep field queries bounded and add unit coverage for cache generations
  and sensitive snapshots.
- [x] Extend a sealed Wayland deferred run through pass-through text with
  forced-paste accounting and bounded length; add unit tests.
- [x] Fix `--diagnose` Wayland input reporting and stale X11 warning text.
- [x] Resolve the cargo target directory in test and packaging scripts.
- [x] Protect the debug log permissions and update THREAT_MODEL wording.
- [x] Update README, TESTING, CHANGELOG, and SPEC_STATUS.
- [x] Run workspace tests, clippy, formatting, isolated e2e/stress checks,
  rebuild, and restart the installed daemon.
