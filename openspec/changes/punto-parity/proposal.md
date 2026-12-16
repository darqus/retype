# Change: punto-parity

## Why

`core-parity` covers the typing loop. This change turns the official Punto
Switcher documentation (Windows and macOS help centers) into the entry point
for the rest of the feature surface, so every documented behaviour is either
implemented, explicitly marked platform-specific, or listed as a gap.

Sources (read in full):

- Windows: <https://yandex.ru/support2/punto-win/ru/>
- macOS: <https://yandex.ru/support2/punto-mac/ru/>

## What Changes

- Specify the documented behaviour as requirements with scenarios.
- Track the parity of each requirement in `tasks.md` (implemented, partial,
  gap, or not applicable on Linux).
- Implement the gaps area by area, with tests, starting from the ones that
  affect the typing loop and the recovery keys.

## In Scope

1. Auto-switch, rules, exceptions, password fields, learning.
2. Layout switching keys, undo/cancel, conversion tools.
3. Autocorrect, clipboard, diary, sounds, indicator, hotkeys.
4. Search-everywhere and troubleshooting options.
5. Startup, updates, removal.

## Out of Scope

- Yandex cloud services (search backend, translator) beyond a configurable
  URL.
- Windows-only integration issues (elevated processes, MS Office conflicts);
  they are recorded as not applicable.
- Claiming Windows/macOS runtime parity without real-machine evidence.
