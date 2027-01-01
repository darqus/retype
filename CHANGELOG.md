# Changelog

All notable changes to this project are documented here. The format is based
on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.5] - 2027-01-02

### Changed

- The Windows installer now requires administrator rights, installs to
  `Program Files\Retype`, and offers to launch Retype after installation.
- Windows autostart is now a Task Scheduler logon task with the highest
  privileges when enabled from an elevated process, with the per-user `Run`
  registry key kept as a non-elevated fallback. This lets Retype work in
  windows that run as administrator without a manual restart.
- The "Restart as administrator" tray item and the elevated-restart path were
  removed because Retype now starts elevated from the installer/logon task.

### Fixed

- The Windows installer task list is localized in Russian: `Дополнительно:`,
  `Запускать Retype при входе в систему`, and `Создать ярлык на рабочем столе`.
- The Windows tray agent now detaches from its console with `FreeConsole`
  instead of only hiding the console window, so the Windows Terminal window/tab
  created for a shortcut or autostart launch closes on Windows 11 ConPTY while
  terminal-launched runs keep their console.

## [0.1.4] - 2027-01-01

### Added

- README documentation was reorganized into per-system tabs (Linux, Windows,
  macOS) and a full Russian translation was added in `README.ru.md`.
- Windows uninstaller now offers a checkbox to also remove Retype settings,
  clipboard history, and diary (`--purge-data` equivalent in the installer),
  closes running Retype instances (using the new `retype-win --quit` command
  plus a taskkill fallback), and removes the login autostart entry.
- Windows tray menu now follows the system light/dark app theme and keeps its
  icons visible on both themes.
- macOS now has a complete packaging toolkit: universal arm64+x86_64 builds,
  DMG/zip packaging, app icon, optional Developer ID signing and notarization,
  install and uninstall scripts, and both `update-macos-aarch64.txt` and
  `update-macos-x86_64.txt` release manifests.
- macOS onboarding requests Accessibility, Input Monitoring, and event-posting
  access, shows native alerts when launched from Finder, reports permission
  status in Settings → Troubleshooting, and supports `retype-mac --quit`.
- macOS menu bar labels follow `ui-language`, show the active layout and
  auto-switch state, and quit through the agent instead of exiting immediately.

### Changed

- The desktop settings, history, diary, search, and confirmation windows are
  now centered and use Windows-style button states: hover and press change only
  the background subtly, with no bright outline.
- The settings and viewer UI now uses the system theme and accent color with
  hover/pressed button fills derived from the active theme.

### Fixed

- macOS cache paths now use `~/Library/Caches/retype` instead of
  `~/.cache/retype`.
- Uninstall scripts and documentation now cover removing the macOS LaunchAgent
  and optional complete user-data removal.

## [0.1.3] - 2027-01-01

### Fixed

- The whole Cargo workspace now builds and tests on non-Linux systems:
  `retype-linux`, `retype-wayland`, and `retype-app` keep their Linux-only
  dependencies under `cfg(target_os = "linux")` and compile as stubs elsewhere
  (`retype-app` includes `linux_main.rs` at the crate root only on Linux), and the
  X11 testbed test is Linux-gated. `cargo test --workspace` and `cargo clippy
  --workspace --all-targets -- -D warnings` pass on Windows.
- End-of-word switching is now on by default (`early-switch = true`): a wrong-layout
  word converts as soon as it is complete instead of waiting for Space, so `[jhjij`
  becomes `хорошо` and `hf,jnftn` becomes `работает`. `early-switch = false`
  restores boundary-only switching.
- The bundled common words from `[extra-words]` now participate in early-switch
  target/prefix checks (separately from dictionary membership), so common words not
  in the curated core list still switch at the end of the word.
- Windows: the agent syncs its active layout from the OS on every key press and on
  idle context refreshes, so a manual layout change is not missed before the next
  word.
- Wrong-layout detection for common words on Windows (and any system without
  Hunspell dictionaries): the bundled `ru`/`en` models now include 20,000 common
  words each in a new `[extra-words]` section used only to derive plausible
  trigrams, not to mark the words as dictionary entries. `hf,jnftn` now switches
  to `работает`, `ujnjd` to `готов`, while correctly typed `работает` and `готов`
  stay as typed. `LanguageModel::extend_words`/`extend_hunspell` keep those
  extra trigrams when rebuilding the trigram set.
- Windows: the agent now checks the foreground/secure-input context before starting
  background capture and refreshes it every 250 ms while idle, so clipboard history
  and the clipboard diary capture the first copied text immediately instead of
  staying paused until the first key press.
- Windows: launching the tray agent from a shortcut, the Start Menu, or autostart
  now hides the console window Windows creates for it; a terminal that launched
  Retype keeps its window and log output visible.
- Windows: "Restart as administrator" preserves a custom `--config <path>`.
- Windows: `WindowsKeyCapture::replace_hotkeys` waits for the hook thread's actual
  registration result and tracks only successfully registered chords; modifier
  state resets between hook sessions.

### Added

- Windows tray menu items now use Retype's own monochrome outline SVG icon set
  (15 embedded 16x16 SVGs, no fill), rasterized at menu-open time in the current
  system menu text color and attached to every item; Windows unit tests verify the
  SVG parser, rasterizer, and menu attachment. The tray icon now shows the active
  layout code (`EN`, `RU`, ...) instead of a letter R, updates on layout changes,
  and is faded while auto-switch is off. The first menu item shows the live
  auto-switch state (`Auto-switch: on` / `Auto-switch: off` / Russian labels), the
  tray tooltip mirrors layout and state, and clicking the tray icon opens the menu
  instead of silently toggling auto-switch.
- The settings and viewer windows now follow the Windows system light/dark theme,
  use the system accent color for active/selection elements and primary buttons,
  and load Segoe UI when available; the accent contrast chooses black or white text.
  Covered by `retype-desktop` unit tests for theme/accent application and contrast.
- `crates/retype-app-windows/tests/windows_e2e.rs`: an ignored end-to-end test that
  starts the real agent with `RETYPE_ALLOW_INJECTED=1` and types both `руддщ `
  (RU→EN, becomes `hello `) and `hf,jnftn ` (EN→RU, becomes `работает `) through
  the real low-level keyboard hook into a real Win32 Edit control, checking the
  resulting text and layout switch. Only injected events tagged with
  `TEST_INJECTED_MAGIC` are accepted; Retype's own replacement input stays ignored.
- Regression tests for punctuation-key agent switching
  (`switches_a_wrong_layout_word_with_punctuation_keys`) and Windows-without-
  Hunspell detection (`common_russian_word_switches_without_system_dictionary`).
- Windows `RETYPE_DEBUG=1` logging for raw key codes and agent decisions (key codes
  and action names only, never typed text).
- Windows tray menu and tooltip now follow `ui-language` (English or Russian)
  and update on `reload`/settings save, matching the localized settings window;
  covered by the `tray_text_follows_the_ui_language` unit test.
- `crates/retype-windows/tests/windows_runtime.rs`: an ignored live Windows desktop
  test against a real Win32 Edit control covering foreground/editability/secure
  checks, Unicode injection, backspace, caret movement, layout switching, a full
  `ReplacementExecutor` run (`ghbdtn` → `привет`), clipboard round trip,
  `copy_selection`, and typing over a selection.
