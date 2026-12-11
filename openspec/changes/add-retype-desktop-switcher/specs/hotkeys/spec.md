## Purpose

Define the global hotkey system: default actions, customization, conflict
handling, short-press layout switching, and suppression in sensitive contexts.

> **Status:** Partial. Toggle, undo, manual conversion, configurable chords,
> short-press switching, and left/right Shift directional switching have
> shared or Linux implementations. Settings UI and complete cross-platform
> runtime verification are not complete.

## ADDED Requirements

### Requirement: Global hotkey registration

Retype SHALL register its configured hotkeys globally so they work while any application is focused, where the platform permits it.

#### Scenario: Hotkey in another application
- **GIVEN** a text editor is focused
- **WHEN** the user presses the convert-selection hotkey
- **THEN** Retype receives the action
- **AND** the editor receives no unconsumed key event for that chord

#### Scenario: Registration failure
- **GIVEN** another application already owns a configured chord
- **WHEN** Retype tries to register it
- **THEN** registration fails for that action only
- **AND** Retype reports the conflict and keeps the other hotkeys working

### Requirement: Default binding table

Retype SHALL ship with a documented default binding for every primary action, using `Super` to mean the Windows key on Windows and Linux and Command on macOS.

| Action | Default |
| --- | --- |
| Convert selection or last word | `Shift+Break` (fallback `Shift+Super+X`) |
| Invert case of selection | `Alt+Break` (fallback `Alt+Super+X`) |
| Transliterate selection | `Alt+ScrollLock` (fallback `Alt+Super+T`) |
| Undo last conversion | `Break` (fallback `Super+Z` when no text field owns it) |
| Toggle automatic switching | `Ctrl+Super+Alt+K` |
| Open settings | `Ctrl+Super+Alt+P` |
| Convert clipboard | `Ctrl+Super+Alt+X` |
| Clipboard history | `Ctrl+Super+Alt+H` |
| Save selection to diary | `Ctrl+Super+Alt+C` |
| Open diary | `Ctrl+Super+Alt+D` |
| Paste as plain text | `Ctrl+Alt+V` (`Cmd+Option+V` on macOS) |
| Search selected text | `Super+S` (fallback `Ctrl+Super+S` on macOS) |

#### Scenario: Defaults are visible
- **GIVEN** a fresh installation
- **WHEN** the user opens the hotkey settings
- **THEN** every action and its effective default chord is listed
- **AND** platform fallbacks are shown for keys the keyboard lacks

#### Scenario: Reserved chord avoids AltGr
- **GIVEN** a layout where `AltGr` is reported as `Ctrl+Alt`
- **WHEN** the user types an `AltGr` character
- **THEN** no Retype action bound to the `Ctrl+Super+Alt` chord fires

### Requirement: Hotkey customization

Retype SHALL let the user assign a new chord to any action or clear it to disable the action.

#### Scenario: Assign a chord
- **GIVEN** the hotkey settings are open
- **WHEN** the user assigns `Ctrl+Shift+F9` to conversion
- **THEN** the new chord is saved and used immediately

#### Scenario: Clear a chord
- **GIVEN** an action has a chord
- **WHEN** the user clears it
- **THEN** the action has no global hotkey
- **AND** the action remains reachable from the tray menu

#### Scenario: Invalid chord
- **GIVEN** the user presses only a modifier key
- **WHEN** they try to save it
- **THEN** the assignment is rejected with an explanation

### Requirement: Short-press layout switching

Retype SHALL optionally switch the layout when a configured modifier key is pressed and released quickly without another key being pressed in between.

#### Scenario: Short press switches
- **GIVEN** short-press switching is enabled for `Ctrl`
- **WHEN** the user taps and releases `Ctrl` within the configured threshold
- **THEN** the layout switches to the other layout of the pair

#### Scenario: Long press or chord does not switch
- **GIVEN** the same setting
- **WHEN** the user holds `Ctrl` longer than the threshold or presses `Ctrl+C`
- **THEN** no layout switch occurs
- **AND** the normal modifier behavior is preserved

#### Scenario: Caps Lock exception
- **GIVEN** `Caps Lock` is configured as the switch key
- **WHEN** the user presses it
- **THEN** the layout switches
- **AND** the Caps Lock state is handled as configured

### Requirement: Supplementary directional switching

Retype SHALL optionally map the left and right variants of `Shift` to the two layouts of the pair.

#### Scenario: Left Shift selects Russian
- **GIVEN** the supplementary mapping is enabled
- **AND** the pair is English/Russian
- **WHEN** the user presses left `Shift` alone
- **THEN** the layout becomes Russian

#### Scenario: Right Shift selects English
- **GIVEN** the same configuration
- **WHEN** the user presses right `Shift` alone
- **THEN** the layout becomes English

#### Scenario: Only the configured pair
- **GIVEN** more than two layouts are installed
- **WHEN** supplementary switching is used
- **THEN** it switches only between the two configured layouts

### Requirement: Hotkey suppression in sensitive contexts

Retype SHALL NOT act on hotkeys while secure input is active or while a hard-excluded application is focused.

#### Scenario: Secure input
- **GIVEN** a password prompt has secure input active
- **WHEN** the user presses a Retype hotkey
- **THEN** Retype performs no conversion or storage

#### Scenario: Hard exclusion
- **GIVEN** a hard-excluded application is focused
- **WHEN** the user presses a Retype hotkey
- **THEN** Retype performs no action

### Requirement: Independence from automatic switching

Retype SHALL keep configurable hotkeys working when automatic switching is disabled, unless the user chooses to ignore hotkeys in that state.

#### Scenario: Auto-switch off
- **GIVEN** automatic switching is disabled
- **WHEN** the user presses the convert hotkey
- **THEN** the selected text or last word is still converted

#### Scenario: Ignore hotkeys when auto-switch is off
- **GIVEN** the user enabled "ignore hotkeys when auto-switch is inactive"
- **WHEN** automatic switching is disabled
- **THEN** hotkey actions are suppressed
- **AND** this is useful in games and other exclusive contexts

### Requirement: Hotkey feedback

Retype SHALL give immediate feedback when a hotkey action cannot be performed.

#### Scenario: Unavailable action
- **GIVEN** no selection and no buffered word
- **WHEN** the user presses the convert hotkey
- **THEN** Retype shows a brief non-blocking message
- **AND** no key event is injected
