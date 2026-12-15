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
    use std::fs;
    use std::io;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};

    use super::InstanceError;

    #[derive(Debug)]
    pub struct Guard {
        _listener: UnixListener,
        path: PathBuf,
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
            let _ = fs::remove_file(&self.path);
        }
    }

    /// `$XDG_RUNTIME_DIR/retype.sock`, or a per-user file in the temp dir.
    pub fn socket_path() -> PathBuf {
        if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
            return PathBuf::from(dir).join("retype.sock");
        }
        // The shared temporary directory is writable by others, so the
        // socket lives in a private subdirectory instead of a predictable
        // file name.
        let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
        std::env::temp_dir()
            .join(format!("retype-{user}"))
            .join("retype.sock")
    }

    fn acquire_at(path: &Path) -> Result<Guard, InstanceError> {
        match bind(path) {
            Ok(listener) => Ok(Guard {
                _listener: listener,
                path: path.to_path_buf(),
            }),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
                if UnixStream::connect(path).is_ok() {
                    return Err(InstanceError::AlreadyRunning);
                }
                // The owner died without cleaning up: reclaim the socket.
                let _ = fs::remove_file(path);
                let listener = bind(path)?;
                Ok(Guard {
                    _listener: listener,
                    path: path.to_path_buf(),
                })
            }
            Err(error) => Err(InstanceError::Io(error)),
        }
    }

    fn bind(path: &Path) -> io::Result<UnixListener> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            // Keep the directory private so the socket cannot be replaced.
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
        let listener = UnixListener::bind(path)?;
        // The socket reveals nothing, but keep it private to the user.
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        listener.set_nonblocking(true)?;
        Ok(listener)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn temp_path(name: &str) -> PathBuf {
            std::env::temp_dir().join(format!(
                "retype-instance-{}-{name}.sock",
                std::process::id()
            ))
        }

        #[test]
        fn a_second_instance_is_refused() {
            let path = temp_path("second");
            let _ = fs::remove_file(&path);
            let first = acquire_at(&path).unwrap();
            assert!(matches!(
                acquire_at(&path),
                Err(InstanceError::AlreadyRunning)
            ));
            drop(first);
            assert!(acquire_at(&path).is_ok());
        }

        #[test]
        fn a_stale_socket_is_reclaimed() {
            let path = temp_path("stale");
            let _ = fs::remove_file(&path);
            let stale = UnixListener::bind(&path).unwrap();
            drop(stale);
            assert!(path.exists());
            let guard = acquire_at(&path).unwrap();
            assert_eq!(guard.path, path);
        }

        #[test]
        fn the_socket_is_private() {
            let path = temp_path("private");
            let _ = fs::remove_file(&path);
            let _guard = acquire_at(&path).unwrap();
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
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
