//! UI-free application facade used by both the native and Tauri frontends.

use std::path::Path;
use std::sync::Arc;

use crate::error::{AppError, ErrorKind, Result};
use crate::local_scope::LocalScope;
use crate::model::{
    DirListing, LocalCopySummary, OpenSessionOutcome, RemoteEditPath, SessionKind, SessionProfile,
};
use crate::remote_edit::{RemoteEditSink, RemoteEdits};
use crate::session::auth::AuthPrompts;
use crate::session::host_keys::HostKeyChanges;
use crate::session::ssh::{ConnectOutcome, SftpConnectOutcome, SshTransports};
use crate::session::transfer::Transfers;
use crate::session::{
    self, EventSink, ProgressSink, SessionCommand, SessionHandle, SessionManager, SftpRequest,
    SftpResponse,
};
use crate::store::Store;
use crate::transfer_access::{TransferAccess, TransferKind};

pub struct AppService {
    pub sessions: Arc<SessionManager>,
    pub store: Arc<Store>,
    pub remote_edits: RemoteEdits,
    pub auth_prompts: AuthPrompts,
    pub host_key_changes: HostKeyChanges,
    pub transfers: Transfers,
    pub ssh_transports: SshTransports,
    pub transfer_access: TransferAccess,
    pub local_scope: LocalScope,
    events: Arc<dyn EventSink>,
    remote_events: Arc<dyn RemoteEditSink>,
    closed_connects: parking_lot::Mutex<std::collections::HashSet<String>>,
}

impl AppService {
    pub fn new(events: Arc<dyn EventSink>, remote_events: Arc<dyn RemoteEditSink>) -> Self {
        Self {
            sessions: Arc::new(SessionManager::default()),
            store: Arc::new(Store::load()),
            remote_edits: RemoteEdits::default(),
            auth_prompts: AuthPrompts::default(),
            host_key_changes: HostKeyChanges::default(),
            transfers: Transfers::default(),
            ssh_transports: SshTransports::default(),
            transfer_access: TransferAccess::default(),
            local_scope: LocalScope::default(),
            events,
            remote_events,
            closed_connects: Default::default(),
        }
    }

    pub fn events(&self) -> Arc<dyn EventSink> {
        self.events.clone()
    }

    pub async fn open_session(
        &self,
        profile: SessionProfile,
        session_id: String,
        reuse_session_id: Option<String>,
        cols: u16,
        rows: u16,
    ) -> Result<OpenSessionOutcome> {
        let name = profile.name.clone();
        let outcome = self
            .start_session(profile, session_id, reuse_session_id, cols, rows)
            .await;
        if let Err(error) = &outcome
            && error.kind() != ErrorKind::Cancelled
        {
            crate::log_error!("session {name} could not be opened: {error}");
        }
        outcome
    }

