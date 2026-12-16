use std::sync::Arc;

use tauri::State;
use tauri::ipc::Channel;

use super::{AppState, expect_listing, expect_path};
use crate::host::TauriProgress;
use edgeterm_core::error::Result;
use edgeterm_core::model::DirListing;
use edgeterm_core::session::{SftpRequest, TransferProgress};
use edgeterm_core::transfer_access::TransferKind;

#[tauri::command]
pub async fn sftp_home(state: State<'_, AppState>, id: String) -> Result<String> {
    expect_path(state.sessions.sftp(&id, SftpRequest::Home).await?)
}

#[tauri::command]
pub async fn sftp_list(state: State<'_, AppState>, id: String, path: String) -> Result<DirListing> {
    expect_listing(state.sessions.sftp(&id, SftpRequest::List { path }).await?)
}

#[tauri::command]
pub async fn sftp_canonicalize(
    state: State<'_, AppState>,
    id: String,
    path: String,
) -> Result<String> {
    expect_path(
        state
            .sessions
            .sftp(&id, SftpRequest::Canonicalize { path })
            .await?,
    )
}

#[tauri::command]
pub async fn sftp_mkdir(state: State<'_, AppState>, id: String, path: String) -> Result<()> {
    state
        .sessions
        .sftp(&id, SftpRequest::Mkdir { path })
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn sftp_create_file(state: State<'_, AppState>, id: String, path: String) -> Result<()> {
    state
        .sessions
        .sftp(&id, SftpRequest::CreateFile { path })
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn sftp_remove(
    state: State<'_, AppState>,
    id: String,
    path: String,
    is_dir: bool,
    recursive: bool,
    on_progress: Channel<TransferProgress>,
    transfer: Option<String>,
) -> Result<()> {
    let active = state.transfers.begin(transfer);
    state
        .sessions
        .sftp(
            &id,
            SftpRequest::Remove {
                path,
                is_dir,
                recursive,
                progress: Arc::new(TauriProgress::new(on_progress)),
                cancel: active.flag(),
            },
        )
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn sftp_rename(
    state: State<'_, AppState>,
    id: String,
    from: String,
    to: String,
) -> Result<()> {
    state
        .sessions
        .sftp(&id, SftpRequest::Rename { from, to })
        .await?;
    Ok(())
}

fn prepare_local(state: &AppState, local: &str, write: bool) -> Result<()> {
    edgeterm_core::local_scope::checked_absolute(local)?;
    let allowed = if write {
        state.local_scope.allows_transfer(local, true)
    } else {
        state.local_scope.allows_transfer(local, false)
    };
    if !allowed {
        state.transfer_access.require_transfer(
            local,
            if write {
                TransferKind::Write
            } else {
                TransferKind::Read
            },
        )?;
    }
    Ok(())
}

#[tauri::command]
pub async fn sftp_download(
    state: State<'_, AppState>,
    id: String,
    remote: String,
    local: String,
    on_progress: Channel<TransferProgress>,
    transfer: Option<String>,
) -> Result<()> {
    prepare_local(&state, &local, true)?;
    let active = state.transfers.begin(transfer);
    let cancel = active.flag();
    state
        .sessions
        .sftp(
            &id,
            SftpRequest::Download {
                remote,
                local,
                progress: Arc::new(TauriProgress::new(on_progress)),
                cancel,
            },
        )
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn sftp_download_directory(
    state: State<'_, AppState>,
    id: String,
    remote: String,
    local: String,
    on_progress: Channel<TransferProgress>,
    transfer: Option<String>,
) -> Result<()> {
    prepare_local(&state, &local, true)?;
    let active = state.transfers.begin(transfer);
    state
        .sessions
        .sftp(
            &id,
            SftpRequest::DownloadDirectory {
                remote,
                local,
                progress: Arc::new(TauriProgress::new(on_progress)),
                cancel: active.flag(),
            },
        )
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn sftp_upload(
    state: State<'_, AppState>,
    id: String,
    local: String,
    remote: String,
    on_progress: Channel<TransferProgress>,
    transfer: Option<String>,
) -> Result<()> {
    prepare_local(&state, &local, false)?;
    let active = state.transfers.begin(transfer);
    state
        .sessions
        .sftp(
            &id,
            SftpRequest::Upload {
                local,
                remote,
                progress: Arc::new(TauriProgress::new(on_progress)),
                cancel: active.flag(),
            },
        )
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn sftp_upload_directory(
    state: State<'_, AppState>,
    id: String,
    local: String,
    remote: String,
    on_progress: Channel<TransferProgress>,
    transfer: Option<String>,
) -> Result<()> {
    prepare_local(&state, &local, false)?;
    let active = state.transfers.begin(transfer);
    state
        .sessions
        .sftp(
            &id,
            SftpRequest::UploadDirectory {
                local,
                remote,
                progress: Arc::new(TauriProgress::new(on_progress)),
                cancel: active.flag(),
            },
        )
        .await?;
    Ok(())
}

#[tauri::command]
pub fn cancel_transfer(state: State<'_, AppState>, transfer: String) {
    state.transfers.cancel(&transfer);
}
