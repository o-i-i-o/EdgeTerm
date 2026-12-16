use std::path::Path;

use tauri::State;

use super::AppState;
use edgeterm_core::error::Result;
use edgeterm_core::model::{APP_DATA_APP, APP_DATA_FORMAT, AppData, DataSummary};
use edgeterm_core::ssh_config::{SshConfigPreview, SshImportSummary};
use edgeterm_core::store;

#[tauri::command]
pub async fn export_session_data(
    state: State<'_, AppState>,
    path: String,
    exported_at: String,
) -> Result<DataSummary> {
    edgeterm_core::data::require_data_file_path(&path)?;
    let mut data = state.store.snapshot();
    data.exported_at = Some(exported_at);
    data.settings = None;
    let summary = DataSummary {
        profiles: data.profiles.len(),
        groups: data.groups.len(),
        sender_commands: data.sender_commands.len(),
        skipped_sender_commands: 0,
    };
    write_data_file(&path, &data).await?;
    Ok(summary)
}

#[tauri::command]
pub async fn export_settings_data(
    path: String,
    settings: serde_json::Value,
    exported_at: String,
) -> Result<()> {
    edgeterm_core::data::require_data_file_path(&path)?;
    let data = AppData {
        app: APP_DATA_APP.to_string(),
        format: APP_DATA_FORMAT,
        exported_at: Some(exported_at),
        settings: Some(settings),
        profiles: Vec::new(),
        groups: Vec::new(),
        sender_commands: Vec::new(),
    };
    write_data_file(&path, &data).await
}

async fn write_data_file(path: &str, data: &AppData) -> Result<()> {
    let payload = serde_json::to_string_pretty(data)?;
    let path = path.to_string();
    tokio::task::spawn_blocking(move || store::write_owner_only(Path::new(&path), &payload))
        .await
        .map_err(|error| {
            edgeterm_core::error::AppError::new(format!("export task failed: {error}"))
        })?
}

#[tauri::command]
pub fn read_app_data(path: String) -> Result<AppData> {
    edgeterm_core::data::read_app_data(path)
}

#[tauri::command]
pub async fn import_app_data(state: State<'_, AppState>, data: AppData) -> Result<DataSummary> {
    if data.profiles.is_empty() && data.groups.is_empty() && data.sender_commands.is_empty() {
        return Err(edgeterm_core::error::AppError::new(
            "the file contains no sessions: use Import Settings for a settings file",
        ));
    }
    state.store.import_data(data)
}

#[tauri::command]
pub fn default_ssh_config_path() -> String {
    edgeterm_core::ssh_config::Context::from_environment()
        .default_config_path()
        .to_string_lossy()
        .into_owned()
}

#[tauri::command]
pub fn read_ssh_config(state: State<'_, AppState>, path: String) -> Result<SshConfigPreview> {
    let context = edgeterm_core::ssh_config::Context::from_environment();
    edgeterm_core::ssh_config::preview(&state.store, Path::new(&path), &context)
}

#[tauri::command]
pub async fn import_ssh_config(
    state: State<'_, AppState>,
    path: String,
    aliases: Vec<String>,
    group_id: Option<String>,
) -> Result<SshImportSummary> {
    let context = edgeterm_core::ssh_config::Context::from_environment();
    let entries = edgeterm_core::ssh_config::parse_file(Path::new(&path), &context)?;
    edgeterm_core::ssh_config::import(&state.store, &entries, &aliases, group_id, &context)
}
