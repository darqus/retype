## Purpose

Define the optional clipboard history and the optional typing diary, including
capture rules, limits, persistence, encryption, and viewer actions.

> **Status:** Implemented on Linux. Opt-in clipboard capture and the diary,
> bounded and de-duplicated storage, optional encryption at rest, retention
> limits, CLI viewers, and a settings section. See `docs/SPEC_STATUS.md` for
> the remaining platform caveats.

## ADDED Requirements

### Requirement: Clipboard capture is opt-in

Retype SHALL capture clipboard contents only while clipboard history is enabled.

#### Scenario: Disabled
- **GIVEN** clipboard history is disabled
- **WHEN** the user copies text
- **THEN** Retype stores nothing

#### Scenario: Enabled
- **GIVEN** clipboard history is enabled
- **WHEN** the user copies text
- **THEN** the entry is added to the history

### Requirement: Bounded clipboard history

Retype SHALL keep a bounded, most-recent-first history with a default capacity of 30 entries.

#### Scenario: Capacity
- **GIVEN** the capacity is 30 and 30 entries exist
- **WHEN** a new entry is copied
- **THEN** the oldest entry is evicted
- **AND** the history contains 30 entries

#### Scenario: Consecutive duplicates
- **GIVEN** the newest entry is `hello`
- **WHEN** `hello` is copied again
- **THEN** no duplicate entry is added
- **AND** the existing entry becomes the newest

#### Scenario: Configurable capacity
- **GIVEN** the user sets capacity to 100
- **WHEN** the setting is applied
- **THEN** new entries are retained up to 100

### Requirement: Clipboard entry limits

Retype SHALL store text entries only and SHALL reject entries larger than the configured limit.

#### Scenario: Text entry
- **GIVEN** the clipboard contains plain text
- **WHEN** it is captured
- **THEN** the text is stored

#### Scenario: Non-text content
- **GIVEN** the clipboard contains only an image or a file
- **WHEN** it changes
- **THEN** no text entry is added

#### Scenario: Oversized entry
- **GIVEN** an entry larger than the configured limit
- **WHEN** it is copied
- **THEN** it is skipped
- **AND** the history is unchanged

### Requirement: Clipboard privacy

Retype SHALL keep clipboard history in memory by default and SHALL NOT capture content copied from secure contexts.

#### Scenario: Memory only
- **GIVEN** persistence is disabled
- **WHEN** Retype exits
- **THEN** the clipboard history is gone

#### Scenario: Optional persistence
- **GIVEN** the user enables persistence
- **WHEN** entries are saved
- **THEN** they are written in the platform data directory
- **AND** they are encrypted when an encryption key is configured

#### Scenario: Password manager
- **GIVEN** a password manager or secure field is the copy source
- **WHEN** the clipboard changes
- **THEN** the entry is not captured

#### Scenario: Pause capture
- **GIVEN** capture is paused
- **WHEN** the user copies text
- **THEN** nothing is stored
- **AND** existing entries remain

### Requirement: Clipboard history actions

Retype SHALL let the user inspect and act on clipboard entries.

#### Scenario: Paste an entry
- **GIVEN** the history viewer is open
- **WHEN** the user selects an entry
- **THEN** it is placed in the clipboard and pasted into the previously focused application
- **AND** the application regains focus before pasting

#### Scenario: Convert an entry
- **GIVEN** a history entry is selected
- **WHEN** the user chooses "change layout" or "transliterate"
- **THEN** the converted text becomes a new entry
- **AND** the original entry remains

#### Scenario: Save to diary
- **GIVEN** the diary is enabled
- **WHEN** the user chooses "save to diary" for an entry
- **THEN** the entry is recorded with a timestamp and the source application if known

#### Scenario: Clear history
- **GIVEN** the history contains entries
- **WHEN** the user clears it
- **THEN** all entries are removed
- **AND** persisted copies are removed as well

### Requirement: Diary is opt-in