- Native Windows desktop runtime verification for the CLI, hotkeys, tray commands,
  live reload/restart/layout, elevated restart, shared settings/history/diary/search
  windows, and clipboard history/diary capture (see `docs/TESTING.md`).

## [0.1.2] - 2027-01-01

### Fixed

- Leading command-prefix keys follow the target layout, so a Russian-layout
  slash command `.ьщв` becomes `/mod` instead of `.mod` in automatic,
  manual last-word, selection, clipboard, and CLI conversion. Trailing prose
  punctuation and paired quotes stay as typed, and `$`, `@`, `#`, `^`, `&`,
  `|`, `?`, `%`, `*`, `<`, `>` prefixes map the same way.

### Added

- The shared settings window now hides Linux/X11/Wayland-only controls on Windows
  and macOS (floating indicator, paste/injection modes, compositor layout
  shortcut, unreachable-paste, selection-layout), including in settings search.
- Clipboard history opened from the Windows/macOS agent now shows in-memory
  history even when `clipboard-persist = false`: a private temporary snapshot is
  passed through `RETYPE_HISTORY_FILE` and removed when the viewer exits.
  Clipboard capture is paused during replacements, selection tools,
  search-selection, and clipboard conversions.
- Native system sounds are discovered as `system:windows/<name>` from
  `%WINDIR%\Media` and `system:macos/<name>` from `/System/Library/Sounds`.
- Windows tray and macOS menu bar gained Convert clipboard, Open search, Reload
  configuration, and Restart Retype actions.
- Windows `set_layout` now confirms the asynchronous layout switch before a
  replacement deletes text (bounded 200 ms wait).
- `retype-win --version`/`--diagnose` and `retype-mac --version`/`--diagnose`
  include the build hash.

- Windows and macOS shells now handle learning outputs: repeated undos are
  recorded as rule suggestions, and repeated unknown words open a non-blocking
  `--ui-confirm` dialog that adds the word and teaches the running detector.
- Live `reload` on Windows/macOS now rebuilds the agent with a fresh detector
  and updates global hotkeys when the hotkey config changed:
  `WindowsKeyCapture::replace_hotkeys` re-registers ids through the hook
  thread; `MacosKeyCapture::replace_hotkeys` swaps bindings in the active tap.
- Added the `open-search` hotkey and `clipboard-result` result windows on
  Windows/macOS; `search` without text opens the shared egui search prompt.
- Windows tray command window now stays alive even if the tray icon cannot be
  added, so reload/restart control still works.
- `retype-desktop::cli` gained `confirm` and `write_private`; Windows/macOS
  `config import` and `config reset` now ask for confirmation (`--yes` skips),
  and `config export` writes mode `0600` on Unix.

- Running Windows and macOS agents accept live control commands: Windows uses
  `WM_COPYDATA` to the tray window, macOS uses the instance Unix socket, and
  both support `reload`, `restart`, and `switch-layout <next|layout-id|language>`.
  The shared settings window now applies saved config to a running agent and
  can restart it on all platforms.
- The active `--config` path is remembered by `retype-desktop` and passed to
  spawned settings/history/diary/search windows and to update checks.
  Windows GUI child processes use `CREATE_NO_WINDOW` to avoid console flashes.
- Windows and macOS shells expose the remaining platform-neutral CLI commands:
  `verify`, `layouts`, `suggestions`, `words`, `reload`, `restart`, `layout`,
  `config reset`, and `sound import`; `save-selection` is wired as a hotkey.
- The shared settings window's restart action now works on Windows and macOS
  through the new control channel.

- New shared `retype-desktop` crate used by Linux, Windows, and macOS:
  egui settings window, clipboard history and diary storage/encryption/CLI,
  history/diary/search viewers, i18n, and the shared system clipboard helper.
  Windows and macOS now have `--settings`, `history`, `diary`, `data`, the
  tray/menu entries, and background clipboard-history/diary capture.
- `retype-win` and `retype-mac` expose the shared desktop commands and open
  their settings/history/diary windows; both shells also feed the diary from
  typed input and run the opt-in clipboard capture threads.
- macOS shell now supports the configured layout pair, custom/system/user
  dictionaries and learned words, `early-switch`, transliteration tables,
  per-application layout memory, Escape/manual undo, editing-shortcut resets,
  sounds (`afplay`), and the same CLI commands as the Windows shell
  (`--config`, `config`, `rules`, `snippets`, `clipboard`, `sound`, `search`).
- macOS menu bar gained Convert last word and Switch layout; selection tools
  and manual hotkeys now check secure input, editability, and wait for
  modifiers to be released before injecting.
- Windows shell now supports the configured layout pair, custom/system/user
  dictionaries and learned words (`retype-config::dictionaries`/`words`),
  `early-switch`, transliteration tables, per-application layout memory,
  unbound `Pause` layout cycling, Escape/manual undo, editing-shortcut resets,
  own-hotkey chord filtering, and a wait for hotkey modifiers before injecting.
- Windows selection tools (`convert-selection`, `case-selection`,
  `transliterate-selection`, `number-selection`) now check secure/inactive
  fields and elevation, and the shell wires `paste-plain`,
  `convert-clipboard`, and `search-selection` hotkeys.
- Windows CLI gained `--config <path>`, `config export|import`, `rules`,
  `snippets`, `clipboard`, `sound`, and `search` commands, plus `sound` and
  selection feedback through the shared `retype-sound` crate (with Windows
  `PlaySoundW` playback).
- Windows tray menu gained Convert last word, Switch layout, and the restart as
  administrator action now goes through the main loop so cancelling UAC keeps
  the current agent running.

### Fixed

- Windows and macOS shells now reset the agent mirror to the real active
  layout whenever a replacement returns a non-`Replaced` outcome (for example
  `Skipped(InputPending)` during fast typing), matching the Linux invariant.
- Fixed update checks on Windows/macOS using the default config path instead
  of the agent's `--config` path.
- macOS event tap now consumes registered hotkeys (active tap instead of
  listen-only), handles modifier changes through `kCGEventFlagsChanged`
  (Shift/Ctrl/Alt/Command/Caps Lock), maps special keys before Unicode text
  (so Backspace/Enter/Tab/Escape/Space are never mistaken for punctuation),
  decodes surrogate-pair text, and reports mouse clicks as `PointerClick` so a
  click resets the pending token.
- macOS CGEvent injection clears inherited modifier flags, chunks Unicode
  text on character boundaries (20 UTF-16 units per event), and rolls back a
  partially typed prefix on failure; replacements wait for the boundary key and
  abort on pending input.
- macOS layout detection maps common input-source IDs to language tags
  (`keys::language_for_id`) instead of only Russian/English, and `--diagnose`
  reports the config path and focused editability.
- macOS secure-input detection also checks the focused AX element for
  `AXSecureTextField`; `focused_is_editable` rejects secure fields.
- macOS hotkey chords call `Agent::on_hotkey_chord`, so holding Shift/Ctrl/Alt
  for a chord cannot trigger a bare-modifier layout switch, and the stale
  "custom hotkeys are not applied" warning was removed.
