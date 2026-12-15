# Tasks: add-layout-state-sync

- [x] Subscribe to XKB `StateNotify` group events in the X11 backend.
- [x] Update the cached capture group from the event.
- [x] Expose the change as `X11Event::LayoutChanged(group)`.
- [x] Skip layout events in `KeyCapture::next_input`.
- [x] Update the agent layout, floating indicator, and tray in the daemon loop.
- [x] Add an ignored X11 integration test for the event.
- [x] Update `docs/SPEC_STATUS.md`.
- [x] Run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`.

The workspace now builds: `cargo test --workspace` (438 tests),
`cargo clippy --workspace --all-targets -- -D warnings`, and
`cargo fmt --all --check` are all green, and the ignored X11 test
`live_group_change_is_reported` passes under Xvfb.
