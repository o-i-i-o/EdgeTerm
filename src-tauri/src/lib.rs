mod commands;
mod host;
mod window_state;

pub use edgeterm_core::log_error;

#[cfg(target_os = "macos")]
mod file_promise;

use std::sync::Arc;

use commands::AppState;
use edgeterm_core::model::Theme;
use edgeterm_core::store;
use tauri::Manager;
use window_state::{Observation, WindowMemory};

const DARK_BACKGROUND: tauri::window::Color = tauri::window::Color(0x18, 0x18, 0x18, 0xff);
const LIGHT_BACKGROUND: tauri::window::Color = tauri::window::Color(0xf8, 0xf8, 0xf8, 0xff);
const SERIALX_DARK_BACKGROUND: tauri::window::Color = tauri::window::Color(0x0f, 0x11, 0x16, 0xff);
const SERIALX_LIGHT_BACKGROUND: tauri::window::Color = tauri::window::Color(0xf4, 0xf4, 0xf2, 0xff);

#[cfg(target_os = "windows")]
static STARTUP_REVEALED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "windows")]
fn set_startup_cloak(
    window: &tauri::WebviewWindow,
    cloaked: bool,
) -> std::result::Result<(), String> {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
    let hwnd =
        window.hwnd().map_err(|error| error.to_string())?.0 as windows_sys::Win32::Foundation::HWND;
    let value: i32 = i32::from(cloaked);
    let result = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK as u32,
            &value as *const i32 as *const std::ffi::c_void,
            std::mem::size_of_val(&value) as u32,
        )
    };
    if result < 0 {
        return Err(format!(
            "DwmSetWindowAttribute(DWMWA_CLOAK) failed: {result:#x}"
        ));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn reveal_main_window(window: &tauri::WebviewWindow) {
    use std::sync::atomic::Ordering;
    if STARTUP_REVEALED
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    if set_startup_cloak(window, false).is_err() {
        STARTUP_REVEALED.store(false, Ordering::SeqCst);
        return;
    }
    let _ = window.set_focus();
}

fn min_dimension(value: Option<f64>) -> u32 {
    value.unwrap_or(0.0).clamp(0.0, f64::from(u32::MAX)) as u32
}

fn create_main_window(app: &tauri::App) -> tauri::Result<()> {
    let config = app
        .config()
        .app
        .windows
        .first()
        .cloned()
        .unwrap_or_default();
    let remembered = store::startup_window().map(|geometry| {
        let min = (
            min_dimension(config.min_width),
            min_dimension(config.min_height),
        );
        window_state::fit(geometry, min, work_area(app))
    });
    app.manage(WindowMemory::new(remembered));
    let mut builder = tauri::WebviewWindowBuilder::from_config(app.handle(), &config)?
        .enable_clipboard_access()
        .background_color(match store::startup_theme() {
            Theme::Dark => DARK_BACKGROUND,
            Theme::Light => LIGHT_BACKGROUND,
            Theme::SerialxDark => SERIALX_DARK_BACKGROUND,
            Theme::SerialxLight => SERIALX_LIGHT_BACKGROUND,
        });
    if let Some(geometry) = remembered {
        builder = builder
            .inner_size(f64::from(geometry.width), f64::from(geometry.height))
            .maximized(geometry.maximized);
    }
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        builder = builder.decorations(false);
    }
    let window = builder.visible(false).build()?;
    #[cfg(target_os = "windows")]
    let _ = set_startup_cloak(&window, true);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(4));
        if !window.is_visible().unwrap_or(false) {
            let _ = window.show();
        }
        #[cfg(target_os = "windows")]
        reveal_main_window(&window);
    });
    Ok(())
}

fn work_area(app: &tauri::App) -> Option<(u32, u32)> {
    let monitor = app.primary_monitor().ok().flatten()?;
    let size = monitor
        .work_area()
        .size
        .to_logical::<u32>(monitor.scale_factor());
    (size.width > 0 && size.height > 0).then_some((size.width, size.height))
}

