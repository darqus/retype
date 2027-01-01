## Purpose

Define when Retype automatically rewrites a word typed in the wrong keyboard
layout, how the decision can be cancelled or undone, and how user rules and
exceptions influence it.

> **Status:** Partial. Detection, rules/exceptions, undo, learning suggestions,
> and enable/disable are implemented. Early switching depends on exact layout
> source information and is still deferred in paste-oriented modes.

## ADDED Requirements

### Requirement: Token buffering

Retype SHALL maintain a bounded buffer of the token currently being typed and
SHALL reset it on events that make the previous context invalid.

#### Scenario: Normal typing
- **GIVEN** the buffer is empty
- **WHEN** the user types `ghbdtn`
- **THEN** the buffer contains `ghbdtn`

#### Scenario: Backspace edits the buffer
- **GIVEN** the buffer contains `ghbdtn`
- **WHEN** the user presses Backspace
- **THEN** the buffer contains `ghbdt`

#### Scenario: Word boundary commits the token
- **GIVEN** the buffer contains a token
- **WHEN** the user types Space, Enter, Tab, or punctuation that ends the token
- **THEN** the token is evaluated and the buffer is reset

#### Scenario: Cursor movement resets the buffer
- **GIVEN** the buffer contains a token
- **WHEN** the user presses Left, Right, Home, End, or moves the caret with the mouse
- **THEN** the buffer is reset
- **AND** subsequent characters are treated as a new token

#### Scenario: Focus change resets the buffer
- **GIVEN** the buffer contains a token in one application
- **WHEN** the foreground application or focused field changes
- **THEN** the buffer is reset

#### Scenario: Buffer size is bounded
- **GIVEN** the user keeps typing without a boundary
- **WHEN** the token exceeds the configured maximum length
- **THEN** Retype stops growing the buffer
- **AND** no automatic switch is attempted for that token

### Requirement: Layout pair restriction

Retype SHALL attempt automatic switching only between the layouts of the
configured pair, defaulting to English and Russian.

#### Scenario: Active layout is outside the pair
- **GIVEN** the configured pair is English/Russian and the active layout is German
- **WHEN** the user types a token
- **THEN** no automatic switch is attempted
- **AND** manual conversion remains available

#### Scenario: Pair is configurable
- **GIVEN** the user configures another supported pair
- **WHEN** the user types text in one of those layouts
- **THEN** automatic detection uses that pair

### Requirement: Plausibility-based detection

Retype SHALL decide whether to switch by comparing the plausibility of the
typed token in its language with the plausibility of its converted candidate.

#### Scenario: Implausible original, plausible candidate
- **GIVEN** the active layout is English and the user types `ghbdtn`
- **WHEN** `ghbdtn` is implausible in English and `привет` is plausible in Russian
- **THEN** Retype switches the layout to Russian and replaces the token with `привет`

#### Scenario: Reverse direction
- **GIVEN** the active layout is Russian and the user types `руддщ`
- **WHEN** `руддщ` is implausible in Russian and `hello` is plausible in English
- **THEN** Retype switches the layout to English and replaces the token with `hello`

#### Scenario: Correctly typed text is left alone
- **GIVEN** the active layout is Russian and the user types `привет`
- **WHEN** `привет` is plausible in Russian
- **THEN** no switch occurs

#### Scenario: Both forms are plausible
- **GIVEN** a token whose original and converted forms are both plausible
- **WHEN** the token is evaluated
- **THEN** no switch occurs

#### Scenario: Neither form is plausible
- **GIVEN** a token whose original and converted forms are both implausible
- **WHEN** the token is evaluated
- **THEN** no switch occurs

### Requirement: Early and deferred decisions

Retype SHALL switch before the end of a word only when the evidence is strong,
and otherwise SHALL wait for a word boundary.

#### Scenario: Strong evidence early
- **GIVEN** the user has typed a prefix that is impossible in the active language
- **AND** its converted form is a plausible word prefix
- **WHEN** the prefix reaches the configured minimum length
- **THEN** Retype may switch immediately

#### Scenario: Weak evidence waits
- **GIVEN** a short prefix that is plausible in both languages
- **WHEN** no word boundary has been typed
- **THEN** Retype does not switch yet
- **AND** it re-evaluates when more characters arrive or the token ends

#### Scenario: Minimum length
- **GIVEN** a one-character token
- **WHEN** it is evaluated
- **THEN** no automatic switch occurs

### Requirement: Conservative token shapes

Retype SHALL NOT automatically switch tokens that look like credentials,
addresses, or identifiers rather than natural-language words.

#### Scenario: Password-like token
- **GIVEN** the token `Passw0rd!`
- **WHEN** it is evaluated
- **THEN** no automatic switch occurs

#### Scenario: URL
- **GIVEN** the token `https://example.com`
- **WHEN** it is evaluated
- **THEN** no automatic switch occurs

#### Scenario: E-mail address
- **GIVEN** the token `user@example.com`
- **WHEN** it is evaluated
- **THEN** no automatic switch occurs

#### Scenario: Code identifier
- **GIVEN** a token containing digits, underscores, or mixed scripts
- **WHEN** it is evaluated
- **THEN** no automatic switch occurs

### Requirement: Case and surrounding text preservation

Retype SHALL replace only the letter content of the token and SHALL preserve
the original case pattern and any surrounding punctuation or whitespace.

