# Feature matrix: Punto Switcher → Retype

Status snapshot: 2026-12-11.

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
| Automatic layout switch on implausible text | 🟠 | RU/EN, dictionary and n-gram scoring; switches at word boundaries only |
| Early switch before the word ends | 🟠 | Applied in layout-switch mode when the exact layout source is available; paste mode still waits for a boundary |
| Manual conversion of the last word | ✅ | `Pause`/`Break` on Linux (X11 and privileged Wayland) and Windows; `Ctrl+Alt+Cmd+P` on macOS; converts the word being typed, before it ends |
| Manual conversion of the selection | 🟠 | `Shift+Break` on Linux: X11 hotkey and the privileged Wayland backend; reads the PRIMARY selection, force-converts to the other layout, pastes through the clipboard and restores it; needs a live check |
| Undo the last switch | ✅ | `Ctrl+Alt+Super+Z` on Linux; equivalent menus on Windows/macOS |
| Cancel a pending switch with an arrow key | 🟠 | Arrow keys reset the buffer; no per-token cancel window |
| Replace the OS layout shortcut | ❌ | |
| Rules and exceptions | 🟠 | Engine, rule matching, and a basic editor in the settings window; no per-rule preview |
| Learning suggestions after repeated undo | 🟠 | Records a suggestion after `learn-threshold` undos; accept or dismiss in `retype suggestions` or the settings window |
| Per-application layout memory | ✅ | `per-app-layout = true`; keyed by process id, bounded |
| Programs exclusions (exe/title/folder) | ✅ | Soft and hard modes |
| Password/secure-field protection | 🟠 | AT-SPI on Linux, UI Automation plus `ES_PASSWORD` on Windows, secure input on macOS |
| Elevated target handling | 🟠 | Windows detects and warns; does not restart elevated |
| Caps Lock and double-capital correction | ✅ | Conservative: duplicated leading capital (`ПРивет`) and Caps Lock signatures (`пРИВЕТ`); all-caps words are left alone |
| Abbreviation correction | ❌ | |

## Text tools

| Feature | Status | Notes |
| --- | --- | --- |
| Transliteration RU↔EN | 🟠 | Core + `translit` CLI on all shells; no hotkey |
| Case inversion | 🟠 | Core + `case` CLI on all shells; no hotkey |
| Number to words / currency | 🟠 | Core + `number` CLI on all shells; no hotkey |
| Paste without formatting | ❌ | |
| Clear formatting on copy | ❌ | |
| Clipboard layout conversion | 🟠 | Linux CLI: `retype clipboard convert\|translit\|case`; no hotkey or UI |
| Autocorrect snippets | 🟠 | Core expansion, cross-layout matching, `snippet = trigger => replacement` config, and a `|` cursor marker; no management UI |
| Typo corrections | 🟠 | Edit-distance correction in the engine, on by default (`autocorrect = true`), tray toggle and settings entry; only unambiguous or unique-transposition candidates |

## Data and history

| Feature | Status | Notes |
| --- | --- | --- |
| Clipboard history | 🟠 | Opt-in polling capture in the Wayland daemon; bounded, de-duplicated, memory by default; CLI viewer `retype history` |
| Diary | 🟠 | Opt-in; records lines on Enter per window; CLI viewer `retype diary` |
| Diary password / encryption | 🟠 | Argon2 + ChaCha20-Poly1305 when `RETYPE_DIARY_PASSWORD` is set; no settings UI or keyring |

## UI and system integration

| Feature | Status | Notes |
| --- | --- | --- |
| Tray indicator | ✅ | Linux StatusNotifier; Windows native tray |
| Temporarily pause auto-switch | ✅ | Tray action, inactive tray icon, `Ctrl+Alt+Super+K`; not persisted |
| Per-app layout memory | ✅ | `per-app-layout = true`; restores the last layout of each running application |
| Floating indicator | ✅ | X11 only |
| Flag-style indicator | ❌ | Text/badge label |
| Menu bar item | ✅ | macOS, Objective-C runtime |
| Configurable global hotkeys | 🟠 | Shared config supports custom chords and disabling actions; no settings UI |
| Settings UI | 🟠 | CLI/config file and tray toggles; no window |
| Sound on switch | ✅ | Linux; `sound = true` |
| Per-event sounds | ❌ | |
| Autostart | ✅ | Shared `retype-startup` |
| Search selected text | ❌ | |
| Multi-user mode | ❌ | Single user by design |

## Wayland and platforms

| Feature | Status | Notes |
| --- | --- | --- |
| X11 backend | ✅ | Reference implementation |
| Wayland privileged evdev/uinput backend | 🟠 | `retype wayland`; starts with granted access, end-to-end conversion not verified |
| Wayland without privileges | 🟠 | Detected and explained; XWayland clients only |
| Windows backend | 🟡 | Hook, layout, injection, tray, hotkeys, autostart, elevation check |
| macOS backend | 🟡 | Event tap, TIS, CGEvent, AX, secure input, hotkeys, menu bar |
| Runtime tests on Windows/macOS | ❌ | Needs real machines |
| 24-hour soak test | ❌ | |

## What is still required for a full Punto equivalent

1. Selection conversion runtime verification on Wayland, Windows, and macOS
   (Linux/X11 has `Shift+Break`).
2. Complete settings/UI management for snippets, rules, clipboard history,
   and the diary.
3. Expose transliteration, case inversion, and number-to-words as complete
   shell/UI actions and hotkeys.
4. Add clipboard persistence encryption and remaining history/diary safeguards.
5. Complete rules/learning UI.
6. Multi-language detection beyond the RU/EN pair.
7. Runtime verification on Windows and macOS.
