## Purpose

Define the privacy and security guarantees Retype makes: no telemetry, no
network access by default, no typed text in logs, safe handling of sensitive
input, protected local storage, and an explicit threat model.

> **Status:** Partial. No network by default, no telemetry, no typed text in
> logs, memory-only clipboard history, and encrypted diary storage with a
> configured password are implemented or covered by code. The threat model is
> documented in [`../../../../../docs/THREAT_MODEL.md`](../../../../../docs/THREAT_MODEL.md).
> Persisted clipboard encryption, complete file-deletion UI, and signed updates
> remain incomplete.

## ADDED Requirements

### Requirement: No network access by default

Retype SHALL make no network requests unless the user enables a feature that requires them.

#### Scenario: Fresh install
- **GIVEN** a fresh installation with default settings
- **WHEN** Retype runs for a day
- **THEN** it performs no network requests

#### Scenario: Update check enabled
- **GIVEN** the user enables update checks
- **WHEN** Retype checks for updates
- **THEN** it sends only the information required to fetch the version metadata
- **AND** it sends no typed text, clipboard content, diary content, or application list

#### Scenario: No telemetry
- **GIVEN** any configuration
- **THEN** Retype does not send analytics, usage events, or crash reports automatically

### Requirement: No typed text in logs

Retype SHALL NOT write typed text, clipboard content, diary content, or passwords to logs, crash reports, or diagnostics.

#### Scenario: Debug logging
- **GIVEN** debug logging is enabled
- **WHEN** the user types text
- **THEN** logs contain event categories, timings, and error codes only
- **AND** no token content appears

#### Scenario: Crash report
- **GIVEN** Retype crashes while processing a token
- **WHEN** a diagnostic file is produced
- **THEN** it contains no buffer contents
- **AND** it contains no window titles unless the user explicitly includes them

#### Scenario: Automated check
- **WHEN** the test suite runs a typed-text logging check
- **THEN** any log line containing test token content fails the build

### Requirement: Data minimization and retention

Retype SHALL keep text in memory only for as long as it is needed and SHALL persist text only for features the user enabled.

#### Scenario: Token processing
- **GIVEN** a token has been evaluated and no history feature is enabled
- **WHEN** processing finishes
- **THEN** the token is discarded from memory as soon as the decision is complete

#### Scenario: History limits
- **GIVEN** clipboard history or diary retention is configured
- **WHEN** limits are reached
- **THEN** older entries are removed according to the configured policy

#### Scenario: Disable a feature
- **GIVEN** clipboard persistence is enabled
- **WHEN** the user disables it
- **THEN** persisted clipboard data is deleted

### Requirement: Sensitive input protection

Retype SHALL never observe, convert, or store text from secure input fields and SHALL treat password-shaped tokens as sensitive.

#### Scenario: Secure field
- **GIVEN** secure input is active
- **WHEN** the user types
- **THEN** no text is buffered beyond the current event, converted, or stored

#### Scenario: Lock screen
- **GIVEN** the user session is locked
- **WHEN** input occurs on the lock screen
- **THEN** Retype ignores it
- **AND** its buffer is empty after unlock

### Requirement: Local file protection

Retype SHALL create configuration and data files with permissions restricted to the current user.

#### Scenario: Unix permissions
- **GIVEN** Retype creates its configuration directory on Linux or macOS
- **THEN** directories use mode `0700`
- **AND** files use mode `0600` unless the platform requires otherwise

#### Scenario: Windows ACLs
- **GIVEN** Retype creates its data directory on Windows
- **THEN** the current user has full control
- **AND** other non-administrator users have no access

### Requirement: Encryption at rest

Retype SHALL encrypt diary contents when a password is configured and SHALL encrypt persisted clipboard history when a key is configured.

#### Scenario: Diary encryption
- **GIVEN** a diary password is set
- **WHEN** data is written
- **THEN** an authenticated cipher with a random nonce is used
- **AND** the key is derived with a memory-hard password function
- **AND** tampering is detected on read

#### Scenario: Wrong password
- **GIVEN** encrypted diary data
- **WHEN** the wrong password is entered
- **THEN** decryption fails safely
- **AND** the file is not overwritten or truncated

#### Scenario: Persisted clipboard encryption
- **GIVEN** clipboard persistence is enabled with encryption
- **WHEN** entries are written
- **THEN** they are encrypted with the configured key

### Requirement: Just-in-time permission requests

Retype SHALL request OS permissions only when needed and SHALL explain why.

#### Scenario: First run on macOS
- **GIVEN** Retype starts on macOS without permissions
- **WHEN** it needs Accessibility or Input Monitoring
- **THEN** it explains the purpose before sending the user to System Settings
- **AND** it does not claim the permission was granted until it is verified

#### Scenario: Linux device access
- **GIVEN** Retype needs input device access on Wayland
- **WHEN** it offers the privileged backend
- **THEN** it explains what will be readable and how to revoke access

### Requirement: User data deletion

Retype SHALL let the user delete all local data and SHALL document what uninstall removes.

#### Scenario: Delete all data
- **GIVEN** settings are open
- **WHEN** the user chooses "delete all local data"
- **THEN** they must confirm
- **AND** configuration, history, and diary files are deleted
- **AND** settings return to defaults

#### Scenario: Uninstall
- **GIVEN** the application is uninstalled
- **THEN** the documentation states which user data directories remain
- **AND** how to remove them

### Requirement: Update integrity

Retype SHALL verify the authenticity of updates before installing them.

#### Scenario: Signed update
- **GIVEN** an update package
- **WHEN** it is downloaded
- **THEN** its signature is verified against the embedded public key
- **AND** installation is refused if verification fails

#### Scenario: Downgrade
- **GIVEN** an update older than the installed version
- **WHEN** it is offered
- **THEN** it is not installed automatically

### Requirement: Documented threat model

Retype SHALL document what it protects against and what it does not.

#### Scenario: Protected threats
- **WHEN** the user reads the security documentation
- **THEN** it states that Retype protects against accidental disclosure through logs, world-readable files, insecure clipboard persistence, and network exfiltration by the application itself

#### Scenario: Unprotected threats
- **WHEN** the user reads the security documentation
- **THEN** it states that Retype does not protect against malware running as the same user, a compromised OS, kernel-level keyloggers, screen capture, or an attacker who knows the user's password

### Requirement: Minimal accessibility data use

Retype SHALL read only the accessibility information needed to decide editability and security, and SHALL not retain it.

#### Scenario: Field inspection
- **GIVEN** the focused field exposes accessibility metadata
- **WHEN** Retype checks whether it is editable and secure
- **THEN** it reads only the relevant traits
- **AND** it does not cache field contents
