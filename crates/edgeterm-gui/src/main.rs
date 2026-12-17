mod app;
mod dialogs;
mod filer;
mod i18n;
mod paste;
mod sender;
mod settings;
mod shortcuts;
mod suggestions;
mod terminal;
mod theme;
mod xmodem;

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
    Job(JobResult),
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
        info: Option<SessionInfo>,
        host_key: Option<HostKeyChange>,
    },
    Listing(edgeterm_core::model::DirListing),
    Path(String),
    Done,
}

fn main() -> eframe::Result {
    edgeterm_core::logging::install();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("edgeterm-core")
        .build()
        .expect("tokio runtime");
    let settings = Settings::load();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("EdgeTerm")
        .with_inner_size([
            settings.window_width.unwrap_or(1440.0),
            settings.window_height.unwrap_or(900.0),
        ])
        .with_min_inner_size([860.0, 560.0]);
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
    eframe::run_native(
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
            Ok(Box::new(EdgeApp::new(
                runtime, settings, service, host, tx, rx,
            )))
        }),
    )
}
