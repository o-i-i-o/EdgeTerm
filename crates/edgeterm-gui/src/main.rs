mod ai_tools;
mod app;
mod crash;
mod dialogs;
mod file_session;
mod filer;
mod i18n;
mod layout;
mod paste;
mod semantic;
mod sender;
mod settings;
mod shortcuts;
mod single_instance;
mod suggestions;
mod terminal;
mod theme;
mod tmux;
mod tmux_client;
mod tmux_protocol;
mod xmodem;
mod zmodem;

use std::sync::Arc;

use edgeterm_core::model::{AuthPrompt, HostKeyChange, SessionInfo};
use eframe::egui;

use crate::app::EdgeApp;
use crate::filer::FilerKind;
use crate::settings::Settings;

#[derive(Debug)]
pub enum UiEvent {
    Output {
        id: String,
        bytes: Vec<u8>,
    },
    SessionState {
        id: String,
        state: String,
        message: Option<String>,
    },
    AuthPrompt(AuthPrompt),
    RemoteEdit(edgeterm_core::remote_edit::RemoteEditEvent),
    TransferProgress {
        id: String,
        transferred: u64,
        total: u64,
        name: String,
    },
    SenderDone {
        token: u64,
    },
    ScheduleState {
        token: u64,
        sent: u32,
        next_at: Option<std::time::Instant>,
        done: bool,
    },
    Error(String),
    Job(Box<JobResult>),
}

#[derive(Debug)]
pub struct JobResult {
    pub kind: JobKind,
    pub result: Result<JobValue, String>,
}

#[derive(Debug, Clone)]
pub enum JobKind {
    Open { session_id: String },
    List { key: FilerKey },
    Home { key: FilerKey },
    RemoteOperation { session_id: String },
    Transfer { id: String },
    LocalOperation { key: FilerKey },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FilerKey {
    pub session_id: String,
    pub kind: FilerKind,
}

#[derive(Debug)]
pub enum JobValue {
    Opened {
        info: Option<Box<SessionInfo>>,
        host_key: Option<Box<HostKeyChange>>,
    },
    Listing(edgeterm_core::model::DirListing),
    Path(String),
    Done,
}

fn main() -> eframe::Result {
    crash::install_panic_hook();
    let instance = match single_instance::acquire_or_activate() {
        Ok(Some(instance)) => Some(instance),
        Ok(None) => return Ok(()),
        Err(_) => None,
    };
    edgeterm_core::logging::install();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("edgeterm-core")
        .build()
        .expect("tokio runtime");
    let settings = Settings::load();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("EdgeTerm")
        .with_decorations(false)
        .with_inner_size([
            settings.window_width.unwrap_or(1440.0),
            settings.window_height.unwrap_or(900.0),
        ])
        .with_min_inner_size([860.0, 560.0])
        .with_clamp_size_to_monitor_size(true);
    if let (Some(x), Some(y)) = (settings.window_x, settings.window_y) {
        viewport = viewport.with_position([x, y]);
    }
    if settings.window_maximized {
        viewport = viewport.with_maximized(true);
    }
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let result = eframe::run_native(
        "EdgeTerm",
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            let (tx, rx) = terminal::event_channel();
            let queues = Arc::new(parking_lot::Mutex::new(Vec::new()));
            let host = Arc::new(terminal::QueueHost {
                queues,
                ctx,
                ui: tx.clone(),
            });
            let remote = Arc::new(app::RemoteBridge(tx.clone()));
            let service = Arc::new(edgeterm_core::AppService::new(host.clone(), remote));
            app::install_fonts(&cc.egui_ctx, &settings);
            let mut app = EdgeApp::new(runtime, settings, service, host, tx, rx);
            app.attach_single_instance(instance, &cc.egui_ctx);
            Ok(Box::new(app))
        }),
    );
    if let Err(error) = &result {
        crash::report_fatal("eframe startup", &error.to_string());
    }
    result
}