    async fn start_session(
        &self,
        profile: SessionProfile,
        session_id: String,
        reuse_session_id: Option<String>,
        cols: u16,
        rows: u16,
    ) -> Result<OpenSessionOutcome> {
        let id = if session_id.is_empty() {
            uuid::Uuid::new_v4().to_string()
        } else {
            session_id
        };
        if self.closed_connects.lock().remove(&id) {
            return Err(AppError::cancelled(format!(
                "connection for {id} was closed"
            )));
        }
        let connecting = self.ssh_transports.begin_connect(&id);
        if connecting.cancellation().is_cancelled() {
            return Err(AppError::cancelled(format!(
                "connection for {id} was closed"
            )));
        }

        let profile = if !profile.id.is_empty() {
            match self.store.get(&profile.id)? {
                Some(saved) => merge_secrets(saved, profile),
                None => profile,
            }
        } else {
            profile
        };

        let (tx, rx) = tokio::sync::mpsc::channel(session::COMMAND_QUEUE);
        let events = self.events.clone();
        let info = session::make_info(&id, &profile);
        let start_recording = || -> Result<Option<session::recording::Recorder>> {
            if !profile.record {
                return Ok(None);
            }
            session::recording::Recorder::start(&id, &profile).map(Some)
        };

        let close_cancel = Arc::new(session::CancelFlag::default());
        let mut close_socket = None;
        let owner_thread = match profile.kind {
            SessionKind::Ftp => {
                let connect_profile = profile.clone();
                let conn =
                    tokio::task::spawn_blocking(move || session::ftp::connect(&connect_profile))
                        .await
                        .map_err(|e| AppError::new(format!("ftp connection task failed: {e}")))??;
                let (thread, socket) = session::ftp::spawn(
                    events.clone(),
                    id.clone(),
                    conn,
                    rx,
                    close_cancel.clone(),
                )?;
                close_socket = socket;
                Some(thread)
            }
            SessionKind::Local => {
                let recorder = start_recording()?;
                session::local::spawn(
                    events.clone(),
                    id.clone(),
                    &profile,
                    rx,
                    recorder,
                    cols,
                    rows,
                )?;
                None
            }
            SessionKind::Serial => {
                let recorder = start_recording()?;
                Some(session::serial::spawn(
                    events.clone(),
                    id.clone(),
                    &profile,
                    rx,
                    recorder,
                )?)
            }
            SessionKind::Telnet => {
                let stream = session::telnet::connect(&profile).await?;
                let recorder = start_recording()?;
                session::telnet::spawn(
                    events.clone(),
                    id.clone(),
                    stream,
                    profile.port.unwrap_or(session::telnet::DEFAULT_PORT),
                    rx,
                    recorder,
                    session::telnet::AutoLogin::new(&profile, std::time::Instant::now()),
                );
                None
            }
            SessionKind::Ssh => {
                let shared = match reuse_session_id
                    .as_ref()
                    .and_then(|reuse| self.ssh_transports.get(reuse))
                {
                    Some(transport) => Some(
                        session::ssh::connect_on(transport, &profile, &connecting.cancellation())
                            .await?,
                    ),
                    None => None,
                };
                let conn = match shared {
                    Some(conn) => conn,
                    None => {
                        let prompter = session::auth::AuthPrompter::ui(
                            events.as_ref(),
                            &self.auth_prompts,
                            &id,
                        );
                        match session::ssh::connect(
                            &profile,
                            &self.store.jump_chain(&profile)?,
                            &prompter,
                            &connecting.cancellation(),
                        )
                        .await?
                        {
                            ConnectOutcome::Ready(conn) => conn,
                            ConnectOutcome::HostKeyChanged(change) => {
                                return Ok(OpenSessionOutcome::HostKeyChanged {
                                    change: self.host_key_changes.register(change),
                                });
                            }
                        }
                    }
                };
                self.ssh_transports.register(&id, &conn.transport());
                let recorder = start_recording()?;
                session::ssh::spawn(events.clone(), id.clone(), conn, rx, recorder);
                None
            }
            SessionKind::Sftp => {
                let shared = match reuse_session_id
                    .as_ref()
                    .and_then(|reuse| self.ssh_transports.get(reuse))
                {
                    Some(transport) => Some(session::ssh::connect_sftp_on(transport, &profile)?),
                    None => None,
                };
                let conn = match shared {
                    Some(conn) => conn,
                    None => {
                        let prompter = session::auth::AuthPrompter::ui(
                            events.as_ref(),
                            &self.auth_prompts,
                            &id,
                        );
                        match session::ssh::connect_sftp(
                            &profile,
                            &self.store.jump_chain(&profile)?,
                            &prompter,
                            &connecting.cancellation(),
                        )
                        .await?
                        {
                            SftpConnectOutcome::Ready(conn) => conn,
                            SftpConnectOutcome::HostKeyChanged(change) => {
                                return Ok(OpenSessionOutcome::HostKeyChanged {
                                    change: self.host_key_changes.register(change),
                                });
                            }
                        }
                    }
                };
                self.ssh_transports.register(&id, &conn.transport());
                session::ssh::spawn_sftp(events.clone(), id.clone(), conn, rx);
                None
            }
        };

        let mut closed = self.closed_connects.lock();
        if closed.contains(&id) || connecting.cancellation().is_cancelled() {
            closed.remove(&id);
            drop(closed);
            close_cancel.cancel();
            if let Some(socket) = &close_socket {
                let _ = socket.shutdown(std::net::Shutdown::Both);
            }
            let _ = tx.try_send(SessionCommand::Close);
            drop(tx);
            if let Some(thread) = owner_thread {
                if info.kind == SessionKind::Serial {
                    let _ = thread.join();
                }
            }
            return Err(AppError::cancelled(format!(
                "session {id} was closed while connecting"
            )));
        }

        self.sessions.insert(SessionHandle {
            info: info.clone(),
            tx,
            encoding: session::encoding::terminal_encoding(&profile),
            owner_thread,
            close_cancel,
            close_socket,
        });
        drop(closed);
        Ok(OpenSessionOutcome::Connected { info })
    }

