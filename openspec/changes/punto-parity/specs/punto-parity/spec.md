# Punto Parity

## Purpose

Define the behaviour documented for Punto Switcher (Windows and macOS help)
that Retype must reproduce, with the source page cited for every requirement.
Windows-only integrations that have no Linux meaning are marked as such.

## Auto-switch

### Requirement: Switch on impossible letter combinations

Retype SHALL switch the layout only when the typed token is implausible in
the active language and the converted token is plausible in the target
language (Punto Win: *Автопереключение раскладки*).

#### Scenario: Impossible English

- **GIVEN** the English layout is active
- **WHEN** `ghbdtn` is typed
- **THEN** the text becomes `привет`

#### Scenario: Valid abbreviation

- **GIVEN** the English layout is active
- **WHEN** a token that is a plausible English word or abbreviation (`Intl`) is typed
- **THEN** no switch happens

### Requirement: Auto-switch rules

Retype SHALL let the user create conversion or deny rules that match by
contains, prefix, or exact text, optionally case-sensitively, and SHALL
evaluate them before the detector (Punto Win: *Создать правило*).

#### Scenario: Abbreviation

- **GIVEN** an exact deny rule for `внж`
- **WHEN** `внж` is typed
- **THEN** it stays as typed

### Requirement: Rule exceptions

Retype SHALL let a more specific rule (exception) override a broader one,
e.g. a `Ы` deny rule with an exact `Ышьщт` allow exception (Punto Win:
*Добавить исключение*).

### Requirement: Learn from repeated undos

Retype SHALL propose a rule after the same token's switch is undone N times,
with N configurable, and SHALL keep the proposal until the user accepts or
dismisses it (Punto Win: *Предлагать добавить правило...*; Punto mac: *Правила*).

### Requirement: Password fields

Retype SHALL not switch text in password fields, and SHALL treat tokens that
look like passwords (digits, mixed case, punctuation) as sensitive
(Punto Win: *Ввод пароля*).

#### Scenario: Arrow cancels

- **GIVEN** a password was typed in a non-standard field and the layout switched
- **WHEN** an arrow key is pressed
- **THEN** the switch is cancelled

## Switching keys

### Requirement: Short-press switching

A short press of the configured modifier (Ctrl, Shift, Caps Lock, Alt, or
Space; Caps Lock also on hold) SHALL switch the layout; holding it SHALL not
(Punto Win: *Переключение раскладки по клавише*).

### Requirement: Additional Shift switching

The left Shift SHALL select the Russian layout and the right Shift the English
one when the additional switching is enabled (Punto Win: *Дополнительный
способ переключения*).

### Requirement: Russian/English only

With the option enabled, the switching key SHALL cycle only between Russian
and English even when more layouts are installed; other shortcuts still reach
the other layouts (Punto Win: *Только русская и английская раскладки*).

### Requirement: One layout for all applications

With the option enabled, the layout chosen by the switching key SHALL be used
in every application; otherwise the layout is remembered per application
(Punto Win: *Одна раскладка для всех программ*; Punto mac: *Запоминать
раскладку в приложениях*).

## Conversion and undo

### Requirement: Convert the last word or the selection

Hotkeys SHALL convert the last typed word (layout), and the selected text
(layout, case, transliteration, number to words), as documented (Punto Win:
*Конвертация*; Punto mac: *Конвертация выделенного текста*).

### Requirement: Layout after a selection conversion

After converting a selection, Retype SHALL switch the layout to the language
of the converted text when the option is enabled (Punto mac: *Переключать
раскладку при конвертации выделенного текста*).

#### Scenario: Converted to Russian

- **GIVEN** the selection `ghbdtn` is converted with the layout tool
- **WHEN** the conversion succeeds
- **THEN** the layout becomes Russian

### Requirement: Undo a conversion

Break (Pause) SHALL undo the last layout conversion, and pressing it when a
word is pending SHALL convert that word (Punto Win: *Отменить конвертацию*;
Punto mac: *Отмена и обратная конвертация*, Alt).

#### Scenario: Undo after a switch

- **GIVEN** `ghbdtn` was converted to `привет`
- **WHEN** Break is pressed before typing further
- **THEN** the text returns to `ghbdtn`

### Requirement: User transliteration tables

The transliteration rules SHALL be replaceable by user files, as the original's
`translit-en.dat` and `translit-ru.dat` (Punto Win: *Как изменить правила
транслитерации*).

## Autocorrect

### Requirement: Snippets

