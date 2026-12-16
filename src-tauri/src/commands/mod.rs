//! Tauri IPC wrappers over the shared [`edgeterm_core::AppService`].

use std::sync::Arc;

pub mod appearance;
pub mod data;
pub mod drag_out;
pub mod local_fs;
pub mod profiles;
pub mod remote_fs;
pub mod sender;
pub mod sessions;
pub mod transfer;

pub struct AppState {
    pub service: Arc<edgeterm_core::AppService>,
}

impl AppState {
    pub fn new(service: edgeterm_core::AppService) -> Self {
        Self {
            service: Arc::new(service),
        }
    }
}

impl std::ops::Deref for AppState {
    type Target = edgeterm_core::AppService;

    fn deref(&self) -> &Self::Target {
        &self.service
    }
}

fn expect_listing(
    response: edgeterm_core::session::SftpResponse,
) -> edgeterm_core::error::Result<edgeterm_core::model::DirListing> {
    match response {
        edgeterm_core::session::SftpResponse::Listing(listing) => Ok(listing),
        _ => Err(edgeterm_core::error::AppError::new(
            "unexpected sftp response",
        )),
    }
}

fn expect_path(
    response: edgeterm_core::session::SftpResponse,
) -> edgeterm_core::error::Result<String> {
    match response {
        edgeterm_core::session::SftpResponse::Path(path) => Ok(path),
        _ => Err(edgeterm_core::error::AppError::new(
            "unexpected sftp response",
        )),
    }
}
