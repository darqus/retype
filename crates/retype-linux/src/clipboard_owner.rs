//! X11 clipboard service that reports when the text was read.
//!
//! The target application reads the clipboard asynchronously. Owning the
//! selection ourselves lets a replacement wait for the actual read instead of
//! guessing with a sleep, which is what makes backspace-and-paste safe.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use retype_platform::{PlatformError, Result};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, SelectionNotifyEvent,
    SelectionRequestEvent, Window, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{COPY_DEPTH_FROM_PARENT, CURRENT_TIME, NONE};

fn xerr(error: impl std::fmt::Display) -> PlatformError {
    PlatformError::new(format!("X11 clipboard: {error}"))
}

/// Number of text reads served since the clipboard service started.
type ReadCount = Arc<Mutex<u64>>;

/// Signal fired when a client has read the offered text.
///
/// Reads are counted from zero for every offer. The caller passes the count
/// it saw before the paste chord as the baseline, so reads from clipboard
/// managers before the chord are ignored while a read during the chord
/// counts.
#[derive(Clone, Debug)]
pub struct ReadSignal {
    reads: ReadCount,
}

impl ReadSignal {
    fn new(reads: ReadCount) -> Self {
        Self { reads }
    }

    /// Number of reads served so far.
    pub fn count(&self) -> u64 {
        *self
            .reads
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

/// Handle to the clipboard-owner thread.
#[derive(Debug)]
pub struct ClipboardService {
    commands: Sender<Command>,
}

#[derive(Debug)]
enum Command {
    /// Offer text and count the reads.
    Offer {
        text: String,
        reads: ReadCount,
        /// Signalled once the selection is owned (or with false on failure).
        ready: Sender<bool>,
    },
    /// Put text back once the offered text was read, or after a timeout.
    ///
    /// The wait happens on the owner thread, so a slow target never blocks
    /// the input loop.
    RestoreWhenRead {
        signal: ReadSignal,
        /// Read count before the paste chord.
        baseline: u64,
        text: Option<String>,
        /// Give the target this long to finish reading after the first read.
        grace: Duration,
        /// Deadline after which the text is put back even without a read.
        timeout: Duration,
    },
    /// Put text back right away.
    Restore { text: Option<String> },
}

impl ClipboardService {
    /// Own the clipboard on a background thread.
    pub fn start() -> Result<Self> {
        let owner = ClipboardOwner::connect()?;
        let (commands, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("retype-clipboard-owner".into())
            .spawn(move || owner.run(receiver))
            .map_err(|error| PlatformError::new(error.to_string()))?;
        Ok(Self { commands })
    }

    /// Offer text and return the signal for its reads.
    ///
    /// Waits briefly until the selection is owned, so a paste chord sent
    /// right after cannot read the previous clipboard content.
    pub fn offer(&self, text: &str) -> Result<ReadSignal> {
        let reads: ReadCount = Arc::new(Mutex::new(0));
        let (ready, wait) = mpsc::channel();
        self.commands
            .send(Command::Offer {
                text: text.to_string(),
                reads: Arc::clone(&reads),
                ready,
            })
            .map_err(|_| PlatformError::new("clipboard owner is gone"))?;
        // The owner thread answers in milliseconds; never send a paste
        // chord when ownership was not confirmed.
        match wait.recv_timeout(Duration::from_millis(300)) {
            Ok(true) => Ok(ReadSignal::new(reads)),
            Ok(false) => Err(PlatformError::new("clipboard ownership was not acquired")),
            Err(_) => Err(PlatformError::new(
                "clipboard owner did not confirm in time",
            )),
        }
    }

    /// Put the previous text back once the offered text was read.
    ///
    /// Does not block: the owner thread restores after the target read plus
    /// `grace`, or after `timeout` without a read.
    pub fn restore_when_read(
        &self,
        signal: ReadSignal,
        baseline: u64,
        text: Option<&str>,
        grace: Duration,
        timeout: Duration,
    ) {
        let _ = self.commands.send(Command::RestoreWhenRead {
            signal,
            baseline,
            text: text.map(str::to_string),
            grace,
            timeout,
        });
    }

    /// Put the previous text back unless another application took over.
    pub fn restore(&self, text: Option<&str>) {
        let _ = self.commands.send(Command::Restore {
            text: text.map(str::to_string),
        });
    }
}

/// A clipboard restore waiting for the target to read the offered text.
struct PendingRestore {
    signal: ReadSignal,
    baseline: u64,
    text: Option<String>,
    /// When to restore after the first read, so a target reading the data in
    /// several steps still sees it.
    ready_at: Option<Instant>,
    grace: Duration,
    deadline: Instant,
}

impl PendingRestore {
    /// Whether the text can be put back now.
    fn is_due(&mut self) -> bool {
        let now = Instant::now();
        if self.signal.count() > self.baseline {
            let ready = *self.ready_at.get_or_insert(now + self.grace);
            now >= ready
        } else {
            now >= self.deadline
        }
    }
}

struct ClipboardOwner {
    conn: x11rb::rust_connection::RustConnection,
    window: Window,
    clipboard: Atom,
    utf8: Atom,
    text: Atom,
    string: Atom,
    plain: Atom,
    timestamp: Atom,
    targets: Atom,
}

impl ClipboardOwner {
    fn connect() -> Result<Self> {
        let (conn, screen) = crate::x11::connect_x11().map_err(xerr)?;
        let root = conn.setup().roots[screen].root;
        let window = conn.generate_id().map_err(xerr)?;
        conn.create_window(
            COPY_DEPTH_FROM_PARENT,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new(),
        )
        .map_err(xerr)?;
        let atom = |name: &[u8]| -> Result<Atom> {
            Ok(conn
                .intern_atom(false, name)
                .map_err(xerr)?
                .reply()
                .map_err(xerr)?
                .atom)
        };
        Ok(Self {
            clipboard: atom(b"CLIPBOARD")?,
            utf8: atom(b"UTF8_STRING")?,
            text: atom(b"TEXT")?,
            string: atom(b"STRING")?,
            plain: atom(b"text/plain;charset=utf-8")?,
            timestamp: atom(b"TIMESTAMP")?,
            targets: atom(b"TARGETS")?,
            conn,
            window,
        })
    }

    fn run(mut self, commands: Receiver<Command>) {
        let mut current: Option<String> = None;
        let mut readers: Vec<ReadCount> = Vec::new();
        let mut owns = false;
        let mut pending_restore: Option<PendingRestore> = None;

        loop {
            loop {
                match commands.try_recv() {
                    Ok(Command::Offer { text, reads, ready }) => {
                        // A new paste is in flight: an older restore must not
                        // overwrite the text it is about to read.
                        pending_restore = None;
                        let offered = self.offer(&text).is_ok();
                        if offered {
                            owns = true;
                            current = Some(text);
                            readers.clear();
                            readers.push(reads);
                        }
                        let _ = ready.send(offered);
                    }
                    Ok(Command::RestoreWhenRead {
                        signal,
                        baseline,
                        text,
                        grace,
                        timeout,
                    }) => {
                        pending_restore = Some(PendingRestore {
                            signal,
                            baseline,
                            text,
                            ready_at: None,
                            grace,
                            deadline: Instant::now() + timeout,
                        });
                    }
                    Ok(Command::Restore { text }) => {
                        pending_restore = None;
                        self.restore(text, &mut owns, &mut current);
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => return,
                }
            }

            loop {
                let event = match self.conn.poll_for_event() {
                    Ok(Some(event)) => event,
                    Ok(None) => break,
                    Err(_) => return,
                };
                match event {
                    Event::SelectionRequest(request) => {
                        let served_text = self.handle(request, current.as_deref()).unwrap_or(false);
                        if served_text {
                            for reads in &readers {
                                *reads.lock().unwrap_or_else(|poison| poison.into_inner()) += 1;
                            }
                        }
                    }
                    Event::SelectionClear(_) => {
                        owns = false;
                        readers.clear();
                        pending_restore = None;
                    }
                    _ => {}
                }
            }

            if let Some(pending) = &mut pending_restore {
                if pending.is_due() {
                    let text = pending.text.clone();
                    pending_restore = None;
                    self.restore(text, &mut owns, &mut current);
                }
            }

            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Put `text` back on the clipboard while this service still owns it.
    fn restore(&mut self, text: Option<String>, owns: &mut bool, current: &mut Option<String>) {
        if !*owns {
            return;
        }
        match text {
            Some(text) => {
                let _ = self.offer(&text);
                *current = Some(text);
            }
            None => {
                let _ = self
                    .conn
                    .set_selection_owner(NONE, self.clipboard, CURRENT_TIME);
                let _ = self.conn.flush();
                *owns = false;
                *current = None;
            }
        }
    }

    fn offer(&mut self, _text: &str) -> Result<()> {
        self.conn
            .set_selection_owner(self.window, self.clipboard, CURRENT_TIME)
            .map_err(xerr)?;
        self.conn.flush().map_err(xerr)?;
        let owner = self
            .conn
            .get_selection_owner(self.clipboard)
            .map_err(xerr)?
            .reply()
            .map_err(xerr)?
            .owner;
        if owner != self.window {
            return Err(PlatformError::new("X11 CLIPBOARD owner is not Retype"));
        }
        Ok(())
    }

    /// Serve one request. Returns whether text was transferred.
    fn handle(&mut self, request: SelectionRequestEvent, text: Option<&str>) -> Result<bool> {
        let property = if request.property == NONE {
            request.target
        } else {
            request.property
        };
        let mut served = false;
        let mut reply = Some(property);

        if request.target == self.targets {
            let atoms = [
                self.targets,
                self.utf8,
                self.text,
                self.string,
                self.plain,
                self.timestamp,
            ];
            self.conn
                .change_property32(
                    PropMode::REPLACE,
                    request.requestor,
                    property,
                    AtomEnum::ATOM,
                    &atoms,
                )
                .map_err(xerr)?;
        } else if request.target == self.timestamp {
            self.conn
                .change_property32(
                    PropMode::REPLACE,
                    request.requestor,
                    property,
                    self.timestamp,
                    &[0],
                )
                .map_err(xerr)?;
        } else if matches!(request.target, target if target == self.utf8 || target == self.text || target == self.string || target == self.plain)
        {
            self.conn
                .change_property8(
                    PropMode::REPLACE,
                    request.requestor,
                    property,
                    request.target,
                    text.unwrap_or("").as_bytes(),
                )
                .map_err(xerr)?;
            served = true;
        } else {
            reply = None;
        }

        let notify = SelectionNotifyEvent {
            response_type: x11rb::protocol::xproto::SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property: reply.unwrap_or(NONE),
        };
        self.conn
            .send_event(false, request.requestor, EventMask::NO_EVENT, notify)
            .map_err(xerr)?;
        self.conn.flush().map_err(xerr)?;
        Ok(served)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_are_counted_from_the_offer() {
        let reads = Arc::new(Mutex::new(0));
        let signal = ReadSignal::new(Arc::clone(&reads));
        let baseline = signal.count();
        assert_eq!(baseline, 0);
        *reads.lock().unwrap() += 1;
        assert!(signal.count() > baseline);
    }

    /// Run with an X server: `DISPLAY=:99 cargo test -p retype-linux -- --ignored`.
    fn clipboard() -> arboard::Clipboard {
        arboard::Clipboard::new().expect("needs an X display")
    }

    fn wait_for_text(clipboard: &mut arboard::Clipboard, expected: &str) {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if clipboard.get_text().ok().as_deref() == Some(expected) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "clipboard never became {expected:?}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    #[ignore = "needs an X display; run with --test-threads=1"]
    fn restore_runs_after_the_target_reads() {
        let service = ClipboardService::start().expect("clipboard service");
        let mut clipboard = clipboard();
        let signal = service.offer("staged").expect("offer");
        // Baseline before the paste chord, as the backend records it.
        let baseline = signal.count();
        // The target reads the text during the paste.
        wait_for_text(&mut clipboard, "staged");
        service.restore_when_read(
            signal,
            baseline,
            Some("original"),
            Duration::from_millis(50),
            Duration::from_secs(2),
        );
        wait_for_text(&mut clipboard, "original");
    }
}
