## Purpose

Define the minimum behavior of Retype: fix a word typed in the wrong layout,
never touch sensitive text, stay out of the user's way, and remain fast and
recoverable on every supported desktop.

> **Status:** The MVP core and the Linux/X11 agent are implemented. Windows and macOS are compile-checked. Dictionary-backed detection and typo autocorrection are implemented; other P1/P2 features are not.

## ADDED Requirements

### Requirement: Layout conversion

Retype SHALL convert letters between the configured layout pair while
preserving case, and SHALL preserve whitespace and punctuation in text mode.

#### Scenario: English to Russian
- **GIVEN** the English and Russian layouts are active
- **WHEN** `ghbdtn` is converted
- **THEN** the result is `привет`
- **AND** `Ghbdtn` becomes `Привет`

#### Scenario: Prose punctuation
- **GIVEN** the text `Ghbdtn, vbh!`
- **WHEN** it is converted in text mode
- **THEN** the result is `Привет, мир!`

### Requirement: Token buffering

Retype SHALL buffer the token being typed, SHALL reset the buffer on cursor movement or focus change, and SHALL bound its size.

#### Scenario: Word boundary
- **GIVEN** the buffer contains `ghbdtn`
- **WHEN** the user types a space
- **THEN** the token is evaluated
- **AND** the buffer is reset

#### Scenario: Backspace
- **GIVEN** the buffer contains `ghbdtn`
- **WHEN** the user presses Backspace
- **THEN** the buffer contains `ghbdt`

#### Scenario: Bounded buffer
- **GIVEN** a token longer than the configured maximum
- **WHEN** the user keeps typing
- **THEN** no automatic switch is attempted for that token

### Requirement: Automatic switching

Retype SHALL switch the layout only when the typed token is implausible in the active language and its converted candidate is plausible, by a configured margin.

#### Scenario: Wrong layout
- **GIVEN** the English layout is active and the user types `ghbdtn`
- **WHEN** the token is evaluated
- **THEN** the layout becomes Russian
- **AND** the token becomes `привет`

#### Scenario: Correct text
- **GIVEN** the Russian layout is active and the user types `привет`
- **WHEN** the token is evaluated
- **THEN** no switch occurs

#### Scenario: Ambiguous text
- **GIVEN** a token that is plausible in both languages
- **WHEN** it is evaluated
- **THEN** no switch occurs

#### Scenario: Early decision
- **GIVEN** a prefix that is impossible in the active language and plausible after conversion
- **WHEN** the evidence exceeds the early-decision threshold
- **THEN** Retype may switch before the word ends
- **AND** otherwise it waits for a word boundary

### Requirement: Conservative token handling

Retype SHALL NOT automatically switch tokens that look like credentials, addresses, or identifiers.

#### Scenario: Password-like token
- **GIVEN** the token `Passw0rd!`
- **WHEN** it is evaluated
- **THEN** no switch occurs

#### Scenario: URL or e-mail
- **GIVEN** `https://example.com` or `user@example.com`
- **WHEN** it is evaluated
- **THEN** no switch occurs

#### Scenario: Mixed script or digits
- **GIVEN** a token containing digits, internal symbols, or mixed Cyrillic and Latin letters
- **WHEN** it is evaluated
- **THEN** no switch occurs

### Requirement: Safe replacement

Retype SHALL replace text only after verifying the target is editable and the target layout can be activated, and SHALL bound the operation in time.

#### Scenario: Successful replacement
- **GIVEN** an editable field contains `ghbdtn`
- **WHEN** the switch is executed
- **THEN** the layout is activated first
- **AND** one Backspace per grapheme cluster is sent
- **AND** `привет` is typed

#### Scenario: Layout activation fails
- **GIVEN** the OS refuses the layout change
- **WHEN** the switch is attempted
- **THEN** no text is deleted
- **AND** the failure is reported

#### Scenario: No feedback loop
- **GIVEN** Retype injects the replacement
- **WHEN** its own key events are observed
- **THEN** they are discarded
- **AND** the token is not analyzed again

#### Scenario: Timeout
- **GIVEN** the input queue stops responding
- **WHEN** the transaction timeout expires
- **THEN** Retype abandons the transaction
- **AND** does not block the keyboard hook

### Requirement: Undo and cancel

Retype SHALL let the user cancel a pending switch or undo the last automatic switch.

#### Scenario: Undo
- **GIVEN** `ghbdtn` was just switched to `привет`
- **WHEN** the user presses the undo hotkey
- **THEN** the text and layout return to `ghbdtn`

#### Scenario: Arrow key
- **GIVEN** a switch is pending
- **WHEN** the user presses an arrow key
- **THEN** the pending switch is cancelled

### Requirement: Rules and exceptions

