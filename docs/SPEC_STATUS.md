# Requirement status

Status snapshot: 2026-12-24.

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
| Secure input detection | 🟡 | logind lock on Linux, terminal state derived from the foreground application, the password-shape heuristic (letters mixed with digits/symbols, 6–256 chars), and an opt-in AT-SPI password-field check (`RETYPE_FIELD_TEXT=1`). No AT-SPI event listener is registered and the default path makes no field-text queries: D-Bus calls run in the target application's main loop and can stall its keyboard |
| Password-like content protection | ✅ |  |
| Elevated target handling on Windows | 🟡 | The foreground's integrity level is checked every 250 ms and such windows are skipped (an elevated Retype handles elevated targets); the tray offers Restart as administrator through UAC. Not runtime-tested |
| Permission state on macOS | 🟡 | Accessibility, Input Monitoring, and event-posting access are checked and explained; missing grants refuse automatic features and restart re-checks them. Not runtime-tested |
| Permission state on Linux | ✅ | `SessionInfo`/`InputAccessStatus` drive the backend choice, `--diagnose` lists capabilities, and Wayland without access runs the documented X11 degraded mode with guidance |
| Exclusion list management | ✅ | `retype config` and the settings window (Exclusions section) |

## auto-switch

| Requirement | Status | Note |
| --- | --- | --- |
| Token buffering | ✅ |  |
| Layout pair restriction | ✅ |  |
| Plausibility-based detection | ✅ | `retype verify` sweeps bundled and installed system dictionaries; known dictionary words are scored without heuristic penalties |
| Early and deferred decisions | 🟠 | Early switching on a hopeless prefix is opt-in (`early-switch = true`) and additionally needs layout-switch mode with the exact layout source; it is off by default because it replaces text while the triggering key is still held. A prefix that can still become a matching rule or snippet waits for the boundary, weak evidence waits for a boundary, and a one-character prefix never switches early. A completed one-letter token follows the dictionary rule, so `f ` becomes `а` while `a ` stays |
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
| Cursor position in expansion | ✅ | `|` in the replacement; implemented on Linux, type-checked for Windows/macOS. |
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
| Hotkey customization | ✅ | Every action (including the Pause defaults) is editable in the config and the settings window; chords support characters, `f1`–`f24`, `pause`, and `scrolllock`, and `none` disables an action. X11 regrabs on reload. The Windows and macOS shells register the configured chords for the actions they support; macOS uses its documented fallback when the key does not exist on a Mac keyboard. Runtime on those systems is still untested |
| Short-press layout switching | ✅ | `short-press-switch` + `short-press-ms`; Caps Lock is delivered as a modifier in both backends, unit-tested |
| Supplementary directional switching | ✅ | `shift-switch = true|false`; left Shift selects the second layout, right Shift the first, pair only |
| Hotkey suppression in sensitive contexts | ✅ |  |
| Independence from automatic switching | ✅ | Toggle, undo, and manual last-word conversion keep working; `ignore-hotkeys-paused` suppresses actions while off (the toggle stays) |
| Hotkey feedback | ✅ | A non-blocking `notify-send` message (sound fallback) when a convert hotkey has nothing to convert |

## indicator-and-menu

| Requirement | Status | Note |
| --- | --- | --- |
| Tray indicator | ✅ |  |
| Indicator click behavior | ✅ | Floating indicator click cycles the layout (verified on Xvfb); the tray gesture opens the menu |
| Application menu | ✅ | Auto-switch, sound, layout submenu, convert clipboard, history, diary, settings, about, quit |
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
| Transliteration | 🟡 | Core, `translit` CLI, and the selection hotkey on Linux; the macOS shell now reads and replaces the AX selection and the Windows shell copies and retypes the selection. Windows/macOS are not runtime-tested |
| Case inversion | 🟡 | Core, `case` CLI, and the selection hotkey on Linux; the macOS and Windows shells now handle the selection hotkey too. Not runtime-tested on them |
| Number to words | 🟡 | Core, `number` CLI, and the selection hotkey on Linux; the macOS and Windows shells now handle the selection hotkey too. Not runtime-tested on them |
| Manual conversion target | 🟡 | CLI on all shells; last-word hotkey on Linux (Pause), Windows (Pause), and macOS (`Ctrl+Alt+Cmd+P`); selection hotkeys on all three shells (Linux/X11 and Wayland, macOS AX, Windows clipboard+retype), with the non-Linux paths not runtime-tested |
| Conversion is non-destructive on failure | ✅ |  |

## searching

