# Requirement status

Status snapshot: 2026-12-24 (Windows desktop runtime checks added 2027-01-01).

Line-by-line status for every requirement in
`openspec/changes/add-retype-desktop-switcher/specs/`.

Legend: ✅ implemented or runtime-exercised on Linux · 🟡 cross-platform build
verified but not runtime-tested · 🟠 partial or platform-dependent · ❌ not
implemented.

Total: 122 tracked entries (the 120 requirements in the specs plus the two
search entries, whose spec file is not in the tree) — ✅ 99 · 🟡 14 · 🟠 8 · ❌ 1.

## app-integration

| Requirement | Status | Note |
| --- | --- | --- |
| Foreground application identity | ✅ |  |
| Exclusions by executable | ✅ |  |
| Exclusions by window title | ✅ |  |
| Exclusions by folder | ✅ |  |
| Soft and hard exclusion modes | ✅ |  |
| Per-application layout memory | ✅ | `per-app-layout = true`; keyed by process id, bounded |
| Secure input detection | 🟡 | Linux default: logind `LockedHint` (followed over D-Bus; `known` becomes true only after a confirmed initial read and resets to false on connection loss, failing closed via `SecureInputUnknown`), the password-shape heuristic, and terminal state from the foreground app. AT-SPI password/field-text checks are opt-in with exact `RETYPE_FIELD_TEXT=1` (no AT-SPI listener is registered and default path makes no field queries, avoiding target main-loop stalls). Password-only letter strings in password fields are not detected by default without AT-SPI |
| Password-like content protection | ✅ |  |
| Elevated target handling on Windows | 🟡 | The foreground's integrity level is checked on focus changes and every 250 ms and such windows are skipped (an elevated Retype handles elevated targets); the tray offers Restart as administrator through UAC, and the new instance waits briefly for the old single-instance mutex. The elevated restart (preserving a custom `--config`) was exercised on real Windows; a non-elevated agent against an elevated target still needs the manual matrix |
| Permission state on macOS | 🟡 | Accessibility is requested with `AXIsProcessTrustedWithOptions`; Accessibility, Input Monitoring, and event-posting access are checked and explained in `--diagnose` and Settings → Troubleshooting. Missing grants refuse automatic features and restart re-checks them. Not runtime-tested |
| Permission state on Linux | ✅ | `SessionInfo`/`InputAccessStatus` drive the backend choice, `--diagnose` lists capabilities, and Wayland without access runs the documented X11 degraded mode with guidance |
| Exclusion list management | ✅ | `retype config` and the settings window (Exclusions section) |

## auto-switch

| Requirement | Status | Note |
| --- | --- | --- |
| Token buffering | ✅ |  |
| Layout pair restriction | ✅ |  |
| Plausibility-based detection | ✅ | `retype verify` sweeps bundled and installed system dictionaries; known dictionary words are scored without heuristic penalties. The bundled `en`/`ru` models also include 20,000 common words each in `[extra-words]` for trigram plausibility only, so Windows detection works without Linux Hunspell dictionaries (`hf,jnftn` → `работает`, `ujnjd` → `готов`) |
| Early and deferred decisions | 🟠 | Early switching (`early-switch`) is on by default and additionally needs layout-switch mode with the exact layout source; `early-switch = false` restores word-boundary-only switching. A prefix that can still become a matching rule or snippet waits for the boundary, weak evidence waits for a boundary, and a one-character prefix never switches early. A converted word of four or more characters commits early when the active prefix can start no word in either the dictionary or the bundled common-word list (so `Пдщифд` becomes `Global` and `[jhjij` becomes `хорошо` without Space); short words and all-caps abbreviations wait for a boundary. A completed one-letter token follows the dictionary rule, so `f ` becomes `а` while `a ` stays |
| Conservative token shapes | ✅ |  |
| Case and surrounding text preservation | ✅ |  |
| Switch execution order | ✅ |  |
| No repeated switching of the same token | ✅ |  |
| Cancel and undo | ✅ | Undo hotkey, Escape cancels the last switch until more text arrives, arrow keys reset the token and can revert the switch when `arrow-undo` is enabled (opt-in on X11 because the arrow event races the replacement; safe on Wayland/evdev) |
| Rules and exceptions | ✅ |  |
| Learning suggestions | ✅ | Counts repeated undos; accept or dismiss with `retype suggestions` or in the settings window |
| Global enable and disable | ✅ |  |
| Deterministic evaluation | ✅ |  |

