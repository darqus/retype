## Purpose

Define the supported operating systems, the platform capability matrix, how
Retype behaves when a platform cannot provide a feature, and the application
lifecycle shared by all platforms.

> **Status:** Partial. Linux/X11 is the runtime-verified reference
> implementation; Windows and macOS backends are implemented and
> cross-compiled; the privileged Wayland backend is experimental. Real-machine
> runtime tests on Windows and macOS are pending.

## ADDED Requirements

### Requirement: Supported platform matrix

Retype SHALL support Windows 10/11, macOS 12+, and Linux, with the capability
levels documented below.

| Capability | Windows | macOS | Linux X11 | Linux Wayland |
| --- | --- | --- | --- | --- |
| Automatic switching | Full | Full with permissions | Full | Limited |
| Manual conversion | Full | Full with permissions | Full | Limited |
| Layout control | Full | Full | Full | Compositor-dependent |
| Per-application exclusions | Full | Full | Full | Partial |
| Tray indicator | Full | Full | Full | Full |
| Floating indicator | Full | Full | Full | Full |
| Global hotkeys | Full | Full | Full | Limited |
| Clipboard access | Full | Full | Full | Full |
| Secure-input detection | Full | Full | Partial | Partial |
| Autostart | Full | Full | Full | Full |

#### Scenario: Unsupported capability
- **GIVEN** a platform cannot provide a capability
- **WHEN** Retype starts
- **THEN** the capability is reported as unavailable
- **AND** dependent features are disabled
- **AND** unrelated features keep working

### Requirement: Windows backend behavior

On Windows, Retype SHALL capture and inject keyboard input through the supported OS interfaces and SHALL handle elevated targets explicitly.

#### Scenario: Normal application
- **GIVEN** a normal-integrity application is focused
- **WHEN** the user types
- **THEN** Retype receives key events
- **AND** it can replace text

#### Scenario: Hook installation failure
- **GIVEN** the OS refuses to install the keyboard hook
- **WHEN** Retype starts
- **THEN** it reports the failure
- **AND** it keeps the tray and settings available
- **AND** it does not claim that automatic switching works

#### Scenario: Session lock
- **GIVEN** the Windows session is locked
- **WHEN** lock events arrive
- **THEN** Retype clears the token buffer
- **AND** it does not capture input on the lock screen
- **AND** it resumes after unlock

### Requirement: macOS backend behavior

On macOS, Retype SHALL operate only with the required Accessibility and Input Monitoring permissions and SHALL handle secure input.

#### Scenario: Permissions granted
- **GIVEN** both permissions are granted
- **WHEN** the user types in a normal application
- **THEN** Retype captures and replaces text

#### Scenario: Event tap disabled by timeout
- **GIVEN** the event tap is disabled by the system
- **WHEN** Retype detects it
- **THEN** it attempts to re-enable the tap
- **AND** it reports the problem if re-enabling fails

#### Scenario: Secure input
- **GIVEN** secure input is enabled by any application
- **WHEN** the user types
- **THEN** Retype suspends capture and storage

#### Scenario: Menu bar
- **GIVEN** Retype is running
- **THEN** its indicator is present in the menu bar
- **AND** closing all windows does not terminate it

### Requirement: Linux X11 backend behavior

On Linux with X11, Retype SHALL capture and inject input through the X11 interfaces and SHALL control the XKB layout group.

#### Scenario: Normal application
- **GIVEN** an X11 session
- **WHEN** the user types in an application
- **THEN** Retype captures and replaces text

#### Scenario: Layout group unavailable
- **GIVEN** the X server does not expose the expected layout group
- **WHEN** a switch is attempted
- **THEN** Retype leaves the text unchanged
- **AND** it reports that layout control is unavailable

### Requirement: Linux Wayland behavior

On Linux with Wayland, Retype SHALL detect the compositor capabilities and SHALL offer only the modes it can actually support.

#### Scenario: Privileged input backend
- **GIVEN** the user granted access to input devices and uinput
- **WHEN** Retype starts
- **THEN** it may use the privileged backend
- **AND** the UI explains the access being used

#### Scenario: Portal shortcuts only
- **GIVEN** the compositor exposes global shortcuts through a portal
- **WHEN** Retype starts
- **THEN** hotkey actions may work
- **AND** automatic switching is reported as unavailable if capture is not possible

#### Scenario: Degraded mode
- **GIVEN** neither capture nor injection is permitted
- **WHEN** Retype starts
- **THEN** it shows the indicator and settings
- **AND** it clearly states which features are unavailable
- **AND** it never silently discards typed text

#### Scenario: No false success
- **GIVEN** a Wayland session
- **WHEN** the user types text that would be switched on another platform
- **THEN** Retype does not claim a switch happened unless it actually did

### Requirement: Single instance

Retype SHALL run as a single instance per user session.

#### Scenario: Second launch
- **GIVEN** Retype is already running
- **WHEN** the user launches it again
- **THEN** the existing instance handles the request
- **AND** it opens the requested window (for example, settings)
- **AND** no second keyboard hook is installed

#### Scenario: Stale instance file
- **GIVEN** a stale lock or socket from a crashed process
- **WHEN** Retype starts
- **THEN** it detects the stale state
- **AND** it starts normally without a manual cleanup step

### Requirement: Command-line interface

Retype SHALL provide a small CLI for lifecycle and diagnostics.

#### Scenario: Commands
- **WHEN** the user runs `retype`
- **THEN** the tray application starts
- **WHEN** the user runs `retype --settings`
- **THEN** the settings window opens in the running instance or starts it
- **WHEN** the user runs `retype --diagnose`
- **THEN** Retype prints the platform, display server, available backends, permissions, and enabled features
- **AND** it prints no typed text or secrets
- **WHEN** the user runs `retype --version`
- **THEN** the version and build target are printed
- **WHEN** the user runs `retype --quit`
- **THEN** the running instance exits cleanly

#### Scenario: Unknown argument
- **WHEN** the user passes an unknown flag
- **THEN** the CLI prints usage and exits non-zero

### Requirement: Clean shutdown

Retype SHALL remove hooks, hotkeys, tray icons, and temporary state when exiting.

#### Scenario: Exit from menu
- **GIVEN** Retype is running
- **WHEN** the user selects Exit
- **THEN** the keyboard hook is removed
- **AND** the tray icon disappears
- **AND** pending data writes complete or are safely abandoned

#### Scenario: SIGTERM on Unix
- **GIVEN** Retype is running on Linux or macOS
- **WHEN** it receives SIGTERM
- **THEN** it shuts down cleanly within the configured timeout

### Requirement: Upgrade and update behavior

Retype SHALL check for updates only when the user enables it and SHALL NOT install an update silently.

#### Scenario: Update check disabled
- **GIVEN** update checks are disabled
- **WHEN** the application runs
- **THEN** it makes no network request

#### Scenario: Update available
- **GIVEN** update checks are enabled
- **WHEN** a newer signed version is found
- **THEN** the user is informed
- **AND** installation requires explicit consent

#### Scenario: Offline
- **GIVEN** no network connection
- **WHEN** Retype checks for updates
- **THEN** it fails quietly without affecting typing features

### Requirement: Packaging per platform

Retype SHALL be distributed in a standard installable form for each supported platform.

#### Scenario: Windows package
- **THEN** a signed installer is provided
- **AND** it supports per-user installation without administrator rights

#### Scenario: macOS package
- **THEN** a signed and notarized application bundle is provided
- **AND** it explains the required permissions on first run

#### Scenario: Linux packages
- **THEN** packages for common distributions are provided
- **AND** a sandboxed package documents any portal or device-access limitations