| Requirement | Status | Note |
| --- | --- | --- |
| Search selected text | ✅ | Linux: `Super+S` (configurable `search-selection`), tray item, double-click on X11, and `retype search [text]` all open `search-url` with the query URL-encoded. The Windows/macOS shells do not wire the search action yet |
| Automatic search bar | ❌ | Out of scope: the requirement is optional ("SHALL optionally show a search bar"), the project has no UI toolkit, and the core search features above satisfy the mandatory part |

## performance-reliability

| Requirement | Status | Note |
| --- | --- | --- |
| Keyboard hook latency | 🟠 | Detection ~1.1 µs and a full 7-character engine token ~43 µs (release bench); evdev delivery lag over 278 samples on Xvfb: p50 27 µs, p95 55 µs, p99 69 µs, max 80 µs (`RETYPE_DEBUG=1`). The replacement transaction (backspaces, layout switch, retyping) over 60 samples in release was p50 0.49 ms, p95 2.3 ms, p99 2.4 ms, max 2.6 ms. End-to-end p99 including the target application on real hardware is not measured |
| Bounded memory | ✅ |  |
| Idle resource usage | ✅ | 0.20% CPU and ~21 MB RSS while idle in an Xvfb session (10 s sample); the loops block on events instead of busy-polling, and on battery the command poll backs off from 200 ms to 1 s (power state re-read once a minute) |
| Input ordering and no loss | 🟠 | Owned evdev input forwards every event exactly once in order with a bounded held queue; the slow-typing regression passes at 120/300/600 ms and a 300 s physical-typing soak was clean, but the 24-hour xdotool soak lost 6 of 334365 typed spaces, so rare input loss under continuous synthetic typing is not ruled out (see the soak row). |
| Watchdog and self-recovery | 🟡 | Replacement-grab watchdog; the macOS tap re-enables itself when disabled; a dead Wayland keyboard reader is retried at most five times a minute, and a dying Windows hook message pump is reinstalled up to three times, after which automatic switching turns off while the tray stays available; `packaging/linux/retype.service` restarts a crashed daemon with a bounded retry. The Windows supervisor is not runtime-tested |
| Crash isolation | ✅ | Release builds unwind, so a worker panic no longer aborts the agent; the panic hook logs only the location unless `RETYPE_DEBUG_TEXT` is set; config, history, and diary writes are atomic (temp file + rename) and are only persisted after a successful replacement. The optional systemd unit supervises the process |
| Startup time | ✅ | Daemon ready in 124 ms (release, Xvfb, loaded machine) including tray registration (budget 1 s); the settings window is interactive in 222–234 ms over three runs (budget 500 ms) |
| Soak and stress verification | 🟠 | The injection interleaving bug from the first soak was fixed by batching the burst (09d3353). A full 24 h re-run under a private Xvfb/xterm session completed: the daemon stayed alive and RSS stayed bounded (9168–22152 kB, no upward trend), but 6 of 334365 typed spaces were lost, so a rare input-loss window remains. Earlier 10 minute runs were clean (0 mismatched lines) and 12 repeated isolated e2e runs passed. On 2026-12-20 runs using the testbed's XTEST physical typer were clean: 300 s (1044/1044 spaces, RSS 58736–58748 kB), 600 s (2079/2079 spaces, RSS 59704–59768 kB), 1 ms bursts for 120 s (37477/37477 characters, 6844/6844 spaces) and 1800 s (31180 phrases, 597621/597621 characters, 109131/109131 spaces, RSS 58912–58976 kB), and 90 s at 0 ms (55128/55128 characters, 10067/10067 spaces), plus exact text matches with auto-switch off (26416 bytes at 1 ms, 30863 bytes at 0 ms). The historical runs used `xdotool type`, which remaps keycodes while the layout changes, so part of the old mismatch may be harness noise; the gate stays open until a 24 h run with physical typing is clean. The intermittent slow-typing failures were traced to the testbed typing before the daemon had selected raw key events; it now waits for the daemon's ready line. On 2026-12-23 the current build was clean in the isolated harness: e2e matrix 33/33, stress 20/20, a 120 s soak at a 1 ms delay (45259/45259 characters, 8265/8265 spaces), a 120 s soak under four busy cores, and an exact-text soak with auto-switch off (8872 bytes). The 2026-12-24 build repeated e2e matrix 33/33 and stress 20/20 after the field-check fix. The field-input hardening build kept workspace tests and clippy clean, repeated e2e matrix 33/33 and stress 20/20, and passed the live GTK field-text check. |
| Cross-platform verification | 🟠 | `cargo check` passes for `x86_64-pc-windows-gnu` and `aarch64-apple-darwin` after the shared-crate changes; runtime on those systems is untested |

## platform-support