- macOS backend now implements `Clipboard` (arboard) and `input_pending`, and
  `retype-sound` uses `afplay` on macOS.
- Windows key translation now reads the real modifier and Caps Lock state
  (`GetAsyncKeyState`/`GetKeyState`) instead of the hook thread's stale
  `GetKeyboardState` buffer, so Shift, punctuation, AltGr, and Caps Lock work.
- Windows capture now maps generic Shift by scan code, Caps Lock
  (`short-press-switch = capslock`), and function keys; injected events also
  ignore `LLKHF_LOWER_IL_INJECTED`. A low-level mouse hook reports button
  clicks as `InputEvent::PointerClick` so clicking elsewhere resets the token
  mirror instead of backspacing at a new caret position.
- Windows secure-field detection now combines UI Automation `IsPassword` with
  Win32 `ES_PASSWORD`/`ES_READONLY`, initializes COM, and checks secure input
  before hotkey/selection actions.
- Windows layout switching now reports failures instead of silently continuing,
  and the replacement transaction waits briefly for the boundary key to arrive
  and aborts on pending user input.
- Windows Unicode/Backspace/caret injection is batched through `SendInput` with
  scan codes and rolls back a partially typed prefix on failure.
- Windows `set_layout` no longer changes the agent thread's own layout and
  returns an error when no foreground window or message queue is available.
- Windows restart-as-administrator no longer races the single-instance mutex:
  the elevated child retries the named mutex for a short window while the old
  process exits.
- Windows clipboard selection copy uses the clipboard sequence number so
  selecting text identical to the previous clipboard still works.
- Windows autostart disable treats a missing registry path as "not enabled";
  update reveal passes the path to Explorer quoted correctly.
- Shared dictionary loading and sound playback moved to `retype-config` and
  `retype-sound` so the Windows shell uses the same models, learned words, and
  sound configuration as the Linux daemon.

## [0.1.1] - 2026-12-31

### Fixed

- Early auto-switch commits on the final character when the converted token is
  a known dictionary word of four or more characters and the active-layout
  prefix cannot start any word, so `Пдщифд` becomes `Global` without waiting
  for Space; short words and all-caps abbreviations still wait for a boundary.

## [0.1.0] - 2026-12-31

First public release. Linux (X11 and opt-in Wayland) is the primary platform;
the Windows and macOS shells are experimental: they share the tested Rust core
and update mechanism but still need real-hardware runtime testing, and their
installers are unsigned (macOS is not notarized).

### Added

- An unbound Pause key switches to the other layout, like the original's
  layout key; a configured chord for Pause still wins.

### Fixed

- Wayland early auto-switch no longer drops a replacement when the
  triggering key is still physically held; the run is deferred to the idle
  flush instead of being reset.
- `early-switch` is applied on Wayland config reload, so toggling it in the
  config takes effect without restarting the daemon.
- `retype-testbed key <evdev-code>...` sends raw keys through a virtual
  keyboard, so Pause and other special keys can be exercised in tests.
- Scroll Lock is a supported hotkey key (`scrolllock`, also as
  `alt-scroll-lock`), translated on X11, the Wayland backend, and Windows.
- The Windows and macOS shells take the single-instance guard (named mutex or
  Unix socket), so a second copy exits instead of installing a second hook.
- The Windows and macOS shells register the configured hotkeys for the
  actions they support; macOS falls back to its documented chord when a Mac
  keyboard lacks the key, and registration failures or collisions are
  reported instead of ignored.
- `scripts/soak.sh` can type through the testbed's XTEST physical typer
  (`xtype`) instead of `xdotool type`, which remaps keycodes while the layout
  changes. `RETYPE_SOAK_DELAY` selects the burst speed and
  `RETYPE_SOAK_AUTO_SWITCH=false` checks the whole received text exactly; runs
  from 0 to 50 ms per key were clean.
- The floating indicator reports secure input: it tints the badge and adds
  the state to its window and AT-SPI name.
- Tray submenu with the enabled snippets: choosing one inserts its expansion
  at the caret. `retype x11` really forces the X11 backend now, and the diary
  viewer asks for the password when the file is encrypted.
- One- and two-letter words switch by the curated dictionary alone
  (`f ns` -> `а ты`), while real short words (`a`, `i`, `to`, `is`) stay.
- Detector uses a narrower margin when the converted form is a known
  dictionary word and the typed form is not, reducing missed switches
  (down to ~0.05% on a system dictionary sweep) without switching
  vowel-heavy noise like `etnf` -> `уета`.
- `retype verify` checks the detector offline against bundled, custom, and
  installed system dictionaries; known dictionary words are no longer held
  back by vowel-balance, doubled-letter, or forbidden-bigram penalties.
- Multi-language groundwork: detector/verify resolve models from the
  configured layout pair, custom `dictionary-<lang>` config keys are
  supported, user models can be loaded from `~/.config/retype/models/<lang>.txt`,
  and system dictionaries are auto-discovered for arbitrary language tags.
- Hunspell affix rules are honored, so inflected forms count as known words
  without expanding the whole dictionary in memory (Russian would be about
  1.4 million forms). Nearest-word autocorrect stays on explicitly listed
  stems, since affixes also generate obscure forms.
- Bundled Ukrainian (`uk`) layout and language model as a proof-of-concept
  third language; `retype verify` passes for an `en/uk` pair.
- `convert`/`detect` CLI commands and selection/clipboard conversion use the
  configured layout pair instead of a hardcoded en/ru default.
- Capitalization repair matches the original: `СПб` and `МГц` are left alone,
  and a doubled capital typed in the wrong layout switches the layout and
  repairs the converted word (`GHbdtn` -> `Привет`).
- X11 layout names are mapped to language tags for common languages
  (German, French, ...), and the indicator shows the language text when it
  has no flag for it.
- X11 key slots use the standard physical keycodes, so capture and injection
  no longer assume the first layout is US QWERTY (for example German, where
  `y` and `z` are swapped).
- X11 layouts use the server's real XKB keymap per group, so capture and
  injection follow the actual characters of the active layout instead of
  guessing them from the layout name. Legacy keysym ranges (Cyrillic,
  Greek, Latin-2/3/4, ...) are converted too, and the bundled Russian
  layout now matches the standard XKB one (`/` on Shift+backslash).
- AltGr (level 3/4) characters such as `@` or `€` are captured and injected
  on X11, and tracked and injected by the Wayland evdev backend.
- Learned words: a word the dictionary does not know and that is typed ten
  times is offered in a dialog and, on confirmation, saved per language to
  `~/.config/retype/models/<lang>.learned.txt` and loaded by the detector.
  `learn-words` enables the offer; `retype words list|add|remove` manage the
  file directly.
- Arrow keys can revert the last automatic switch right after it happens
  (`arrow-undo`). It is on by default on Wayland/evdev backends and opt-in
  on X11 because the original arrow event cannot be suppressed there.
- RU/EN layout detection and conversion: dictionary and n-gram scoring,
  password/URL/identifier heuristics, user rules with precedence, exceptions,
  and the `no-switch` list.
