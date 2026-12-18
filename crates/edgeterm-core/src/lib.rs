//! UI-independent EdgeTerm sessions, storage and file operations.

pub mod data;
pub mod error;
pub mod fs_local;
pub mod local_scope;
pub mod logging;
pub mod model;
pub mod remote_edit;
pub mod service;
pub mod session;
pub mod ssh_config;
pub mod store;
pub mod transfer_access;

#[cfg(test)]
mod tests;

pub use service::AppService;
