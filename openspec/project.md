# Retype

## Product

Retype is a cross-platform desktop keyboard layout switcher inspired by
Punto Switcher. It watches typed text, detects when a word was typed in the
wrong keyboard layout, and replaces it with the same word in the intended
layout. It also provides manual text conversion, auto-correction, an
on-screen layout indicator, clipboard history, and an optional typing diary.

Working name: **Retype**. The name is not part of the behavior contract and
can be changed before release.

## Goals

- Make typing in the wrong layout self-correcting on every major desktop OS.
- Keep the core logic platform-independent and testable without a GUI.
- Be privacy-first: no telemetry, no network access by default, no typed text
  stored unless the user explicitly enables a storing feature.
- Degrade explicitly on platforms that do not allow global input access
  instead of failing silently.
- Provide a Rust workspace that can be packaged for Windows, macOS, and Linux.

## Implementation status

The current implementation covers the MVP core and the Linux/X11 agent, plus
compile-checked Windows and macOS backends. It is **not** a full Punto
Switcher equivalent. Implemented text tools include manual conversion,
transliteration, case inversion, number-to-words, snippets, and Caps Lock
repair. Clipboard history and the diary are opt-in implementations with CLI
viewers, tray entries, and hotkeys. The settings window covers every feature
area; runtime verification on Windows and macOS is still pending.

Implementation status is defined by the following states:

- **Implemented** means exercised on Linux or covered by shared unit tests.
- **Compile-checked** means a cross-platform backend builds for its target,
  but it has not been runtime-verified on that OS.
- **Partial** means the core or a platform slice exists without complete UI,
  lifecycle, or verification coverage.
- **Not implemented** means no working implementation is present.

The canonical summaries are [`docs/SPEC_STATUS.md`](../docs/SPEC_STATUS.md)
and [`docs/FEATURE_MATRIX.md`](../docs/FEATURE_MATRIX.md). Security assumptions
are documented in [`docs/THREAT_MODEL.md`](../docs/THREAT_MODEL.md). Spec status
blocks and task progress notes must not contradict the canonical summaries.

## Current scope

The active MVP is `openspec/changes/add-retype-mvp/`. It covers the core engine
and the desktop agent needed for automatic switching, manual conversion, undo,
rules, exclusions, secure-input protection, hotkeys, the tray indicator, and
settings.

The broader change `openspec/changes/add-retype-desktop-switcher/` is kept as a
backlog reference for later features and detailed behavior. It is not the
current implementation scope.

## Supported platforms

| Platform | Target support |
| --- | --- |
| Windows 10/11 (x86_64, aarch64) | Implemented; cross-compiled, runtime verification pending |
| macOS 12+ (Apple Silicon, Intel) | Implemented; requires Accessibility and Input Monitoring permissions; runtime verification pending |
| Linux X11 (x86_64, aarch64) | Runtime-verified reference implementation |
| Linux Wayland | Limited; depends on compositor and user-granted input access |

"All desktop platforms" is interpreted as the matrix above. Wayland's
security model does not permit unrestricted global key capture, so Retype
must expose the limitation rather than pretend to work.

## Primary languages and layouts

- Russian (ЙЦУКЕН) and English (QWERTY) are the default layout pair.
- The layout registry is data-driven so additional Latin and Cyrillic layouts
  can be added without recompiling the detection engine.
- Automatic detection is specified for the configured layout pair. Other
  installed layouts remain usable manually.

## Feature priority

- **P0 (core):** automatic layout switching, manual conversion, safe text
  replacement, global hotkeys, per-application exclusions, tray indicator,
  settings persistence, platform integration, privacy controls.
- **P1:** auto-correction, floating indicator, sounds, clipboard history,
  diary, transliteration, case inversion, number-to-words.
- **P2:** search selected text, clipboard conversion, import/export, portable
  mode, additional layouts and languages.

## Non-goals

- Mobile or web applications.
- Cloud synchronization, user accounts, or telemetry.
- Keylogging for any purpose other than the explicitly enabled local diary.
- Bypassing OS security controls or injecting into secure-input fields.
- Reproducing Yandex-specific services (for example, Yandex search or
  Yandex Translator). A generic "search the selected text" action may be
  provided instead.

## Terminology

- **Layout:** a mapping from physical keys and modifier levels to characters.
- **Token:** the run of characters currently being typed, usually a word.
- **Conversion:** rewriting text from one layout to another, character by
  character, using the layout registry.
- **Auto-switch:** automatic conversion after the detection engine decides
  that the typed text is implausible in the active language.
- **Manual conversion:** conversion triggered by the user on a selection or
  on the last typed word.
- **Secure input:** an OS signal or an editable field classified as a
  password field, where Retype must not observe, store, or rewrite text.
- **Replacement:** the operation that deletes the typed token and types the
  converted token.

## References

- Punto Switcher documentation (Windows): https://yandex.ru/support/punto-win/
- Punto Switcher documentation (macOS): https://yandex.ru/support/punto-mac/
- OpenSpec conventions: https://openspec.dev/docs
