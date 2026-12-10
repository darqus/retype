//! X11 clipboard service that reports when the text was read.
//!
//! The target application reads the clipboard asynchronously. Owning the
//! selection ourselves lets a replacement wait for the actual read instead of
//! guessing with a sleep, which is what makes backspace-and-paste safe.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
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
type ReadCount = Arc<(Mutex<u64>, Condvar)>;

/// Signal fired when a client has read the offered text.
pub struct ReadSignal {
    reads: ReadCount,
    baseline: u64,
}

impl ReadSignal {
    fn new(reads: ReadCount) -> Self {
        let baseline = *reads.0.lock().unwrap_or_else(|poison| poison.into_inner());
        Self { reads, baseline }
    }

    /// Ignore reads that already happened, for example clipboard managers
    /// polling the selection before the paste chord is sent.
    pub fn arm(mut self) -> Self {
        self.baseline = *self
            .reads
            .0
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        self
    }

    /// Wait for a read after the baseline. Returns false on timeout.
    pub fn wait(self, timeout: Duration) -> bool {
        let (lock, condvar) = &*self.reads;
        let mut reads = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        let deadline = Instant::now() + timeout;
        while *reads <= self.baseline {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (guard, result) = condvar
                .wait_timeout(reads, deadline - now)
                .unwrap_or_else(|poison| poison.into_inner());
            reads = guard;
            if result.timed_out() && *reads <= self.baseline {
                return false;
            }
        }
        true
    }
}

/// Handle to the clipboard-owner thread.
pub struct ClipboardService {
    commands: Sender<Command>,
}

enum Command {
    /// Offer text and count the reads.
    Offer { text: String, reads: ReadCount },
    /// Put text back only if the selection is still ours.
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
        let reads: ReadCount = Arc::new((Mutex::new(0), Condvar::new()));
        self.commands
            .send(Command::Offer {
                text: text.to_string(),
                reads: Arc::clone(&reads),
            })
            .map_err(|_| PlatformError::new("clipboard owner is gone"))?;
        Ok(ReadSignal::new(reads))
    }

    /// Put the previous text back unless another application took over.
    pub fn restore(&self, text: Option<&str>) {
        let _ = self.commands.send(Command::Restore {
            text: text.map(str::to_string),
        });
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

        loop {
            while let Ok(command) = commands.try_recv() {
                match command {
                    Command::Offer { text, reads } => {
                        if self.offer(&text).is_ok() {
                            owns = true;
                            current = Some(text);
                            readers.push(reads);
                        }
                    }
                    Command::Restore { text } => {
                        if !owns {
                            continue;
                        }
                        match text {
                            Some(text) => {
                                let _ = self.offer(&text);
                                current = Some(text);
                            }
                            None => {
                                let _ = self.conn.set_selection_owner(
                                    NONE,
                                    self.clipboard,
                                    CURRENT_TIME,
                                );
                                let _ = self.conn.flush();
                                owns = false;
                                current = None;
                            }
                        }
                    }
                }
            }

            while let Ok(Some(event)) = self.conn.poll_for_event() {
                match event {
                    Event::SelectionRequest(request) => {
                        let served_text = self.handle(request, current.as_deref()).unwrap_or(false);
                        if served_text {
                            for reads in &readers {
                                let (lock, condvar) = &**reads;
                                *lock.lock().unwrap_or_else(|poison| poison.into_inner()) += 1;
                                condvar.notify_all();
                            }
                        }
                    }
                    Event::SelectionClear(_) => {
                        owns = false;
                        readers.clear();
                    }
                    _ => {}
                }
            }

            std::thread::sleep(Duration::from_millis(2));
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
