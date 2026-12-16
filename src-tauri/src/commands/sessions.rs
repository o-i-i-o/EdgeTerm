use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use tauri::State;

use super::AppState;
use edgeterm_core::error::{Result, err};
use edgeterm_core::model::{OpenSessionOutcome, SerialPortDesc, SessionInfo, SessionProfile};

#[tauri::command]
pub async fn open_session(
    state: State<'_, AppState>,
    profile: SessionProfile,
    session_id: String,
    reuse_session_id: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<OpenSessionOutcome> {
    state.service.clear_closed(&session_id);
    state
        .service
        .open_session(profile, session_id, reuse_session_id, cols, rows)
        .await
}

#[tauri::command]
pub fn accept_host_key(state: State<'_, AppState>, id: String) -> Result<()> {
    state.service.accept_host_key(&id)
}

#[tauri::command]
pub fn answer_auth_prompt(
    state: State<'_, AppState>,
    id: String,
    responses: Option<Vec<String>>,
) -> Result<()> {
    state.service.answer_auth_prompt(&id, responses)
}

#[tauri::command]
pub fn close_session(
    state: State<'_, AppState>,
    id: String,
    cancel_pending: Option<bool>,
) -> Result<()> {
    state
        .service
        .close_session(&id, cancel_pending.unwrap_or(false))
}

#[tauri::command]
pub fn list_sessions(state: State<'_, AppState>) -> Vec<SessionInfo> {
    state.service.sessions.list()
}

#[tauri::command]
pub fn default_recording_dir() -> String {
    edgeterm_core::session::recording::default_dir()
        .display()
        .to_string()
}

#[tauri::command]
pub async fn list_system_fonts() -> Vec<edgeterm_core::fonts::FontFamily> {
    tauri::async_runtime::spawn_blocking(edgeterm_core::fonts::system_font_families)
        .await
        .unwrap_or_default()
}

#[tauri::command]
pub async fn system_monospace_family() -> Option<String> {
    tauri::async_runtime::spawn_blocking(edgeterm_core::fonts::system_monospace_family)
        .await
        .ok()
        .flatten()
}

#[tauri::command]
pub fn write_session(state: State<'_, AppState>, id: String, data: String) -> Result<()> {
    state.service.write_text(&id, &data)
}

#[tauri::command]
pub async fn write_session_binary(
    state: State<'_, AppState>,
    id: String,
    data: String,
) -> Result<()> {
    let bytes = B64.decode(data).map_err(err)?;
    state.service.sessions.write_confirmed(&id, bytes).await
}

#[tauri::command]
pub fn resize_session(state: State<'_, AppState>, id: String, cols: u16, rows: u16) -> Result<()> {
    state.service.resize(&id, cols, rows)
}

#[tauri::command]
pub fn list_serial_ports() -> Result<Vec<SerialPortDesc>> {
    edgeterm_core::session::serial::list_ports()
}
