# Design: polish-platform-runtime

## Learning feedback

`retype-desktop::learn` owns the shared logic:

- `offer_suggestion(&Suggestion)` stores the token through
  `retype_config::suggestions::Suggestions` and prints the platform-correct
  command name (`retype-win suggestions accept ...`, `retype-mac ...`).
- `WordOffer::spawn(word, language, config)` starts `<current exe> --ui-confirm`,
  writes the localized prompt to its stdin, and polls it without blocking input.
  On Yes it saves the word with `retype_config::words::add` and calls
  `Agent::learn_word` for the running detector.
- `handle_learning` is called after key and hotkey actions in both shells.

The shared ``--ui-confirm`` child already exists in `retype-desktop::viewers`
and is implemented by all three shells.

## Live hotkey replacement

- Windows `capture.rs` keeps the current hotkey list on the hook thread.
  `replace_hotkeys` stores the new list in `HOTKEYS_UPDATE` and posts
  `WM_APP + 10` to the hook thread. The message loop unregisters the old ids,
  registers the new ones, and keeps the hook/mouse hook installed.
- macOS `backend.rs` exposes `MacosKeyCapture::replace_hotkeys`, which replaces
  the entries in the existing `HOTKEYS` mutex and clears `ACTIVE_HOTKEYS`.
- Shell `reload_runtime_config` rebuilds the agent with
  `dictionaries::detector_for_config` and the configured pair, restores the
  actual layout language, reconfigures transliteration/sounds/ diary, and
  updates hotkeys when the hotkey configuration changed.

## Windows command window

`tray_thread` sends `false` on icon creation failure but continues its message
loop, so `FindWindowW("RetypeTrayWindow", "Retype")` and `WM_COPYDATA`
continue to work. `start()` still reports `Err` so the agent warns that the icon
is unavailable.

## Search and clipboard result

- `open-search` hotkey spawns `search`; with no arguments `search` now opens
  the shared search prompt when a display is available.
- `convert-clipboard` respects `clipboard-result` by spawning the shared
  `--ui-text` egui window through `retype_desktop::show_result_window`.
- Spawned GUI children add `--config <path>` from the stored active config path;
  Windows children use `CREATE_NO_WINDOW`.

## Config CLI safety

`retype-desktop::cli::confirm` supports `--yes`/`yes`; `write_private` creates
exported config files with mode 0600 on Unix.
