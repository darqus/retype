//! Best-effort access to the focused editable text through AT-SPI.
//!
//! A replacement deletes text at the caret, so knowing what is actually
//! before the caret turns blind backspaces into a checked operation. The text
//! is queried on a dedicated thread with its own accessibility connection.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use atspi::connection::AccessibilityConnection;
use atspi::proxy::accessible::{AccessibleProxy, ObjectRefExt};
use atspi::proxy::text::TextProxy;
use atspi::ObjectRef;

/// Text around the caret in the focused object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// Text from a bounded offset up to the caret.
    pub before_caret: String,
    pub caret: i32,
    pub count: i32,
    /// The focused object reports itself as read-only and not editable.
    pub read_only: bool,
    /// The focused object is a password field.
    pub password: bool,
}

enum Request {
    Around {
        max: usize,
        reply: Sender<Option<Snapshot>>,
    },
}

/// Handle to the text-query thread.
pub struct FieldText {
    requests: Sender<Request>,
    /// Consecutive reads without text and when to try again.
    ///
    /// A slow or unreadable accessibility tree must not cost a timeout on
    /// every replacement, since the daemon's input loop waits for the reply.
    backoff: Mutex<(u32, Option<Instant>)>,
    /// Incremented on focus changes so a cached object is never reused for
    /// another application.
    generation: Arc<AtomicU64>,
}

impl FieldText {
    /// Start the query thread.
    pub fn start() -> Option<Self> {
        let (requests, receiver) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let thread_generation = Arc::clone(&generation);
        std::thread::Builder::new()
            .name("retype-field-text".into())
            .spawn(move || {
                let Ok(connection) = futures_lite::future::block_on(AccessibilityConnection::new())
                else {
                    return;
                };
                // The tree scan takes a while, so its result is reused while
                // focus stays on the same application.
                let mut cached: Option<(ObjectRef, std::time::Instant, u64)> = None;
                while let Ok(Request::Around { max, mut reply }) = receiver.recv() {
                    // Only the newest text matters: answer superseded requests
                    // with nothing instead of scanning for each of them.
                    while let Ok(Request::Around { reply: older, .. }) = receiver.try_recv() {
                        let _ = reply.send(None);
                        reply = older;
                    }
                    let current_generation = thread_generation.load(Ordering::Relaxed);
                    let mut from_cache = false;
                    let mut object = cached.as_ref().and_then(|(object, at, cached_gen)| {
                        cache_usable(*cached_gen, current_generation, at.elapsed()).then(|| {
                            from_cache = true;
                            object.clone()
                        })
                    });
                    // The focus monitor sees nothing when the toolkit does not
                    // emit focus events; the tree still knows which object has
                    // the focus.
                    if object.is_none() {
                        object = futures_lite::future::block_on(find_focused(&connection));
                        if debug() {
                            eprintln!("retype: field text: scanned object {object:?}");
                        }
                        cached = object.clone().map(|cached_object| {
                            (cached_object, std::time::Instant::now(), current_generation)
                        });
                    }
                    let snapshot = match &object {
                        Some(object) => {
                            futures_lite::future::block_on(read(&connection, object, max))
                        }
                        None => None,
                    };
                    if snapshot.is_none() && from_cache {
                        cached = None;
                    }
                    let _ = reply.send(snapshot);
                }
            })
            .ok()?;
        Some(Self {
            requests,
            backoff: Mutex::new((0, None)),
            generation,
        })
    }

    /// Forget the cached accessibility object after a focus change.
    pub fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
    }

    /// Read the text before the caret, waiting at most `timeout`.
    pub fn around_caret(&self, max: usize, timeout: Duration) -> Option<Snapshot> {
        let mut backoff = self.backoff.lock().ok()?;
        if backoff.1.is_some_and(|until| Instant::now() < until) {
            return None;
        }
        let (reply, response) = mpsc::channel();
        self.requests.send(Request::Around { max, reply }).ok()?;
        let snapshot = response.recv_timeout(timeout).ok().flatten();
        if snapshot.is_some() {
            *backoff = (0, None);
        } else {
            backoff.0 += 1;
            if backoff.0 >= 3 {
                // Three empty reads in a row: stop paying for them for a while.
                *backoff = (0, Some(Instant::now() + Duration::from_secs(30)));
            }
        }
        snapshot
    }
}

