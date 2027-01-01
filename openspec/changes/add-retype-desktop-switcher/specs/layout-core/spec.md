## Purpose

Define how Retype models keyboard layouts and converts text between them,
including the text tools that operate on selected text: case inversion,
transliteration, and number-to-words.

> **Status:** Partial. Layout conversion, case preservation, transliteration,
> case inversion, number-to-words, and CLI text commands are implemented.
> Dedicated hotkeys and complete shell/UI integration remain incomplete.

## ADDED Requirements

### Requirement: Data-driven layout registry

Retype SHALL load keyboard layouts from data files that map physical keys and
modifier levels to characters, and SHALL ship at least English (QWERTY) and
Russian (ЙЦУКЕН) definitions.

#### Scenario: Converting with the default pair
- **GIVEN** the English and Russian layouts are loaded
- **WHEN** the user converts the text `ghbdtn`
- **THEN** the result is `привет`

#### Scenario: Adding a layout without recompiling
- **GIVEN** a valid layout definition file for another Latin layout
- **WHEN** the user places it in the layouts directory and restarts Retype
- **THEN** the layout appears in the settings layout list
- **AND** conversion to and from it uses the same conversion engine

#### Scenario: Invalid layout definition
- **GIVEN** a layout file with a malformed key mapping
- **WHEN** Retype loads it
- **THEN** the layout is rejected with an error naming the file and entry
- **AND** the built-in layouts remain available

### Requirement: Conversion modes

Retype SHALL provide a text mode and a strict mode for layout conversion, with
text mode as the default for manual conversion.

#### Scenario: Text mode preserves prose punctuation
- **GIVEN** the text `Ghbdtn, vbh!`
- **WHEN** the user converts it from English to Russian in text mode
- **THEN** the result is `Привет, мир!`
- **AND** the comma is preserved instead of becoming the Russian letter `б`

#### Scenario: Text mode maps a leading command key
- **GIVEN** the text `.ьщв` typed on the Russian layout
- **WHEN** the user converts it from Russian to English in text mode
- **THEN** the result is `/mod`
- **AND** a trailing `.` or a paired quote stays prose punctuation

#### Scenario: Strict mode maps every key
- **GIVEN** the text `Ghbdtn,`
- **WHEN** the user converts it in strict mode
- **THEN** every character is mapped by its physical key
- **AND** the comma becomes the character on the same key in the target layout

#### Scenario: Mode is configurable
- **GIVEN** the user selects strict mode in settings
- **WHEN** a manual conversion runs
- **THEN** strict mode is used

#### Scenario: Auto-switch always uses token mode
- **GIVEN** a token surrounded by punctuation
- **WHEN** automatic switching runs
- **THEN** only the letter core is converted
- **AND** surrounding punctuation is untouched regardless of the manual mode

### Requirement: Key-position conversion

Retype SHALL convert text by locating each character in the source layout and
emitting the character assigned to the same physical key and modifier level in
the target layout when strict mode is used.

#### Scenario: Converting a mixed token
- **GIVEN** the active text `Ghbdtn, world!`
- **WHEN** the user converts it from English to Russian in strict mode
- **THEN** mappable characters are converted with their case preserved
- **AND** characters that have no mapping are left unchanged

#### Scenario: Digits and whitespace
- **GIVEN** the text `123 abc`
- **WHEN** the user converts it between English and Russian
- **THEN** digits and whitespace remain unchanged
- **AND** letters are converted

#### Scenario: Round-trip on a bijective mapping
- **GIVEN** a text made only of characters that map bijectively between two layouts
- **WHEN** the text is converted to the other layout and back
- **THEN** the result equals the original text

### Requirement: Case preservation

Retype SHALL preserve the case pattern of the source text during layout
conversion, including lowercase, uppercase, and mixed case.

#### Scenario: Lowercase word
- **GIVEN** the text `ghbdtn`
- **WHEN** it is converted to Russian
- **THEN** the result is `привет`

#### Scenario: Capitalized word
- **GIVEN** the text `Ghbdtn`
- **WHEN** it is converted to Russian
- **THEN** the result is `Привет`

#### Scenario: All caps
- **GIVEN** the text `GHBDTN`
- **WHEN** it is converted to Russian
- **THEN** the result is `ПРИВЕТ`

### Requirement: Transliteration

Retype SHALL transliterate text between Russian and English using
user-editable rule tables with longest-match semantics and case preservation.

#### Scenario: Russian to Latin
- **GIVEN** the text `Привет`
- **WHEN** the user runs transliteration to English
- **THEN** the result is `Privet`

#### Scenario: Multi-letter rules
- **GIVEN** a rule table containing `ж → zh` and `ш → sh`
- **WHEN** the text `жук шум` is transliterated
- **THEN** the result contains `zhuk shum`

#### Scenario: Unknown characters
- **GIVEN** a character absent from the transliteration table
- **WHEN** the text is transliterated
- **THEN** that character is left unchanged
- **AND** the rest of the text is still converted

### Requirement: Case inversion

Retype SHALL invert the case of each selected character on request.

#### Scenario: Inverting mixed case
- **GIVEN** the selected text `пРИВЕТ`
- **WHEN** the user invokes case inversion
- **THEN** the selection becomes `Привет`

#### Scenario: Non-letter characters
- **GIVEN** the selected text `abc-123 Ж`
- **WHEN** the user invokes case inversion
- **THEN** the result is `ABC-123 ж`

### Requirement: Number to words

Retype SHALL convert selected integers, decimals, and currency-like amounts
into Russian words with correct grammatical agreement.

#### Scenario: Integer
- **GIVEN** the selected text `58`
- **WHEN** the user invokes number-to-words
- **THEN** the result is `Пятьдесят восемь`

#### Scenario: Currency amount with dash or comma
- **GIVEN** the selected text `247-23` or `247,23`
- **WHEN** the user invokes number-to-words in currency mode
- **THEN** the result is `Двести сорок семь рублей 23 копейки`

#### Scenario: Negative and zero values
- **GIVEN** the selected text `-1`
- **WHEN** the user invokes number-to-words
- **THEN** the result is `Минус один`

#### Scenario: Out-of-range input
- **GIVEN** a number larger than the supported range
- **WHEN** the user invokes number-to-words
- **THEN** the text is left unchanged
- **AND** Retype shows an error explaining the supported range

### Requirement: Manual conversion target

Retype SHALL apply a manual text tool to the current selection when one
exists, otherwise to the last typed word, and SHALL do nothing when neither is
available.

#### Scenario: Selection takes precedence
- **GIVEN** a selection exists and a last word is buffered
- **WHEN** the user presses the manual conversion hotkey
- **THEN** only the selection is converted

#### Scenario: No selection
- **GIVEN** no selection exists and the last token was `ghbdtn`
- **WHEN** the user presses the manual conversion hotkey
- **THEN** the last token is replaced with `привет`

#### Scenario: Nothing to convert
- **GIVEN** no selection exists and the token buffer is empty
- **WHEN** the user presses the manual conversion hotkey
- **THEN** no text is changed
- **AND** Retype may show a brief informational message

### Requirement: Conversion is non-destructive on failure

Retype SHALL leave the original text unchanged when a conversion cannot be applied.

#### Scenario: Target field rejects input
- **GIVEN** the focused field is read-only
- **WHEN** a conversion is attempted
- **THEN** the original text remains unchanged
- **AND** Retype reports that the field is not editable