## autocorrect

| Requirement | Status | Note |
| --- | --- | --- |
| Snippet matching | ✅ | Exact match at a word boundary; managed in the settings window |
| Expansion triggers | 🟠 | `snippet-trigger = space|enter|tab|hotkey`; Space and the `expand-snippet` hotkey work on every backend. Enter/Tab also expand on the Wayland backend when it owns the input pipeline (it holds the key and forwards it after the expansion); X11 cannot suppress the key, so only Space works there |
| Cursor position in expansion | ✅ | `|` in the replacement; implemented on Linux, runtime-verified on a real Windows Edit control, and type-checked for macOS. |
| Case handling in snippets | ✅ | Leading capital and all-caps preserved |
| Cross-layout snippet matching | ✅ |  |
| Duplicated capital correction | ✅ |  |
| Accidental Caps Lock correction | ✅ | Conservative signatures only; all-caps words are left alone |
| Abbreviation correction | ✅ | All-caps 2-4 letter tokens are switched when the target layout knows the result and the active one does not; `autocorrect` and rules still gate it |
| Precedence with automatic layout switching | ✅ | Rules, then snippets, then typo corrections, then layout switching; early switches wait while the typed prefix can still match a rule or snippet |
| Undo auto-correction | ✅ | Undo hotkey and Escape cancel the last correction until more text arrives |
| Snippet management | ✅ | CLI and the settings window (Snippets section) |

## hotkeys

| Requirement | Status | Note |
| --- | --- | --- |
| Global hotkey registration | ✅ |  |
| Default binding table | ✅ | Every primary action has a default (see `retype config list`); some chords differ from the spec's fallback table: Punto's Break/Shift+Break/Alt+Break/Alt+ScrollLock map to Pause, Shift+Pause, Alt+Super+X and Alt+Super+T, and undo is Ctrl+Alt+Super+Z (Pause also undoes when no word is pending). A Pause with no chord bound switches to the other layout |
| Hotkey customization | ✅ | Every action is editable in config and settings; chords support characters, `f1`–`f24`, `pause`, `scrolllock`, and `none` disables an action (unknown `hotkey-*` action ids are rejected). X11 regrabs on reload and filters its raw hotkey chord letters out of the agent token so manual `convert-last-word` sees the word; `Agent::on_hotkey` refuses mutating actions in hard-excluded apps and secure/heuristic-secure fields. Wayland hotkeys deduplicate evdev autorepeat; in non-owned observation mode a Wayland hotkey chord still reaches the application itself. Windows registers the configured chords with `RegisterHotKey`, filters successfully registered chord keys from the agent token (cancelling pending short-press state without losing the token), and waits for modifiers to be released before injecting. macOS matches and consumes chords in the now-active event tap, cancels short-press state on modifier chords, and waits for modifiers to be released before injecting. Windows `RegisterHotKey`, chord dispatch, and live hotkey reload were exercised on real Windows; real macOS hardware runtime remains unverified |
| Short-press layout switching | ✅ | `short-press-switch` + `short-press-ms`; Caps Lock is delivered as a modifier in both backends, unit-tested |
| Supplementary directional switching | ✅ | `shift-switch = true|false`; left Shift selects the second layout, right Shift the first, pair only |
| Hotkey suppression in sensitive contexts | ✅ |  |
| Independence from automatic switching | ✅ | Toggle, undo, and manual last-word conversion keep working; `ignore-hotkeys-paused` suppresses actions while off (the toggle stays) |
| Hotkey feedback | ✅ | A non-blocking `notify-send` message (sound fallback) when a convert hotkey has nothing to convert |

## indicator-and-menu