/// Whether a state set means the field refuses edits.
///
/// Only an explicit read-only state counts, and only when the object does not
/// also report itself editable.
fn is_read_only(state: &atspi::StateSet) -> bool {
    state.contains(atspi::State::ReadOnly) && !state.contains(atspi::State::Editable)
}

/// Whether RETYPE_DEBUG is set (the daemon's debug switch).
fn debug() -> bool {
    std::env::var_os("RETYPE_DEBUG").is_some()
}

/// Objects visited by one focused-object scan.
const SCAN_LIMIT: usize = 2000;

/// How long a cached accessibility object may be reused within one focus
/// generation.
const CACHE_TTL: Duration = Duration::from_secs(2);

fn cache_usable(cached_generation: u64, current_generation: u64, age: Duration) -> bool {
    cached_generation == current_generation && age < CACHE_TTL
}

/// Whether a field's text may be fetched.
fn should_read_text(read_only: bool, password: bool) -> bool {
    !read_only && !password
}

/// Read the text of the object that has the keyboard focus.
///
/// Walks the accessibility tree from the registry root and returns the first
/// focused object with readable text. Slower than following focus events, so
/// it is only the fallback when the monitor has no object.
///
/// The walk is round-robin over the applications: a browser's tree alone is
/// larger than the scan limit, so visiting one application depth-first would
/// never reach another one.
async fn find_focused(connection: &AccessibilityConnection) -> Option<ObjectRef> {
    let conn = connection.connection();
    let bus = zbus::fdo::DBusProxy::new(conn).await.ok()?;
    let registry = zbus::names::BusName::try_from("org.a11y.atspi.Registry").ok()?;
    let name = bus.get_name_owner(registry).await.ok()?;
    let root = ObjectRef {
        name,
        path: "/org/a11y/atspi/accessible/root".try_into().ok()?,
    };
    let mut apps: Vec<std::collections::VecDeque<ObjectRef>> =
        vec![std::collections::VecDeque::from(vec![root])];
    let mut seen = 0;
    loop {
        let mut progressed = false;
        for queue in apps.iter_mut() {
            let Some(object) = queue.pop_front() else {
                continue;
            };
            progressed = true;
            seen += 1;
            if seen > SCAN_LIMIT {
                return None;
            }
            let builder = AccessibleProxy::builder(conn)
                .destination(object.name.clone())
                .and_then(|builder| builder.path(object.path.clone()));
            let Ok(builder) = builder else {
                continue;
            };
            let Ok(proxy) = builder.build().await else {
                continue;
            };
            if let Ok(children) = proxy.get_children().await {
                queue.extend(children);
            }
            if let Ok(state) = proxy.get_state().await {
                // Several objects can report the focus (the shell's own
                // objects do), and a terminal scrollback or a document view
                // also has text. Terminals do not mark themselves editable,
                // but they are text surfaces too.
                let focused = state.contains(atspi::State::Focused);
                let role = if focused {
                    proxy.get_role().await.ok()
                } else {
                    None
                };
                // A password object is returned without reading its text so
                // the caller can refuse it.
                if focused && matches!(role, Some(atspi::Role::PasswordText)) {
                    return Some(object);
                }
                let text_surface = focused
                    && (state.contains(atspi::State::Editable)
                        || matches!(role, Some(atspi::Role::Terminal)));
                // Only an editable object is the field; with none the check
                // stays blind instead of verifying against a transcript and
                // refusing every replacement.
                if text_surface {
                    let text = TextProxy::builder(conn)
                        .destination(object.name.clone())
                        .ok()
                        .and_then(|builder| builder.path(object.path.clone()).ok());
                    if let Some(text) = text {
                        if let Ok(text) = text.build().await {
                            if text.character_count().await.is_ok_and(|count| count > 0) {
                                return Some(object);
                            }
                        }
                    }
                }
            }
        }
        if !progressed {
            return None;
        }
        // Each application is its own queue after the first round.
        if apps.len() == 1 && apps[0].len() > 1 {
            let children: Vec<ObjectRef> = apps[0].drain(..).collect();
            apps = children
                .into_iter()
                .map(|child| std::collections::VecDeque::from(vec![child]))
                .collect();
        }
    }
}