| Requirement | Status | Note |
| --- | --- | --- |
| Supported platform matrix | ✅ |  |
| Windows backend behavior | 🟡 |  |
| macOS backend behavior | 🟡 |  |
| Linux X11 backend behavior | ✅ |  |
| Linux Wayland behavior | 🟠 | Privileged evdev/uinput backend, runtime-exercised in a GNOME/XWayland session where input access is available and the GlobalShortcuts portal is present. The exact per-window layout comes from the GNOME Shell extension in `packaging/gnome-shell/` (`$XDG_RUNTIME_DIR/retype-layout`): a live session reported compositor group 1 (Russian) while XWayland still said group 0, with `mru-sources` only as a fallback. An opt-in field check (`RETYPE_FIELD_TEXT=1`) can convert a token so it matches the field text, but it never changes the layout by itself; it is off by default because AT-SPI D-Bus calls run in the focused application's main loop and can stall typing. Field queries are bounded and cached per focus generation, password/read-only objects are refused before text is read, and completed conversions are kept through fast typing by extending a paste-backed tail. Terminal state for paste shortcuts comes from the foreground application without AT-SPI event listeners. The portal fallback itself is fake-tested but has not bound a shortcut in a real session. Layout-switch is the default; paste remains available |
| Single instance | ✅ | One agent per session (Unix socket, Windows named mutex); the Windows/macOS shells take the same guard, so a second copy exits instead of installing a second hook; a second `retype --settings` opens the window in the running daemon over its socket; stale sockets are reclaimed |
| Command-line interface | ✅ |  |
| Clean shutdown | ✅ | SIGINT/SIGTERM end the loop so Drop releases the grab, held keys, and the instance socket (verified on Xvfb) |
| Upgrade and update behavior | ✅ | `retype update check` (opt-in network), `update verify`, the settings section, a tray item, and a background check at startup only when enabled; a newer signed version is reported and installation stays an explicit package-manager action |
| Packaging per platform | 🟠 | `packaging/linux/build-deb.sh` builds an unsigned `.deb`, `packaging/macos/make-app.sh` an ad-hoc signed app, and `packaging/windows/retype.iss` an Inno Setup installer; no signed packages

## privacy-security

| Requirement | Status | Note |
| --- | --- | --- |
| No network access by default | ✅ |  |
| No typed text in logs | ✅ | Characters are never logged by default; text appears only with the explicit `RETYPE_DEBUG_TEXT` switch. |
| Data minimization and retention | ✅ | Tokens are dropped after a decision, history is bounded, and disabling clipboard persistence deletes the stored file. |
| Sensitive input protection | 🟡 | logind's LockedHint on Linux (followed over D-Bus; the lock transition was observed live on a GNOME session and is covered by a fake-logind test), the password-shape heuristic, and an opt-in AT-SPI password-field check (`RETYPE_FIELD_TEXT=1`, off by default because field queries run in the target's main loop and can stall its keyboard); UI Automation and `ES_PASSWORD` on Windows; secure input on macOS. The diary and clipboard history drop password-shaped lines (one whitespace-free token mixing letters with digits or symbols) as a best-effort filter. The Windows/macOS paths are not runtime-tested |
| Local file protection | 🟠 | Unix: directories 0700 and files 0600 for config, data, the instance socket, and the sound cache, covered by tests (Windows ACLs unverified, no Windows machine) |
| Encryption at rest | ✅ | Diary and clipboard history are sealed with Argon2id + ChaCha20-Poly1305 when their password environment variable is set. |
| Just-in-time permission requests | 🟡 | Linux: `retype wayland` offers to install the input-access rule when it is missing. macOS: explains each permission, opens the Accessibility pane, and prompts for Input Monitoring and event posting before claiming anything works; not runtime-tested |
| User data deletion | ✅ | `retype data status|delete` and the settings action remove config, history, diary, and cache after confirmation |
| Update integrity | ✅ | Ed25519-signed manifests are verified against the embedded project public key (a fork can override it with `update-key`), the package SHA-256 is checked, and older versions are refused. `retype update keygen`/`sign` create and use signing keys; the private key is never in the repository |
| Documented threat model | ✅ | docs/THREAT_MODEL.md lists assets, protected and unprotected threats, and the permission boundary. |
| Minimal accessibility data use | ✅ | Default path makes no accessibility queries. The opt-in `RETYPE_FIELD_TEXT=1` worker reads only the focused object's text before the caret, bounded to the typed token plus slack, and the read-only/password state; a password or read-only object yields no text and the cached object is invalidated on focus changes |

## settings-and-sounds

