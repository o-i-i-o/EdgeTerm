mod commands;
mod error;
// Dragging a remote entry out as a file *promise* is an AppKit feature; see
// the module docs.
#[cfg(target_os = "macos")]
mod file_promise;
mod fonts;
mod fs_local;
mod graphics_compat;
mod host;
mod local_scope;
mod logging;
mod model;
// Unix test builds compile it too: the detection is pure, and no CI job
// runs the Rust tests on Linux.
#[cfg(any(target_os = "linux", all(test, unix)))]
mod nvidia_quirk;
mod remote_edit;
mod session;
mod ssh_config;
mod store;
mod transfer_access;
mod transfer_io;
mod window_state;

#[cfg(test)]
mod tests;

use commands::AppState;
use model::Theme;
#[cfg(target_os = "windows")]
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::Manager;
use window_state::{Observation, WindowMemory};

/// What the window and the webview surface are painted in until the page has
/// drawn its first frame: `--bg-app` of each theme in `styles.css`. WebView2
/// takes long enough to start that a light-theme user saw the dark one as a
/// black flash on every launch (issue #35), so the window opens in the theme
/// the front end last applied (`store::startup_theme`). Windows honours it in
/// both places (the window erases with it, WebView2 makes it its default
/// background); WKWebView keeps painting its own white over the macOS window
/// until the page loads.
const DARK_BACKGROUND: tauri::window::Color = tauri::window::Color(0x18, 0x18, 0x18, 0xff);
const LIGHT_BACKGROUND: tauri::window::Color = tauri::window::Color(0xf8, 0xf8, 0xf8, 0xff);
const SERIALX_DARK_BACKGROUND: tauri::window::Color = tauri::window::Color(0x0f, 0x11, 0x16, 0xff);
const SERIALX_LIGHT_BACKGROUND: tauri::window::Color = tauri::window::Color(0xf4, 0xf4, 0xf2, 0xff);

#[cfg(target_os = "windows")]
static STARTUP_REVEALED: AtomicBool = AtomicBool::new(false);

/// Keep the HWND visible to WebView2, but out of the desktop composition
/// until it has rendered. A hidden HWND does not run animation frames, while
/// showing it directly exposes the bare background for a couple of frames.
#[cfg(target_os = "windows")]
fn set_startup_cloak(
    window: &tauri::WebviewWindow,
    cloaked: bool,
) -> std::result::Result<(), String> {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};

    let hwnd =
        window.hwnd().map_err(|error| error.to_string())?.0 as windows_sys::Win32::Foundation::HWND;
    let value: i32 = i32::from(cloaked);
    // SAFETY: hwnd belongs to this live window; DWM only reads the BOOL
    // during the call. A failed request leaves the normal window path usable.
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

/// A configured minimum size as a pixel count. `clamp` keeps a negative or
/// NaN entry inside the range, and the cast saturates, so neither wraps around
/// into a huge constraint.
fn min_dimension(value: Option<f64>) -> u32 {
    value.unwrap_or(0.0).clamp(0.0, f64::from(u32::MAX)) as u32
}

