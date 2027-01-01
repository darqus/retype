# Feature matrix: Punto Switcher → Retype

Status snapshot: 2026-12-20. Requirement-level status is in `docs/SPEC_STATUS.md`.

Status of every documented Punto behavior against this repository. The
long-form behavior is in `openspec/changes/add-retype-desktop-switcher/`; the
active MVP is `openspec/changes/add-retype-mvp/`.

Legend:

- ✅ implemented and exercised on Linux
- 🟡 implemented and type-checked for Windows/macOS, not runtime-tested
- 🟠 partial or heuristic
- ❌ specified but not implemented yet

## Switching and text replacement

| Feature | Status | Notes |
| --- | --- | --- |
| Automatic layout switch on implausible text | 🟠 | RU/EN, dictionary and n-gram scoring; switches at word boundaries, and before Enter/Tab on Wayland when Retype owns the input (X11 cannot hold those keys) |
| Early switch before the word ends | 🟠 | Opt-in via `early-switch = true`; applied in layout-switch mode when the exact layout source is available and waits while the typed prefix can still become a matching rule or snippet. A converted dictionary word of four or more characters commits early when the active prefix can start no word (so `Пдщифд` becomes `Global` without Space); short words and all-caps abbreviations wait for a boundary. Off by default because the replacement then runs while the triggering key is still held. Paste mode always waits for a boundary |
| Manual conversion of the last word | ✅ | `Pause`/`Break` on Linux (X11 and privileged Wayland) and Windows; `Ctrl+Alt+Cmd+P` on macOS; converts the word being typed, before it ends, and reverses the last switch when nothing is pending; Alt tap does the same (`alt-tap-undo`). Windows also handles the unbound Pause layout switch and waits for hotkey modifiers to be released before injecting |
| Manual conversion of the selection | 🟠 | `Shift+Break` on Linux: X11 hotkey and the privileged Wayland backend; reads the PRIMARY selection, force-converts to the other layout, pastes through the clipboard and restores it; needs a live check. Windows copies the selection with Ctrl+C and retypes the conversion (terminals are skipped) |
| Undo the last switch | ✅ | `Ctrl+Alt+Super+Z` on Linux; equivalent menus on Windows/macOS |
| Cancel a pending switch with an arrow key | 🟠 | Arrow keys reset the buffer; no per-token cancel window |
| Replace the OS layout shortcut | ❌ | |
| Rules and exceptions | 🟠 | Engine, rule matching, and a basic editor in the settings window; no per-rule preview |
| Learning suggestions after repeated undo | 🟠 | Records a suggestion after `learn-threshold` undos on all platforms; accept or dismiss in `retype suggestions` (or `retype-win`/`retype-mac suggestions`) or the settings window |
| Per-application layout memory | ✅ | `per-app-layout = true`; keyed by process id, bounded |
| Programs exclusions (exe/title/folder) | ✅ | Soft and hard modes |
| Password/secure-field protection | 🟠 | Linux default uses logind lock state and a content-shape heuristic; AT-SPI password/field checks are opt-in (`RETYPE_FIELD_TEXT=1`). Windows checks UI Automation `IsPassword`/read-only/disabled and Win32 `ES_PASSWORD`/`ES_READONLY`, and refuses selection tools while secure input is active; macOS uses secure input. A content-shape heuristic (letters mixed with digits/symbols, 6–256 chars) marks non-standard fields as secure until focus changes |
| Elevated target handling | 🟠 | Windows detects and warns; the tray can restart Retype elevated through the UAC prompt. Not runtime-tested |
| Caps Lock and double-capital correction | ✅ | Conservative: duplicated leading capital (`ПРивет`) and Caps Lock signatures (`пРИВЕТ`); all-caps words are left alone |
| Abbreviation correction | ✅ | All-caps tokens are switched when the target layout knows the result; `autocorrect-abbreviations` |

## Text tools