#### Scenario: Capitalized token
- **GIVEN** the user types `Ghbdtn` at the start of a sentence
- **WHEN** it is auto-switched
- **THEN** the replacement is `Привет`

#### Scenario: Trailing punctuation
- **GIVEN** the user types `ghbdtn,`
- **WHEN** it is auto-switched
- **THEN** the replacement is `привет,`

#### Scenario: Leading command key
- **GIVEN** the user types `.ьщв` on the Russian layout
- **WHEN** it is switched to English
- **THEN** the replacement is `/mod`
- **AND** a trailing `.` stays a period

### Requirement: Switch execution order

Retype SHALL verify that the target layout can be activated before rewriting
text, and SHALL NOT delete text if the layout switch fails.

#### Scenario: Layout switch succeeds
- **GIVEN** a token is eligible for switching
- **WHEN** the target layout is activated successfully
- **THEN** Retype replaces the token with the converted text

#### Scenario: Layout switch fails
- **GIVEN** a token is eligible for switching
- **WHEN** the OS rejects or ignores the layout change
- **THEN** Retype leaves the text unchanged
- **AND** Retype reports the failure without retrying indefinitely

### Requirement: No repeated switching of the same token

Retype SHALL evaluate each token at most once per switch decision and SHALL
NOT oscillate between layouts.

#### Scenario: Converted token is buffered
- **GIVEN** a token was auto-switched from `ghbdtn` to `привет`
- **WHEN** the buffer is updated
- **THEN** it contains `привет`
- **AND** the converted form is marked as already decided
- **AND** no second switch back to `ghbdtn` occurs

### Requirement: Cancel and undo

Retype SHALL let the user cancel a pending switch or undo the last automatic
switch.

#### Scenario: Undo hotkey after switch
- **GIVEN** Retype just switched `ghbdtn` to `привет`
- **WHEN** the user presses the undo hotkey
- **THEN** the text becomes `ghbdtn` again
- **AND** the layout returns to English

#### Scenario: Arrow key cancel
- **GIVEN** Retype is about to commit a switch
- **WHEN** the user presses an arrow key
- **THEN** the pending switch is cancelled
- **AND** the token is not switched again until it is edited

#### Scenario: Undo is bounded
- **GIVEN** the last switch happened before another edit or a focus change
- **WHEN** the user presses the undo hotkey
- **THEN** Retype does not undo unrelated text

### Requirement: Rules and exceptions

Retype SHALL support user-defined rules that allow, forbid, or force switching
for a pattern, and SHALL apply them before the language model.

#### Scenario: Exact rule forbids switching
- **GIVEN** a rule with pattern `внж`, match mode exact, action "do not convert"
- **WHEN** the user types `внж`
- **THEN** no automatic switch occurs

#### Scenario: Prefix rule allows switching
- **GIVEN** a rule with pattern `ь`, match mode prefix, action "convert"
- **WHEN** the user types `ьщь`
- **THEN** Retype switches it to `mom`

#### Scenario: Contains rule
- **GIVEN** a rule with pattern `:` and action "do not convert"
- **WHEN** the user types `Логин:`
- **THEN** `Логин:` is not converted

#### Scenario: Case-sensitive rule
- **GIVEN** a case-sensitive rule for `Ы` with action "do not convert"
- **WHEN** the user types `Ын-джон`
- **THEN** it is not converted
- **AND** a lowercase `ы` token is unaffected by that rule

#### Scenario: Exception overrides a broader rule
- **GIVEN** a prefix rule that forbids converting words starting with `Ы`
- **AND** an exact exception for `Ышьщт` that allows conversion
- **WHEN** the user types `Ышьщт`
- **THEN** it is converted to `Simon`
- **AND** `Ын-джон` remains unconverted

#### Scenario: Precedence
- **GIVEN** multiple rules match one token
- **WHEN** Retype selects a rule
- **THEN** exact match wins over prefix, and prefix wins over contains
- **AND** a case-sensitive rule wins over a case-insensitive rule with the same pattern
- **AND** a user exception wins over a user rule

### Requirement: Learning suggestions

Retype SHALL offer to create a rule when the user repeatedly undoes the same
automatic switch.

#### Scenario: Repeated undo triggers a suggestion
- **GIVEN** the learning suggestion is enabled
- **WHEN** the user undoes the automatic switch of the same token the configured number of times
- **THEN** Retype offers to add a rule for that token
- **AND** no rule is created without user confirmation

### Requirement: Global enable and disable

Retype SHALL allow automatic switching to be toggled without disabling the
rest of the application.

#### Scenario: Toggle by hotkey
- **GIVEN** automatic switching is enabled
- **WHEN** the user presses the toggle hotkey
- **THEN** automatic switching is disabled
- **AND** the tray indicator shows the disabled state
- **AND** manual conversion and other features still work

#### Scenario: Toggle persists
- **GIVEN** the user disabled automatic switching
- **WHEN** Retype restarts
- **THEN** automatic switching remains disabled until the user enables it

### Requirement: Deterministic evaluation

Retype SHALL produce the same decision for the same token, layout, settings,
and model data.

#### Scenario: Repeated evaluation
- **GIVEN** the same input and configuration
- **WHEN** the token is evaluated multiple times
- **THEN** the decision is identical each time