    pub fn accept_host_key(&self, id: &str) -> Result<()> {
        let change = self.host_key_changes.peek(id).ok_or_else(|| {
            AppError::new("this host key change is no longer waiting for a decision")
        })?;
        session::ssh::accept_host_key(&change.host, change.port, &change.public_key)?;
        self.host_key_changes.forget(id);
        Ok(())
    }

    pub fn answer_auth_prompt(&self, id: &str, responses: Option<Vec<String>>) -> Result<()> {
        self.auth_prompts.answer(id, responses)
    }

    pub fn close_session(&self, id: &str, cancel_pending: bool) -> Result<()> {
        self.closed_connects.lock().insert(id.to_string());
        self.ssh_transports.cancel_connect(id, cancel_pending);
        self.ssh_transports.forget(id);
        if let Some(handle) = self.sessions.remove(id) {
            self.closed_connects.lock().remove(id);
            handle.close_cancel.cancel();
            if let Some(socket) = &handle.close_socket {
                let _ = socket.shutdown(std::net::Shutdown::Both);
            }
            let _ = handle.tx.try_send(SessionCommand::Close);
            drop(handle.tx);
            if let Some(owner_thread) = handle.owner_thread
                && handle.info.kind == SessionKind::Serial
            {
                owner_thread.join().map_err(|_| {
                    AppError::new(format!("serial session {id} panicked while closing"))
                })?;
            }
        }
        Ok(())
    }

    /// Allows an explicit reconnect to reuse an id whose connection was closed.
    pub fn clear_closed(&self, id: &str) {
        self.closed_connects.lock().remove(id);
    }

    pub fn write_text(&self, id: &str, text: &str) -> Result<()> {
        self.sessions.write_text(id, text)
    }