| Requirement | Status | Note |
| --- | --- | --- |
| Tray indicator | ✅ | Linux StatusNotifier; Windows native tray; macOS menu bar |
| Indicator click behavior | ✅ | Floating indicator click cycles the layout (verified on Xvfb); the tray gesture opens the menu |
| Application menu | ✅ | Linux StatusNotifier: auto-switch, sound, layout submenu, convert clipboard, history, diary, settings, about, quit. Windows tray/macOS menu bar: toggle auto-switch, undo, convert last word, convert clipboard, switch layout, open search, settings, history, diary, reload, restart, updates, quit (Windows also restart as administrator) |
| Floating indicator | ✅ |  |
| Indicator appearance | ✅ | Text or flag style (`indicator-flags`), `indicator-bright`, drag/pin, and a DPI-derived scale (verified 80x32 at 96 dpi, 160x64 at 192 dpi) |
| Indicator accessibility and localization | ✅ | The floating indicator is published on the AT-SPI bus as a status-bar object of a `Retype` application: its name reports the layout, auto-switch and secure-input state (verified through the registry, with a `PropertyChange` event on change) and `ui-language = en|ru` localizes the tray and the name, live on reload. Secure input also tints the indicator |
| Menu reflects real state | ✅ | Auto-switch state and layout label follow XKB state changes. |

## layout-core

| Requirement | Status | Note |
| --- | --- | --- |
| Data-driven layout registry | ✅ | Built-in en/ru plus `*.conf` files from `~/.config/retype/layouts` (`retype layouts list`); `layout-a`/`layout-b` (CLI, settings) select the conversion pair. Detection models remain RU/EN |
| Conversion modes | ✅ |  |
| Key-position conversion | ✅ |  |
| Case preservation | ✅ |  |
| Transliteration | 🟡 | Core, `translit` CLI on all shells, and the selection hotkey on Linux, macOS (AX), and Windows (Ctrl+C/type with secure-input and elevation checks). Windows CLI and clipboard/selection primitives are runtime-exercised; the full selection-hotkey chord flow and macOS remain in the manual matrix |
| Case inversion | 🟡 | Core, `case` CLI on all shells, and the selection hotkey on Linux, macOS, and Windows. Windows CLI and clipboard/selection primitives are runtime-exercised; the full selection-hotkey chord flow and macOS remain in the manual matrix |
| Number to words | 🟡 | Core, `number` CLI on all shells, and the selection hotkey on Linux, macOS, and Windows. Windows CLI and clipboard/selection primitives are runtime-exercised; the full selection-hotkey chord flow and macOS remain in the manual matrix |
| Manual conversion target | 🟡 | CLI on all shells; last-word hotkey on Linux (Pause), Windows (Pause), and macOS (`Ctrl+Alt+Cmd+P`); selection hotkeys on all three shells (Linux/X11 and Wayland, macOS AX, Windows clipboard+retype). Windows CLI, clipboard selection read/restore, and typing over a selection are runtime-exercised; the full macOS path remains unverified |
| Conversion is non-destructive on failure | ✅ |  |

## searching

| Requirement | Status | Note |
| --- | --- | --- |
| Search selected text | ✅ | Linux: `Super+S` (configurable `search-selection`), tray item, double-click on X11, and `retype search [text]` all open `search-url` with the query URL-encoded. Windows and macOS wire `search-selection` and their `search` CLI commands |
| Automatic search bar | ❌ | Out of scope: the requirement is optional ("SHALL optionally show a search bar"), the project has no UI toolkit, and the core search features above satisfy the mandatory part |

## performance-reliability