| Requirement | Status | Note |
| --- | --- | --- |
| Settings interface | ✅ | One egui window with a section sidebar and a page for every feature area plus Updates and Troubleshooting; Search lists matching setting keys and jumps to their section; the tray's About entry and `retype --settings <section>` open it at a section; every label follows `ui-language` (English or Russian) |
| Versioned configuration | ✅ | `version = N`; older files load with defaults for new keys, newer files are refused and left untouched |
| Validation and defaults | ✅ |  |
| Atomic persistence | ✅ |  |
| Corrupt configuration recovery | ✅ | Unparsable file moved to `config.conf.corrupt-<timestamp>` and reported |
| Apply and save semantics | ✅ | Edits stay in memory until the window closes, closing discards them, and saving reloads the running daemon (`retype reload`): agent settings, hotkeys (X11 regrabs), and the floating indicator apply live; the window then offers a restart for backend-owned settings |
| Export, import, and reset | ✅ | `retype config export|import|reset` |
| Platform data locations | ✅ |  |
| Autostart | ✅ |  |
| Sound events | ✅ | `sound-<event> = off|beep|click|tick|chime|pop|system:<theme>/<name>|/path` per event; `retype sound list|preview|set|import|reset`; master toggle keeps the choices |
| Non-blocking sound playback | ✅ |  |

## text-history

| Requirement | Status | Note |
| --- | --- | --- |
| Clipboard capture is opt-in | ✅ | Polling capture in the X11 and Wayland daemons only while `clipboard-history` is enabled. |
| Bounded clipboard history | ✅ | Default 30 entries, de-duplicated, newest first. |
| Clipboard entry limits | ✅ | Text only; oversized entries are skipped. |
| Clipboard privacy | ✅ | Memory by default, optional persistence with 0600 files, sealed when a password is set; skipped during secure input and replacements. |
| Clipboard history actions | ✅ | CLI and the zenity `retype history view` (copy, convert, transliterate, save to diary, clear) |
| Diary is opt-in | ✅ |  |
| Diary record rules | ✅ | Per-window lines on Enter, exclusions respected (`diary-in-excluded` overrides), secure input and the lock screen stop it, `Ctrl+Super+Alt+C` saves the selection, `diary-clipboard` auto-saves copies |
| Diary retention | ✅ | Optional day-based retention. |
| Diary protection | ✅ | User-only permissions; with `RETYPE_DIARY_PASSWORD` the file is sealed with Argon2id + ChaCha20-Poly1305 and the password is never stored. |
| Diary viewer | ✅ | CLI and the zenity `retype diary view` (browse, search, filter by date, export, clear) |

## text-replacement

| Requirement | Status | Note |
| --- | --- | --- |
| Delete-and-retype replacement | ✅ |  |
| IBus engine (experimental) | 🟠 | A Rust engine receives every key through IBus, but as the global engine it made the whole keyboard depend on it; when it stopped answering, all keys hung. It is parked and not activated by default |
| Preflight editability check | 🟡 | Linux skips an AT-SPI object that reports read-only and checks the text before the caret; a snapshot that merely lags behind the typed text (the client is behind the keys) is retried for up to 500 ms instead of dropping the switch. Windows uses UI Automation plus a Win32 fallback; macOS checks the focused AX text control's settable value. Live field coverage is platform-dependent |
| Injected-event guard | 🟡 | Linux: X11 marks raw events from the XTEST device as synthetic and the guard never drops events from a physical keyboard; Wayland excludes the virtual device. Windows uses its injected-event flag; the macOS tap drops events tagged with `kCGEventSourceUserData`, but macOS is not runtime-tested |
| Input serialization during replacement | ✅ | The Wayland backend holds the keyboard only during a replacement, bounded by a 200 ms watchdog on its own thread that releases it even if the replacement hangs; keys pressed meanwhile are replayed in order after the converted text (overflow abandons the replay and lets the OS deliver). A synthetic press of a still-held key is cycled so the kernel does not treat it as a repeat and swallow the character; its release is left to the physical event. A still-held modifier is likewise left to the physical events, so a synthetic release cannot drop it. Replacements also wait for the triggering key's release and a typing pause, and abort before deleting when a user key is already waiting |
| Transaction timeout and rollback | ✅ |  |
| Selection conversion through the clipboard | 🟡 | Linux/X11 and the Wayland daemon, plus macOS (AX selected-text read/write) and Windows (Ctrl+C read, typed replacement; terminals are skipped); the Windows/macOS paths are not runtime-tested |
| Characters not reachable from the active layout | ✅ | Direct typing when reachable; with `unreachable-paste` it pastes instead, otherwise it aborts before deleting |
| Bounded replacement size | ✅ |  |
| Secure input refusal | ✅ |  |

