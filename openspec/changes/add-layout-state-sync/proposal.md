# Change: add-layout-state-sync

## Why

On Linux/X11 Retype reads the XKB group only at startup and at token
boundaries (space, Enter, Tab, punctuation). It does not observe XKB state
changes, so a layout switch made by the desktop shortcut, an input method, or
another tool stays invisible until the user types a boundary key.

The visible result is two disagreeing indicators: the Retype tray badge can
show `EN` while the desktop panel shows `ru`. The same stale group is used to
translate keys, so the first token after an external switch can be scored in
the wrong layout.

## What Changes

- Subscribe to XKB `StateNotify` events for the core keyboard, limited to the
  effective group state.
- Feed group changes into the cached capture group and surface them as a
  `LayoutChanged` event from the X11 backend.
- Handle that event in the X11 daemon loop: update the agent's active layout,
  the floating indicator, and the tray badge immediately.
- Keep Retype's own layout switches working: their notifications are harmless
  and leave the state at the target group.

## Impact

- Affected specs: `platform-support`, `indicator-and-menu`.
- Affected code: `crates/retype-linux/src/x11.rs`,
  `crates/retype-app/src/main.rs`.
- No new dependencies. The event is selected through the existing `xkb`
  feature of `x11rb`.
