//! The only local files file transfers may touch.
//!
//! Paths come from a native dialog, drag-and-drop or the Filer, so every
//! chosen file or folder is remembered and everything else is refused.

use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::Mutex;

use crate::error::{AppError, Result};
use crate::local_scope::checked_absolute;

/// How many picks are remembered per run. A long session with many transfers
/// must not grow this without bound; the oldest pick makes way.
const MAX_PICKS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferKind {
    Read,
    Write,
}

#[derive(Clone, Debug)]
struct Grant {
    path: PathBuf,
    kind: TransferKind,
    /// A picked folder covers descendants for reads and the directory tree
    /// created beneath it for writes. A picked file remains exact-path only.
    recursive: bool,
}

#[derive(Clone, Default)]
pub struct TransferAccess {
    picked: Arc<Mutex<Vec<Grant>>>,
}

impl TransferAccess {
    /// Records a file the user picked for reading or an exact save target.
    pub fn grant(&self, path: PathBuf, kind: TransferKind) {
        self.insert(Grant {
            path,
            kind,
            recursive: false,
        });
    }

    /// Records a folder chosen in a native dialog or dropped onto the window.
    pub fn grant_directory(&self, path: PathBuf, kind: TransferKind) {
        self.insert(Grant {
            path,
            kind,
            recursive: true,
        });
    }

    fn insert(&self, grant: Grant) {
        let mut picked = self.picked.lock();
        if let Some(existing) = picked
            .iter_mut()
            .find(|known| known.path == grant.path && known.kind == grant.kind)
        {
            existing.recursive |= grant.recursive;
            return;
        }
        if picked.len() == MAX_PICKS {
            picked.remove(0);
        }
        picked.push(grant);
    }

    /// A file/folder used by an ordinary SFTP/FTP transfer. A directory
    /// picked for a recursive transfer also authorizes the entries beneath
    /// it. The grant still comes from a native dialog, a drag already
    /// accepted by the Filer, or an application-created temporary path —
    /// never from a bare IPC string.
    pub fn require_transfer(&self, path: &str, kind: TransferKind) -> Result<PathBuf> {
        let path = checked_absolute(path)?;
        let known = self.picked.lock().clone();
        let chosen = known.iter().any(|grant| {
            if grant.kind != kind {
                return false;
            }
            if grant.path == path {
                return true;
            }
            // A file grant is exact. A folder grant covers its descendants;
            // for writes that includes directories the recursive download
            // creates below the selected destination.
            grant.recursive && path.starts_with(&grant.path)
        });
        if !chosen {
            return Err(AppError::new(
                "a transfer may only use a file or folder chosen in the file dialog",
            ));
        }
        // For an existing path, never follow a final symbolic link. Parent
        // directory reparse/link races are checked again by the file layer.
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => Err(AppError::new(
                "refusing to transfer through a local symbolic link",
            )),
            Ok(_) => Ok(path),
            Err(error)
                if kind == TransferKind::Write && error.kind() == std::io::ErrorKind::NotFound =>
            {
                Ok(path)
            }
            Err(error) => Err(error.into()),
        }
    }
}
