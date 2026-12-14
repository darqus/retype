# Tasks: add-input-ownership

- [x] Study keyd and kanata input ownership.
- [x] Write the proposal and design.
- [x] Grab keyboards in the privileged backend and forward every event (the freeze was an unbounded drain; it now uses `poll`).
- [x] Hold and replay events during a replacement (held implicitly while the daemon owns input; the fallback keeps the explicit replay).
- [x] Keep the observe-only fallback when the grab fails.
- [x] Unit tests for the hold/replay ordering.
- [x] Live verification with the virtual-keyboard harness.
