//! Single-instance activation for the native build.
//!
//! A second launch connects to the first instance's local socket, asks it to
//! raise and focus its window, and exits. Unix domain sockets are used on
//! Unix platforms; elsewhere the check is skipped so the app still starts.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(unix)]
use std::io::{Read as _, Write as _};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(unix)]
use std::time::Duration;

/// Shared flag set by the listener thread when another instance asks to
/// activate the window.
#[derive(Clone, Default)]
pub struct ActivationFlag(Arc<AtomicBool>);

impl ActivationFlag {
    /// Returns `true` once per incoming activation request.
    pub fn take(&self) -> bool {
        self.0.swap(false, Ordering::SeqCst)
    }

    fn signal(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Guard owned by the running instance; removes the socket on drop.
pub struct SingleInstance {
    #[cfg(unix)]
    socket: PathBuf,
    #[cfg(unix)]
    listener: Option<UnixListener>,
}

impl SingleInstance {
    /// Starts listening for activation requests. The listener thread exits
    /// when the process exits.
    pub fn spawn_listener(&mut self, ctx: egui::Context, activation: ActivationFlag) {
        #[cfg(unix)]
        {
            let Some(listener) = self.listener.take() else {
                return;
            };
            std::thread::Builder::new()
                .name("edgeterm-single-instance".into())
                .spawn(move || {
                    loop {
                        match listener.accept() {
                            Ok((mut stream, _)) => {
                                let mut buffer = [0_u8; 64];
                                let _ = stream.read(&mut buffer);
                                activation.signal();
                                ctx.request_repaint();
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                                std::thread::sleep(Duration::from_millis(120));
                            }
                            Err(_) => break,
                        }
                    }
                })
                .ok();
        }
        #[cfg(not(unix))]
        {
            let _ = (ctx, activation);
        }
    }
}

#[cfg(unix)]
fn socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
    dir.join(format!("edgeterm-{}.sock", sanitize(&user)))
}

#[cfg(unix)]
fn sanitize(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(unix)]
fn bind_listener(path: &PathBuf) -> std::io::Result<UnixListener> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Returns `Ok(Some(instance))` for the first instance, or `Ok(None)` after
/// asking an already-running instance to activate its window. `Err` means the
/// socket could not be created; the caller should continue without single
/// instance handling.
#[cfg(unix)]
pub fn acquire_or_activate() -> Result<Option<SingleInstance>, String> {
    acquire_or_activate_at(&socket_path())
}

#[cfg(unix)]
fn acquire_or_activate_at(path: &PathBuf) -> Result<Option<SingleInstance>, String> {
    if let Ok(mut stream) = UnixStream::connect(path) {
        let _ = stream.write_all(b"activate\n");
        let _ = stream.flush();
        return Ok(None);
    }
    let listener = bind_listener(path).map_err(|error| error.to_string())?;
    Ok(Some(SingleInstance {
        socket: path.clone(),
        listener: Some(listener),
    }))
}

#[cfg(not(unix))]
pub fn acquire_or_activate() -> Result<Option<SingleInstance>, String> {
    Ok(Some(SingleInstance {}))
}

#[cfg(unix)]
impl Drop for SingleInstance {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
    }
}

#[cfg(all(test, unix))]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn second_instance_wakes_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.sock");
        let mut first = acquire_or_activate_at(&path)
            .unwrap()
            .expect("first instance owns socket");
        let activation = ActivationFlag::default();
        let ctx = egui::Context::default();
        first.spawn_listener(ctx, activation.clone());
        let second = acquire_or_activate_at(&path).unwrap();
        assert!(second.is_none());
        for _ in 0..50 {
            if activation.take() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("second instance did not activate the first");
    }

    #[test]
    fn socket_path_is_sanitized() {
        assert_eq!(sanitize("alice/bob"), "alice_bob");
    }
}
