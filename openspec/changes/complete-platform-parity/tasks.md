# Tasks: complete-platform-parity

## 1. Control channel and config propagation

- [x] 1.1 Add Windows `WM_COPYDATA` command sender and tray-window handler.
- [x] 1.2 Add macOS instance-socket IPC listener forwarding commands into the agent.
- [x] 1.3 Implement `reload`/`restart`/`switch-layout <target>` handling in both shells.
- [x] 1.4 Persist the active `--config` path in `retype-desktop` and pass it to spawned windows.
- [x] 1.5 Hide console windows for spawned Windows GUI children.

## 2. Agent correctness

- [x] 2.1 Return `ReplacementOutcome` from Windows/macOS `apply`.
- [x] 2.2 Resynchronize the agent mirror to the actual layout on every non-`Replaced` outcome.
- [x] 2.3 Pass the custom config path to startup/manual update checks.

## 3. CLI and hotkey parity

- [x] 3.1 Share `verify`, `layouts`, `suggestions`, `words` commands in `retype-desktop`.
- [x] 3.2 Add those commands plus `reload`, `restart`, `layout`, `config reset`, and `sound import` to Windows/macOS shells.
- [x] 3.3 Wire `save-selection` on Windows/macOS.
- [x] 3.4 Update `--help` and docs for the new commands.

## 4. Verification

- [x] 4.1 Run workspace formatting, Clippy, and tests on Linux.
- [x] 4.2 Run Windows-target Clippy and tests under Wine 10.
- [x] 4.3 Verify live Windows IPC `reload`, `restart`, and `layout` against a running agent under Wine.
- [x] 4.4 Cross-check/clippy the macOS target.
- [ ] 4.5 Real Windows/macOS hardware runtime matrix (requires hardware unavailable in this environment).

## Notes

- Windows IPC verified under Wine 10: `retype-win reload` logs
  `retype: configuration reloaded` twice; `retype-win layout bogus` logs
  `retype: unknown layout \`bogus\``; `retype-win restart` returns 0 and the
  replacement agent accepts a later `reload`.
- macOS has no runtime in this environment; only cross-compilation and strict
  Clippy with `aarch64-apple-darwin` are verified, plus host-run pure tests.