    pub fn write_binary(&self, id: &str, bytes: &[u8]) -> Result<()> {
        self.sessions.write_binary(id, bytes)
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<()> {
        self.sessions
            .send(id, SessionCommand::Resize { cols, rows })
    }

    pub async fn sftp(&self, id: &str, request: SftpRequest) -> Result<SftpResponse> {
        self.sessions.sftp(id, request).await
    }

    pub async fn list_remote(&self, id: &str, path: String) -> Result<DirListing> {
        match self.sftp(id, SftpRequest::List { path }).await? {
            SftpResponse::Listing(listing) => Ok(listing),
            _ => Err(AppError::new("unexpected remote listing response")),
        }
    }

    pub async fn remote_home(&self, id: &str) -> Result<String> {
        match self.sftp(id, SftpRequest::Home).await? {
            SftpResponse::Path(path) => Ok(path),
            _ => Err(AppError::new("unexpected remote path response")),
        }
    }

    pub async fn remote_mkdir(&self, id: &str, path: String) -> Result<()> {
        self.sftp(id, SftpRequest::Mkdir { path }).await?;
        Ok(())
    }

    pub async fn remote_rename(&self, id: &str, from: String, to: String) -> Result<()> {
        self.sftp(id, SftpRequest::Rename { from, to }).await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn transfer<F>(&self, id: &str, transfer_id: Option<String>, build: F) -> Result<()>
    where
        F: FnOnce(session::CancelFlag) -> SftpRequest,
    {
        let active = self.transfers.begin(transfer_id);
        let request = build(active.flag());
        self.sftp(id, request).await?;
        Ok(())
    }

    pub fn cancel_transfer(&self, id: &str) {
        self.transfers.cancel(id);
    }

    pub async fn local_list(&self, path: String) -> Result<DirListing> {
        let listing = tokio::task::spawn_blocking(move || crate::fs_local::list(&path))
            .await
            .map_err(|error| AppError::new(format!("local listing task failed: {error}")))??;
        self.local_scope.grant(Path::new(&listing.path));
        Ok(listing)
    }

    pub fn local_mkdir(&self, path: &str) -> Result<()> {
        self.local_scope.require_entry(path)?;
        crate::fs_local::mkdir(path)
    }

    pub fn local_create_file(&self, path: &str) -> Result<()> {
        self.local_scope.require_entry(path)?;
        crate::fs_local::create_file(path)
    }

    pub fn local_rename(&self, from: &str, to: &str) -> Result<()> {
        self.local_scope.require_entry(from)?;
        self.local_scope.require_entry(to)?;
        crate::fs_local::rename(from, to)
    }

    pub async fn local_copy_into(
        &self,
        source: String,
        destination: String,
    ) -> Result<LocalCopySummary> {
        self.local_scope.require_dir(&destination)?;
        let progress = session::no_progress();
        tokio::task::spawn_blocking(move || {
            crate::fs_local::copy_into(&source, &destination, progress.as_ref())
        })
        .await
        .map_err(|error| AppError::new(format!("local copy task failed: {error}")))?
    }

    pub async fn remove_with_cancel(
        &self,
        path: String,
        is_dir: bool,
        recursive: bool,
        progress: Arc<dyn ProgressSink>,
        transfer_id: String,
    ) -> Result<()> {
        self.local_scope.require_entry(&path)?;
        let active = self.transfers.begin(Some(transfer_id));
        let cancel = active.flag();
        tokio::task::spawn_blocking(move || {
            crate::fs_local::remove(&path, is_dir, recursive, progress.as_ref(), &cancel)
        })
        .await
        .map_err(|error| AppError::new(format!("local remove task failed: {error}")))?
    }

    pub fn prepare_download(&self, local: &str) -> Result<()> {
        crate::local_scope::checked_absolute(local)?;
        if !self.local_scope.allows_transfer(local, true) {
            self.transfer_access
                .require_transfer(local, TransferKind::Write)?;
        }
        Ok(())
    }

    pub fn prepare_upload(&self, local: &str) -> Result<()> {
        crate::local_scope::checked_absolute(local)?;
        if !self.local_scope.allows_transfer(local, false) {
            self.transfer_access
                .require_transfer(local, TransferKind::Read)?;
        }
        Ok(())
    }

    pub fn grant_picked_path(&self, path: impl Into<std::path::PathBuf>, write: bool) {
        self.transfer_access.grant(
            path.into(),
            if write {
                TransferKind::Write
            } else {
                TransferKind::Read
            },
        );
    }

    pub fn grant_picked_directory(&self, path: impl Into<std::path::PathBuf>, write: bool) {
        self.transfer_access.grant_directory(
            path.into(),
            if write {
                TransferKind::Write
            } else {
                TransferKind::Read
            },
        );
    }

    pub fn remote_edit_path(&self, id: &str, remote: &str, name: &str) -> Result<RemoteEditPath> {
        let (path, reuse) = self.remote_edits.local_path(id, remote, name)?;
        self.transfer_access.grant(path.clone(), TransferKind::Read);
        self.transfer_access
            .grant(path.clone(), TransferKind::Write);
        Ok(RemoteEditPath {
            path: path.to_string_lossy().into_owned(),
            reuse,
        })
    }

    pub fn watch_remote_edit(&self, id: String, local: String, remote: String) -> Result<()> {
        self.remote_edits.watch(
            self.sessions.clone(),
            self.remote_events.clone(),
            id,
            std::path::PathBuf::from(local),
            remote,
        )
    }

    pub fn stop_remote_edits(&self, id: &str) {
        self.remote_edits
            .stop_session(self.remote_events.clone(), id);
    }

    pub fn stop_all_remote_edits(&self) {
        self.remote_edits.stop_all(self.remote_events.clone());
    }
}

fn merge_secrets(mut saved: SessionProfile, incoming: SessionProfile) -> SessionProfile {
    if incoming.password.is_some() {
        saved.password = incoming.password;
    }
    if incoming.passphrase.is_some() {
        saved.passphrase = incoming.passphrase;
    }
    saved
}
