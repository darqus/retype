//! Single-instance guard for the agent.
//!
//! One agent per user session. Unix binds a socket in the runtime directory;
//! Windows creates a named mutex. A second launch gets
//! [`InstanceError::AlreadyRunning`] instead of starting a second daemon.

use std::fmt;

/// Why an instance guard could not be taken.
#[derive(Debug)]
pub enum InstanceError {
    /// Another agent already owns the session.
    AlreadyRunning,
    /// The guard could not be created or removed.
    Io(std::io::Error),
}

impl fmt::Display for InstanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstanceError::AlreadyRunning => f.write_str("another instance is already running"),
            InstanceError::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for InstanceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            InstanceError::Io(error) => Some(error),
            InstanceError::AlreadyRunning => None,
        }
    }
}

impl From<std::io::Error> for InstanceError {
    fn from(error: std::io::Error) -> Self {
        InstanceError::Io(error)
    }
}

/// Holds the session lock until dropped.
#[derive(Debug)]
pub struct InstanceGuard {
    _inner: imp::Guard,
}

impl InstanceGuard {
    /// Take the session lock, or report that another instance has it.
    pub fn acquire() -> Result<Self, InstanceError> {
        Ok(Self {
            _inner: imp::Guard::acquire()?,
        })
    }

    /// A listener another thread can accept commands on (Unix only).
    #[cfg(unix)]
    pub fn command_listener(&self) -> Option<std::os::unix::net::UnixListener> {
        self._inner.command_listener()
    }
}

/// Path of the running instance's command socket (Unix only).
#[cfg(unix)]
pub fn socket_path() -> std::path::PathBuf {
    imp::socket_path()
}

/// Send one command line to a running instance.
///
/// Returns false when no instance is listening.
#[cfg(unix)]
pub fn send_command(command: &str) -> bool {
    use std::io::Write;
    let Ok(mut stream) = std::os::unix::net::UnixStream::connect(socket_path()) else {
        return false;
    };
    writeln!(stream, "{command}").is_ok()
}