- Automatic switching per token, early switching where the layout can change
  immediately, undo, per-application layout memory, and exclusion lists by
  executable, title, or folder.
- Linux desktop daemon on X11 with a safe replacement transaction (verify,
  switch, delete by grapheme, type, roll back) and an injected-event guard.
- Privileged Wayland backend (evdev capture, uinput injection) with input
  ownership, held-key replay during replacements, hotplug handling, and
  bounded keyboard-reader restarts.
- GlobalShortcuts portal fallback when input access is not granted.
- Global hotkeys on X11 grabs, evdev chords, and the portal, with `pause` and
  `f1`–`f24` chords; Pause converts the last word and Shift+Pause the
  selection.
- User transliteration tables (`translit-en`, `translit-ru`) that extend the
  built-in mapping, in a documented line-based format.
- `retype search [text]` and an `open-search` hotkey for searching typed or
  selected text; dialogs exit cleanly when no display is available.
- Double-click search on X11: the word selected by the double click is
  searched in `search-url`.
- The layout follows the converted selection's language
  (`selection-layout`) on Linux.
- Optional result window after converting the clipboard from a hotkey
  (`clipboard-result`).
- Separate switches for capital/Caps Lock repair and abbreviation switching
  (`autocorrect-caps`, `autocorrect-abbreviations`), as in the original.
- Nearest-word autocorrection is opt-in (`autocorrect-nearest`) and off by
  default: it rewrote plausible abbreviations like `Intl`.
- Alt tap converts the pending word or undoes the last switch
  (`alt-tap-undo`), matching the macOS original.
- Diary export to RTF (readable records) when the path ends with `.rtf`; the
  viewer exports privately too and can filter by a date period.
- Feedback sounds: four synthesized built-ins (`click`, `tick`, `chime`,
  `pop`), system sound themes (`system:<theme>/<name>`), custom files imported
  into the data directory, and the `retype sound` command.
- Diary lines that look like a password are skipped (best effort,
  `diary-skip-passwords`), and an About entry in the settings window shares
  its text with the tray.
- StatusNotifier tray with layout submenu, toggles, and tools, and a floating
  X11 layout indicator with flags, HiDPI scaling, drag, pinning, and an
  AT-SPI accessible object.
- Settings window with a section per feature area, search over the setting
  keys, and validation.
- Clipboard history and typing diary, opt-in and bounded, with optional
  encryption at rest, retention limits, CLI viewers, and tray entries.
- Text tools: transliteration, case inversion, number to words, snippets with
  a cursor marker, and typo correction; selection tools on Linux, macOS, and
  Windows.
- Autocorrect learning suggestions from repeated undo, and the suggestion
  commands to accept or dismiss them.
- Autostart on Linux, macOS, and Windows; single-instance guard; IPC commands
  for layout switching, reload, restart, settings, and quit.
- Signed update manifests: check, verify, key generation, and signing.
- Shared `retype-update` crate for Linux, Windows, and macOS: opt-in startup or
  manual checks against Ed25519-signed manifests, explicit download with
  SHA-256 verification (never auto-installed), Settings → Updates controls, and
  tray/menu bar entries. Tag-driven release workflow, manifest signing script,
  and per-platform manifests (`update-<os>-<arch>.txt`).
- Packaging: Debian package, macOS app bundle, Windows installer, systemd user
  unit, and the optional GNOME Shell layout bridge; man page.
- Isolated Wayland uinput end-to-end test (`scripts/wayland-e2e.sh`) that runs
  the real daemon with `RETYPE_EVDEV_DEVICES` filtered to a fake uinput
  keyboard, checks EN→RU and RU→EN layout-switch conversions, modifier
  autorepeat, focus-change protection of deferred runs, burst input fidelity,
  and clean SIGTERM socket cleanup.
- `scripts/focus-e2e.sh`: X11 regression test that moving focus between two
  windows mid-boundary never injects into the new window and that conversion
  recovers after focus returns.
- `RETYPE_EVDEV_DEVICES` (comma/colon separated `/dev/input/eventX` paths) can
  restrict Wayland keyboard capture and hotplug to selected devices.
- GNOME layout bridge heartbeat (every 5 s) keeps `$XDG_RUNTIME_DIR/retype-layout`
  fresh while the extension is alive, and `retype-focus` now includes a stable
  window `id` (`window.get_id()`). Both apply once GNOME Shell loads the updated
  extension after the next login.

### Changed

- The Wayland backend no longer forces XWayland's keyboard group on every
  key. It mirrors the group only when it switches the layout itself, so
  Retype cannot change another application's keyboard state while merely
  observing.
- The daemon does not own the keyboard for its lifetime: the Wayland backend
  observes keys and grabs only during a bounded replacement transaction, so a
  bug or slow replacement in Retype cannot swallow ordinary keys.
- No global hotkey is bound by default. A global chord takes the key away
  from every application, so each action stays unbound until the user
  chooses a chord in the settings.
- The settings window is one egui window with a section sidebar, a page per
  feature area, and search, instead of a chain of separate zenity dialogs.
  `retype --settings [section]` opens it at a section, and the tray's About
  entry opens the About page there.
- The tray menu no longer has a duplicate Settings submenu: the quick toggles
  are top-level items and the snippet expansions have their own submenu.
- Converted words are injected by switching the layout and retyping by
  default; clipboard paste stays available.
- The settings save reloads the running daemon and only asks for a restart for
  the settings that still need one.
- The Hotkeys page groups actions by area, names them in plain language, and
  draws chords as keycaps; clicking a chord edits it in place (Enter applies,
  Escape cancels), and a collision is reported next to the row.
- Settings rows keep their fields aligned: long labels wrap instead of being
  clipped, input fields and combo boxes keep a fixed width, and the per-event
  sounds table uses readable event names.
- The settings window saves with Ctrl+S and closes with Esc, shows "Unsaved
  changes" instead of a bare asterisk, edits numbers as drag values with
  ranges, has file pickers for path settings, captures hotkey chords from the
  keyboard (Super is toggled separately on Linux), and keeps list row actions
  on the right.
### Changed

- Corrupt or unparseable configuration now fails closed (`auto_switch = false`)
  while keeping the quarantined copy, instead of enabling auto-switch with
  default settings and empty exclusions. Newer schema files are never moved.
- Every user-facing dialog and viewer is now built into Retype with egui — no
  `zenity` windows are spawned anymore. Clipboard history and diary viewers are
  single master-detail windows (live filter, full text and actions on the right)
  with in-window confirmations, file picker for diary export (`.rtf` or plain
  text, overwrite prompt), and in-window diary/history password unlock; a wrong
  password shows an inline error without touching the stored file. The web
  search prompt, converted-clipboard result window (with Copy) and word-learning
  yes/no question are also native egui windows. Settings gained a slightly
  roomier typography/spacing theme, a primary Save button, and open-viewer
  buttons on the "Clipboard and diary" page.
- Wayland replacements in observation mode take a temporary `EVIOCGRAB`
  only for the bounded replacement transaction (200 ms watchdog), after a
  quiet-window preflight: keys already delivered before the grab are not
  replayed, while keys captured under the grab are replayed in order after
  ungrab and never interleave with the synthetic burst. The backend still
  does not own the input path for its lifetime.