Retype SHALL expand snippets at a word boundary, preserving the typed case,
honouring a cursor marker, and matching a trigger typed in the other layout
(Punto Win: *Автозамена*).

### Requirement: Expansion keys

The key that expands a snippet SHALL be configurable among Space, Enter, Tab,
and a hotkey (Punto Win: *Заменять по...*).

### Requirement: Typo repair

Retype SHALL repair a doubled leading capital (`ПРивет`), an apparent Caps
Lock accident (`пРИВЕТ`), and abbreviations, with each repair separately
switchable (Punto Win: *Исправлять опечатки*).

## Clipboard

### Requirement: Clipboard history

Retype SHALL keep the last 30 clipboard texts (configurable), in memory by
default, optionally persisted across restarts, and SHALL let the user view,
copy, and clear the history (Punto Win: *Буфер обмена*).

### Requirement: Clipboard tools

Retype SHALL convert the layout, transliterate, and invert the case of the
clipboard text in place (Punto Win: *Транслитерация*, *Смена раскладки*).

### Requirement: Paste without formatting

A hotkey SHALL paste plain text (Punto Win: *Вставка без форматирования*).

## Diary

### Requirement: Diary recording

The diary SHALL record typed text per window, only above a configured word
minimum, with an optional retention period, and SHALL be skippable for
excluded applications (Punto Win: *Дневник*).

#### Scenario: Passwords

- **GIVEN** single-word entries are below the default minimum
- **THEN** a typed password is not recorded

### Requirement: Diary sources

The diary SHALL accept the clipboard content automatically (when enabled) and
the current selection on demand (Punto Win: *Сохранить в дневник*).

### Requirement: Diary viewer

The viewer SHALL show entries by date and application, search text, copy,
delete shown entries, and export to a file (Punto Win: *Использовать*).

### Requirement: Diary password

A password SHALL encrypt the diary, and a lost password SHALL make the
content unrecoverable (Punto Win: *Защитить паролем*).

## Exceptions

### Requirement: Exclusions

Retype SHALL exclude applications by executable, window-title substring, or
folder, and SHALL optionally not interact with excluded applications at all
(Punto Win: *Исключения*).

## Indicator

### Requirement: Layout indicator

The indicator SHALL show the active layout (`Ru`/`En` or a flag), grey out
when auto-switch is off, allow a manual layout choice on click, and support a
floating, pinned variant (Punto Win: *Индикатор раскладки*).

## Sounds

### Requirement: Per-event sounds

Each feedback event SHALL be configurable to a bundled sound, a system sound
theme entry, a sound file, the system beep, or off; the master switch SHALL
keep the choices (Punto Win: *Звуковые сигналы*; Punto mac: *Звуки*).

## Searching

### Requirement: Search everywhere

Retype SHALL search the selected text (or a double-clicked word) in the
configured search URL, and SHALL optionally show a search bar while typing
outside an input field (Punto Win: *Поиск*; Punto mac: *Ищите везде*).

## Troubleshooting options

### Requirement: Do not switch after cursor movement

After an arrow key (or mouse move, where observable) Retype SHALL not switch
until the next real token (Punto Win: *Неожиданно переключается раскладка*;
Punto mac: *При исправлении слова неожиданно переключается раскладка*).

**Platform note:** the original also *reverts* the last switch when an arrow
is pressed. Here the arrow has already reached the application by the time
Retype sees it, so a revert would delete text at a moved caret. The supported
recovery is the undo key (Pause, Alt tap, or the undo hotkey), which is
implemented and tested.

### Requirement: Do not switch on Tab/Enter

Switching SHALL be skippable after Tab and Enter, for applications with
autotext (Punto Win: *Проблемы с функцией Автотекст*).

## Startup

### Requirement: Autostart and updates

Retype SHALL start at login when enabled, check signed updates when enabled,
and be removable without leaving user data behind unless asked
(Punto Win: *Установка и обновление*; Punto mac: *Установка, обновление и
удаление*).

## Verification

### Requirement: Documented examples are executable tests

Every example in the official documentation that maps onto Retype's
documented semantics SHALL be encoded as a test, so a claim about parity is
backed by a run.

#### Scenario: Rule examples

- **GIVEN** the prefix convert rule `ь` from the documentation
- **WHEN** `ьщь` is typed
- **THEN** it becomes `mom`

## Platform applicability

### Requirement: Windows-only integrations

Behaviour that depends on Windows (elevated processes, MS Office conflicts,
administrator startup) is not applicable on Linux and SHALL be recorded as
such instead of being implemented as a stub.