Retype SHALL record typed text only while the diary is explicitly enabled.

#### Scenario: Disabled
- **GIVEN** the diary is disabled
- **WHEN** the user types
- **THEN** nothing is recorded

#### Scenario: Enabled
- **GIVEN** the diary is enabled
- **WHEN** the user types text into a normal application
- **THEN** the text is recorded with a timestamp and application name

### Requirement: Diary record rules

Retype SHALL group diary records per window and SHALL skip records shorter than the configured minimum.

#### Scenario: Per-window records
- **GIVEN** the user types in two different applications
- **WHEN** the records are saved
- **THEN** each record identifies its application and window
- **AND** the texts are not merged

#### Scenario: Minimum words
- **GIVEN** the minimum is two words
- **WHEN** the user types a single word
- **THEN** it is not recorded

#### Scenario: Excluded applications
- **GIVEN** an application is excluded
- **WHEN** the user types there
- **THEN** nothing is recorded
- **AND** the "record in excluded applications" option can override this

#### Scenario: Secure input
- **GIVEN** secure input is active
- **WHEN** the user types
- **THEN** nothing is recorded regardless of diary settings

#### Scenario: Clipboard auto-save
- **GIVEN** "automatically save clipboard" is enabled
- **WHEN** the user copies text
- **THEN** it is recorded in the diary

#### Scenario: Save selection or clipboard by hotkey
- **GIVEN** the diary is enabled
- **WHEN** the user presses the save-selection or save-clipboard hotkey
- **THEN** that text is recorded immediately

### Requirement: Diary retention

Retype SHALL optionally delete diary records older than a configured number of days.

#### Scenario: Retention enabled
- **GIVEN** retention is set to 30 days
- **WHEN** a record is older than 30 days
- **THEN** it is deleted automatically

#### Scenario: Retention disabled
- **GIVEN** retention is disabled
- **WHEN** records age
- **THEN** they remain until the user deletes them

### Requirement: Diary protection

Retype SHALL protect diary contents with user-only file permissions and SHALL encrypt them when a diary password is configured.

#### Scenario: Password set
- **GIVEN** the user sets a diary password
- **WHEN** the diary is written to disk
- **THEN** its contents are encrypted with an authenticated cipher
- **AND** the key is derived from the password with a memory-hard function
- **AND** the password itself is not stored

#### Scenario: No password
- **GIVEN** no diary password is set
- **THEN** the diary file is readable only by the user
- **AND** the UI shows that a password is recommended

#### Scenario: Unlock
- **GIVEN** an encrypted diary exists
- **WHEN** the user opens the diary viewer
- **THEN** they are asked for the password
- **AND** a wrong password does not modify or delete data

#### Scenario: Lost password
- **GIVEN** the user forgot the password
- **WHEN** they try to recover it
- **THEN** Retype explains that recovery is impossible
- **AND** offers to delete the diary after explicit confirmation

### Requirement: Diary viewer

Retype SHALL provide a viewer for searching, filtering, copying, exporting, and deleting diary records.

#### Scenario: Filter by date
- **GIVEN** records exist for several dates
- **WHEN** the user selects a date or range
- **THEN** only matching records are shown

#### Scenario: Search
- **GIVEN** the viewer shows records
- **WHEN** the user searches for a phrase
- **THEN** matching records are highlighted
- **AND** case-sensitive and whole-word options are available

#### Scenario: Export
- **GIVEN** records are shown
- **WHEN** the user exports them
- **THEN** a file is written in a documented text format
- **AND** the user chooses the destination

#### Scenario: Delete shown records
- **GIVEN** records are shown
- **WHEN** the user chooses "delete shown records"
- **THEN** they are asked for confirmation
- **AND** only the shown records are deleted

#### Scenario: Clear diary
- **GIVEN** the diary contains records
- **WHEN** the user chooses "clear diary"
- **THEN** all records are deleted after confirmation