- `scripts/wayland-e2e-udev.sh install [minutes]` accepts an optional 1–240
  minute auto-removal timer (default 45), and `scripts/wayland-e2e.sh`
  supports `HUMAN_SIM=fast|multi|full` seeded human-typing matrices under the
  same isolation.
- `scripts/dev-sync.sh` restarts an active systemd user unit through
  `systemctl --user restart` (or with `--systemd`) instead of detaching an
  unsupervised process with `RETYPE_DEBUG=1`; direct fallback finds processes
  by `/proc/<pid>/exe` (including deleted-binary suffixes) and writes a bounded,
  private log under `$XDG_RUNTIME_DIR/retype`.

### Fixed

- A valid word typed after a pending layout switch (`еще` after an English
  conversion) is no longer transliterated as wrong-layout input (`tot`): the
  deferred tail keeps a curated core word of the old layout in place and
  restores that layout after replacing the converted prefix. Hunspell
  abbreviations such as `rf` are still converted (`rf` -> `ка`), because they
  are ordinary wrong-layout input. A deferred tail replacement
  aborted before deletion now also releases its temporary input grab and
  replays captured keys instead of leaking them to the watchdog.
- Added human-simulator regression `human_sim_known_word_tail_keeps_layout`
  (`руддщ еще ` -> `hello еще ` across normal, fast and burst tempos).
- X11 connection fallback to Linux abstract sockets (`connect_x11` in
  `retype-linux`): `x11rb` only tried `/tmp/.X11-unix/Xn` and then TCP, failing
  with `Connection refused` (and crashing the Wayland backend at startup with
  start-limit-hit) when XWayland's filesystem socket node was unlinked while
  the server still listened on its abstract socket. Mirrors libX11's fallback
  with proper Xauthority lookup.
- Fixed lost spaces/letters and cascading corruption on words with letter-bearing
  symbol keys (Russian `э` on `'` etc.):
  - Virtual-keyboard release guard suppressed `key(0)` releases for any physically
    held key (`held`), not only modifiers. When a virtual Space/letter press stayed
    DOWN in kernel input state, kernel input core dropped the next press of that
    code as redundant state while returning Ok from `emit`, silently swallowing
    spaces (`какдела`, `worldworld`) and breaking subsequent text. Physical-held
    release suppression now applies only to modifiers; non-modifier keys always
    receive their paired release.
  - `TokenBuffer::starts_token` dropped leading non-alphanumeric chars from
    `token.raw`, so a word starting with a punctuation key (`э`=`'`, `ж`=`;`) had a
    shorter mirror than the field and left leftover symbols behind. `raw` now keeps
    every non-whitespace character (exact backspace count), and `Engine::evaluate`
    uses full Strict token mapping for detection/replacement when edge symbols map
    to target letters forming a known model word (via new `Detector::knows_core`,
    which checks both curated core words and full dictionary). Added missing common
    Russian words `это` and `юг` to `ru.txt` core list.
  - Extended the simulator's key table with letter-bearing punctuation keys and
    added regression multi-word phrases (`это на проде`, `ждать на холод`,
    `юг и север`); matrix is now 160 scenarios (all green both default and with
    20 ms consumer stalls on the new phrase set).
- Paste-mode stability and modifier-aware idle window:
  - Quiet-window deadline in `next_key_timeout` now resets on modifier events
    (e.g. pressing Shift for the next `?`/`&` symbol inside the 120 ms window),
    so a replacement no longer starts underneath a Shift chord and swallows its
    trailing symbol into replay.
  - Paste replacements now also hold physical keyboards for the bounded
    transaction (`paste_text` already waits synchronously for the target's
    `ReadSignal`), preventing mid-backspace `DeleteFailed` rollbacks from
    racing live physical typing; held keys replay after the post-paste switch
    to the target layout, in the same group as normal post-switch typing.
  - Fixed a test-only keycode constant typo in `human_sim_matrix.rs` (`KEY_7`
    was `7` = `KEY_6` instead of Linux `8`), which made the `&` case type `^`
    and expect `?`/`&` inconsistently.
- Fixed lost, reordered, or unshifted user keys arriving during a replacement
  under temporary EVIOCGRAB: `replay` now syncs physical `held` per event (so a
  stale held snapshot never swallows a release and leaves a key logically down
  on the virtual keyboard) and `key()` defers modifiers only when `owns_input`
  is actually true (previously Shift presses during replay were skipped in
  observation mode, turning `?` into `7`). `release_input` replays captured
  keys in fast ring-safe chunks while still holding the physical keyboards and
  waits for a bounded 35 ms quiet gap (max 450 ms) before ungrabbing so the
  compositor drains the virtual stream before fresh physical input flows on a
  second evdev fd. On window focus change, queued mirror input and ~25 ms of
  post-focus stragglers are dropped from the agent mirror so keys typed in
  window A but read late can never be converted into window B.
- Fixed lost or scrambled letters (`как` -> `кк`, `дела` -> `едал`) from evdev
  ring overflow on a busy GNOME compositor: pacing of 16 events per 1 ms let
  the 64-event kernel client buffer overflow after just ~4 ms of compositor
  lag (`SYN_DROPPED` dropped key events mid-word; test consumers drained in a
  tight loop and never reproduced it). Pacing is now at most 8 events per
  18 ms (~0.45 events/ms, tolerating >120 ms of compositor stall; unit-tested),
  and the per-replacement grab watchdog moved from 200 ms to 1.5 s so paced
  replacements of long words finish atomically before ungrab.
- Fixed a resume race between `reopen_keyboards` and the hotplug watcher that
  made reopen report `reopened 0 keyboard reader(s)` while the watcher spawned
  them, and dropped freshly typed post-resume keys in a second post-spawn queue
  drain. Reader spawning is now serialized under one mutex and the raw queue is
  drained once before spawning; keys arriving after spawn are kept.
- Slow or missing auto-switch after wake / unlock:
  - The password-heuristic observation branch ran before the key-release check,
    so key releases fed characters into the mirror twice (turning ordinary
    words into password-like shapes). Releases are ignored now.
  - `Engine::observe_char` never recorded `last_token`, and the plain word
    that lifted the heuristic guard returned `None` instead of switching.
    It now switches immediately via normal detection; `Enter`/`Tab` also
    complete observation tokens (lifting the guard even when Enter/Tab
    switching itself is off in non-owned mode).
  - Quick S3 suspends last ~6 s wall time; the wake clock-jump threshold of
    >10 s missed them. Lowered to >2 s so even short sleeps reopen readers,
    clear heuristic state and drop queued lock-screen keys.
  - `heuristic_secure` also survived `agent.reset()` on suspend recovery.
    Resume now explicitly clears the guard and the daemon logs when it lifts.
  - Right after `LockedHint` turns false, keys still queued from the lock
    screen were processed into the next token. On unlock transition and on
    resume the daemon now drops queued raw input and resets token state.
  - Old-generation evdev readers checked generation only per batch; they now
    check before every send, and `reopen_keyboards` drains the shared channel
    before and after spawning fresh readers so pre-sleep events cannot
    interleave with post-wake keys.