| Requirement | Status | Note |
| --- | --- | --- |
| Keyboard hook latency | 🟠 | Detection ~1.1 µs and a full 7-character engine token ~43 µs (release bench); evdev delivery lag over 278 samples on Xvfb: p50 27 µs, p95 55 µs, p99 69 µs, max 80 µs (`RETYPE_DEBUG=1`). The replacement transaction (backspaces, layout switch, retyping) over 60 samples in release was p50 0.49 ms, p95 2.3 ms, p99 2.4 ms, max 2.6 ms. End-to-end p99 including the target application on real hardware is not measured |
| Bounded memory | ✅ |  |
| Idle resource usage | ✅ | 0.20% CPU and ~21 MB RSS while idle in an Xvfb session (10 s sample); the loops block on events instead of busy-polling, and on battery the command poll backs off from 200 ms to 1 s (power state re-read once a minute) |
| Input ordering and no loss | 🟠 | Wayland observation mode takes a bounded per-replacement `EVIOCGRAB` (1.5 s watchdog) with ordered replay of keys captured under the grab, never replays keys already delivered before it, runs replacements only on quiet input with abort-before-delete on pending input, paces synthetic output well below the 64-event kernel evdev client buffer (max 8 events per 18 ms, ~0.45 events/ms, tolerating >120 ms of compositor lag without ring overflow), and does not use `drain_device` discards. Daemon and test readers drain evdev until `EAGAIN`. Isolated Wayland uinput E2E passes (`scripts/wayland-e2e.sh`, including ~1 ms burst exact text and 100/100 seeded multi-word scenarios); a full 375-scenario human simulator matrix remains optional. X11 injection uses batched bursts and guard append; a rare X11 user key arriving mid-backspace-burst without grab is still theoretically possible and the 24 h physical-typing soak gate remains open (see soak row) |
| Watchdog and self-recovery | ✅ | Wayland reader threads use nonblocking `poll` (500 ms) + generation counter and exit cleanly on unplug, Drop, or resume. Suspend/resume or clock jumps (>2 s wall-clock lead over monotonic `CLOCK_MONOTONIC`) reopen all keyboard readers immediately (with generation checks per sent event and serializing reader spawn with the hotplug watcher under one mutex and draining the raw queue once before spawning so stale pre-sleep keys cannot interleave while post-reopen keys are never discarded), clear deferred and password-heuristic state, resync agent/layout, and discard leftover lock-screen input on unlock transition. `WaylandInput::foreground()` reads only a background-thread X11 snapshot (never blocks on XWayland round-trips on the input thread). `restart_self` re-execs in place after Drop (same PID, systemd supervision preserved, 5 restarts per 120 s). `packaging/linux/retype.service` (`Restart=on-failure`) supervises the daemon; `scripts/dev-sync.sh --systemd` uses it. Portal startup has a 45 s SIGTERM-cancellable timeout. Auto-switch/password-heuristic/exclusion/resume transitions are logged text-free even without `RETYPE_DEBUG` |
| Crash isolation | ✅ | Release builds unwind. `retype translit en` Unicode lowercase-expansion panic and Hunspell >64-flag shift panic are fixed with regression tests. Corrupt config recovery is fail-closed (`auto_switch = false`). `Agent::on_hotkey` guards hard exclusions and secure input. Background reaper `wait()`s spawned children so sound/dialog processes do not accumulate as zombies. Config/history/diary writes are atomic |
| Startup time | ✅ | Daemon ready in 124 ms (release, Xvfb, loaded machine) including tray registration (budget 1 s); the settings window is interactive in 222–234 ms over three runs (budget 500 ms) |
| Soak and stress verification | 🟠 | 2026-12-24 stabilization build verified in isolated sessions: workspace tests and strict Clippy (Linux and cross-target Windows/macOS) green; live X11 ignored tests 8/8; e2e matrix 33/33; stress 20/20; slow-typing 14 cases pass; snippet-e2e, settings-smoke (clean Escape close, release and debug), and focus-e2e (debug and release) pass. Soak at 1 ms paste burst 60 s: 1383 phrases, 26514/26514 characters, 4842/4842 spaces, RSS 48748–48808 kB; exact-text auto-switch off 30 s (0 ms): 21505/21505 bytes, RSS 48512–48728 kB; layout-switch at 1 ms 30 s: 6521/6521 characters, 1191/1191 spaces, flat RSS 48560 kB. All passed without panics, `internal error at`, zombies, or RSS bound failures. Isolated Wayland uinput E2E (`scripts/wayland-e2e.sh`) passes (EN↔RU conversion, Shift autorepeat, focus guard, ~1 ms burst exact text with auto-switch off, clean SIGTERM). Historical 24 h xdotool run lost 6/334365 spaces; the full 24 h physical-typing soak gate remains open (24 h not re-run in this batch) |
| Cross-platform verification | 🟠 | `cargo test --workspace`, `cargo check --workspace --all-targets`, and strict Clippy pass natively on Windows (`x86_64-pc-windows-gnu`); Linux-only crates (`retype-linux`, `retype-wayland`, `retype-app`) are target-gated and compile as stubs elsewhere. `cargo check` and strict Clippy also pass for `x86_64-pc-windows-gnu` (including `retype-windows`, `retype-app-windows`, `retype-desktop`, `retype-sound`, `retype-startup`, `retype-update`) and `aarch64-apple-darwin` (including `retype-macos`, `retype-app-macos`, `retype-desktop`, `retype-sound`, `retype-config`, `retype-agent`). Windows-target unit tests run under Wine 10, including all 45 `retype-desktop` settings/history/diary/learning tests; Wine runtime checks covered the CLI, config/rules/snippets, autostart registry, `WH_KEYBOARD_LL` capture (including Shift/Caps Lock/Russian), `SendInput` Unicode/Backspace/caret/rollback, secure/read-only checks, clipboard selection copy/restore, tray/agent startup, opening the shared settings/history/diary windows, and live `reload`/`restart`/`layout` IPC against a running agent (including reload after changing a hotkey). On a real Windows desktop the native Windows-target build and the ignored `retype-windows/tests/windows_runtime.rs` test now also pass: full `ReplacementExecutor` conversion on a Win32 Edit control, layout switching, Unicode/Backspace/caret, `ES_PASSWORD`/`ES_READONLY`, clipboard and selection copy, plus CLI, tray commands, hotkeys, live reload/restart/layout, elevated restart, settings/history/diary/search windows, and clipboard history/diary capture. macOS pure key/input-source tables are tested on Linux; physical-keyboard hook switching on Windows and real macOS hardware runtime still require the manual matrix |

