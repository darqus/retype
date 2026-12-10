# Tasks: add-rust-testbed

- [x] Add the crate to the workspace.
- [x] Implement `type`, `click`, `vkbd`, and `pty`.
- [x] Unit tests for the escaped-byte parser.
- [ ] Use it for the live input regression: virtual keyboard -> daemon ->
      captured virtual-keyboard stream -> pty model.
- [ ] Move the remaining ad-hoc harness scripts into it.
