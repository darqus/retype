# Change: add-input-ownership

> **Status: implemented.** The earlier live build froze key input because the
> pre-grab drain read the blocking device fd. The drain now polls with a zero
> timeout, the lifetime grab is released on exit, and the observe-only path
> remains when the grab fails. Verified with the virtual-keyboard harness:
> forwarded keys, layout switch, backspaces, and the retyped word all appear in
> order.

## Why

The privileged Wayland backend observes physical keys but does not own them:
the focused application receives every key immediately, while Retype injects
corrections asynchronously (backspaces followed by a clipboard paste). Under
fast typing the application's text changes between the decision and the
injection, so backspaces can delete newer characters and two pastes can race
over the shared clipboard.

Evidence from live sessions:

- `ghbdtn rfr ltkf&` produced `приветкак …`: the space after the first
  converted word disappeared and later tokens were mangled.
- `hf,jnftn ` produced `jnftn `: the leading characters were deleted by the
  previous token's backspaces.
- A 270 ms clipboard settle removed the corruption in one run, but the caret
  race (keys typed during the backspace burst) remains.

## What Changes

- Grab the physical keyboards for the backend's lifetime (`EVIOCGRAB`), the
  way keyd and kanata do, after waiting for a neutral key state and draining
  events queued before the grab.
- Forward every captured event to the virtual keyboard in order, so the daemon
  becomes the single owner of the input path.
- While a replacement runs, hold events instead of forwarding them, then
  replay them after the injection in their original order.
- Keep the clipboard settle delay: it covers the target's asynchronous read of
  the clipboard, which input ownership cannot fix.

## Impact

- Affected specs: `text-replacement`, `performance-reliability`.
- Affected code: `crates/retype-wayland/src/backend.rs`,
  `crates/retype-app/src/main.rs`.
- New direct dependency: `libc`, already present in the tree through `evdev`.
