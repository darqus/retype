# Change: stabilize-core-input

## Why

An audit of the basic switching loop found reproducible panics on user text and
system dictionaries (`translit en` with `İ`, Hunspell `.aff` with >64 flags such
as `en_GB`), undo and deferred replacements that could backspace or paste into
text/caret positions that moved (after `Ctrl+V`/`Ctrl+X`/mouse click or a focus
switch into another window), engine/OS layout mirror divergence after a skipped
or failed replacement, X11 Caps Lock and left/right modifier tracking gaps, and
Wayland observation-mode temporary grabs whose watchdog and replay disagreed.

## What Changes

- Eliminate the transliteration and Hunspell panics and fix multi-flag parsing;
  track buffer overflow excess until backspaced away; invalidate undo and
  tokens on mouse click, focus/window change, and editing shortcuts; enforce
  hard exclusions and secure input on hotkey actions.
- Make replacement transactions confirm layout before deleting, restore
  partial deletions and backend partial typing on failure, and resync the
  engine mirror to actual OS layout whenever an outcome is not `Replaced`.
- Keep Wayland observation mode free of `EVIOCGRAB` during replacement, never
  emit synthetic releases for physically held keys, batch backspace writes, and
  move `gsettings` fallback queries off the input thread with cached results.
- Verify focus (`XGetInputFocus` on X11, window id/bridge file on Wayland)
  immediately before replacement and on idle flush; dedupe Pause/hotkeys on
  autorepeat; track real X11 Caps Lock and left/right modifiers.
- Fail closed on corrupt config (`auto_switch = false`), harden `Config::save`
  and `InstanceGuard` (flock + inode + euid), restart via in-process `exec` after
  Drop, reap child processes, and filter GlobalShortcuts signals by session.
- Add an isolated Wayland uinput E2E test and an X11 focus-change E2E test, and
  add CI gates for them. Windows/macOS runtime and the 24 h soak stay open.

## Impact

- Affected specs: `core`, `auto-switch`, `text-replacement`, `hotkeys`,
  `app-integration`, `privacy-security`, `performance-reliability`,
  `platform-support`, `settings-and-sounds`.
- No new runtime dependencies (`libc` for `retype-startup` on Unix is already a
  workspace dependency). GNOME Shell extension gains a 5 s heartbeat and window
  `id` field, loaded on the next extension login.