| Feature | Status | Notes |
| --- | --- | --- |
| Transliteration RU↔EN | 🟠 | Core, `translit` CLI on all shells, and a selection hotkey on Linux, macOS (AX), and Windows (Ctrl+C/type with secure-input checks; not real-hardware tested) |
| Case inversion | 🟠 | Core, `case` CLI on all shells, and a selection hotkey on Linux, macOS (AX), and Windows (Ctrl+C/type with secure-input checks; not real-hardware tested) |
| Number to words / currency | 🟠 | Core, `number` CLI on all shells, and a selection hotkey on Linux, macOS (AX), and Windows (Ctrl+C/type with secure-input checks; not real-hardware tested) |
| Paste without formatting | ✅ | Linux: `Ctrl+Alt+V` re-owns the clipboard as plain text and pastes it (both Linux daemons) |
| Clear formatting on copy | ❌ | |
| Clipboard layout conversion | ✅ | `retype clipboard convert\|translit\|case`, the `Ctrl+Alt+Super+X` hotkey, and a tray item for conversion |
| Autocorrect snippets | ✅ | Core expansion, cross-layout matching (always on, no separate toggle yet), `snippet = trigger => replacement` config, a `|` cursor marker, a Snippets section in the settings, and a configurable expansion trigger (`space|enter|tab|hotkey`; Enter/Tab work on Wayland when Retype owns the input, Space and the hotkey work everywhere, X11 cannot use Enter/Tab) |
| Typo corrections | ✅ | Capital/Caps Lock repair on by default (`autocorrect-caps`); edit-distance correction is opt-in (`autocorrect-nearest`) because it rewrote plausible abbreviations |

## Data and history

| Feature | Status | Notes |
| --- | --- | --- |
| Clipboard history | ✅ | Opt-in polling capture in the Linux, Windows, and macOS agents; bounded, de-duplicated, memory by default; shared egui viewer, CLI viewer, tray/menu item, and hotkey |
| Diary | ✅ | Opt-in; records lines on Enter per window on Linux, Windows, and macOS; shared egui/CLI viewer with date/period filters and text/RTF export, tray/menu item, and hotkey; password-shaped lines are skipped (`diary-skip-passwords`) |
| Diary password / encryption | 🟠 | Argon2 + ChaCha20-Poly1305 when `RETYPE_DIARY_PASSWORD` is set; no settings UI or keyring |

## UI and system integration

| Feature | Status | Notes |
| --- | --- | --- |
| Tray indicator | ✅ | Linux StatusNotifier; Windows native tray; macOS menu bar |
| Temporarily pause auto-switch | ✅ | Tray action, inactive tray icon, `Ctrl+Alt+Super+K`; not persisted |
| Per-app layout memory | ✅ | `per-app-layout = true`; restores the last layout of each running application |
| Floating indicator | ✅ | X11 only |
| Flag-style indicator | ✅ | `indicator-flags = true` draws the RU/EN flags in the floating indicator |
| Menu bar item | ✅ | macOS, Objective-C runtime |
| Configurable global hotkeys | ✅ | Config and settings section; characters, `f1`–`f24`, `pause`, `scrolllock`; `none` disables an action. The Windows and macOS shells register the configured chords for the actions they support; macOS substitutes its documented fallback when a Mac keyboard lacks the key |
| Settings UI | ✅ | Single-window settings app (`retype --settings [section]`): a section sidebar, a page per feature area, search, and keyboard navigation in one egui window, plus CLI and tray/menu toggles. Shared by Linux, Windows, and macOS through `retype-desktop`; saving can reload a running Windows/macOS agent (including detector and hotkeys) through IPC and restart it when needed. Windows/macOS runtime windows still need real-hardware verification |
| Sound on switch | ✅ | Linux, Windows, and macOS (`retype-sound`, with `PlaySoundW`/`afplay`); `sound = true` |
| Per-event sounds | ✅ | `sound-<event>`: off, beep, four synthesized sounds, `system:<theme>/<name>`, or a file; `retype sound list|preview|set|import|reset` on Linux, `retype-win sound list|preview|set|import|reset` on Windows, and `retype-mac sound list|preview|set|import|reset` on macOS (native `windows/*` and `macos/*` system sounds); the settings editor lists the choices |
| Autostart | ✅ | Shared `retype-startup` (XDG desktop entry, LaunchAgent, or Windows Run key) |
| Search selected text | ✅ | Linux: `Super+S` opens `search-url` with the primary selection (clipboard fallback); `retype search [text]`; a double click searches the selected word on X11. Windows and macOS wire `search-selection` and their `search` CLI command |
| Automatic search bar | ❌ | Out of scope: the spec marks it optional, no UI toolkit is present, and the core search features above already cover the requirement |
| Multi-user mode | ❌ | Single user by design |

