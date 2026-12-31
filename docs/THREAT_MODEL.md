# Retype threat model

This document describes the threats Retype is designed to reduce and the threats
that remain outside its trust boundary. It is a product-level security
description, not a security guarantee.

## Assets

- Typed text visible to or buffered by the application
- Clipboard history and diary content
- Configuration, rules, exclusions, and local history files
- Keyboard and layout state
- OS permissions for global capture and injection

## Protected threats

Retype is designed to reduce the following risks:

- Accidental logging of typed text. Diagnostics normally record event categories
  and timings, not text. Text logging requires the explicit
  `RETYPE_DEBUG_TEXT` switch. Note that `RETYPE_DEBUG=1` still records raw
  evdev keycodes; together with modifiers and layout changes these can
  reconstruct typed input, so debug logs are treated as sensitive and the
  development log file is created with user-only permissions.
- Sensitive-input capture. Password fields and OS-reported secure input should
  suspend buffering and replacement.
- World-readable local data. User configuration and sensitive diary files are
  intended to use user-only file permissions.
- Unencrypted diary disclosure when a password is configured. Diary writes use
  Argon2id plus ChaCha20-Poly1305 and an authenticated nonce. Persisted clipboard
  history uses the same construction when `RETYPE_HISTORY_PASSWORD` is set.
- Clipboard privacy by default. Clipboard history is memory-only unless the
  user explicitly enables persistence.
- Unrequested network activity. Retype does not enable telemetry or network
  features in the default configuration.

## Unprotected threats

Retype does not protect against:

- Malware running with the same user privileges or kernel access
- A compromised operating system, desktop session, or input stack
- Kernel-level keylogging or device capture before application-level filtering
- Screen capture, remote desktop, or visual observation of the active window
- An attacker who knows or obtains the diary password
- Physical access to an unlocked and running session
- Clipboard managers or other applications that independently copy or read
  clipboard content
- Malicious applications that run elevated beyond Retype's permitted integrity

## Permission boundary

Global keyboard capture is security-sensitive. Retype must describe the
permissions it requests and must fail explicitly when capture or injection is
not available.

- Linux X11 provides the most complete reference implementation, but X11 itself
  does not provide a universal secure-input signal.
- Linux Wayland does not provide unrestricted capture or injection. The
  privileged evdev/uinput mode is opt-in and requires explicit device access.
- macOS requires Accessibility and Input Monitoring permissions.
- Windows requires appropriate process integrity and may not control elevated
  targets unless Retype itself is elevated.

## Trust and key handling

- Diary passwords are not stored in the application configuration.
- Persisted clipboard history is encrypted only when
  `RETYPE_HISTORY_PASSWORD` is set; otherwise it relies on user-only
  permissions. The diary is encrypted when `RETYPE_DIARY_PASSWORD` is set.
- Configuration may contain user rules and exclusions but must not contain typed
  text or secrets.
- A crash or failed replacement must leave the original text and layout
  recoverable where the platform provides enough information.

## Developer sandbox

The Linux testbed may run under Bubblewrap. The sandbox closes the host input
and display boundary for test processes:

- private `/tmp` and `/dev`;
- private process and mount namespaces;
- no host Wayland socket;
- no host X11 display;
- no host `/dev/input` or `/dev/uinput`.

The test itself uses its own Xvfb server and xterm process. This is a testing
boundary, not a production privilege model: a test launched outside the
sandbox can still access host devices according to normal OS permissions.

## Out of scope

This project does not protect against account compromise, cloud synchronization
by a third party, or malicious operating-system updates. On Linux, Windows, and
macOS, update checks are opt-in (`update-check = false` makes no network
requests) and verify Ed25519-signed manifests against the embedded project key
or one the user configures; downloading requires an explicit click or command
and checks the package SHA-256 against the signed manifest before exposing it.
There is no silent automatic installer: the OS opens the verified file's folder
for manual installation, and signed installers/notarization remain separate
release requirements.