/// Build the main window from `tauri.conf.json` (`create: false` there keeps
/// Tauri from creating it first), at the size it had when it last changed
/// (`store::startup_window`, maximized again if it was) rather than the
/// configured one; the configured size is only the first launch's.
///
/// It is created hidden and shown when the front end commits its first render
/// (`show_main_window`). Windows keeps the shown window DWM-cloaked until two
/// animation frames or the native timeout, so WebView2 can replace its bare
/// background before it is presented. The window colours below paint what
/// the webview has not drawn yet; WKWebView
/// paints its own white over them regardless (issue #35).
///
/// The menubar is the title bar: it is the drag region and shares its row
/// with the window controls (see `MenuBar.tsx`), the VS Code arrangement.
/// - macOS keeps `titleBarStyle: "Overlay"`: the native traffic lights are
///   painted over the menubar, which leaves room for them.
/// - Windows and Linux drop the native decorations and the menubar draws the
///   app icon and minimize / maximize / close itself. tao keeps edge resizing
///   on both (a hit-test on the undecorated GTK window, X11 and Wayland
///   alike), plus the DWM shadow and the maximized work-area fit on Windows.
///   Linux loses the GTK client-side shadow, which is the price of not
///   carrying a 46px GNOME header bar above the menubar.
fn create_main_window(app: &tauri::App) -> tauri::Result<()> {
    // `generate_context!` validates the configuration at build time, so the
    // windows list is never empty in practice; the fallback keeps a broken
    // configuration from aborting the process at launch.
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
    // Managed before the window exists: its first `Resized` may arrive as
    // soon as it is built.
    app.manage(WindowMemory::new(remembered));

    // A paste reads the clipboard from the page (`navigator.clipboard.readText`),
    // which Windows and Linux gate behind a permission. With this, wry answers
    // WebView2's PermissionRequested with "allow" and turns on WebKitGTK's
    // javascript-can-access-clipboard; without it WebView2 shows its own
    // prompt, remembers a refusal, and every paste fails silently (#45).
    // `read_clipboard_text` covers a profile that already refused, and is
    // the whole paste path on macOS, where WebKit confirms any page read
    // outside its own ⌘V with a "Paste" menu (#47).
    let mut builder = tauri::WebviewWindowBuilder::from_config(app.handle(), &config)?
        .enable_clipboard_access()
        .background_color(match store::startup_theme() {
            Theme::Dark => DARK_BACKGROUND,
            Theme::Light => LIGHT_BACKGROUND,
            Theme::SerialxDark => SERIALX_DARK_BACKGROUND,
            Theme::SerialxLight => SERIALX_LIGHT_BACKGROUND,
        });
    if let Some(geometry) = remembered {
        // tao applies `maximized` to the hidden window and shows it that
        // way; the size underneath is what un-maximizing returns to.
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

    // The guard for a front end that never reaches its first paint: without
    // it a page that fails to load would leave the application running with
    // no window to close it from.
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

/// The logical size of the primary display's work area, where a window with
/// no position of its own opens (macOS centres it there), for capping a
/// remembered size.
fn work_area(app: &tauri::App) -> Option<(u32, u32)> {
    let monitor = app.primary_monitor().ok().flatten()?;
    let size = monitor
        .work_area()
        .size
        .to_logical::<u32>(monitor.scale_factor());
    (size.width > 0 && size.height > 0).then_some((size.width, size.height))
}

/// What a `Resized` event says about the window, for `WindowMemory`.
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

/// Minimize / maximize / restore the main window.
///
/// The menubar's window controls (and a double-click on the drag region) call
/// this instead of `window.minimize()` / `window.toggleMaximize()`. On Linux
/// (and macOS, for the drag-region double-click) it simply forwards to the
/// window. On Windows those go
/// through tao's `set_maximized`, which follows `ShowWindow(SW_MAXIMIZE)` with
/// a `SetWindowLong` + `SetWindowPos(SWP_FRAMECHANGED)` style refresh, and on
/// the undecorated window that cuts the DWM grow / shrink animation short, so
/// the window just snaps between sizes. Posting `WM_SYSCOMMAND` is exactly
/// what the native caption buttons send: `DefWindowProc` does the
/// `ShowWindow` itself and nothing else touches the frame, so DWM animates
/// the transition. tao still tracks the result through `WM_SIZE` /
/// `WM_SYSCOMMAND`, so `isMaximized()` stays right.
#[tauri::command]
fn window_control(window: tauri::Window, action: String) -> std::result::Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IsZoomed, PostMessageW, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE, WM_SYSCOMMAND,
        };

        let hwnd =
            window.hwnd().map_err(|e| e.to_string())?.0 as windows_sys::Win32::Foundation::HWND;
        // SAFETY: `hwnd` is the live handle of a window tauri owns; IsZoomed
        // only reads its state and PostMessageW copies its arguments, so
        // neither cares that the command runs off the window's thread.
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
        let err = |e: tauri::Error| e.to_string();
        match action.as_str() {
            "minimize" => window.minimize().map_err(err),
            "toggle-maximize" => {
                if window.is_maximized().map_err(err)? {
                    window.unmaximize().map_err(err)
                } else {
                    window.maximize().map_err(err)
                }
            }
            other => Err(format!("unknown window action: {other}")),
        }
    }
}