- Button groups in dialogs, modals, empty-state cards and footer bars are now
  consistently right-aligned on one compact row (cancel/discard on the left of
  the group, primary action rightmost): settings `Info`/`Confirm`/`CloseRequest`/
  `File` modals, diary/history clear and export modals, word-learn and password
  prompts, empty-state cards, search prompt and converted-text window.
- Settings layout: bottom actions (`Close` / primary `Save`) are now right-aligned
  with proper margins and the unsaved indicator on the left; scrollbars reserve
  their own lane instead of covering the `…` browse buttons and combo boxes on
  the right; browse buttons sit beside fields in a common-height right column;
  text labels are vertically aligned with their inputs; error labels
  sit below the row instead of widening it off-screen. Fixed a false
  `Unsaved changes` state right after opening a page (`edits` cached untouched
  initial values).
- CLI argument parsing no longer turns positional words that match subcommand
  names into subcommands (`retype config get diary` used to run `diary get`).
  Empty diary/history viewer states (and empty filter results) now show one
  centered explanation card with buttons to open the matching settings page,
  refresh, or reset filters, instead of two empty panes.
- More live multi-word Wayland corruption (`rак`, `gпривет`, `ltа` in `привет rак дела?`):
  - Characters typed after a completed word before the quiet-window flush were
    kept unconverted in the `Deferred` tail (`converted` simply copied the raw
    Latin characters) while the layout still switched to the target group. The
    next letters of the SAME word were then typed in the new group, splicing a
    Latin head onto a Cyrillic body (`r` + `ак` = `rак`). At flush time
    `Deferred::convert_trailing_tail` now positionally maps convertible tail
    characters into the target layout (preserving only genuinely unmapped
    characters in place).
  - Replacement confirmation now waits for XWayland's real `XkbGetState` group
    to match the target group (XWayland learns it from Mutter's
    `wl_keyboard.modifiers` when the group is actually applied) in addition to
    the GNOME extension file, which fires on Shell's early JS
    `current-source-changed` signal tens of milliseconds before Mutter/XKB.
    Confirmation also requires a 5 ms stability window and avoids re-sending
    Super+Space on retry once the source file already shows the target group.
    Key planning refreshes `self.group` from the real XWayland group instead of
    the extension file.
  - `SecuredTarget` now forwards `input_pending` (and `move_caret_right`) to the
    underlying backend: it previously used the trait's default `false`, which
    silently disabled every pending-input guard inside `ReplacementExecutor`
    on BOTH Wayland and X11. On retry-after-skip the stored `Deferred` mirror
    also stays unmutated (`convert_trailing_tail` runs only on a local copy at
    the moment of replacement), and new user keys fold into its preserved
    `tail` via caret movement on the next quiet pause.
  - Input arriving after `set_layout` or between backspaces no longer rolls the
    layout back to `previous` mid-word (`DeleteFailed` rollback used to switch
    back to English and mix the user's next letters across two groups): it now
    skips cleanly (`Skipped(InputPending)`) with zero backspaces, leaving the
    target group active. New keys fold into the pending run's tail and it
    retries on the next quiet pause (bounded to 4 retries).
  - Backspaces are refused when a physical key was read within the last 10 ms
    (covering keys in flight between the kernel, uinput and the focused window)
    or when input is pending right before a burst, and a bounded temporary
    `EVIOCGRAB` keeps new physical keys from interleaving with the synthetic
    replacement (including modifier state mirroring for captured keys).
  - Synthetic uinput output is paced below the kernel evdev per-client buffer
    (64 events): backspaces go in 4-key chunks and injection pauses 1 ms after
    at most 16 events, so fast multi-word replacements no longer drop typed
    characters. Daemon and test evdev readers drain until `EAGAIN` (the crate
    returns at most 32 events per fetch) to match libinput and avoid ring
    overflow during fast typing.
  - Seeded human-typing simulator `human_sim_matrix.rs` models hold times,
    inter-key intervals, key rollover, merged Shift holds, hesitations and
    compositor group lag (0–85 ms), running only under verified udev
    `LIBINPUT_IGNORE_DEVICE` isolation. Production Wayland capture ignores
    keyboards named `Retype E2E*` unless explicitly listed in
    `RETYPE_EVDEV_DEVICES`, so a live daemon never reacts to isolated test
    keyboards.

- Fast multi-word Wayland replacements no longer corrupt text: a latched
  `force_paste` flag (plus non-empty `tail` from inter-word typing before the
  120 ms quiet window) silently turned ordinary `layout-switch` runs into
  asynchronous clipboard pastes via an X11-owned CLIPBOARD crossing XWayland.
  Now paste is used only when `injection = paste` is configured, or the explicit
  `force_paste` intent; an unconverted tail in `layout-switch` is preserved in
  place by moving the caret left over the tail, replacing ONLY the converted
  prefix by direct typing in the confirmed target group, and moving the caret
  back over the tail. Explicit `injection = paste` replacements now sleep a
  bounded 25 ms for XWayland's offer to reach Wayland clients and require the
  target to actually read the staged clipboard within 400 ms (`ReadSignal`)
  before returning `Replaced` — otherwise they return an error instead of a
  false success and a stale clipboard paste. `Deferred.force_paste` latch
  removed; `PendingSwitch` carries `tail` and `TextInjector` gains
  `move_caret_right`.
- Wayland uinput E2E test isolation hardened after finding that uinput devices
  are read by the host compositor: test keyboards are named `Retype E2E*`, the
  test virtual keyboard can be named via `RETYPE_UINPUT_NAME` (and is skipped
  from capture), and before emitting any key the test asserts
  `LIBINPUT_IGNORE_DEVICE=1` on the udev `event*` node AND scans `gnome-shell`
  open fds to prove it has not opened the device. Added
  `scripts/wayland-e2e-udev.sh install|remove` (temporary rule plus a
  configurable 1–240 minute auto-removal timer, default 45 min). Multi-word
  profile and 56-phrase serial burst E2E tests added.
- Post-suspend freeze/non-switching on Wayland: keyboard reader threads no
  longer block forever in `evdev_read` on stale USB/Bluetooth fds — they use
  nonblocking `poll` (500 ms) plus a generation counter, and suspend/resume
  (wall clock advancing >10 s ahead of `CLOCK_MONOTONIC`, which pauses in S3)
  triggers `reopen_keyboards()` immediately before handling more keys. A
  background thread now caches X11 `foreground()` snapshots for Wayland so the
  input thread never blocks on XWayland socket round-trips after resume, and
  `/proc/<pid>/exe` paths are cached. State transitions (auto-switch on/off,
  password-heuristic arming, resume recovery) are logged without `RETYPE_DEBUG`
  and without typed text so future stalls are diagnosable in the journal.
### Fixed

- `translit en` no longer panics on characters whose lowercase expands to
  multiple code points (for example `İ`, which exited 101 via the panic hook),
  and user transliteration patterns with an empty source can never loop.
- Hunspell affix parsing supports any number of flags (previously flag 65
  panicked debug builds at `1u64 << 64` and aliased bits in release, e.g. with
  `en_GB` having 66 flags) and parses `FLAG` modes (`UTF-8`, `long`, `num`)
  instead of silently truncating multi-character flags.
- Backspace after token-buffer overflow tracks the excess characters until
  they are actually removed, so manual `convert-last` can no longer treat an
  incomplete mirror as exact and leave extra characters around a replacement.
- Undo (`last_switch`) is invalidated by mouse clicks, focus loss/change, and
  non-hotkey editing shortcuts (paste/cut/undo/select-all and related editing
  keys), and is refused by `Agent::on_hotkey` in hard-excluded applications and
  secure or heuristic-secure fields. Pure modifier presses no longer wipe the
  token buffer; overlapping left/right Shift presses are not Shift taps.
- Replacement failures on X11 and Windows/macOS shells now reconcile the
  agent's layout/mirror with the real OS layout instead of leaving the engine
  committed to an unapplied conversion. Backspace deletion restores characters
  already removed when a burst fails midway, and backend `type_text` failures
  clean up their partial prefix before rollback. Layout switching is confirmed
  before backspaces on X11 and Wayland.
- X11 replacement guard no longer mixes stale `injected` events from earlier
  paste/selection chords into the next replacement's `SyntheticGuard`; paste
  chords arm the guard too and batches append without dropping an unarrived
  tail. X11 `input_pending()` is implemented, hotkey selections and paste-plain
  wait for physical chord release (bounded), and no longer swallow keys or
  leave phantom `held` entries.
- X11 Caps Lock follows real XKB lock events (`MODIFIER_STATE`/`MODIFIER_LOCK`)
  and modifier booleans track left/right keys independently, verified on Xvfb.
- Wayland modifier safety: injection aborts on modifier-release timeout instead
  of continuing; a synthetic release is never emitted for a physically held
  key; `chord`, `replay`, and `type_direct` clean up pressed keys and partial
  characters on failure; backspaces are emitted in one batched uinput write.
- Wayland layout group lookup never spawns `gsettings` synchronously on the
  input thread or in `active_layout()`: `mru-sources` is cached on a background
  worker (2 s idle refresh, immediate wake on Retype switch, 250 ms kill
  timeout on helpers). A runtime `retype-layout` file older than 30 s is treated
  as stale (protects against a crashed GNOME Shell leaving a frozen group), and
  background polling no longer forces XWayland's group with `mirror_group`.
- Deferred replacements on both X11 and Wayland record their source window and
  re-check focus right before replacement, including the idle-timeout path
  (previously a mouse focus switch within 120 ms could apply backspaces/paste
  in the new window). X11 window identity uses `XGetInputFocus` (`XGetInputFocus`
  rather than `_NET_ACTIVE_WINDOW`), and Wayland compares window `id` when the
  updated extension supplies it. Mouse clicks on X11 reset token/undo/deferred.
- `restart_self` no longer spawns a detached `sh` child and exits 0 (which under
  `Restart=on-failure` stopped the unit permanently). Loops drop backends and
  the instance guard and `main` performs an in-process `exec` (same PID, systemd
  supervision and journald stdio preserved, bounded to 5 restarts per 120 s).
- Sound players, `notify-send`, `xdg-open`, settings, and dialog child processes
  are reaped by a background reaper (no zombie accumulation over long uptimes).
- Portal fallback filters `Activated` signals by `session_handle` (another
  app's shortcut with the same id no longer triggers Retype), bounds startup
  and dialog response waiting (45 s, cancellable via SIGTERM `SHUTDOWN` by
  closing the connection), and skips `BindShortcuts` when no hotkeys are set
  while keeping IPC and tray active.
- Hotplug cleanup removes dead reader dup'd fds from `grab_fds`, removes paths
  from `opened` when spawning fails, and a single failing device no longer
  disables auto-switch for all keyboards.
- `SecureInputProvider` reports `SecureInputUnknown` until logind's initial
  `LockedHint` read succeeds and after connection loss, and `RETYPE_FIELD_TEXT`
  opts in only on the exact value `1` (not `=0` or empty).
- `Config::save` no longer chmods existing parent directories to `0700`,
  follows symlinks instead of replacing them, fsyncs the parent directory,
  validates serializability before writing, and persists disabled exclusions
  (`*-off` keys); `hotkey-*` rejects unknown action ids; `Suggestions` writes
  atomically and sets `0600` on existing files. `InstanceGuard` serializes
  stale-socket reclaim with `flock`, deletes on drop only its own socket inode,
  and keys its fallback temp directory by real euid.
- `scripts/settings-smoke.sh` runs with isolated `HOME`/`XDG_*`/`--config` and
  fails (non-zero) if the window does not open or close cleanly; stress/soak/
  e2e-matrix scripts use unique work dirs, `timeout`, fresh default builds, and
  check `internal error at` and RSS/zombie bounds in soak. Packaging `install.sh`
  writes absolute `Exec`/`ExecStart` paths and cleans up unit/autostart on
  uninstall; `retype-input-access.sh` propagates revoke errors and returns
  non-zero `status` when access is unavailable; `build-deb.sh` checks ELF
  machine architecture.

- Disabled the on-demand AT-SPI field-text worker in the daemon by default.
  Its D-Bus queries run in the focused application's own main loop; a slow
  terminal accessibility tree stalled typing (including ordinary letters)
  until the daemon was killed. `RETYPE_FIELD_TEXT=1` opts in for development.
  Password protection keeps logind's lock state and the password-shape
  heuristic; the default path registers no AT-SPI listener and makes no
  accessibility queries.
- Holding Shift until evdev starts autorepeating no longer looks like a
  Shift release: modifier repeats are ignored by the agent, so Shift+7 in the
  Russian layout produces `?` instead of switching to English and typing `&`.
- Wayland terminals are detected from the foreground application again, so
  paste uses `Ctrl+Shift+V` instead of `Ctrl+V`; no AT-SPI event listener is
  registered.
- The field-text cache is tied to a focus generation, so it cannot read the
  previous application's field after a focus change.
- Password and read-only fields are refused before their text is fetched, and
  boundary reconciliation ignores sensitive snapshots.
- A completed Wayland deferred conversion is extended with pass-through text
  while the user keeps typing instead of being discarded; extended runs use
  paste so mixed-script text survives, and the run length is bounded.
- `retype --diagnose` reports privileged Wayland input as available when
  evdev/uinput access is granted, and the stale X11-mode warning no longer
  claims the evdev backend is unimplemented.
- Test and packaging scripts resolve the cargo target directory through
  `cargo metadata`; the development debug log is created with mode `0600`.
- Checking the field text can no longer change the layout: it only
  returns a text conversion or nothing. An ambiguous boundary (a `?` after
  a word) used to flip the layout under the user's fingers.
- A token ending with punctuation is reconciled too: the field comparison
  trims the terminator from both sides, so `ltkf&` is recognized as `дела?`
  instead of being skipped, and the layout follows the text.
- The GNOME layout extension publishes the focused window (application
  id, pid, title) and the daemon uses it as foreground context on Wayland,
  resetting the agent when focus moves. Exclusions and per-application
  layout memory finally have an application to match.
- When the field already contains the converted text, only the layout is
  aligned instead of injecting a replacement. The desktop's reported group
  and the application's layout can disagree; the run used to be skipped,
  so nothing happened at all.
- A replacement holds the keyboard only for its own transaction, with a
  200 ms watchdog on a separate thread that releases it even if the
  replacement hangs. Keys typed meanwhile are replayed in order instead of
  being deleted by the injection, and the keyboard cannot stay blocked.
- A completed conversion is no longer merged into the next token. On X11 the
  pending run is dropped instead of growing across tokens; on Wayland it may
  take pass-through text into a bounded paste-backed tail so fast typing keeps
  the earlier conversion without touching the new text.
- The layout-switch chord holds its keys for the shortest time the
  compositor accepts. It blocks the input loop, and every millisecond is a
  window where the next key typed by the user lands in the wrong layout in
  the middle of a replacement.
- A replacement aborts before deleting anything when a key from the user is
  already waiting: the layout switch can take over a hundred milliseconds, and
  the backspace burst used to delete the first letter of the next word. The
  layout is put back and the new key stays in the field.
- Clipboard history (and the diary's clipboard auto-save) skips
  password-shaped text. With no secure-input signal on Wayland, the shape of
  the text is the remaining filter.
- On Wayland the focused field is checked on demand before a replacement:
  a password field reported by AT-SPI is refused and a read-only field is
  skipped. The check is a bounded tree query, not an event listener, so it
  does not take the keyboard away from Qt applications.
- The daemon no longer registers AT-SPI event listeners. Registering any
  listener (even the legacy focus event) makes Qt applications stop
  accepting keyboard input; Double Commander lost Backspace, arrows, Enter
  and the rest until the listener went away. Secure input stays best effort:
  the lock screen comes from logind, and a password-shaped token arms the
  agent's own heuristic.
- The Wayland daemon no longer queries the focused application's
  accessibility tree for field-text reconciliation. Those D-Bus calls run in
  the application's own main loop, so a slow or hung object there stalled the
  application and its keyboard until the daemon died.
- A Backspace while a conversion was pending now discards that run instead
  of applying it afterwards. The replacement retyped the word and undid the
  deletion, so Backspace looked broken whenever auto-switching was about to
  convert.
- A password-shaped token only arms the heuristic secure guard until a plain
  word shows the field is ordinary prose (or the focus changes). A false
  positive used to disable automatic switching for the whole application
  until the focus moved, which in a Wayland session could be never.
- The agent follows the layout group that the backend actually used to
  translate each key, so a lagging external layout source cannot make it
  convert in the wrong direction or stop switching.
- Learned words must be typeable in the active layout. A Latin word seen while
  the layout source wrongly reported Russian is no longer learned as a Russian
  word, which used to suppress switching for exactly that word forever.
- On X11 the synthetic guard now knows which events came from the XTEST
  device and never drops a key from the user's physical keyboard.
- X11 selection paste restores the clipboard after the target has read it
  (bounded by a 2 s timeout) instead of after a fixed 1.5 s sleep.
- The bounded X11 event mirror stops polling when full instead of dropping
  the event it has just read.
- Wayland replacements leave a modifier that is still physically held to the
  physical key instead of emitting a synthetic release. A synthetic release
  dropped the user's real modifier (for example Shift during a replacement),
  which shifted or desynchronized the following key.
- Wayland replacements forward modifier events consumed while waiting for a
  clean keyboard, drain queued non-modifier events so held-key tracking stays
  accurate before injection, and still deliver those forwarded modifier events
  to the agent. Otherwise the target or the agent could keep a stuck modifier,
  or a stale held key made a replacement cycle the wrong code.
- Wayland replacements cycle a key that is still physically held instead of
  emitting a second press that the kernel treats as a repeat and drops. Its
  release is left to the physical event, so a key held by the user stays down.
- A deferred run that drifted or failed now resets the engine mirror and
  follows the actual layout instead of keeping a partially reverted undo
  state.
- Keys typed during a Wayland replacement stay queued until the whole
  replacement finishes instead of being replayed between the backspaces and
  the converted text.
- Early switching before the word ends is now opt-in (`early-switch = true`,
  off by default): it replaces text while the key that triggered it is still
  held, which can lose a character.
- The field scan only accepts editable focused objects, so a terminal
  scrollback or a document view is not mistaken for the input field.
- Manual conversion handles words typed with punctuation keys (`hf,jnftn`
  becomes `работает`); addresses, identifiers and secrets are still refused.
- The active layout can be set by language tag as well as by id, so a user
  layout whose id differs from its language stays in sync with the OS.
- `scripts/dev-sync.sh` resolves the configured target directory, installs the
  fresh binary to `~/.local/bin/retype`, and only restarts a daemon that is
  already running.
- The field check retries while the AT-SPI snapshot lags behind the typed
  text (up to 500 ms) instead of dropping the conversion under load; a caret
  that is genuinely elsewhere is still refused at once.
- Dropping a deferred replacement on an arrow, Escape, or a modified key now
  clears the engine's unapplied undo state and follows the layout that is
  really active, so `arrow-undo` cannot rewrite text that was never injected.
- The password-shape heuristic no longer treats a lone layout punctuation key
  as a password: a word like `ghjljk;fq` (a Russian word typed in English) is
  converted again instead of marking the field secure.
- Words typed with punctuation keys switch now: `,` is `б` and `;` is `ж` on
  the Russian layout, so `hf,jnftn` becomes `работает` instead of being
  treated as an identifier.
- Early layout switching no longer preempts a configured rule or snippet that
  the typed prefix can still become; those wait for the word boundary.
- Property tests for the detector: known words are never switched in their
  own layout, decisions are deterministic, and switches always target the
  other language.
- Configurable snippet expansion trigger (`snippet-trigger = space|enter|tab|hotkey`).
  Space and the `expand-snippet` hotkey work on every backend; Enter/Tab also
  work on the Wayland backend when it owns the input pipeline (the key is held
  and forwarded after the expansion). X11 cannot suppress the key.
- On Wayland with input ownership, a word ended by Enter or Tab is converted
  before the held key is forwarded, so a message typed in the wrong layout and
  sent with Enter is fixed too.
- Non-standard password-field heuristic: a token that looks like a password
  (letters mixed with digits/symbols, 6–256 characters, no whitespace) now
  marks the current field as heuristically secure until focus changes, so
  Retype does not switch in password-like fields that the OS did not report
  as secure input.
- Automatic search bar is explicitly out of scope: the spec marks it
  optional, the project has no UI toolkit, and the existing search features
  (selected-text search, double-click search, `retype search`) cover the
  mandatory behavior.
- Multi-word conversions, stuck modifier keys, Caps Lock delivery, `,` to `?`
  conversion, ambiguous autocorrect candidates, read-only fields, and clean
  shutdown on signals.
- Private permissions on configuration, history, diary, socket, and the sound
  cache; keyboard hotplug and reader recovery.

### Security

- Secure input is detected through AT-SPI, the session lock hint, UI
  Automation, `ES_PASSWORD`, and the macOS secure-input state; unknown state
  fails closed.
- No telemetry and no network access unless update checking is enabled.
