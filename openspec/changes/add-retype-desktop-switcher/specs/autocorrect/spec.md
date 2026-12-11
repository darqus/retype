## Purpose

Define auto-correction: user-defined snippets that expand while typing, and
common typo fixes for duplicated capitals, accidental Caps Lock, and
abbreviations.

> **Status:** Partial. Edit-distance correction, snippets, cursor markers,
> cross-layout snippet matching, duplicated-capital repair, and Caps Lock
> repair are implemented in the core/Linux agent. Management UI and
> abbreviation correction remain incomplete.

## ADDED Requirements

### Requirement: Snippet matching

Retype SHALL match typed text against user-defined snippets and SHALL expand a snippet only on an exact token match.

#### Scenario: Exact match
- **GIVEN** a snippet `снп` → `С наилучшими пожеланиями`
- **WHEN** the user types `снп` and a trigger
- **THEN** the abbreviation is replaced with the full phrase

#### Scenario: Partial match is not expanded
- **GIVEN** the same snippet
- **WHEN** the user types `снпп` and a trigger
- **THEN** no expansion occurs

#### Scenario: Snippet with spaces
- **GIVEN** a snippet whose trigger contains spaces
- **WHEN** the user types it exactly
- **THEN** the snippet is eligible for expansion

### Requirement: Expansion triggers

Retype SHALL expand snippets on the configured trigger: Space, Enter, Tab, or a custom hotkey.

#### Scenario: Space trigger
- **GIVEN** the trigger is Space
- **WHEN** the user types a matching abbreviation followed by Space
- **THEN** the abbreviation is replaced
- **AND** a single space follows the replacement

#### Scenario: Enter trigger
- **GIVEN** the trigger is Enter
- **WHEN** the user types a matching abbreviation followed by Enter
- **THEN** the abbreviation is replaced
- **AND** a newline is inserted once

#### Scenario: Hotkey trigger
- **GIVEN** the trigger is a custom hotkey
- **WHEN** the user presses it after a matching abbreviation
- **THEN** the abbreviation is replaced
- **AND** no additional character is inserted

#### Scenario: No trigger
- **GIVEN** a matching abbreviation
- **WHEN** the user types another ordinary character instead of a trigger
- **THEN** no expansion occurs
- **AND** the text remains as typed

### Requirement: Cursor position in expansion

Retype SHALL support a cursor marker in the replacement text so the caret can be placed inside the expanded phrase.

#### Scenario: Remember cursor position
- **GIVEN** a snippet `подп` → `С уважением, |Отдел продаж`
- **WHEN** the snippet expands
- **THEN** the caret is placed where the marker was
- **AND** the marker itself is not typed

### Requirement: Case handling in snippets

Retype SHALL preserve a leading capital in the typed abbreviation when configured.

#### Scenario: Capitalized abbreviation
- **GIVEN** a snippet `дд` → `добрый день`
- **AND** the user types `Дд`
- **WHEN** the snippet expands
- **THEN** the result is `Добрый день`

#### Scenario: Case-sensitive matching
- **GIVEN** a snippet marked case-sensitive
- **WHEN** the user types it with different case
- **THEN** no expansion occurs

### Requirement: Cross-layout snippet matching

Retype SHALL optionally match snippets typed in the other layout of the pair.

#### Scenario: Typed in the wrong layout
- **GIVEN** the option "replace when typed in another layout" is enabled
- **AND** a snippet trigger is `дд`
- **WHEN** the user types the physical keys for `дд` while the English layout is active
- **THEN** the snippet is recognized and expanded

#### Scenario: Option disabled
- **GIVEN** the same snippet
- **WHEN** the option is disabled and the user types in the English layout
- **THEN** no expansion occurs

### Requirement: Duplicated capital correction

Retype SHALL optionally fix a word that begins with two capitals, except for known exceptions.

#### Scenario: Two capitals at the start
- **GIVEN** the option is enabled
- **WHEN** the user types `ПРивет`
- **THEN** it is corrected to `Привет`

#### Scenario: Known abbreviation is preserved
- **GIVEN** the word `СПб` or `МГц`
- **WHEN** the correction runs
- **THEN** it is not changed

#### Scenario: Other layout
- **GIVEN** the option is enabled
- **WHEN** the two leading capitals were produced in the other layout
- **THEN** the correction also applies after layout conversion

### Requirement: Accidental Caps Lock correction

Retype SHALL optionally fix a word typed with Caps Lock on when it has a lowercase first letter and uppercase remaining letters.

#### Scenario: Caps Lock mistake
- **GIVEN** Caps Lock was on
- **WHEN** the user types `пРИВЕТ`
- **THEN** it is corrected to `Привет`

#### Scenario: Intentional casing is preserved
- **GIVEN** the word `iPhone`
- **WHEN** the correction runs
- **THEN** it is not changed

### Requirement: Abbreviation correction

Retype SHALL optionally correct abbreviations that are implausible in the active language, unless the user disabled the option or added a rule.

#### Scenario: Abbreviation corrected
- **GIVEN** abbreviation correction is enabled
- **WHEN** the user types a known abbreviation that is implausible in the active language
- **THEN** it is corrected according to the language model

#### Scenario: User disables it
- **GIVEN** abbreviation correction is disabled
- **WHEN** the same abbreviation is typed
- **THEN** no correction occurs

#### Scenario: Rule protects an abbreviation
- **GIVEN** a rule that forbids converting `внж`
- **WHEN** `внж` is typed
- **THEN** no abbreviation correction changes it

### Requirement: Precedence with automatic layout switching

Retype SHALL apply explicit rules and exceptions first, then snippet expansion, then typo corrections, then automatic layout switching.

#### Scenario: Snippet wins over layout switch
- **GIVEN** a snippet matches the typed token
- **WHEN** the token is finalized
- **THEN** the snippet is expanded
- **AND** automatic layout switching is not applied to that token

#### Scenario: Typo correction wins over layout switch
- **GIVEN** a token matches a typo correction
- **WHEN** it is finalized
- **THEN** the typo correction is applied
- **AND** no layout switch is attempted for the corrected form

### Requirement: Undo auto-correction

Retype SHALL let the user undo the most recent auto-correction while it is still the last action.

#### Scenario: Undo
- **GIVEN** a snippet was just expanded
- **WHEN** the user presses the undo hotkey
- **THEN** the original abbreviation is restored
- **AND** the expansion is not re-applied until the text is edited again

#### Scenario: Undo window expired
- **GIVEN** the user moved the caret or focused another field after expansion
- **WHEN** the user presses the undo hotkey
- **THEN** unrelated text is not modified

### Requirement: Snippet management

Retype SHALL let the user add, edit, delete, enable, and disable snippets from the settings UI.

#### Scenario: Add a snippet
- **GIVEN** the snippet list is open
- **WHEN** the user adds `макр` → `макроэкономика`
- **THEN** it is available immediately

#### Scenario: Reject invalid snippet
- **GIVEN** the user enters an empty trigger or an empty replacement
- **WHEN** they save
- **THEN** the snippet is rejected with a validation message

#### Scenario: No recursive expansion
- **GIVEN** a snippet whose replacement contains its own trigger
- **WHEN** it expands
- **THEN** the replacement is inserted literally
- **AND** it is not expanded again in the same action
