## Purpose

Define the latency, resource, and reliability budgets that keep Retype from
degrading typing or losing input, and the verification required to prove them.

> **Status:** Partial. Core benchmarks, bounded buffers, latency checks, and cross-target type checks exist. The 24-hour soak and runtime platform latency tests are pending.

## ADDED Requirements

### Requirement: Keyboard hook latency

Retype SHALL keep work in the keyboard hook callback bounded so the OS input queue is never blocked.

#### Scenario: Decision latency
- **GIVEN** a reference desktop machine
- **WHEN** a key event is processed
- **THEN** the hook callback returns within 5 ms at the 99th percentile
- **AND** it never exceeds 10 ms

#### Scenario: End-to-end replacement
- **GIVEN** a token eligible for switching
- **WHEN** the switch is performed
- **THEN** the user-visible replacement completes within 50 ms at the 95th percentile on the reference machine

#### Scenario: No blocking work in the hook
- **GIVEN** a key event arrives
- **WHEN** the hook handles it
- **THEN** it performs no disk I/O, no network I/O, no UI work, and no unbounded computation
- **AND** heavy work is queued to a worker

### Requirement: Bounded memory

Retype SHALL use bounded buffers and SHALL NOT grow memory with the number of keystrokes.

#### Scenario: Token buffer
- **GIVEN** the maximum token length
- **WHEN** the user types a longer run
- **THEN** the buffer stops growing

#### Scenario: Input queue
- **GIVEN** a replacement is in progress
- **WHEN** user input accumulates
- **THEN** the queue has a fixed maximum
- **AND** if the maximum is reached, Retype abandons the replacement and passes input through rather than dropping user keys

#### Scenario: Long-running memory
- **GIVEN** Retype runs for 24 hours with normal use
- **WHEN** memory is sampled
- **THEN** resident memory does not grow by more than 10% after warm-up
- **AND** it remains below 100 MB

### Requirement: Idle resource usage

Retype SHALL remain cheap while the user is not typing.

#### Scenario: Idle CPU
- **GIVEN** no input for one minute
- **THEN** average CPU usage is below 0.5% on a modern four-core machine

#### Scenario: Event-driven waiting
- **GIVEN** no input
- **WHEN** the process waits for events
- **THEN** it does not busy-poll

#### Scenario: Battery-sensitive work
- **GIVEN** a laptop on battery
- **WHEN** no user-visible feature needs work
- **THEN** timers and background tasks are reduced to the minimum needed

### Requirement: Input ordering and no loss

Retype SHALL preserve the order of user keystrokes and SHALL NOT silently drop them.

#### Scenario: Ordering
- **GIVEN** keys A, B, C arrive during a replacement
- **WHEN** they are replayed
- **THEN** they are delivered as A, B, C

#### Scenario: Queue overflow
- **GIVEN** the input queue is full
- **WHEN** a new key arrives
- **THEN** Retype stops injecting and lets the OS deliver the key normally
- **AND** the text is left in a recoverable state
- **AND** the event is not swallowed

### Requirement: Watchdog and self-recovery

Retype SHALL detect a stalled or disabled input backend and SHALL attempt to recover or report it.

#### Scenario: macOS event tap disabled
- **GIVEN** the event tap is disabled by the system
- **WHEN** the watchdog notices
- **THEN** it re-enables the tap or reports the failure

#### Scenario: Hook thread crash
- **GIVEN** the hook worker panics or exits
- **WHEN** the supervisor detects it
- **THEN** it restarts the worker with a bounded retry policy
- **AND** after repeated failures it disables automatic features and keeps the UI available

### Requirement: Crash isolation

Retype SHALL avoid corrupting user text or data when it crashes.

#### Scenario: Crash during replacement
- **GIVEN** a replacement is in progress
- **WHEN** the process crashes
- **THEN** no persisted state claims the replacement succeeded
- **AND** settings and history files remain valid

#### Scenario: Panic policy
- **GIVEN** a panic in a non-hook worker
- **WHEN** it is caught
- **THEN** it is logged without user text
- **AND** the rest of the application keeps running where safe

### Requirement: Startup time

Retype SHALL become usable quickly after launch.

#### Scenario: Tray available
- **GIVEN** a warm start on the reference machine
- **WHEN** Retype launches
- **THEN** the tray indicator is available within 1 second

#### Scenario: Settings
- **GIVEN** Retype is running
- **WHEN** the user opens settings
- **THEN** the window is interactive within 500 ms

### Requirement: Soak and stress verification

Retype SHALL be verified under sustained and burst input before release.

#### Scenario: 24-hour soak
- **GIVEN** a synthetic typing workload
- **WHEN** Retype runs for 24 hours
- **THEN** there is no input loss, deadlock, or unbounded memory growth

#### Scenario: Burst input
- **GIVEN** input arriving faster than a human can type
- **WHEN** the burst is processed
- **THEN** ordering is preserved
- **AND** the hook latency budget is still met or automatic switching disables itself safely

### Requirement: Cross-platform verification

Retype SHALL run automated checks on every supported platform family.

#### Scenario: CI matrix
- **WHEN** a change is proposed
- **THEN** core tests run on Windows, macOS, and Linux
- **AND** platform-specific integration tests run where runners are available
- **AND** a platform that cannot run in CI has a documented manual test plan