## platform-support

| Requirement | Status | Note |
| --- | --- | --- |
| Supported platform matrix | ✅ |  |
| Windows backend behavior | 🟡 | Low-level keyboard and mouse hooks (the latter resets the token on clicks) with async modifier and Caps Lock state for `ToUnicodeEx`, left/right and generic modifier mapping, Caps Lock/function keys, own-hotkey chord filtering, pending-input guard, batched Unicode/Backspace/caret injection with partial rollback, `WM_INPUTLANGCHANGEREQUEST` layout switch, UIA + `ES_PASSWORD`/`ES_READONLY` field checks, COM initialization, clipboard/selection tools, `save-selection`, tray actions (toggle/undo/convert/switch/settings/history/diary/elevate/update/quit, each with a branded monochrome outline SVG icon; the tray icon shows the active layout code, the first item shows the live auto-switch state, the tooltip mirrors layout and state, and the menu/tooltip follow `ui-language`), configured hotkeys, autostart, sound, shared desktop settings/history/diary windows and the full platform-neutral CLI (`verify`, `layouts`, `suggestions`, `words`, `config reset`, `sound import`, `reload`, `restart`, `layout`). Live reload/restart/switch-layout over `WM_COPYDATA` (the hidden command window survives a missing tray icon); reload rebuilds the agent/detector and replaces hotkeys through the hook thread; learning suggestions and word offers are wired. Non-`Replaced` replacements reset the agent mirror. Exercised on a real Windows desktop for the CLI, backend primitives, full replacement on a real Edit control, shared UI windows, tray command channel, `RegisterHotKey` chords, live reload/restart/layout including a hotkey-change reload, clipboard history/diary capture, and elevated restart preserving `--config`; the agent also refreshes foreground/secure state at startup and while idle, and hides its own console window when launched from a shortcut/autostart. Physical-keyboard EN↔RU auto-switch through the low-level hook still needs the manual matrix |
| macOS backend behavior | 🟡 | Active CGEventTap captures key down/up, modifier `flagsChanged` (Shift/Ctrl/Alt/Cmd/Caps Lock with physical state), and mouse clicks; hotkeys are consumed; TIS layout switching and input-source language mapping cover common languages; AX foreground/selection/editability/secure-field checks; batched CGEvent Unicode injection, Backspace, caret movement, and input-pending guard; arboard clipboard; menu actions (including settings/history/diary); configured hotkeys, autostart, updates, sound, shared desktop settings/history/diary windows, and the same platform-neutral CLI with live `reload`/`restart`/`layout` over the instance socket, `open-search`, `clipboard-result`, and `save-selection`; reload rebuilds the agent/detector and swaps hotkeys in place, and learning suggestions/word offers are wired; non-`Replaced` replacements reset the agent mirror. Cross-built with `aarch64-apple-darwin` and pure mapping tests run on Linux; real macOS runtime still required |
| Linux X11 backend behavior | ✅ |  |
| Linux Wayland behavior | ✅ | Privileged evdev/uinput backend, runtime-exercised in a GNOME session with input access and covered end-to-end by `scripts/wayland-e2e.sh` (isolated fake uinput keyboard + consumer modeling non-owned compositor: EN↔RU layout-switch conversion, Shift autorepeat, focus-change guard, burst exact input with auto-switch off, clean SIGTERM). Observation mode grabs keyboards only for a bounded replacement transaction (1.5 s watchdog); layout group comes from fresh extension file (`retype-layout` with 30 s staleness TTL and 5 s extension heartbeat after next extension load), with a non-blocking background-cached `mru-sources` fallback and 250 ms kill timeout on `gsettings`. Extension window `id` in `retype-focus` distinguishes windows of one process; background polling never forces XWayland group. `RETYPE_FIELD_TEXT=1` opt-in only. Portal fallback is fake-tested (`session_handle` checked, bounded startup/cancel) |
| Single instance | ✅ | One agent per session (Unix socket guarded by a companion `flock` lock file held for process lifetime plus inode-checked unlink on Drop; Windows named mutex). Concurrent stale-socket acquisition race tested (N threads -> exactly one winner); fallback socket dir uses `geteuid()`, not `USER`. A second `retype --settings` opens settings via the running daemon socket |
| Command-line interface | ✅ |  |
| Clean shutdown | ✅ | SIGINT/SIGTERM end the loop so Drop releases the grab, held keys, and the instance socket (verified on Xvfb) |
| Upgrade and update behavior | ✅ | `retype update check` (opt-in network), `update download [dir]` (explicit click/command only, SHA-256 verified, never installed automatically), `update verify`, Settings → Updates buttons, Linux tray items, Windows tray and macOS menu bar items (native confirmation before download), and a startup check only when enabled on Linux, Windows, and macOS; installation stays an explicit manual step |
| Packaging per platform | 🟠 | `packaging/linux/build-deb.sh` builds an unsigned `.deb`, `packaging/windows/retype.iss` an Inno Setup installer, and `packaging/macos/make-app.sh` builds a universal arm64+x86_64 app with optional Developer ID signing; `packaging/macos/package-dmg.sh` creates a DMG/zip, `notarize.sh` notarizes, `install.sh` installs, and `uninstall.sh` removes the app/LaunchAgent with optional `--purge-data`; no signed packages have been published yet