Retype SHALL apply user rules before the language model, with exact matches winning over prefixes and prefixes over substrings.

#### Scenario: Forbid conversion
- **GIVEN** an exact rule for `внж` that forbids conversion
- **WHEN** the user types `внж`
- **THEN** no switch occurs

#### Scenario: Exception wins
- **GIVEN** a broad prefix rule that forbids words starting with `Ы`
- **AND** an exact exception that allows `Ышьщт`
- **WHEN** the user types `Ышьщт`
- **THEN** it is converted
- **AND** `Ын-джон` is not

### Requirement: Per-application exclusions

Retype SHALL support exclusions by executable, window title, and folder, and SHALL disable automatic features in excluded applications.

#### Scenario: Excluded application
- **GIVEN** an application is excluded
- **WHEN** it is focused
- **THEN** automatic switching and auto-correction are disabled there
- **AND** manual hotkeys still work unless hard exclusion is enabled

### Requirement: Secure input protection

Retype SHALL NOT capture, convert, or store text while secure input is active.

#### Scenario: Password field
- **GIVEN** the focused field is a password field or the OS reports secure input
- **WHEN** the user types
- **THEN** no text is buffered, converted, or stored
- **AND** the indicator shows the secure state

### Requirement: Manual conversion and hotkeys

Retype SHALL convert the selection if one exists, otherwise the last word, on a
configurable global hotkey. The layout conversion is forced: it does not depend
on the plausibility detector and works while automatic switching is disabled.

#### Scenario: Manual conversion
- **GIVEN** the selected text `Ghbdtn`
- **WHEN** the user presses the conversion hotkey
- **THEN** the selection becomes `Привет`

#### Scenario: Forced conversion ignores plausibility
- **GIVEN** the selected text `hello` and the active layout is English
- **WHEN** the user presses `Shift+Break`
- **THEN** the selection becomes `руддщ`
- **AND** the detector is not consulted

#### Scenario: Opposite direction when the active layout does not apply
- **GIVEN** the selected text `привет` and the active layout is English
- **WHEN** the user presses `Shift+Break`
- **THEN** the selection becomes `ghbdtn`

#### Scenario: Clipboard is restored
- **GIVEN** the clipboard contains unrelated text
- **WHEN** a selection conversion finishes
- **THEN** the previous clipboard content is restored

#### Scenario: Secure input
- **GIVEN** secure input is active
- **WHEN** the conversion hotkey is pressed
- **THEN** nothing is copied, converted, or pasted

#### Scenario: Toggle automatic switching
- **GIVEN** automatic switching is enabled
- **WHEN** the user presses the toggle hotkey
- **THEN** it is disabled
- **AND** manual conversion still works

### Requirement: Indicator and settings

Retype SHALL show the active layout in the tray, SHALL indicate when automatic switching is disabled, and SHALL persist settings across restarts.

#### Scenario: Indicator state
- **GIVEN** automatic switching is disabled
- **THEN** the tray indicator is dimmed
- **AND** it still shows the active layout

#### Scenario: Persistence
- **GIVEN** the user changes a setting
- **WHEN** Retype restarts
- **THEN** the setting is restored

### Requirement: Performance and reliability

Retype SHALL keep the keyboard hook within budget, SHALL use bounded memory, and SHALL NOT lose user keystrokes.

#### Scenario: Hook latency
- **GIVEN** a reference machine
- **WHEN** a key event is processed
- **THEN** the hook returns within 5 ms at the 99th percentile
- **AND** never exceeds 10 ms

#### Scenario: Input during replacement
- **GIVEN** a replacement is in progress
- **WHEN** the user types
- **THEN** the keys are queued in order
- **AND** replayed after the replacement

#### Scenario: Idle cost
- **GIVEN** no input
- **THEN** CPU usage stays below 0.5% on a four-core machine

### Requirement: Platform behavior

Retype SHALL support Windows 10/11, macOS 12+, and Linux, and SHALL state clearly when a platform cannot provide a feature.

#### Scenario: Wayland limitation
- **GIVEN** a Wayland session without input access
- **WHEN** Retype starts
- **THEN** it reports the unavailable features
- **AND** it never claims a switch that did not happen

#### Scenario: Single instance
- **GIVEN** Retype is already running
- **WHEN** it is launched again
- **THEN** the existing instance handles the request
- **AND** no second keyboard hook is installed

### Requirement: Privacy

Retype SHALL NOT use the network by default, SHALL NOT send telemetry, and SHALL NOT write typed text to logs.

#### Scenario: Fresh install
- **GIVEN** default settings
- **WHEN** Retype runs
- **THEN** it makes no network requests

#### Scenario: Diagnostics
- **GIVEN** debug logging is enabled
- **WHEN** the user types
- **THEN** logs contain event categories and timings only
- **AND** no typed text
