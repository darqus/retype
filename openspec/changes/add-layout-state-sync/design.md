# Design: layout state sync

## Problem

`X11Platform` caches the XKB group in `group` and uses it to translate every
key. The cache was refreshed only by `refresh_group()`, which the daemon calls
on token terminators. External group changes were therefore invisible for the
rest of the token, and the tray/indicator were refreshed only at the same
moments.

## Event source

Use the XKB extension event instead of polling:

```rust
xkb_select_events(
    XKB_CORE_KEYBOARD,
    EventType::default(), // clear
    EventType::default(), // select_all
    MapPart::default(),   // affect_map
    MapPart::default(),   // map
    &SelectEventsAux::new().state_notify(SelectEventsAuxStateNotify {
        affect_state: StatePart::GROUP_STATE,
        state_details: StatePart::GROUP_STATE,
    }),
)
```

`GROUP_STATE` is the effective group, exactly what `XkbGetState` returns and
what `translate()` needs. Selecting only that component keeps modifier
changes out of the event stream.

Why not `XkbGetState` on every key event: it adds a server round trip to the
capture path for every keystroke and still misses changes that happen between
keys. `StateNotify` is pushed by the server, so it is cheap and complete.

## Ordering

X11 delivers events in server order. A `StateNotify` produced by a layout
change is queued before any key event that follows it, so updating the cache
in the event handler guarantees `translate()` sees the layout that was active
when the key was pressed.

## Backend event

`X11Event` gains `LayoutChanged(usize)` carrying the group index. The handler
updates `self.group` and returns the variant. `KeyCapture::next_input` skips
it, because it is state, not input.

The daemon loop reacts by resolving the language for the group, updating the
agent active layout, redrawing the floating indicator, and refreshing the
tray badge. The token buffer is not reset: `Engine::set_active_layout` keeps
the token by design and a reset here would also discard undo state after
Retype's own switches.

## Compatibility

If a compositor or display does not emit XKB state events, the existing
boundary-key `refresh_group()` path remains as a fallback, so behavior
degrades to what it is today instead of breaking.