## privacy-security

| Requirement | Status | Note |
| --- | --- | --- |
| No network access by default | ✅ |  |
| No typed text in logs | ✅ | Characters are never logged by default; text appears only with the explicit `RETYPE_DEBUG_TEXT` switch. |
| Data minimization and retention | ✅ | Tokens are dropped after a decision, history is bounded, and disabling clipboard persistence deletes the stored file. |
| Sensitive input protection | 🟡 | Linux default: logind's `LockedHint` (fail-closed unknown state when logind cannot be read, covered by fake-logind test), password-shape heuristic, and hard exclusion on `on_hotkey` injections; AT-SPI password/field checks are opt-in only (`RETYPE_FIELD_TEXT=1` exact value). Because default field-text reads are disabled, pure-letter passwords in non-password-role fields are protected only by the heuristic — documented limitation. Windows checks UI Automation password/read-only/disabled state plus `ES_PASSWORD`/`ES_READONLY` before replacement and for selection tools (runtime-exercised on a real Windows Edit control); macOS checks `IsSecureEventInputEnabled` plus AX `AXSecureTextField` before replacement and selection tools (not runtime-tested on hardware) |
| Local file protection | 🟠 | Unix: directories 0700 and files 0600 for config, data, the instance socket, and the sound cache, covered by tests (Windows ACLs unverified, no Windows machine) |
| Encryption at rest | ✅ | Diary and clipboard history are sealed with Argon2id + ChaCha20-Poly1305 when their password environment variable is set. |
| Just-in-time permission requests | 🟡 | Linux: `retype wayland` offers to install the input-access rule when it is missing. macOS: requests Accessibility (`AXIsProcessTrustedWithOptions`), Input Monitoring, and event posting, opens the relevant privacy panes, shows a native alert when launched from Finder, and reports the state in Settings → Troubleshooting; not runtime-tested |
| User data deletion | ✅ | `retype data status|delete` and the settings action remove config, history, diary, and cache after confirmation |
| Update integrity | ✅ | Per-target Ed25519-signed manifests are verified with pure-Rust cryptography against the embedded project public key (`RETYPE_UPDATE_KEY` at build time, or overridden with `update-key`), downloaded packages are SHA-256-checked against the signed manifest before being placed under their final name, and older versions are refused. Downloads require an explicit user action and use system `curl` with http(s)-only, timeouts, and size limits. `retype update keygen`/`sign` create and use signing keys; the private key is never in the repository |
| Documented threat model | ✅ | docs/THREAT_MODEL.md lists assets, protected and unprotected threats, and the permission boundary. |
| Minimal accessibility data use | ✅ | Default path makes no accessibility queries. The opt-in `RETYPE_FIELD_TEXT=1` worker reads only the focused object's text before the caret, bounded to the typed token plus slack, and the read-only/password state; a password or read-only object yields no text and the cached object is invalidated on focus changes |