async fn read(
    connection: &AccessibilityConnection,
    object: &ObjectRef,
    max: usize,
) -> Option<Snapshot> {
    let conn = connection.connection();
    let mut current = object.clone();
    for _ in 0..6 {
        let accessible = current.as_accessible_proxy(conn).await.ok();
        // An unknown state keeps the conservative behaviour of verifying the
        // text instead.
        let (read_only, password) = match &accessible {
            Some(proxy) => {
                let read_only = match proxy.get_state().await {
                    Ok(state) => is_read_only(&state),
                    Err(_) => false,
                };
                let password = matches!(proxy.get_role().await, Ok(atspi::Role::PasswordText));
                (read_only, password)
            }
            None => (false, false),
        };
        // Never fetch text from a password or read-only field: the caller only
        // needs the flags to refuse the operation, and the characters must not
        // enter the daemon at all.
        if !should_read_text(read_only, password) {
            return Some(Snapshot {
                before_caret: String::new(),
                caret: 0,
                count: 0,
                read_only,
                password,
            });
        }
        let built = match TextProxy::builder(conn)
            .destination(current.name.clone())
            .ok()
            .and_then(|builder| builder.path(current.path.clone()).ok())
        {
            Some(builder) => match builder.build().await {
                Ok(proxy) => Some(proxy),
                Err(error) => {
                    if debug() {
                        eprintln!("retype: field text: no text interface: {error}");
                    }
                    None
                }
            },
            None => None,
        };
        if let Some(proxy) = built {
            match (proxy.character_count().await, proxy.caret_offset().await) {
                (Ok(count), Ok(caret)) => {
                    let start = (caret - max as i32).max(0);
                    match proxy.get_text(start, caret).await {
                        Ok(before_caret) => {
                            return Some(Snapshot {
                                before_caret,
                                caret,
                                count,
                                read_only,
                                password,
                            });
                        }
                        Err(error) => {
                            if debug() {
                                eprintln!("retype: field text: cannot read text: {error}");
                            }
                        }
                    }
                }
                (count, caret) => {
                    if debug() {
                        eprintln!("retype: field text: count={count:?} caret={caret:?}");
                    }
                }
            }
        }
        let parent = match accessible {
            Some(accessible) => accessible.parent().await.ok(),
            None => {
                if debug() {
                    eprintln!("retype: field text: no accessible proxy");
                }
                None
            }
        };
        match parent {
            Some(parent) if parent.path != current.path => current = parent,
            _ => {
                if debug() {
                    eprintln!("retype: field text: no parent text object");
                }
                return None;
            }
        }
    }
    None
}

