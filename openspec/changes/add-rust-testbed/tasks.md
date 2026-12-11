# Tasks: add-rust-testbed

- [x] Add the crate to the workspace.
- [x] Implement `type`, `click`, `vkbd`, and `pty`.
- [x] Implement `x11`: isolated `Xvfb` display with an `xterm` target and the
      daemon, reporting the text the window actually received.
- [x] Unit tests for the escaped-byte parser and the X11 helpers.
- [x] Use it for the live input regression: virtual keyboard -> daemon ->
      captured virtual-keyboard stream -> pty model.
- [x] Isolated windowed loop: `retype-testbed x11 'ghbdtn '` -> `привет `.
- [x] Clipboard paste scenario: `retype-testbed x11 --paste 'привет мир '` ->
      `привет мир `.
- [x] Add a Bubblewrap namespace for X11 tests with private `/tmp` and `/dev`,
      excluding host X11, Wayland, input, and uinput devices.
- [ ] Move the remaining ad-hoc harness scripts into it.
