# Design: harden-field-input

## Context

AT-SPI event subscriptions are forbidden on the Wayland path: any listener
made Qt applications stop accepting keyboard input. On-demand queries are
still used before replacements and at word boundaries, but the focus slot that
used to accompany the listener was left empty. The same removal also left
`is_terminal()` permanently false.

## Decisions

### Terminal identity comes from the foreground application

The daemon already refreshes the foreground context every 250 ms. It maps the
foreground executable or process name to a known terminal list and stores the
result on `SharedSecureInput`. No accessibility events are registered. This
is best effort: an unknown terminal falls back to the configured paste
shortcut, which is the previous behavior.

### Field-text cache is tied to a focus generation

`FieldText` owns an atomic generation counter. The daemon calls `invalidate()`
whenever the focused application changes. The worker thread may reuse a
cached `ObjectRef` only while both its generation matches and its two-second
TTL has not expired. This removes cross-application reads without increasing
the number of accessibility tree scans on every key.

### Sensitive objects short-circuit before text is fetched

`find_focused` returns a focused password object without reading its
character count, and `read` checks read-only and password states before
calling `get_text`. A sensitive snapshot carries flags and no text. Both
`reconcile_field` and `field_ready` refuse it; a password never reaches token
comparison or replacement.

### Field queries stay bounded and off the keyboard critical path

Queries run on the field-text worker thread. The daemon waits at most a short
boundary budget for reconciliation and a bounded pre-replacement check, with
existing backoff after repeated empty reads. Focus invalidation prevents a
stale cached object from producing repeated tree scans.

### Sealed deferred runs survive fast typing

A Wayland run that has a completed conversion (`sealed`) remains pending until
the input pauses. Plain characters and spaces typed before that pause extend
its raw/converted/tail span; modifying keys, editing keys, and cursor keys
still drop it. Once a sealed run is extended, it always uses paste injection
(`force_paste`) so a run spanning token boundaries can hold mixed-script text
that direct layout-switch typing cannot reproduce. The span is capped to keep
memory bounded, and the X11 loop's established behavior is unchanged.

### Diagnostics, scripts, and log permissions match reality

`--diagnose` reports global input available when evdev/uinput access is
granted on Wayland. Scripts and packaging helpers resolve the cargo target
directory with `cargo metadata`. `dev-sync.sh` creates the debug log with mode
`0600`; its raw keycode stream is documented as sensitive development data.

## Invariants

1. No AT-SPI event listener is registered.
2. A password or read-only field never yields its text to the daemon.
3. A cached field object is never used across a focus change.
4. Every wait on the field-text worker is bounded.
5. A completed conversion is not dropped merely because the user kept
   typing; pass-through text is preserved as the run's tail.
6. No keyboard grab lasts longer than the existing bounded replacement
   window.