/// The part of `typed` that is really in the field before the caret.
///
/// Only a full match, or a full match without the trailing terminator (the
/// space may not have reached the application yet), is accepted. A partial
/// match would mean the field drifted and trimming would corrupt it.
pub fn effective_typed<'a>(typed: &'a str, field: &str) -> Option<&'a str> {
    if !typed.is_empty() && field.ends_with(typed) {
        return Some(typed);
    }
    let trimmed = typed.trim_end();
    if trimmed.len() != typed.len() && !trimmed.is_empty() && field.ends_with(trimmed) {
        return Some(trimmed);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a GTK entry and an accessibility bus (scripts/field-check.sh)"]
    fn live_reads_text_from_a_gtk_entry() {
        use atspi::ObjectRef;

        let connection = futures_lite::future::block_on(AccessibilityConnection::new())
            .expect("accessibility bus");
        let bus =
            futures_lite::future::block_on(zbus::fdo::DBusProxy::new(connection.connection()))
                .expect("session bus proxy");
        let registry_name = futures_lite::future::block_on(
            bus.get_name_owner(zbus::names::BusName::try_from("org.a11y.atspi.Registry").unwrap()),
        )
        .expect("registry owner");
        let registry = ObjectRef {
            name: registry_name,
            path: "/org/a11y/atspi/accessible/root".try_into().unwrap(),
        };
        // Walk the tree from the registry root, looking for the typed text.
        let mut queue = vec![registry];
        let mut seen = 0usize;
        let mut found = None;
        while let Some(object) = queue.pop() {
            seen += 1;
            if seen > 2000 {
                break;
            }
            let builder = AccessibleProxy::builder(connection.connection())
                .destination(object.name.clone())
                .and_then(|builder| builder.path(object.path.clone()));
            let Ok(builder) = builder else {
                continue;
            };
            let Ok(proxy) = futures_lite::future::block_on(builder.build()) else {
                continue;
            };
            if let Ok(children) = futures_lite::future::block_on(proxy.get_children()) {
                queue.extend(children);
            }
            if let Some(snapshot) = futures_lite::future::block_on(read(&connection, &object, 64)) {
                if snapshot.before_caret.contains("hello") {
                    found = Some(snapshot);
                    break;
                }
            }
        }
        let snapshot = found.expect("the typed text in the accessible tree");
        eprintln!(
            "before_caret={:?} caret={} count={} read_only={}",
            snapshot.before_caret, snapshot.caret, snapshot.count, snapshot.read_only
        );
        // The focused-object scan must find the same typed text without any
        // focus event.
        let scanned =
            futures_lite::future::block_on(find_focused(&connection)).expect("the focused object");
        let scanned = futures_lite::future::block_on(read(&connection, &scanned, 64))
            .expect("the scanned text");
        assert!(
            scanned.before_caret.contains("hello"),
            "unexpected scan text: {:?}",
            scanned.before_caret
        );
    }

    #[test]
    fn read_only_needs_the_state_without_editable() {
        use atspi::{State, StateSet};
        assert!(is_read_only(&StateSet::new(State::ReadOnly)));
        assert!(!is_read_only(&StateSet::new(
            State::ReadOnly | State::Editable
        )));
        assert!(!is_read_only(&StateSet::new(State::Editable)));
        assert!(!is_read_only(&StateSet::new(State::Focusable)));
    }

    #[test]
    fn effective_typed_requires_a_real_tail() {
        assert_eq!(effective_typed("ghbdtn ", "xx ghbdtn "), Some("ghbdtn "));
        assert_eq!(effective_typed("ghbdtn ", "xx ghbdtn"), Some("ghbdtn"));
        assert_eq!(effective_typed("ghbdtn ", "xx hbdtn "), None);
        assert_eq!(effective_typed("ghbdtn ", "команда"), None);
        assert_eq!(effective_typed("ghbdtn ", ""), None);
    }

    #[test]
    fn effective_typed_keeps_short_tokens() {
        assert_eq!(effective_typed("я ", "я "), Some("я "));
        assert_eq!(effective_typed("я ", "я"), Some("я"));
    }

    #[test]
    fn cache_is_bound_to_its_focus_generation_and_ttl() {
        assert!(cache_usable(3, 3, Duration::from_millis(500)));
        assert!(!cache_usable(3, 4, Duration::from_millis(500)));
        assert!(!cache_usable(3, 3, Duration::from_secs(2)));
    }

    #[test]
    fn sensitive_fields_never_fetch_text() {
        assert!(should_read_text(false, false));
        assert!(!should_read_text(true, false));
        assert!(!should_read_text(false, true));
        assert!(!should_read_text(true, true));
    }
}
