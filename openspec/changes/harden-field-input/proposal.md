# Change: harden-field-input

## Why

The Wayland field-text helper still had gaps that affect reliability, privacy,
and terminal behavior:

- `SharedSecureInput` keeps `focused` and `terminal` fields that are never
  filled after the AT-SPI event listener was removed. `is_terminal()` is
  therefore always false, so terminals receive `Ctrl+V` instead of
  `Ctrl+Shift+V`, and `FieldText` always scans the accessibility tree.
- The field-text cache stores an `ObjectRef` for two seconds without tying it
  to focus. After a focus change it can read the previous application's field.
- Password and read-only objects still have their text fetched over AT-SPI,
  and the boundary reconciliation path ignores the password flag.
- A sealed deferred run is discarded when the next character arrives before
  the idle pause; fast typing silently loses a conversion.
- User-facing diagnostics, scripts, and documents disagree with the code
  (Wayland support, replacement grab, target directory, debug log exposure).

## What Changes

- Derive terminal identity from the foreground application, not from an
  AT-SPI listener; keep the replacement paste shortcut correct in terminals.
- Remove the dead focused-object slot, invalidate the field-text cache on
  focus changes, and scope the cached object to the focus generation.
- Never read text from an object that reports `PasswordText` or read-only;
  make reconciliation refuse sensitive snapshots as well.
- Shorten the boundary query wait, keep all field queries bounded, and skip
  tree scans after failed reads.
- Extend a sealed Wayland deferred run with pass-through text instead of
  discarding it, forcing paste mode when a run spans token boundaries.
- Fix `--diagnose` on Wayland with granted input access, resolve target
  directories through `cargo metadata` in scripts and packaging helpers,
  protect the debug log with user-only permissions, and align README,
  TESTING, CHANGELOG, SPEC_STATUS, and THREAT_MODEL with actual behavior.

## Impact

- Affected specs: `text-replacement`, `app-integration`,
  `privacy-security`, `performance-reliability`, `platform-support`.
- Affected code: `crates/retype-app/src/{daemon.rs,field_text.rs,
  secure_input.rs,commands.rs}`, Linux packaging/install scripts, test
  scripts.
- No new dependencies.