fn observe(window: &tauri::Window) -> Option<Observation> {
    let size = window
        .inner_size()
        .ok()?
        .to_logical::<u32>(window.scale_factor().ok()?);
    Some(Observation {
        width: size.width,
        height: size.height,
        minimized: window.is_minimized().ok()?,
        maximized: window.is_maximized().ok()?,
        fullscreen: window.is_fullscreen().ok()?,
    })
}

#[tauri::command]
fn window_control(window: tauri::Window, action: String) -> std::result::Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IsZoomed, PostMessageW, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE, WM_SYSCOMMAND,
        };
        let hwnd =
            window.hwnd().map_err(|e| e.to_string())?.0 as windows_sys::Win32::Foundation::HWND;
        let command = match action.as_str() {
            "minimize" => SC_MINIMIZE,
            "toggle-maximize" => {
                if unsafe { IsZoomed(hwnd) } != 0 {
                    SC_RESTORE
                } else {
                    SC_MAXIMIZE
                }
            }
            other => return Err(format!("unknown window action: {other}")),
        };
        if unsafe { PostMessageW(hwnd, WM_SYSCOMMAND, command as usize, 0) } == 0 {
            return Err(format!("failed to post WM_SYSCOMMAND for {action}"));
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        match action.as_str() {
            "minimize" => window.minimize().map_err(|e| e.to_string()),
            "toggle-maximize" => {
                if window.is_maximized().map_err(|e| e.to_string())? {
                    window.unmaximize().map_err(|e| e.to_string())
                } else {
                    window.maximize().map_err(|e| e.to_string())
                }
            }
            other => Err(format!("unknown window action: {other}")),
        }
    }
}

