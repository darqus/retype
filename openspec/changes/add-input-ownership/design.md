# Design: add-input-ownership

## Context

Two open-source keyboard processors solve the same problem by owning the
input path:

- **keyd** (`src/device.c`): `device_grab()` waits until `EVIOCGKEY` reports a
  neutral state, grabs the device with `EVIOCGRAB`, then drains events that
  were queued before the grab. Every key is later re-emitted through the
  virtual keyboard (`vkbd_send_key`).
- **kanata** (`src/oskbd/linux.rs`): grabs the evdev device (`dev.grab()`) and
  runs a single event loop that emits through uinput.

Retype currently grabs only for the duration of a replacement, and the
application has normally already received the keys typed during it.

## Decision

Own the input path in the privileged Wayland backend: grab at startup and
forward every event. Ordering then becomes a local property - the application
only sees what we emit, in the order we emit it.

## Invariants

1. Every physical key event is delivered exactly once, in order: forwarded
   immediately, or held and replayed.
2. Forwarding preserves press, release, autorepeat, and modifier ordering.
3. A replacement runs between *hold* and *replay*: no user key reaches the
   application while backspaces and the paste are injected.
4. The grab waits for a neutral key state and drains pre-grab events, so no
   stuck modifier or lost key-up is left behind.
5. If the grab fails, the backend falls back to observe-only mode (today's
   behavior) instead of failing to start.

## Alternatives

- **Pending-input check only** (implemented): narrows the race but does not
  close it; keys can arrive between the check and the backspace burst.
- **Coalesce replacements until input is idle**: avoids rapid pastes, but the
  engine state assumes each replacement happened and the caret has moved.
  Rejected as more complex than owning the input.

## Risks

- **Latency**: keys are delayed by the agent decision (microseconds) and by
  replacements (held, then replayed).
- **Crash safety**: the grab is released when the process exits and the fds
  close.
- **State forwarding**: autorepeat and LED state must pass through unchanged.
