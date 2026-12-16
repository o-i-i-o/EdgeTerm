use tauri::State;

use super::AppState;
use edgeterm_core::error::Result;
use edgeterm_core::model::{SessionGroup, SessionProfile};

#[tauri::command]
pub fn list_profiles(state: State<'_, AppState>) -> Vec<SessionProfile> {
    state.store.list()
}

#[tauri::command]
pub fn store_recovery_warnings(state: State<'_, AppState>) -> Vec<String> {
    state.store.recovery_warnings()
}

#[tauri::command]
pub async fn save_profile(
    state: State<'_, AppState>,
    profile: SessionProfile,
) -> Result<SessionProfile> {
    state.store.save(profile)
}

#[tauri::command]
pub async fn duplicate_profile(state: State<'_, AppState>, id: String) -> Result<SessionProfile> {
    state.store.duplicate(&id)
}

#[tauri::command]
pub async fn delete_profile(state: State<'_, AppState>, id: String) -> Result<()> {
    state.store.delete(&id)
}

#[tauri::command]
pub fn list_session_groups(state: State<'_, AppState>) -> Vec<SessionGroup> {
    state.store.list_groups()
}

#[tauri::command]
pub async fn save_session_group(
    state: State<'_, AppState>,
    group: SessionGroup,
) -> Result<SessionGroup> {
    state.store.save_group(group)
}

#[tauri::command]
pub async fn delete_session_group(state: State<'_, AppState>, id: String) -> Result<()> {
    state.store.delete_group(&id)
}