#[cfg(unix)]
mod imp {
    use std::ffi::OsStr;
    use std::fs;
    use std::io;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};

    use super::InstanceError;

    #[derive(Debug)]
    pub struct Guard {
        _listener: UnixListener,
        path: PathBuf,
        inode: u64,
        // Held for the whole lifetime of the guard; the kernel releases the
        // flock on drop or process exit.
        _lock_file: fs::File,
    }

    impl Guard {
        pub fn acquire() -> Result<Self, InstanceError> {
            acquire_at(&socket_path())
        }

        /// A second handle on the command socket, for the IPC thread.
        pub fn command_listener(&self) -> Option<UnixListener> {
            self._listener.try_clone().ok()
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            // Only remove the socket inode this guard bound: another process
            // or test may have replaced the path in the meantime. The flock
            // is still held while this runs.
            if let Ok(metadata) = fs::symlink_metadata(&self.path) {
                if metadata.ino() == self.inode {
                    let _ = fs::remove_file(&self.path);
                }
            }
        }
    }

    /// `$XDG_RUNTIME_DIR/retype.sock`, or a per-user file in the temp dir.
    pub fn socket_path() -> PathBuf {
        // SAFETY: geteuid has no preconditions and cannot fail.
        let uid = unsafe { libc::geteuid() };
        socket_path_from(
            std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
            uid,
            &std::env::temp_dir(),
        )
    }

    fn socket_path_from(runtime_dir: Option<&OsStr>, uid: u32, temp_dir: &Path) -> PathBuf {
        // An empty variable means unset: the socket must not land in the
        // current directory.
        if let Some(dir) = runtime_dir.filter(|dir| !dir.is_empty()) {
            return PathBuf::from(dir).join("retype.sock");
        }
        // The shared temporary directory is writable by others, so the
        // socket lives in a private subdirectory keyed by the real effective
        // UID rather than the spoofable USER environment variable.
        temp_dir.join(format!("retype-{uid}")).join("retype.sock")
    }

    fn lock_path(path: &Path) -> PathBuf {
        let mut name = path.as_os_str().to_owned();
        name.push(".lock");
        PathBuf::from(name)
    }

    fn acquire_at(path: &Path) -> Result<Guard, InstanceError> {
        if let Some(parent) = path.parent() {
            ensure_private_dir(parent)?;
        }
        let lock_file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(lock_path(path))?;
        lock_exclusive(&lock_file)?;

        let listener = match bind(path) {
            Ok(listener) => listener,
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
                if UnixStream::connect(path).is_ok() {
                    return Err(InstanceError::AlreadyRunning);
                }
                // The owner died without cleaning up: reclaim the socket.
                // Serialized by the flock, so no live peer loses its socket.
                match fs::remove_file(path) {
                    Ok(()) => {}
                    Err(remove_error) if remove_error.kind() == io::ErrorKind::NotFound => {}
                    Err(remove_error) => return Err(InstanceError::Io(remove_error)),
                }
                bind(path)?
            }
            Err(error) => return Err(InstanceError::Io(error)),
        };
        let inode = fs::symlink_metadata(path)?.ino();
        Ok(Guard {
            _listener: listener,
            path: path.to_path_buf(),
            inode,
            _lock_file: lock_file,
        })
    }

    fn lock_exclusive(file: &fs::File) -> Result<(), InstanceError> {
        loop {
            // SAFETY: `file` is an open file descriptor that stays valid for
            // the call; flock does not retain pointers into user memory.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc == 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if error.kind() == io::ErrorKind::WouldBlock {
                return Err(InstanceError::AlreadyRunning);
            }
            return Err(InstanceError::Io(error));
        }
    }

    fn bind(path: &Path) -> io::Result<UnixListener> {
        if let Some(parent) = path.parent() {
            ensure_private_dir(parent)?;
        }
        let listener = UnixListener::bind(path)?;
        // The socket reveals nothing, but keep it private to the user.
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        listener.set_nonblocking(true)?;
        Ok(listener)
    }

    /// Make sure `dir` exists as a real directory and is private.
    ///
    /// The temporary directory is shared, so a symlink planted at the
    /// directory path must not redirect the chmod (or the socket) outside of
    /// it.
    fn ensure_private_dir(dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        if !fs::symlink_metadata(dir)?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "the socket directory is not a directory",
            ));
        }
        // Keep the directory private so the socket cannot be replaced.
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
    }

    #[cfg(test)]
    mod tests {
        use std::sync::{Arc, Barrier};

        use super::*;

        fn temp_path(name: &str) -> PathBuf {
            // A private subdirectory: the tests must never chmod the shared
            // temp dir itself.
            std::env::temp_dir()
                .join(format!("retype-instance-{}-{name}", std::process::id()))
                .join("retype.sock")
        }

        #[test]
        fn a_second_instance_is_refused() {
            let path = temp_path("second");
            let _ = fs::remove_dir_all(path.parent().unwrap());
            let first = acquire_at(&path).unwrap();
            assert!(matches!(
                acquire_at(&path),
                Err(InstanceError::AlreadyRunning)
            ));
            drop(first);
            assert!(!path.exists());
            assert!(acquire_at(&path).is_ok());
            let _ = fs::remove_dir_all(path.parent().unwrap());
        }

        #[test]
        fn a_stale_socket_is_reclaimed() {
            let path = temp_path("stale");
            let _ = fs::remove_dir_all(path.parent().unwrap());
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let stale = UnixListener::bind(&path).unwrap();
            drop(stale);
            assert!(path.exists());
            let guard = acquire_at(&path).unwrap();
            assert_eq!(guard.path, path);
            drop(guard);
            let _ = fs::remove_dir_all(path.parent().unwrap());
        }

        #[test]
        fn drop_does_not_unlink_a_replaced_socket() {
            let path = temp_path("replaced");
            let _ = fs::remove_dir_all(path.parent().unwrap());
            let guard = acquire_at(&path).unwrap();
            fs::remove_file(&path).unwrap();
            let replacement = UnixListener::bind(&path).unwrap();
            drop(guard);
            assert!(
                path.exists(),
                "replacement socket must survive old guard drop"
            );
            drop(replacement);
            let _ = fs::remove_dir_all(path.parent().unwrap());
        }

        #[test]
        fn concurrent_acquire_exactly_one_wins() {
            let path = temp_path("concurrent-count");
            let _ = fs::remove_dir_all(path.parent().unwrap());
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let stale = UnixListener::bind(&path).unwrap();
            drop(stale);

            let threads = 8;
            let barrier = Arc::new(Barrier::new(threads));
            let handles: Vec<_> = (0..threads)
                .map(|_| {
                    let path = path.clone();
                    let barrier = Arc::clone(&barrier);
                    std::thread::spawn(move || {
                        barrier.wait();
                        acquire_at(&path)
                    })
                })
                .collect();
            let mut winners = 0;
            let mut held = None;
            for handle in handles {
                match handle.join().unwrap() {
                    Ok(guard) => {
                        winners += 1;
                        assert!(held.is_none(), "more than one concurrent winner");
                        held = Some(guard);
                    }
                    Err(InstanceError::AlreadyRunning) => {}
                    Err(error) => panic!("unexpected acquire error: {error}"),
                }
            }
            assert_eq!(winners, 1);
            let winner = held.unwrap();
            assert!(matches!(
                acquire_at(&path),
                Err(InstanceError::AlreadyRunning)
            ));
            drop(winner);
            assert!(!path.exists(), "winner's clean drop removes socket");
            let next = acquire_at(&path).unwrap();
            drop(next);
            assert!(!path.exists());
            let _ = fs::remove_dir_all(path.parent().unwrap());
        }

        #[test]
        fn fallback_socket_dir_uses_uid_not_user_name() {
            let temp = Path::new("/tmp");
            assert_eq!(
                socket_path_from(None, 12345, temp),
                PathBuf::from("/tmp/retype-12345/retype.sock")
            );
            assert_eq!(
                socket_path_from(Some(OsStr::new("")), 4242, temp),
                PathBuf::from("/tmp/retype-4242/retype.sock")
            );
            assert_eq!(
                socket_path_from(Some(OsStr::new("/run/user/7")), 42, temp),
                PathBuf::from("/run/user/7/retype.sock")
            );
        }

        #[test]
        fn a_symlinked_socket_directory_is_refused() {
            let base = std::env::temp_dir()
                .join(format!("retype-instance-symlink-{}", std::process::id()));
            let _ = fs::remove_dir_all(&base);
            fs::create_dir_all(base.join("real")).unwrap();
            std::os::unix::fs::symlink(base.join("real"), base.join("link")).unwrap();
            assert!(acquire_at(&base.join("link").join("retype.sock")).is_err());
            let _ = fs::remove_dir_all(&base);
        }

        #[test]
        fn the_socket_is_private() {
            let path = temp_path("private");
            let _ = fs::remove_dir_all(path.parent().unwrap());
            let guard = acquire_at(&path).unwrap();
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
            drop(guard);
            let _ = fs::remove_dir_all(path.parent().unwrap());
        }
    }
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    use super::InstanceError;

    const NAME: &str = "Local\\retype-single-instance";

    #[derive(Debug)]
    pub struct Guard {
        handle: HANDLE,
    }

    impl Guard {
        pub fn acquire() -> Result<Self, InstanceError> {
            let name = wide(NAME);
            // SAFETY: `name` is NUL-terminated UTF-16 and outlives the call;
            // the returned handle is checked before use.
            let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
            if handle.is_null() {
                return Err(InstanceError::Io(std::io::Error::last_os_error()));
            }
            // SAFETY: called right after CreateMutexW, which reports whether
            // the named mutex already existed through the last error.
            if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
                // SAFETY: we own the handle and close it exactly once here.
                unsafe { CloseHandle(handle) };
                return Err(InstanceError::AlreadyRunning);
            }
            Ok(Self { handle })
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            // SAFETY: the handle came from CreateMutexW and is owned by the
            // guard, so it is closed exactly once.
            unsafe { CloseHandle(self.handle) };
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }
}