/// The default macOS menu's Quit item sends `terminate:` straight to
/// NSApplication, so ⌘Q would kill the app without the webview ever seeing
/// it — bypassing the close-requested hook that guards live sessions. Swap
/// it for an ordinary ⌘Q item whose event is forwarded to the frontend,
/// which confirms and then exits the process itself.
#[cfg(target_os = "macos")]
fn install_menu(app: &tauri::App) -> tauri::Result<()> {
    use tauri::Emitter;
    use tauri::menu::{Menu, MenuItem, MenuItemKind};

    let handle = app.handle();
    let menu = Menu::default(handle)?;
    if let Some(MenuItemKind::Submenu(app_menu)) = menu.items()?.into_iter().next() {
        let quit = MenuItem::with_id(
            handle,
            "quit",
            format!("Quit {}", handle.package_info().name),
            true,
            Some("Cmd+Q"),
        )?;
        // The predefined Quit entry is the last item of the app submenu.
        let items = app_menu.items()?;
        if !items.is_empty() {
            app_menu.remove_at(items.len() - 1)?;
        }
        app_menu.append(&quit)?;
    }
    app.set_menu(menu)?;
    app.on_menu_event(|handle, event| {
        if event.id().as_ref() == "quit" {
            let _ = handle.emit("app:quit-requested", ());
        }
    });
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // First, so that anything that fails from here on leaves a line in the log
    // file: release builds are stripped, panic = "abort", and the Windows
    // binary has no console to report to.
    logging::install();
    // In portable mode the WebView2 profile must travel with the data
    // directory as well — localStorage holds the frontend preferences.  The
    // WebView2 loader reads this variable and it takes precedence over the
    // user data folder wry passes, so it must be set before the webview is
    // created; an already-set variable is the user's and is left alone.
    #[cfg(target_os = "windows")]
    if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
        if let Some(dir) = store::portable_data_dir() {
            // SAFETY: `set_var` is unsafe in edition 2024 because it is not
            // thread-safe; this runs in `run()` before any thread is spawned.
            unsafe {
                std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", dir.join("webview"));
            }
        }
    }
    // Both blocks run before GTK/WebKit are initialised. The NVIDIA detector
    // still respects a DMABUF value supplied by the user's own environment;
    // the compatibility path can then add DMABUF alongside its explicit-sync
    // workaround when both apply.
    #[cfg(target_os = "linux")]
    nvidia_quirk::apply();
    graphics_compat::apply();
    let builder = tauri::Builder::default();
    // This must run before the other plugins and before setup creates the
    // WebView2 window. During the first launch's hidden phase, leave reveal
    // to the normal startup path; its command will focus the window.
    #[cfg(target_os = "windows")]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
        if let Some(window) = app.get_webview_window("main") {
            if STARTUP_REVEALED.load(Ordering::SeqCst) {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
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
            // Off the startup path; no watch of this run exists yet, and no
            // drag has staged anything.
            std::thread::spawn(|| {
                remote_edit::clean_leftovers();
                fs_local::clean_drag_staging();
            });
            Ok(())
        })
        .manage(AppState {
            sessions: Default::default(),
            store: store::Store::load(),
            remote_edits: Default::default(),
            auth_prompts: Default::default(),
            host_key_changes: Default::default(),
            transfers: Default::default(),
            ssh_transports: Default::default(),
            transfer_access: Default::default(),
            local_scope: Default::default(),
        })
        .on_webview_event(|webview, event| {
            if let tauri::WebviewEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event
                && let Some(state) = webview.try_state::<AppState>()
            {
                state.transfer_access.grant_dropped(paths.clone());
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
                // The close may still be refused by the front end (live
                // sessions); writing what is already on disk costs nothing.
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
            // Nothing is on screen yet: the log file is the only place this
            // can land, and exiting cleanly beats a panic on the way out.
            crate::log_error!("EdgeTerm could not start: {error}");
            std::process::exit(1)
        })
        .run(|app, event| match event {
            // ⌘Q and the updater's relaunch never close the window.
            tauri::RunEvent::ExitRequested { .. } => app.state::<WindowMemory>().flush(),
            tauri::RunEvent::Exit => {
                // Copies of remote files opened in local editors have no one
                // to sync them once the app is gone.
                app.state::<AppState>().remote_edits.stop_all(app);
            }
            _ => {}
        });
}
