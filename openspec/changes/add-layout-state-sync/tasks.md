# Tasks: add-layout-state-sync

- [x] Subscribe to XKB `StateNotify` group events in the X11 backend.
- [x] Update the cached capture group from the event.
- [x] Expose the change as `X11Event::LayoutChanged(group)`.
- [x] Skip layout events in `KeyCapture::next_input`.
- [x] Update the agent layout, floating indicator, and tray in the daemon loop.
- [x] Add an ignored X11 integration test for the event.
- [x] Update `docs/SPEC_STATUS.md`.
- [ ] Run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`.

Blocked in the working tree by unrelated in-progress changes (`clipboard.rs`
and the clipboard staging code in `X11Platform` do not compile yet). Verified
in a scratch copy with those temporary errors patched:
`cargo check -p retype-app`, `cargo test -p retype-linux -p retype-app`, and
`cargo clippy -p retype-linux -p retype-app --all-targets` report no findings
from this change.
