# Tasks: input-loss-hardening

## 1. Reproduce and characterize

- [x] 1.1 Record silent-deferral and focus-drop reasons under `RETYPE_DEBUG` and
      surface non-applied outcomes in logs (held key, queued input, focus change).
- [x] 1.2 Build a fast burst reproduction (short xdotool delay, repeated
      phrases) and confirm space loss or an equivalent mismatch.
- [x] 1.3 Identify the exact phase where a user key is deleted or overwritten
      (layout switch, backspaces, paste, caret move, restore).

## 2. Fix

- [x] 2.1 Stop cross-mode grab/replay losses: Wayland observation mode (`owns_input = false`)
      no longer `EVIOCGRAB`s during replacement, never discards kernel fd events, and
      replaces only on quiet input with abort-before-delete on pending input. X11
      replaces on quiet input with `input_pending()` and window-focus checks.
- [x] 2.2 Keep the bounded-buffer guarantees: in observation mode nothing is held or
      replayed by Retype; batch backspaces are a single bounded uinput write and helper
      processes have kill timeouts.
- [x] 2.3 Restore engine mirror/layout to actual OS state on any non-`Replaced` outcome
      and restore partially deleted graphemes on Backspace failure.

## 3. Tests

- [x] 3.1 Unit tests for the fixed transaction state machine, including a key
      arriving between backspaces and paste.
- [x] 3.2 Burst reproduction and cross-window regression tests: Wayland uinput E2E
      (`scripts/wayland-e2e.sh`) and X11 focus-change guard (`scripts/focus-e2e.sh`).
- [x] 3.3 Workspace tests plus strict Clippy stay green.

## 4. Evidence

- [x] 4.1 Short soak (minutes) clean on the fixed build (recorded in `docs/SPEC_STATUS.md`).
- [ ] 4.2 24-hour soak clean: spaces typed = received, RSS bounded.
- [x] 4.3 Update `docs/FEATURE_MATRIX.md` and `docs/SPEC_STATUS.md`.

## Notes

- Burst reproduction: `scripts/soak.sh` with a 1 ms typing delay loses
  hundreds of spaces per minute; the 50 ms run loses 20-30 per 5 minutes on
  the current build.
- Fixed so far: a deferred tail-clearing bug that produced mixed-script
  replacements (TypeFailed after deletion, rollback impossible), a missing
  X11 `prepare_text` reachability check, and a quiet window before the
  boundary flush.
- After the fixes, a 1 ms burst run is clean: 120 s (5426/5426 spaces) and
  300 s (14208/14208 spaces). Earlier builds lost tens of spaces per minute
  in the same test, so the deferred-tail, prepare and quiet-window fixes
  closed the observed loss in this reproduction.
- Remaining: a key can still in principle reach the application between
  injected events. An X11 keyboard grab is not a drop-in fix: XTEST events
  during a grab are delivered to the grab client as core events, not to the
  target and not as XInput2 raw events, so serializing would require
  collecting and replaying the whole stream. The 24 h soak on the current
  build is the gate.
- 2026-12-20: dropping an unapplied deferred run now clears the engine's undo
  state instead of leaving a stale mirror. `scripts/stress.sh 50` and the
  slow-typing e2e pass.
- 2026-12-20: the slow-typing failures were traced to the testbed typing before
  the daemon had selected raw key events (a fixed 1.5 s sleep). The testbed now
  waits for the daemon's `ready` line; the previously failing case passed
  20/20 and the full suite passed. A guard that resynchronized on a later
  matching event was tried and reverted: it can swallow the user's own key
  (observed as a double conversion of `gHBDTN`). Strict next-event matching
  stays.
- 2026-12-20: `scripts/soak.sh` can now type through the testbed's XTEST
  physical typer (`xtype`) instead of `xdotool type`, which remaps keycodes
  when the layout changes. Under Xvfb the uinput `type` command is not
  hotplugged, so XTEST is the working physical path. A 300 s run was clean
  (1044/1044 spaces, stable RSS); earlier xdotool runs mismatched. The 24 h
  physical-typing run is still the gate.
- 2026-12-20: X11 raw events are now classified by their XInput2 source:
  events from the XTEST virtual keyboard are synthetic, so the guard can
  never drop a key from the user's physical keyboard. Under Xvfb all simulated
  input is XTEST, so the sequence guard still applies there (matrix 33/33).
- 2026-12-20: harsh physical bursts were clean after the fixes: 1 ms for
  120 s (37477/37477 characters, 6844/6844 spaces) and 0 ms for 90 s
  (55128/55128 characters, 10067/10067 spaces), plus exact text matches with
  auto-switch off (26416 bytes at 1 ms, 30863 bytes at 0 ms). A 1800 s run at
  1 ms was also clean: 31180 phrases, 597621/597621 characters, 109131/109131
  spaces, RSS 58912–58976 kB. The soak now
  checks the character count in auto-switch mode and the whole text when
  auto-switch is off; `RETYPE_SOAK_DELAY` and `RETYPE_SOAK_AUTO_SWITCH` select
  the mode. Two soaks must not run in parallel: they race for the X display.
- 2026-12-21: under a load of half the CPU cores the slow-typing suite failed
  because the AT-SPI field snapshot lagged behind the typed keys and the
  preflight check dropped every conversion. The check now retries while the
  snapshot is a prefix of the typed text (bounded to 500 ms). The suite then
  passed twice under the same load, and a 120 s soak at a 1 ms delay under
  load was clean (57947/57947 characters, 10582/10582 spaces, flat RSS).
- 2026-12-20: no swallowed injected event was reproduced after the startup fix.
  The earlier `ghивет как дела` failure was the daemon missing the first four
  keys at startup, not a lost injected event. The xdotool-based soak remains
  unreliable while the layout changes, so the physical-typing path is the one
  to trust.

- 2026-12-24 stability batch root causes fixed: temporary `EVIOCGRAB` in Wayland
  observation mode replayed already-delivered pre-grab `before` events and
  discarded kernel-fd events with `drain_device`; a 200 ms watchdog released the
  ioctl while `grab_holds` stayed set (causing post-watchdog duplicates). Removed
  the observation-mode grab path entirely. Also fixed X11 stale `injected` guard
  prefixes, focus-before-deferred applying in another window (checked by XGetInputFocus
  / Wayland window id right before Backspace), `Restart=on-failure` broken by
  `restart_self` exit code 0 (now in-process exec after Drop), `gsettings` spawned
  synchronously on input thread, and held-modifier release races.
- Remaining gate: full 24 h physical-typing soak and X11 non-grab mid-backspace
  theoretical interleave remain open (4.2 stays unchecked until a 24 h run is
  clean). Windows/macOS runtime is still untested on hardware.
