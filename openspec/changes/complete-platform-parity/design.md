# Design: complete-platform-parity

## Control channel

`retype-desktop::send_daemon_command` keeps the Unix instance socket on Linux
and macOS and adds a Windows path:

- **Windows:** the tray window class `RetypeTrayWindow` is created by
  `retype-windows::tray`. `retype_windows::send_command` finds it with
  `FindWindowW` and sends a `WM_COPYDATA` payload with a magic `dwData` value
  through `SendMessageTimeoutW` (1 s, `SMTO_ABORTIFHUNG`). The window procedure
  validates the magic, decodes UTF-8, and sends `InputEvent::Hotkey(command)`
  through the existing capture channel. No new IPC dependency is needed.
- **macOS:** the existing Unix-domain socket from `InstanceGuard` is accepted by
  a `retype-mac-ipc` thread. Each line is forwarded with
  `retype_macos::send_action` into the same capture channel. The socket lives
  under the runtime directory and is created by the single-instance guard, so
  no new socket/permissions code is needed.
- Shells treat `reload`/`reload-config`, `restart`/`restart-agent`, and
  `switch-layout <target>` as internal actions. Reload re-reads the config,
  reapplies agent/dictionary/sound/diary settings and prints when hotkey,
  layout, or dictionary changes still need a restart.

## Config path propagation

`retype-desktop` stores the process's `--config` path in a `OnceLock<Mutex>`
and appends `--config <path>` when spawning settings, history, diary, or search
windows. Windows child GUI processes are created with `CREATE_NO_WINDOW` so a
console subsystem binary does not flash a console window.

## Replacement resynchronization

`apply` on both shells returns `ReplacementOutcome`. When it is not
`Replaced`, the loop calls a `reset_agent_to_actual` helper: read
`platform.active_layout().language`, call `agent.reset()`, then restore that
language. This mirrors the Linux invariant that the engine mirror must match
the field after a failed or skipped transaction.

## Verification

- Pure/shared unit tests (`retype-desktop`, `retype-macos`, `retype-windows`,
  `retype-agent`, `retype-config`).
- Windows-target tests under Wine 10, including live IPC reload/restart and
  layout command against a running `retype-win.exe`.
- macOS cross-check/clippy with `aarch64-apple-darwin`; no macOS runtime is
  available in this environment.