## settings-and-sounds

| Requirement | Status | Note |
| --- | --- | --- |
| Settings interface | ✅ | One egui window with a section sidebar and a page for every feature area plus Updates and Troubleshooting; Search lists matching setting keys and jumps to their section; the tray's About entry and `retype --settings <section>` open it at a section; every label follows `ui-language` (English or Russian). Shared across Linux/Windows/macOS through `retype-desktop`; Linux-only controls (floating indicator, injection/paste mode, compositor layout shortcut, unreachable-paste, selection-layout) are hidden on Windows/macOS |
| Versioned configuration | ✅ | `version = N`; older files load with defaults for new keys, newer files are refused and left untouched |
| Validation and defaults | ✅ | Versioned schema (`version = N`), unknown config keys and unknown `hotkey-*` action ids are rejected by `parse`/`set`, `ExclusionEntry.enabled` round-trips via `*-off` keys, newline injection rejected before save; failing `load_recovering` falls back with `auto_switch = false` |
| Atomic persistence | ✅ |  |
| Corrupt configuration recovery | ✅ | Only confirmed content/parse errors (`ConfigError.line.is_some()`) are quarantined to `.corrupt-<ns>-<pid>-<seq>` (never overwritten, never on I/O error, directory, or newer `version` including BOM/duplicate version lines); running with a fallback config forces `auto_switch = false` until the user fixes settings. `Config::save` validates full round-trip before touching the existing file, leaves existing parent directory modes and symlinks intact, fsyncs parent dir, and persists disabled exclusions |
| Apply and save semantics | ✅ | Edits stay in memory until the window closes, closing discards them, and saving reloads the running daemon (`retype reload`): agent settings, hotkeys (X11 regrabs), and the floating indicator apply live; the window then offers a restart for backend-owned settings |
| Export, import, and reset | ✅ | `retype config export|import|reset` |
| Platform data locations | ✅ |  |
| Autostart | ✅ |  |
| Sound events | ✅ | `sound-<event> = off|beep|click|tick|chime|pop|system:<theme>/<name>|/path` per event; `retype sound list|preview|set|import|reset`; master toggle keeps the choices. Windows/macOS expose native `windows/*` and `macos/*` system sounds; playback uses `PlaySoundW`/`afplay` |
| Non-blocking sound playback | ✅ |  |

## text-history

