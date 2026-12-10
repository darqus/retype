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
/// Reads are counted from zero for every offer, so the baseline is the moment
/// the text became available: a read during the paste chord counts too.
#[derive(Clone)]
pub struct ReadSignal {
    reads: ReadCount,
    baseline: u64,
}

impl ReadSignal {
    fn new(reads: ReadCount) -> Self {
        Self { reads, baseline: 0 }
    }

    /// Number of reads served so far.
    pub fn count(&self) -> u64 {
        *self
            .reads
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Whether a client read the text after the signal was created.
    pub fn was_read(&self) -> bool {
        self.count() > self.baseline
    }
}

/// Handle to the clipboard-owner thread.
pub struct ClipboardService {
    commands: Sender<Command>,
}

enum Command {
    /// Offer text and count the reads.
    Offer { text: String, reads: ReadCount },
    /// Put text back once the offered text was read, or after a timeout.
    ///
    /// The wait happens on the owner thread, so a slow target never blocks
    /// the input loop.
    RestoreWhenRead {
        signal: ReadSignal,
        text: Option<String>,
        timeout: Duration,
    },
    /// Put text back right away.
    Restore { text: Option<String> },
}

impl ClipboardService {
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
    pub fn offer(&self, text: &str) -> Result<ReadSignal> {
        let reads: ReadCount = Arc::new(Mutex::new(0));
        self.commands
            .send(Command::Offer {
                text: text.to_string(),
                reads: Arc::clone(&reads),
            })
            .map_err(|_| PlatformError::new("clipboard owner is gone"))?;
        Ok(ReadSignal::new(reads))
    }

    /// Put the previous text back once the offered text was read.
    ///
    /// Does not block: the owner thread restores after the target read or
    /// after `timeout`, whichever comes first.
    pub fn restore_when_read(&self, signal: ReadSignal, text: Option<&str>, timeout: Duration) {
        let _ = self.commands.send(Command::RestoreWhenRead {
            signal,
            text: text.map(str::to_string),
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
    text: Option<String>,
    deadline: Instant,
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
        let (conn, screen) = x11rb::connect(None).map_err(xerr)?;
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
            while let Ok(command) = commands.try_recv() {
                match command {
                    Command::Offer { text, reads } => {
                        // A new paste is in flight: an older restore must not
                        // overwrite the text it is about to read.
                        pending_restore = None;
                        if self.offer(&text).is_ok() {
                            owns = true;
                            current = Some(text);
                            readers.clear();
                            readers.push(reads);
                        }
                    }
                    Command::RestoreWhenRead {
                        signal,
                        text,
                        timeout,
                    } => {
                        pending_restore = Some(PendingRestore {
                            signal,
                            text,
                            deadline: Instant::now() + timeout,
                        });
                    }
                    Command::Restore { text } => {
                        pending_restore = None;
                        self.restore(text, &mut owns, &mut current);
                    }
                }
            }

            while let Ok(Some(event)) = self.conn.poll_for_event() {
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

            if let Some(pending) = &pending_restore {
                if pending.signal.was_read() || Instant::now() >= pending.deadline {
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
    fn a_read_after_the_offer_is_seen() {
        let reads = Arc::new(Mutex::new(0));
        let signal = ReadSignal::new(Arc::clone(&reads));
        assert!(!signal.was_read());
        *reads.lock().unwrap() += 1;
        assert!(signal.was_read());
        assert_eq!(signal.count(), 1);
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
        wait_for_text(&mut clipboard, "staged");
        // The target reads the text during the paste, before the restore is
        // requested: that read must still count.
        assert_eq!(clipboard.get_text().unwrap(), "staged");
        service.restore_when_read(signal, Some("original"), Duration::from_secs(1));
        wait_for_text(&mut clipboard, "original");
    }
}
