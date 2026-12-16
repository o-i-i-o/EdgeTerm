//! UI-independent EdgeTerm sessions, storage and file operations.

pub mod data;
pub mod error;
pub mod fonts;
pub mod fs_local;
pub mod graphics_compat;
pub mod local_scope;
pub mod logging;
pub mod model;
#[cfg(any(target_os = "linux", all(test, unix)))]
pub mod nvidia_quirk;
pub mod remote_edit;
pub mod service;
pub mod session;
pub mod ssh_config;
pub mod store;
pub mod transfer_access;
pub mod transfer_io;

#[cfg(test)]
mod tests;

pub use service::AppService;
