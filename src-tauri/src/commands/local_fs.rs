use tauri::{AppHandle, State};

use super::AppState;
use edgeterm_core::error::{Result, err};
use edgeterm_core::model::{DirListing, Theme};

#[tauri::command]
pub fn local_home() -> String {
    edgeterm_core::fs_local::home()
}

#[tauri::command]
pub async fn session_cwd(state: State<'_, AppState>, id: String) -> Result<String> {
    state.sessions.query_cwd(&id).await
}

#[tauri::command]
pub fn local_hostname() -> String {
    edgeterm_core::session::cwd::local_hostname()
}

#[tauri::command]
pub async fn local_list(state: State<'_, AppState>, path: String) -> Result<DirListing> {
    state.service.local_list(path).await
}

#[tauri::command]
pub fn local_parent(path: String) -> String {
    edgeterm_core::fs_local::parent_of(&path)
}

#[tauri::command]
pub fn local_mkdir(state: State<'_, AppState>, path: String) -> Result<()> {
    state.service.local_mkdir(&path)
}

#[tauri::command]
pub fn local_create_file(state: State<'_, AppState>, path: String) -> Result<()> {
    state.service.local_create_file(&path)
}

#[tauri::command]
pub fn local_is_directory(path: String) -> bool {
    edgeterm_core::fs_local::is_directory(&path)
}

#[tauri::command]
pub fn open_local_path(path: String, with: Option<String>) -> Result<()> {
    tauri_plugin_opener::open_path(&path, with.as_deref()).map_err(err)
}

#[tauri::command]
pub async fn set_startup_theme(theme: Theme) -> Result<()> {
    edgeterm_core::store::save_startup_theme(theme)
}

#[tauri::command]
pub async fn set_startup_compatibility_mode(enabled: bool) -> Result<()> {
    edgeterm_core::store::save_startup_compatibility_mode(enabled)
}

#[tauri::command]
pub fn show_main_window(window: tauri::WebviewWindow) -> Result<()> {
    window.show().map_err(err)?;
    #[cfg(target_os = "windows")]
    {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            crate::reveal_main_window(&window);
        });
    }
    Ok(())
}

#[cfg(target_os = "windows")]
#[tauri::command]
pub fn finish_main_window(window: tauri::WebviewWindow) {
    crate::reveal_main_window(&window);
}

#[cfg(not(target_os = "windows"))]
#[tauri::command]
pub fn finish_main_window() {}

#[tauri::command]
pub fn read_clipboard_text() -> Result<String> {
    #[cfg(windows)]
    {
        if !clipboard_win::is_format_avail(clipboard_win::formats::CF_UNICODETEXT) {
            return Ok(String::new());
        }
        clipboard_win::get_clipboard_string().map_err(err)
    }
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
        let text =
            NSPasteboard::generalPasteboard().stringForType(unsafe { NSPasteboardTypeString });
        Ok(text.map(|text| text.to_string()).unwrap_or_default())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err("the page reads the clipboard on this platform".into())
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub fn write_clipboard_text(text: String) -> Result<()> {
    #[cfg(windows)]
    {
        clipboard_win::set_clipboard_string(&text).map_err(err)
    }
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
        use objc2_foundation::NSString;
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        if pasteboard.setString_forType(&NSString::from_str(&text), unsafe {
            NSPasteboardTypeString
        }) {
            Ok(())
        } else {
            Err("the pasteboard refused the text".into())
        }
    }
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub fn show_pointer(window: tauri::WebviewWindow) -> Result<()> {
    window
        .run_on_main_thread(|| objc2_app_kit::NSCursor::setHiddenUntilMouseMoves(false))
        .map_err(err)
}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
pub fn show_pointer() -> Result<()> {
    Ok(())
}

#[tauri::command]
pub fn portable_mode() -> bool {
    edgeterm_core::store::portable_data_dir().is_some()
}

#[cfg(windows)]
#[tauri::command]
pub fn open_with_dialog(path: String) -> Result<()> {
    std::process::Command::new("rundll32.exe")
        .arg("shell32.dll,OpenAs_RunDLL")
        .arg(&path)
        .spawn()
        .map_err(err)?;
    Ok(())
}

#[tauri::command]
pub fn remote_edit_path(
    state: State<'_, AppState>,
    id: String,
    remote: String,
    name: String,
) -> Result<edgeterm_core::model::RemoteEditPath> {
    state.service.remote_edit_path(&id, &remote, &name)
}

#[tauri::command]
pub fn watch_remote_edit(
    state: State<'_, AppState>,
    app: AppHandle,
    id: String,
    local: String,
    remote: String,
) -> Result<()> {
    let _ = app;
    state.service.watch_remote_edit(id, local, remote)
}

#[tauri::command]
pub fn stop_remote_edits(app: AppHandle, state: State<'_, AppState>, id: String) {
    let _ = app;
    state.service.stop_remote_edits(&id);
}