| Requirement | Status | Note |
| --- | --- | --- |
| Clipboard capture is opt-in | ✅ | Polling capture in the X11 and Wayland daemons only while `clipboard-history` is enabled. |
| Bounded clipboard history | ✅ | Default 30 entries, de-duplicated, newest first. |
| Clipboard entry limits | ✅ | Text only; oversized entries are skipped. |
| Clipboard privacy | ✅ | Memory by default, optional persistence with 0600 files, sealed when a password is set; skipped during secure input and replacements. |
| Clipboard history actions | ✅ | CLI and the built-in egui `retype history view` window (master-detail list with full text, live filter, copy, convert, transliterate, save to diary, clear with in-window confirmation) |
| Diary is opt-in | ✅ |  |
| Diary record rules | ✅ | Per-window lines on Enter, exclusions respected (`diary-in-excluded` overrides), secure input and the lock screen stop it, `Ctrl+Super+Alt+C` saves the selection, `diary-clipboard` auto-saves copies |
| Diary retention | ✅ | Optional day-based retention. |
| Diary protection | ✅ | User-only permissions; with `RETYPE_DIARY_PASSWORD` the file is sealed with Argon2id + ChaCha20-Poly1305 and the password is never stored. |
| Diary viewer | ✅ | CLI and the built-in egui `retype diary view` window (search, single-date or range filter, master-detail full text, export via in-window file picker with overwrite confirmation, clear confirmation, in-window password unlock; wrong password never marks or overwrites the file) |

## text-replacement

| Requirement | Status | Note |
| --- | --- | --- |
| Delete-and-retype replacement | ✅ |  |
| IBus engine (experimental) | 🟠 | A Rust engine receives every key through IBus, but as the global engine it made the whole keyboard depend on it; when it stopped answering, all keys hung. It is parked and not activated by default |
| Preflight editability check | 🟡 | Before any destructive replacement both Linux backends verify the target window id (X11 `XGetInputFocus`, Wayland extension window `id` when available plus focus-generation check on idle timeout and every key) — a replacement cannot fire into a window that received focus mid-defer. AT-SPI preflight text check is opt-in only (`RETYPE_FIELD_TEXT=1`, off by default because it can stall target UI). Windows UIA/Win32 checks are runtime-exercised on a real Edit control; macOS AX checks are not runtime-tested |
| Injected-event guard | ✅ | Linux/X11 marks XTEST-device events and Retype now clears stale `injected` logs before replacements and arms/appends guard batches across paste chords and replacements (`SyntheticGuard::append` keeps unarrived tails). Wayland excludes its virtual device from capture. Windows injected events are filtered by `LLKHF_INJECTED` (synthetic `SendInput` chords reached the agent only through `RegisterHotKey`, not the key hook, on real Windows); macOS source tags are not runtime-tested |
| Input serialization during replacement | ✅ | Wayland observation mode (`owns_input = false`) holds a bounded `EVIOCGRAB` only for the replacement transaction: conversion waits for quiet input (`input_is_quiet`), aborts before deletion when `input_pending` reports a user press before the grab, replays keys captured under the grab in order after ungrab, paces synthetic output below the evdev client buffer, emits backspaces in 4-key chunks, and refuses to inject while physical modifiers are held (synthetic releases never release physically held keys). X11 hotkey conversions wait (bounded 500 ms) for physical chord/trigger release and abort before deleting on queued user input; X11 non-grab replacement on continuous fast typing is covered by burst soaks (24 h gate tracked separately) |
| Transaction timeout and rollback | ✅ |  |
| Selection conversion through the clipboard | 🟡 | Linux/X11 and the Wayland daemon, plus macOS (AX selected-text read/write, secure-input/editable checks, modifier release wait) and Windows (Ctrl+C read with clipboard sequence check and restore, typed replacement with secure-input/elevation checks; terminals are skipped). Windows clipboard read/restore, `copy_selection`, and typing over a selection are runtime-exercised on a real Edit control; the full selection-hotkey chord flow remains in the manual matrix |
| Characters not reachable from the active layout | ✅ | Direct typing when reachable; with `unreachable-paste` it pastes instead, otherwise it aborts before deleting |
| Bounded replacement size | ✅ |  |
| Secure input refusal | ✅ |  |