## Wayland and platforms

| Feature | Status | Notes |
| --- | --- | --- |
| X11 backend | ✅ | Reference implementation |
| Wayland privileged evdev/uinput backend | ✅ | `retype wayland`; runtime-exercised on GNOME and covered by an isolated uinput E2E test (`scripts/wayland-e2e.sh`) with filtered device capture, EN↔RU conversion, focus-change guard, modifier autorepeat, burst input fidelity, and clean SIGTERM shutdown |
| Wayland without privileges | 🟠 | Detected and explained; XWayland clients only |
| Windows backend | 🟡 | Hook with async modifier/Caps Lock-aware translation, layout control, batched Unicode/Backspace injection, tray, configured hotkeys, autostart, elevation check, clipboard/selection tools, sound, shared settings/history/diary, and full platform-neutral CLI (`config`, `rules`, `snippets`, `clipboard`, `history`, `diary`, `sound`, `search`, `verify`, `layouts`, `suggestions`, `words`, `data`, `reload`, `restart`, `layout`). Live reload/restart over `WM_COPYDATA`; exercised under Wine 10 for CLI, backend primitives, and IPC; real-hardware matrix still open |
| macOS backend | 🟡 | Event tap (keys, modifier flag changes, mouse clicks, consumed hotkeys), TIS layout control with expanded language mapping, batched CGEvent Unicode injection and rollback, AX foreground/selection/editability/secure-field checks, clipboard, hotkeys, menu bar, sound, shared settings/history/diary, and the same platform-neutral CLI with live reload/restart over the instance socket. Cross-built for `aarch64-apple-darwin`; real-hardware matrix still open |
| Runtime tests on Windows/macOS | ❌ | Needs real machines |
| 24-hour soak test | 🟠 | The first 24 h run lost input (X11 injection waited for the server after every key); fixed by batching the burst. The re-run lasted the full 24 h with stable RSS (9–22 MB, no growth) but still lost 6 of 334365 typed spaces. The run typed with `xdotool`, which remaps keycodes while the layout changes; with the testbed's XTEST physical typer, 300 s and 600 s soaks, a 30-minute 1 ms burst (597621/597621 characters, flat RSS), and 0–1 ms bursts (character and space counts, plus exact text with auto-switch off) were clean. A 24 h physical-typing run is the remaining gate |

## What is still required for a full Punto equivalent

1. Runtime verification of the Wayland selection path and of the Windows and
   macOS shells on real hardware (Windows is cross-built, Windows-target tested,
   and Wine-checked for backend primitives and shared desktop UI startup;
   macOS is cross-built and cross-Clippy checked, with pure key/layout tables
   tested on Linux).
2. Rare input loss under continuous typing: the 24-hour soak re-run stayed
   alive with stable memory but lost 6 of 334365 spaces, so the remaining
   interleaving window is not fully closed.
3. Multi-language detection beyond the RU/EN pair. Groundwork is in place
   (detector/verify resolve the configured pair, generic `dictionary-<lang>`
   config, user models in `~/.config/retype/models/<lang>.txt`, system
   Hunspell auto-discovery). Ukrainian (`uk`) is bundled as a proof-of-concept
   third language; other languages still need a layout/model (user-supplied or
   bundled). The CLI text commands and selection/clipboard conversion follow
   the configured pair; X11 reads the real per-group keymap (including AltGr
   levels) and maps layout names for common languages. The script-layout
   heuristic is neutral for same-script pairs.
4. Signed packages and installers (the update public key is already embedded).
5. The automatic search bar is out of scope: the spec marks it optional, the
   project has no UI toolkit, and the core search features already cover the
   mandatory behavior.