#[cfg(target_os = "macos")]
fn install_menu(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
    let package = app.package_info();
    let about = PredefinedMenuItem::about(app, Some(&package.name), None)?;
    let quit = PredefinedMenuItem::quit(app, None)?;
    let app_menu = Submenu::with_items(app, &package.name, true, &[&about, &quit])?;
    let close = MenuItem::with_id(app, "close-tab", "Close Tab", true, Some("Cmd+W"))?;
    let edit_menu = Submenu::with_items(app, "Edit", true, &[&close])?;
    let menu = Menu::with_items(app, &[&app_menu, &edit_menu])?;
    app.set_menu(menu)?;
    app.on_menu_event(|app, event| {
        if event.id() == "close-tab" {
            let _ = app.emit("menu:close-tab", ());
        }
    });
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    edgeterm_core::logging::install();
    #[cfg(target_os = "windows")]
    if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none()
        && let Some(dir) = store::portable_data_dir()
    {
        unsafe { std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", dir.join("webview")) };
    }
    #[cfg(target_os = "linux")]
    edgeterm_core::nvidia_quirk::apply();
    edgeterm_core::graphics_compat::apply();
    let builder = tauri::Builder::default();
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }));
    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            #[cfg(desktop)]
            app.handle()
                .plugin(tauri_plugin_updater::Builder::new().build())?;
            create_main_window(app)?;
            #[cfg(target_os = "macos")]
            install_menu(app)?;
            std::thread::spawn(|| {
                edgeterm_core::remote_edit::clean_leftovers();
                edgeterm_core::fs_local::clean_drag_staging();
            });
            let handle = app.handle().clone();
            let events = Arc::new(host::TauriHost::new(handle.clone()));
            let remote = Arc::new(host::TauriRemote::new(handle));
            app.manage(AppState::new(edgeterm_core::AppService::new(
                events, remote,
            )));
            Ok(())
        })
        .on_webview_event(|webview, event| {
            if let tauri::WebviewEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event
                && let Some(state) = webview.try_state::<AppState>()
            {
                state.service.transfer_access.grant_dropped(paths.clone());
            }
        })
        .on_window_event(|window, event| {
            let Some(memory) = window.try_state::<WindowMemory>() else {
                return;
            };
            match event {
                tauri::WindowEvent::Resized(_) => {
                    if let Some(seen) = observe(window) {
                        memory.record(seen);
                    }
                }
                tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed => {
                    memory.flush()
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::appearance::save_background_image,
            commands::appearance::read_background_image,
            commands::appearance::delete_background_image,
            commands::profiles::list_profiles,
            commands::profiles::store_recovery_warnings,
            commands::profiles::save_profile,
            commands::profiles::duplicate_profile,
            commands::profiles::delete_profile,
            commands::profiles::list_session_groups,
            commands::profiles::save_session_group,
            commands::profiles::delete_session_group,
            commands::sender::list_sender_commands,
            commands::sender::save_sender_command,
            commands::sender::delete_sender_command,
            commands::sender::list_command_history,
            commands::sender::record_command,
            commands::sender::delete_command_history,
            commands::sender::clear_command_history,
            commands::data::export_session_data,
            commands::data::export_settings_data,
            commands::data::read_app_data,
            commands::data::import_app_data,
            commands::data::default_ssh_config_path,
            commands::data::read_ssh_config,
            commands::data::import_ssh_config,
            commands::sessions::open_session,
            commands::sessions::accept_host_key,
            commands::sessions::answer_auth_prompt,
            commands::sessions::close_session,
            commands::sessions::list_sessions,
            commands::sessions::default_recording_dir,
            commands::sessions::write_session,
            commands::sessions::write_session_binary,
            commands::sessions::resize_session,
            commands::sessions::list_serial_ports,
            commands::sessions::list_system_fonts,
            commands::sessions::system_monospace_family,
            commands::transfer::pick_transfer_path,
            commands::transfer::zmodem_file_info,
            commands::transfer::zmodem_read_chunk,
            commands::transfer::zmodem_create_file,
            commands::transfer::zmodem_write_chunk,
            commands::transfer::zmodem_finish_file,
            commands::remote_fs::sftp_home,
            commands::remote_fs::sftp_list,
            commands::remote_fs::sftp_canonicalize,
            commands::remote_fs::sftp_mkdir,
            commands::remote_fs::sftp_create_file,
            commands::remote_fs::sftp_remove,
            commands::remote_fs::sftp_rename,
            commands::remote_fs::sftp_download,
            commands::remote_fs::sftp_download_directory,
            commands::remote_fs::sftp_upload,
            commands::remote_fs::sftp_upload_directory,
            commands::remote_fs::cancel_transfer,
            commands::local_fs::local_home,
            commands::local_fs::session_cwd,
            commands::local_fs::local_hostname,
            commands::local_fs::local_list,
            commands::local_fs::local_parent,
            commands::local_fs::local_is_directory,
            commands::local_fs::local_mkdir,
            commands::local_fs::local_create_file,
            commands::drag_out::local_copy_into,
            commands::drag_out::local_rename,
            commands::drag_out::local_remove,
            commands::drag_out::drag_staging_path,
            commands::drag_out::start_file_drag,
            #[cfg(target_os = "macos")]
            commands::drag_out::start_promised_file_drag,
            #[cfg(target_os = "macos")]
            commands::drag_out::finish_promised_file,
            commands::local_fs::open_local_path,
            #[cfg(windows)]
            commands::local_fs::open_with_dialog,
            commands::local_fs::remote_edit_path,
            commands::local_fs::watch_remote_edit,
            commands::local_fs::stop_remote_edits,
            commands::local_fs::portable_mode,
            commands::local_fs::set_startup_theme,
            commands::local_fs::set_startup_compatibility_mode,
            commands::local_fs::show_main_window,
            commands::local_fs::finish_main_window,
            commands::local_fs::read_clipboard_text,
            #[cfg(any(windows, target_os = "macos"))]
            commands::local_fs::write_clipboard_text,
            commands::local_fs::show_pointer,
            window_control,
        ])
        .build(tauri::generate_context!())
        .unwrap_or_else(|error| {
            edgeterm_core::log_error!("EdgeTerm could not start: {error}");
            std::process::exit(1)
        })
        .run(|app, event| match event {
            tauri::RunEvent::ExitRequested { .. } => app.state::<WindowMemory>().flush(),
            tauri::RunEvent::Exit => app.state::<AppState>().service.stop_all_remote_edits(),
            _ => {}
        });
}
