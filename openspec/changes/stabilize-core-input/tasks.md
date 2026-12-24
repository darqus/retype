# Tasks: stabilize-core-input

- [x] Core panics: transliteration lowercase expansion and empty patterns,
      Hunspell >64 flags and `FLAG` parsing, overflow Backspace accounting.
- [x] Undo/token invalidation on mouse click, focus change, editing shortcuts,
      and hotkey policy checks (hard exclusions, secure/heuristic secure).
- [x] Transaction rollback (per-grapheme deletion tracking + suffix restore,
      backend partial type cleanup), layout confirmation on X11/Wayland, and
      agent mirror resync on failure across Linux callers and shared executor.
- [x] Wayland observation-mode grab removal, batched backspace burst, modifier
      release guards and RAII cleanup on chord/replay/type errors, cached
      background `gsettings` with Condvar wake and runtime file TTL.
- [x] X11 Caps Lock lock-state subscription, left/right modifier tracking,
      `SyntheticGuard` append and paste-chord guard arming, hotkey modifier
      release waits and raw chord filtering, Pause binding/repeat handling.
- [x] Focus-before-deferred and per-key window checks (`XGetInputFocus`, bridge
      `window_id`), mouse-click reset on X11 and per-key reset on focus change.
- [x] Config fail-closed recovery and safe `save`, atomic `Suggestions`,
      `InstanceGuard` flock/inode/euid safety, in-process `exec` restart,
      child reaper, portal `session_handle` and timeout/cancel, hotplug fd cleanup.
- [x] Hardened test scripts, `dev-sync.sh` systemd support, packaging scripts,
      and CI gates.
- [x] Regression tests at unit, Xvfb live, and Wayland uinput E2E levels; all
      workspace tests, strict clippy, cross-target clippy, and E2E scripts pass.
- [ ] Full 24 h physical-typing soak clean (tracked in `input-loss-hardening`).
- [ ] Windows and macOS runtime matrices on real hardware.
