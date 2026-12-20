# Tasks: punto-parity

Status legend: ✅ implemented and tested · 🟡 partial · ❌ gap ·
N/A not applicable on Linux.

## Auto-switch

- ✅ Switch on impossible combinations: the detector is score/margin based,
  and short or mixed-case tokens are gated by conservative heuristics and
  the curated dictionary (`Intl` stays, `f ns` switches, all-caps
  abbreviations switch only when the target layout knows them).
- ✅ Rules (exact/prefix/contains, case, priority, deny wins).
- ✅ Rule exceptions (specificity precedence).
- ✅ Learn from repeated undos (`learn-suggestions`, `learn-threshold`).
- 🟡 Password fields: AT-SPI + logind lock on Linux, UI Automation and
  `ES_PASSWORD` on Windows, secure input on macOS; a password-shaped heuristic
  filters the diary and now also marks the current field as heuristically
  secure until focus changes, so non-standard fields are much less likely to
  switch.
- 🟡 Arrow cancels the switch: pressing an arrow right after an automatic
  switch reverts the conversion (`arrow-undo`). The caret still moves because
  the arrow key is delivered to the application. Default is off on X11
  because the arrow event can race with the replacement injection; it is safe
  on Wayland/evdev backends where Retype owns the input pipeline.

## Switching keys

- ✅ Short-press switching (`short-press-switch`, `short-press-ms`).
- ✅ Additional Shift switching (left Shift = second layout, right = first).
- ✅ Russian/English only: the layout pair is exactly two layouts, so the
  switching key never cycles others.
- ✅ One layout for all applications vs per-application memory
  (`per-app-layout`).

## Conversion and undo

- ✅ Convert last word (`hotkey-convert-last-word`) and selection tools
  (layout, case, transliteration, number to words).
- ✅ Undo a conversion (Pause after a switch, `2b4e5b1`); `ctrl-alt-super-z`.
- ✅ Alt-tap as undo/convert (macOS documentation), `alt-tap-undo`; unit
  tested, runtime on Windows/macOS not verified.
- ✅ User transliteration tables (`translit-en`, `translit-ru`): the
  original file format is undocumented, so Retype defines a documented
  `source = target` line format; longer sources win.

Selection conversion also switches the layout to the converted text's
language (`selection-layout`, on by default), as the macOS settings offer.

## Autocorrect

- ✅ Snippets (case preservation, cursor marker, cross-layout trigger).
- 🟠 Configurable expansion key (Space/Enter/Tab/hotkey): `snippet-trigger`
  accepts all four values and the settings window exposes them. Space and
  the `expand-snippet` hotkey work on every backend. Enter/Tab expansion is
  enabled on Wayland when the backend owns the input pipeline (the key is
  held and forwarded after the expansion). X11 cannot suppress the key, so
  those values fall back to no automatic expansion there.
- ✅ Typo repair (doubled capital, Caps Lock, abbreviations), each part
  switchable (`autocorrect-caps`, `autocorrect-abbreviations`).
- ✅ Edit-distance correction is opt-in (`autocorrect-nearest`, default off):
  it rewrote plausible abbreviations (`Intl` -> `Into`), while the original
  only repairs capitals, Caps Lock, and abbreviations.

## Clipboard

- ✅ History (30 default, persist option, view/copy/clear).
- ✅ Clipboard tools (layout, transliteration, case).
- ✅ Paste without formatting (`hotkey-paste-plain`).
- ✅ Result window after converting the clipboard (`clipboard-result`,
  non-blocking zenity dialog with a notification fallback).

## Diary

- ✅ Recording per window, word minimum, retention, excluded applications.
- ✅ Sources: clipboard auto-save, selected text on demand.
- ✅ Viewer: list/search/copy/delete, filter by date or period, and text or
  RTF export (an `.rtf` path) written with user-only permissions.
- ✅ Password encryption.

## Exceptions

- ✅ Executable, title, folder; hard mode ("do not interact").

## Indicator

- ✅ Layout indicator with letters or flags, greyed when auto-switch is off,
  click to switch, floating and pinned variants.

## Sounds

- ✅ Per-event choice among bundled sounds, system theme sounds, files, beep,
  or off; master switch.

A tray submenu lists the enabled snippets and inserts the chosen expansion
through the instance socket (`expand-snippet`), with a notification when the
snippet is gone or input access is missing.

## Searching

- ✅ Selected text search hotkey and configurable URL exist, plus
  `retype search [text]`, an `open-search` hotkey that opens a query dialog,
  and double-click search on X11 (the double-clicked word is read from
  PRIMARY).
- ❌ Automatic search bar: out of scope. The spec marks it optional, the
  project has no UI toolkit, and the core search features satisfy the
  mandatory part of the requirement.

## Troubleshooting options

- ✅ After arrows the buffer resets, so no new switch follows. If
  `arrow-undo` is enabled, the arrow also reverts the last switch; on X11
  this is opt-in because the arrow event cannot be suppressed and may race
  the replacement injection.
- ✅ No replacement on Tab/Enter terminators where the key cannot be
  suppressed (X11). On Wayland with input ownership the word is converted
  first and the held Enter/Tab is forwarded afterwards.
- ✅ Separate "only ru/en" and "don't interact with exclusions" options exist
  as different settings (`layout-a`/`layout-b` vs `hard-exclusions`).

## Verification

- ✅ Documented examples are encoded in tests (`documented_examples_match`,
  the number/currency examples, the hotkey table).
- ✅ `retype verify` sweeps every bundled word plus user and installed system
  dictionary entries against the detector; ambiguous cross-language forms are
  skipped.

## Startup

- ✅ Autostart, signed update check, removal.

## Platform applicability

- N/A Windows-only integrations (elevated processes, MS Office conflicts,
  administrator startup) are recorded, not stubbed.

## Order of implementation

1. Valid-abbreviation protection in the detector (the reported `Intl` case).
2. Configurable expansion key.
4. Alt-tap undo where the platform can report a modifier tap.
4. Search bar and double-click search.
5. Clipboard result window.
6. Arrow-cancel design decision.
