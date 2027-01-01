# Change: complete-platform-parity

## Why

After the Windows and macOS hardening changes, both shells still have gaps that
keep them from behaving like the Linux reference implementation:

- Saving settings in the shared egui window on Windows/macOS writes the file
  but cannot notify the running agent; `send_daemon_command` is Unix-only and
  the Windows/macOS shells have no reload or restart control channel.
- Windows/macOS ignore `ReplacementOutcome::Skipped`/errors in the agent loop,
  so after an aborted replacement (for example pending fast typing) the agent
  mirror can disagree with the field.
- The Windows/macOS CLIs lack `verify`, `layouts`, `suggestions`, `words`,
  `sound import`, `config reset`, and live `layout` / `reload` / `restart`
  commands; `save-selection` is also not wired.
- `spawn_auto_check` and `spawn_manual_check` on Windows/macOS always read the
  default config instead of a `--config` path.
- Spawned settings/history/diary windows do not inherit a custom `--config`
  path.

## What Changes

- Add a cross-platform control channel for the running agent:
  - Windows: the tray hidden window accepts `WM_COPYDATA` commands and forwards
    them as agent actions; the sender uses `SendMessageTimeoutW`.
  - macOS (and Linux): the instance socket is accepted by a small IPC thread
    and forwards commands to the agent.
  - Shells handle `reload`, `restart`, and `switch-layout <target>`.
- Persist the active config path in `retype-desktop` so `spawn_self` and
  `open_settings_window` pass `--config` to child windows.
- Make the shared settings window's reload/restart actions work on Windows and
  macOS as far as the platform allows (reload applies live; restart spawns a
  fresh agent after dropping the instance guard).
- Resynchronize the `Agent` to the real active layout whenever a Windows/macOS
  replacement is not `Replaced`.
- Share and expose `verify`, `layouts`, `suggestions`, `words` CLI commands
  from `retype-desktop`; add `sound import` and `config reset` to the Windows
  and macOS shells; implement `save-selection` on both.
- Pass the custom config path to startup/manual update checks and to IPC
  handlers on Windows/macOS.
- Add tests for pure helpers and shared commands; run Windows-target tests under
  Wine where available.

## In Scope

1. Windows and macOS agent control channel (`reload`, `restart`,
   `switch-layout`).
2. Replacement outcome handling and agent mirror resynchronization in both
   shells.
3. CLI parity for platform-neutral commands listed above.
4. Update checks honoring `--config`, plus inherited config path for spawned
   windows.
5. Documentation, OpenSpec tasks, and verification evidence.

## Out of Scope

- Real Windows/macOS hardware runtime matrices (no such machines in this
  environment).
- Signed Windows/macOS packages.
- X11-only floating indicator on Windows/macOS.
- New GUI dialogs beyond the shared settings/history/diary windows.
