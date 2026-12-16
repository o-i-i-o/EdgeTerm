use std::sync::Arc;
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender, TryRecvError};
use edgeterm_core::model::{
    HostKeyChange, OpenSessionOutcome, SessionGroup, SessionInfo, SessionKind, SessionProfile,
};
use edgeterm_core::remote_edit::{RemoteEditEvent, RemoteEditSink};
use edgeterm_core::session::SftpRequest;
use eframe::egui::{self, Color32, Key};
use egui_xterm::{
    Osc52ReadPolicy, TerminalConfig, TerminalEvent, TerminalInput, TerminalRuntime, Theme,
};

use crate::dialogs::{AuthDialog, ConfirmDialog, ProfileAction, ProfileDialog, kind_label};
use crate::filer::{self, EntryParent, FileAction, FilerKind, FilerState, TransferPanel};
use crate::settings::{Settings, ThemeMode};
use crate::terminal::{self, QueueHost, Runtime, UiProgress};
use crate::{FilerKey, JobKind, JobResult, JobValue, UiEvent};

pub struct RemoteBridge(pub Sender<UiEvent>);

impl RemoteEditSink for RemoteBridge {
    fn remote_edit_event(&self, event: RemoteEditEvent) {
        let _ = self.0.send(UiEvent::RemoteEdit(event));
    }
}

struct Tab {
    info: SessionInfo,
    profile: SessionProfile,
    runtime: Option<Runtime>,
    terminal_focused: bool,
    state: String,
    message: Option<String>,
    encoding: &'static encoding_rs::Encoding,
    local: FilerState,
    remote: FilerState,
}

impl Tab {
    fn new(info: SessionInfo, profile: SessionProfile, runtime: Option<Runtime>) -> Self {
        let remote_path = String::new();
        Self {
            info,
            profile: profile.clone(),
            runtime,
            terminal_focused: false,
            state: "connected".into(),
            message: None,
            encoding: edgeterm_core::session::encoding::terminal_encoding(&profile),
            local: FilerState::new(edgeterm_core::fs_local::home()),
            remote: FilerState::new(remote_path),
        }
    }

    fn is_file_session(&self) -> bool {
        matches!(self.info.kind, SessionKind::Ftp | SessionKind::Sftp)
    }

    fn supports_remote(&self) -> bool {
        self.info.supports_remote_files || self.is_file_session()
    }
}

pub struct EdgeApp {
    runtime: tokio::runtime::Runtime,
    settings: Settings,
    service: Arc<edgeterm_core::AppService>,
    host: Arc<QueueHost>,
    tx: Sender<UiEvent>,
    rx: Receiver<UiEvent>,
    tabs: Vec<Tab>,
    active: Option<usize>,
    profiles: Vec<SessionProfile>,
    groups: Vec<SessionGroup>,
    sender_commands: Vec<edgeterm_core::model::SavedCommand>,
    profile_dialog: Option<ProfileDialog>,
    auth_dialog: Option<AuthDialog>,
    host_key: Option<(HostKeyChange, String, SessionProfile)>,
    confirm: Option<(ConfirmDialog, ConfirmAction)>,
    error: Option<String>,
    notice: Option<String>,
    command_input: String,
    sender_ending: edgeterm_core::model::LineEnding,
    show_settings: bool,
    new_group_name: String,
    close_requested: bool,
    last_saved_settings: Instant,
    transfers: TransferPanel,
    repaint_at: Instant,
}

#[derive(Clone)]
enum PendingTransfer {
    Upload {
        key: FilerKey,
        local: String,
    },
    Download {
        key: FilerKey,
        remote: String,
        folder: String,
    },
    Rename {
        key: FilerKey,
        from: String,
        to: String,
    },
}

#[derive(Clone)]
enum ConfirmAction {
    CloseTab(String),
    Quit,
    DeleteProfile(String),
    DeleteEntry {
        key: FilerKey,
        path: String,
        is_dir: bool,
    },
    Overwrite {
        proceed: PendingTransfer,
    },
    ImportData(edgeterm_core::model::AppData),
    Paste {
        session_id: String,
        text: String,
    },
}

impl EdgeApp {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        runtime: tokio::runtime::Runtime,
        settings: Settings,
        service: Arc<edgeterm_core::AppService>,
        host: Arc<QueueHost>,
        tx: Sender<UiEvent>,
        rx: Receiver<UiEvent>,
    ) -> Self {
        let store = service.store.clone();
        Self::with_store(runtime, settings, service, host, tx, rx, store)
    }

    pub fn with_store(
        runtime: tokio::runtime::Runtime,
        settings: Settings,
        service: Arc<edgeterm_core::AppService>,
        host: Arc<QueueHost>,
        tx: Sender<UiEvent>,
        rx: Receiver<UiEvent>,
        store: Arc<edgeterm_core::store::Store>,
    ) -> Self {
        let profiles = store.list();
        let groups = store.list_groups();
        let sender_commands = store.list_sender_commands();
        Self {
            runtime,
            settings,
            service,
            host,
            tx,
            rx,
            tabs: Vec::new(),
            active: None,
            profiles,
            groups,
            sender_commands,
            profile_dialog: None,
            auth_dialog: None,
            host_key: None,
            confirm: None,
            error: None,
            notice: None,
            command_input: String::new(),
            sender_ending: edgeterm_core::model::LineEnding::Lf,
            show_settings: false,
            new_group_name: String::new(),
            close_requested: false,
            last_saved_settings: Instant::now(),
            transfers: TransferPanel::default(),
            repaint_at: Instant::now(),
        }
    }

    fn new_profile(&mut self, kind: SessionKind) {
        self.profile_dialog = Some(ProfileDialog::new_session(kind));
    }

    fn open_profile(&mut self, profile: SessionProfile) {
        let session_id = uuid::Uuid::new_v4().to_string();
        let raw = self.host.register(&session_id);
        let encoding = edgeterm_core::session::encoding::terminal_encoding(&profile);
        let input =
            terminal::SessionInput::new(session_id.clone(), self.service.clone(), raw, encoding);
        let runtime = if matches!(profile.kind, SessionKind::Ftp | SessionKind::Sftp) {
            None
        } else {
            Some(TerminalRuntime::with_config(
                input,
                terminal_config(&self.settings),
            ))
        };
        let info = edgeterm_core::session::make_info(&session_id, &profile);
        self.tabs.push(Tab::new(info, profile.clone(), runtime));
        self.active = Some(self.tabs.len() - 1);
        self.error = None;
        let service = self.service.clone();
        let tx = self.tx.clone();
        let sid = session_id.clone();
        self.runtime.spawn(async move {
            let result = service
                .open_session(profile, sid.clone(), None, 80, 24)
                .await;
            let job = match result {
                Ok(OpenSessionOutcome::Connected { info }) => JobResult {
                    kind: JobKind::Open { session_id: sid },
                    result: Ok(JobValue::Opened {
                        info: Some(info),
                        host_key: None,
                    }),
                },
                Ok(OpenSessionOutcome::HostKeyChanged { change }) => JobResult {
                    kind: JobKind::Open { session_id: sid },
                    result: Ok(JobValue::Opened {
                        info: None,
                        host_key: Some(change),
                    }),
                },
                Err(error) => JobResult {
                    kind: JobKind::Open { session_id: sid },
                    result: Err(error.to_string()),
                },
            };
            let _ = tx.send(UiEvent::Job(job));
        });
    }

    fn close_tab(&mut self, index: usize, force: bool) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        if !force && tab.profile.confirm_close != Some(false) && tab.state == "connected" {
            self.confirm = Some((
                ConfirmDialog {
                    title: "Close session?".into(),
                    message: format!(
                        "Close “{}” and terminate its remote process?",
                        tab.info.name
                    ),
                    confirm: "Close".into(),
                    dangerous: true,
                },
                ConfirmAction::CloseTab(tab.info.id.clone()),
            ));
            return;
        }
        let id = tab.info.id.clone();
        let _ = self.service.close_session(&id, true);
        self.service.stop_remote_edits(&id);
        if self
            .auth_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.prompt.session_id == id)
        {
            self.auth_dialog = None;
        }
        if self
            .host_key
            .as_ref()
            .is_some_and(|(_, waiting_id, _)| waiting_id == &id)
        {
            self.host_key = None;
        }
        self.host.unregister(&id);
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.active = None;
        } else if let Some(active) = self.active {
            self.active = Some(active.min(self.tabs.len() - 1));
        }
    }

    fn reconnect(&mut self, index: usize) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let profile = tab.profile.clone();
        let id = tab.info.id.clone();
        self.service.clear_closed(&id);
        let raw = self.host.register(&id);
        let input =
            terminal::SessionInput::new(id.clone(), self.service.clone(), raw, tab.encoding);
        tab.runtime = if tab.is_file_session() {
            None
        } else {
            Some(TerminalRuntime::with_config(
                input,
                terminal_config(&self.settings),
            ))
        };
        tab.state = "connecting".into();
        tab.message = None;
        let service = self.service.clone();
        let tx = self.tx.clone();
        self.runtime.spawn(async move {
            let result = service
                .open_session(profile, id.clone(), None, 80, 24)
                .await;
            let job = match result {
                Ok(OpenSessionOutcome::Connected { info }) => JobResult {
                    kind: JobKind::Open { session_id: id },
                    result: Ok(JobValue::Opened {
                        info: Some(info),
                        host_key: None,
                    }),
                },
                Ok(OpenSessionOutcome::HostKeyChanged { change }) => JobResult {
                    kind: JobKind::Open { session_id: id },
                    result: Ok(JobValue::Opened {
                        info: None,
                        host_key: Some(change),
                    }),
                },
                Err(error) => JobResult {
                    kind: JobKind::Open { session_id: id },
                    result: Err(error.to_string()),
                },
            };
            let _ = tx.send(UiEvent::Job(job));
        });
    }

    fn process_events(&mut self, ctx: &egui::Context) {
        loop {
            match self.rx.try_recv() {
                Ok(UiEvent::SessionState { id, state, message }) => {
                    if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.info.id == id) {
                        tab.state = state;
                        tab.message = message;
                    }
                    ctx.request_repaint();
                }
                Ok(UiEvent::AuthPrompt(prompt)) => {
                    if self.tabs.iter().any(|tab| tab.info.id == prompt.session_id) {
                        self.auth_dialog = Some(AuthDialog::new(prompt));
                    }
                }
                Ok(UiEvent::TransferProgress {
                    id,
                    transferred,
                    total,
                }) => {
                    self.transfers.progress.insert(id, (transferred, total));
                }
                Ok(UiEvent::RemoteEdit(event)) => {
                    let text = match event.message {
                        Some(message) => format!("{}: {message}", event.name),
                        None => format!("{}: {}", event.name, event.status),
                    };
                    self.notice = Some(text);
                }
                Ok(UiEvent::Job(job)) => self.handle_job(job),
                Ok(UiEvent::Output { .. }) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }
    }

    fn handle_job(&mut self, job: JobResult) {
        match job.kind {
            JobKind::Open { session_id } => match job.result {
                Ok(JobValue::Opened {
                    info: Some(info), ..
                }) => {
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.info.id == session_id) {
                        tab.info = info;
                        tab.state = "connected".into();
                        tab.message = None;
                        self.start_initial_listing(session_id);
                    }
                }
                Ok(JobValue::Opened {
                    host_key: Some(change),
                    ..
                }) => {
                    if let Some(profile) = self
                        .tabs
                        .iter()
                        .find(|t| t.info.id == session_id)
                        .map(|t| t.profile.clone())
                    {
                        self.host_key = Some((change, session_id, profile));
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.info.id == session_id) {
                        tab.state = "error".into();
                        tab.message = Some(error.clone());
                        self.error = Some(error);
                    }
                }
            },
            JobKind::List { key } => {
                let result = match job.result {
                    Ok(JobValue::Listing(listing)) => Ok(listing),
                    Ok(_) => Err("unexpected listing result".into()),
                    Err(error) => Err(error),
                };
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.info.id == key.session_id) {
                    let state = match key.kind {
                        FilerKind::Local => &mut tab.local,
                        FilerKind::Remote => &mut tab.remote,
                    };
                    state.loading = false;
                    match result {
                        Ok(listing) => filer::apply_listing(state, listing),
                        Err(error) => state.error = Some(error),
                    }
                }
            }
            JobKind::Home { key } => {
                if let Ok(JobValue::Path(path)) = job.result {
                    self.request_listing(key, path);
                } else if let Err(error) = job.result {
                    self.error = Some(error);
                }
            }
            JobKind::RemoteOperation { session_id } => {
                if let Err(error) = job.result {
                    self.error = Some(error);
                }
                self.refresh_session_files(&session_id);
            }
            JobKind::LocalOperation { key } => {
                if let Err(error) = job.result {
                    self.error = Some(error);
                }
                self.request_listing(key.clone(), self.local_path(&key.session_id));
            }
            JobKind::Transfer { id } => {
                self.transfers.progress.remove(&id);
                match job.result {
                    Ok(_) => self.notice = Some("Transfer complete".into()),
                    Err(error) if error.contains("cancelled") => {
                        self.notice = Some("Transfer cancelled".into())
                    }
                    Err(error) => self.error = Some(error),
                }
                if let Some(id) = self.active_tab().map(|tab| tab.info.id.clone()) {
                    self.refresh_session_files(&id);
                }
            }
        }
    }

    fn start_initial_listing(&mut self, id: String) {
        let file_session = self
            .tabs
            .iter()
            .find(|tab| tab.info.id == id)
            .is_some_and(Tab::is_file_session);
        if file_session || self.remote_path(&id).is_some() {
            self.request_home(FilerKey {
                session_id: id.clone(),
                kind: FilerKind::Remote,
            });
        }
        let local = self.local_path(&id);
        self.request_listing(
            FilerKey {
                session_id: id,
                kind: FilerKind::Local,
            },
            local,
        );
    }

    fn local_path(&self, id: &str) -> String {
        self.tabs
            .iter()
            .find(|tab| tab.info.id == id)
            .map(|tab| tab.local.path.clone())
            .unwrap_or_else(|| edgeterm_core::fs_local::home())
    }

    fn remote_path(&self, id: &str) -> Option<String> {
        self.tabs
            .iter()
            .find(|tab| tab.info.id == id && tab.supports_remote())
            .map(|tab| tab.remote.path.clone())
    }

    fn refresh_session_files(&mut self, id: &str) {
        let local = self.local_path(id);
        let remote = self.remote_path(id);
        self.request_listing(
            FilerKey {
                session_id: id.into(),
                kind: FilerKind::Local,
            },
            local,
        );
        if let Some(remote) = remote {
            self.request_listing(
                FilerKey {
                    session_id: id.into(),
                    kind: FilerKind::Remote,
                },
                remote,
            );
        }
    }

    fn request_home(&mut self, key: FilerKey) {
        let service = self.service.clone();
        let tx = self.tx.clone();
        let task_key = key.clone();
        self.runtime.spawn(async move {
            let result = service.remote_home(&key.session_id).await;
            let job = match result {
                Ok(path) => JobResult {
                    kind: JobKind::Home { key: task_key },
                    result: Ok(JobValue::Path(path)),
                },
                Err(error) => JobResult {
                    kind: JobKind::Home { key: task_key },
                    result: Err(error.to_string()),
                },
            };
            let _ = tx.send(UiEvent::Job(job));
        });
    }

    fn request_listing(&mut self, key: FilerKey, path: String) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.info.id == key.session_id) {
            let state = match key.kind {
                FilerKind::Local => &mut tab.local,
                FilerKind::Remote => &mut tab.remote,
            };
            state.loading = true;
            state.error = None;
        }
        let service = self.service.clone();
        let tx = self.tx.clone();
        self.runtime.spawn(async move {
            let result = match key.kind {
                FilerKind::Local => service.local_list(path).await,
                FilerKind::Remote => service.list_remote(&key.session_id, path).await,
            };
            let job = match result {
                Ok(listing) => JobResult {
                    kind: JobKind::List { key },
                    result: Ok(JobValue::Listing(listing)),
                },
                Err(error) => JobResult {
                    kind: JobKind::List { key },
                    result: Err(error.to_string()),
                },
            };
            let _ = tx.send(UiEvent::Job(job));
        });
    }

    fn service_store_read_ssh(
        &self,
        path: &std::path::Path,
    ) -> edgeterm_core::error::Result<edgeterm_core::ssh_config::SshConfigPreview> {
        let context = edgeterm_core::ssh_config::Context::from_environment();
        edgeterm_core::ssh_config::preview(&self.service.store, path, &context)
    }

    fn export_sessions(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("EdgeTerm data", &["edgeterm"])
            .set_file_name("sessions.edgeterm")
            .save_file()
        else {
            return;
        };
        let path = if path.extension().is_some_and(|e| e == "edgeterm") {
            path
        } else {
            path.with_extension("edgeterm")
        };
        let mut data = self.service.store.snapshot();
        data.exported_at = Some(chrono::Utc::now().to_rfc3339());
        data.settings = None;
        let payload = match serde_json::to_string_pretty(&data) {
            Ok(payload) => payload,
            Err(error) => {
                self.error = Some(error.to_string());
                return;
            }
        };
        if let Err(error) = edgeterm_core::store::write_owner_only(&path, &payload) {
            self.error = Some(error.to_string());
        } else {
            self.notice = Some(format!("Sessions exported to {}", path.display()));
        }
    }

    fn import_sessions(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("EdgeTerm data", &["edgeterm"])
            .pick_file()
        else {
            return;
        };
        match edgeterm_core::data::read_app_data(path.display().to_string()) {
            Ok(data) => {
                let existing = self.service.store.list();
                let conflicts = data
                    .profiles
                    .iter()
                    .filter(|incoming| existing.iter().any(|current| current.id == incoming.id))
                    .count();
                if conflicts > 0 {
                    self.confirm = Some((
                        ConfirmDialog {
                            title: "Replace imported sessions?".into(),
                            message: format!(
                                "{conflicts} session(s) have the same id and will be replaced. Saved credentials for changed endpoints may be removed. Continue?"
                            ),
                            confirm: "Import".into(),
                            dangerous: true,
                        },
                        ConfirmAction::ImportData(data),
                    ));
                } else {
                    self.finish_import(data);
                }
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn finish_import(&mut self, data: edgeterm_core::model::AppData) {
        match self.service.store.import_data(data) {
            Ok(summary) => {
                self.profiles = self.service.store.list();
                self.groups = self.service.store.list_groups();
                self.sender_commands = self.service.store.list_sender_commands();
                self.notice = Some(format!("Imported {} sessions", summary.profiles));
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn send_command(&self, text: &str, ending: edgeterm_core::model::LineEnding) {
        let Some(tab) = self.active_tab() else { return };
        if tab.is_file_session() {
            return;
        }
        let suffix = match ending {
            edgeterm_core::model::LineEnding::None => "",
            edgeterm_core::model::LineEnding::Lf => "\n",
            edgeterm_core::model::LineEnding::Crlf => "\r",
        };
        let _ = self
            .service
            .write_text(&tab.info.id, &format!("{text}{suffix}"));
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.active.and_then(|index| self.tabs.get(index))
    }

    fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.active.and_then(|index| self.tabs.get_mut(index))
    }

    fn save_settings(&mut self, ctx: &egui::Context) {
        if let Err(error) = self.settings.save() {
            self.error = Some(format!("Could not save settings: {error}"));
        }
        install_fonts(ctx, &self.settings);
        for tab in &mut self.tabs {
            if let Some(runtime) = &mut tab.runtime {
                *runtime.config_mut() = terminal_config(&self.settings);
            }
        }
        self.last_saved_settings = Instant::now();
    }
}

impl eframe::App for EdgeApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        self.process_events(ctx);
        if self.last_saved_settings.elapsed().as_secs() > 2 {
            self.last_saved_settings = Instant::now();
        }
        if ctx.input(|i| i.key_pressed(Key::N) && i.modifiers.alt) {
            self.new_profile(SessionKind::Ssh);
        }
        if ctx.input(|i| i.key_pressed(Key::W) && i.modifiers.ctrl && i.modifiers.shift)
            && let Some(index) = self.active
        {
            self.close_tab(index, false);
        }
        if ctx.input(|i| i.key_pressed(Key::F) && i.modifiers.ctrl && i.modifiers.shift)
            && let Some(tab) = self.active_tab_mut()
            && let Some(runtime) = &mut tab.runtime
        {
            runtime.open_search();
        }
        self.draw_menu(ui, ctx);
        if self.settings.show_sessions {
            egui::Panel::left("sessions-panel")
                .default_size(230.0)
                .resizable(true)
                .show(ui, |ui| self.draw_sessions(ui));
        }
        if self.settings.show_sender {
            egui::Panel::right("sender-panel")
                .default_size(250.0)
                .resizable(true)
                .show(ui, |ui| self.draw_sender(ui));
        }
        if self.settings.show_filer {
            egui::Panel::bottom("filer-panel")
                .default_size(310.0)
                .resizable(true)
                .show(ui, |ui| self.draw_filer(ui));
        }
        egui::Panel::bottom("transfer-panel")
            .default_size(if self.transfers.progress.is_empty() {
                28.0
            } else {
                90.0
            })
            .show(ui, |ui| self.draw_transfers(ui));
        egui::CentralPanel::default().show(ui, |ui| self.draw_workspace(ui));
        self.draw_dialogs(ctx);
        if let Some(error) = self.error.clone() {
            egui::Window::new("Error")
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.label(error);
                    if ui.button("Dismiss").clicked() {
                        self.error = None;
                    }
                });
        }
        if let Some(notice) = self.notice.clone() {
            egui::Area::new(egui::Id::unique(egui::IdSalt::new("notice")))
                .anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -40.0])
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(notice);
                            if ui.button("×").clicked() {
                                self.notice = None;
                            }
                        });
                    });
                });
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.close_requested {
            if self.settings.quit_confirm && !self.tabs.is_empty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm = Some((
                    ConfirmDialog {
                        title: "Quit EdgeTerm?".into(),
                        message: format!(
                            "{} session(s) are open. Close them and quit?",
                            self.tabs.len()
                        ),
                        confirm: "Quit".into(),
                        dangerous: true,
                    },
                    ConfirmAction::Quit,
                ));
            } else {
                self.close_requested = true;
            }
        }
        if self.repaint_at.elapsed().as_millis() > 80 {
            self.repaint_at = Instant::now();
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        for tab in &self.tabs {
            let _ = self.service.close_session(&tab.info.id, true);
        }
        self.service.stop_all_remote_edits();
        if let Err(error) = self.settings.save() {
            edgeterm_core::log_error!("could not save settings on exit: {error}");
        }
    }
}

impl EdgeApp {
    fn draw_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::Panel::top("menu").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("Session", |ui| {
                    if ui.button("New SSH…").clicked() {
                        self.new_profile(SessionKind::Ssh);
                        ui.close();
                    }
                    if ui.button("New local shell").clicked() {
                        self.open_profile(local_profile());
                        ui.close();
                    }
                    if ui.button("New Telnet…").clicked() {
                        self.new_profile(SessionKind::Telnet);
                        ui.close();
                    }
                    if ui.button("New serial…").clicked() {
                        self.new_profile(SessionKind::Serial);
                        ui.close();
                    }
                    if ui.button("New FTP…").clicked() {
                        self.new_profile(SessionKind::Ftp);
                        ui.close();
                    }
                    if ui.button("New SFTP…").clicked() {
                        self.new_profile(SessionKind::Sftp);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Close tab").clicked() {
                        if let Some(index) = self.active {
                            self.close_tab(index, false);
                        }
                        ui.close();
                    }
                });
                ui.menu_button("Session", |ui| {
                    if ui.button("Import OpenSSH config…").clicked() {
                        if let Some(path) =
                            rfd::FileDialog::new().set_file_name("config").pick_file()
                        {
                            match self.service_store_read_ssh(&path) {
                                Ok(preview) => {
                                    self.notice = Some(format!(
                                        "OpenSSH config: {} entries, {} new",
                                        preview.entries.len(),
                                        preview
                                            .entries
                                            .iter()
                                            .filter(|e| e.existing_id.is_none())
                                            .count()
                                    ));
                                    let aliases: Vec<String> =
                                        preview.entries.iter().map(|e| e.alias.clone()).collect();
                                    let context =
                                        edgeterm_core::ssh_config::Context::from_environment();
                                    if let Ok(entries) = edgeterm_core::ssh_config::parse_file(
                                        std::path::Path::new(&path),
                                        &context,
                                    ) {
                                        if let Ok(summary) = edgeterm_core::ssh_config::import(
                                            &self.service.store,
                                            &entries,
                                            &aliases,
                                            None,
                                            &context,
                                        ) {
                                            self.profiles = self.service.store.list();
                                            self.notice = Some(format!(
                                                "Imported {} SSH hosts ({} updated)",
                                                summary.added, summary.updated
                                            ));
                                        }
                                    }
                                }
                                Err(error) => self.error = Some(error.to_string()),
                            }
                        }
                        ui.close();
                    }
                    if ui.button("Export sessions…").clicked() {
                        self.export_sessions();
                        ui.close();
                    }
                    if ui.button("Import sessions…").clicked() {
                        self.import_sessions();
                        ui.close();
                    }
                });
                ui.menu_button("Edit", |ui| {
                    if ui.button("Copy").clicked() {
                        if let Some(text) = self
                            .active_tab()
                            .and_then(|t| t.runtime.as_ref())
                            .and_then(|r| r.terminal().selection_text())
                        {
                            ctx.copy_text(text);
                        }
                        ui.close();
                    }
                    if ui.button("Paste").clicked() {
                        if let Some(tab) = self.active_tab_mut()
                            && let Some(runtime) = &mut tab.runtime
                        {
                            runtime.request_clipboard_paste(ctx);
                        }
                        ui.close();
                    }
                    if ui.button("Find").clicked()
                        && let Some(tab) = self.active_tab_mut()
                        && let Some(runtime) = &mut tab.runtime
                    {
                        runtime.open_search();
                        ui.close();
                    }
                    if ui.button("Clear scrollback").clicked()
                        && let Some(tab) = self.active_tab_mut()
                        && let Some(runtime) = &mut tab.runtime
                    {
                        runtime.terminal_mut().advance(b"\x1b[3J\x1b[2J\x1b[H");
                        ui.close();
                    }
                });
                ui.menu_button("View", |ui| {
                    if ui
                        .checkbox(&mut self.settings.show_sessions, "Sessions")
                        .changed()
                    {
                        self.save_settings(ui.ctx());
                    }
                    if ui
                        .checkbox(&mut self.settings.show_sender, "Sender")
                        .changed()
                    {
                        self.save_settings(ui.ctx());
                    }
                    if ui
                        .checkbox(&mut self.settings.show_filer, "Filer")
                        .changed()
                    {
                        self.save_settings(ui.ctx());
                    }
                    ui.separator();
                    for theme in ThemeMode::ALL {
                        if ui
                            .radio(self.settings.theme == theme, theme.label())
                            .clicked()
                        {
                            self.settings.theme = theme;
                            let ctx = ui.ctx().clone();
                            self.save_settings(&ctx);
                        }
                    }
                    ui.separator();
                    if ui.button("Increase font").clicked() {
                        self.settings.terminal_font_size =
                            (self.settings.terminal_font_size + 1.0).min(32.0);
                        let ctx = ui.ctx().clone();
                        self.save_settings(&ctx);
                    }
                    if ui.button("Decrease font").clicked() {
                        self.settings.terminal_font_size =
                            (self.settings.terminal_font_size - 1.0).max(8.0);
                        let ctx = ui.ctx().clone();
                        self.save_settings(&ctx);
                    }
                });
                if ui.button("Settings").clicked() {
                    self.show_settings = true;
                }
            });
        });
    }

    fn draw_sessions(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Sessions");
            if ui.button("+").clicked() {
                self.new_profile(SessionKind::Ssh);
            }
        });
        if self.profiles.is_empty() {
            ui.label("No saved sessions.");
            if ui.button("Open local shell").clicked() {
                self.open_profile(local_profile());
            }
        }
        let profiles = self.profiles.clone();
        let groups = self.groups.clone();
        let mut open = None;
        let mut edit = None;
        let mut delete = None;
        let mut duplicate = None;
        let mut add_group = false;
        let mut group_kind = SessionKind::Ssh;
        let mut move_profile = None;
        let mut group_name = None;
        if ui.button("+ Group").clicked() {
            add_group = true;
            group_kind = SessionKind::Local;
        }
        if add_group {
            egui::Window::new("New group")
                .collapsible(false)
                .show(ui.ctx(), |ui| {
                    egui::ComboBox::from_label("Protocol")
                        .selected_text(kind_label(group_kind))
                        .show_ui(ui, |ui| {
                            for kind in [
                                SessionKind::Ssh,
                                SessionKind::Local,
                                SessionKind::Telnet,
                                SessionKind::Serial,
                                SessionKind::Ftp,
                                SessionKind::Sftp,
                            ] {
                                ui.selectable_value(&mut group_kind, kind, kind_label(kind));
                            }
                        });
                    ui.text_edit_singleline(&mut self.new_group_name);
                    ui.horizontal(|ui| {
                        if ui.button("Create").clicked() {
                            group_name = Some(std::mem::take(&mut self.new_group_name));
                        }
                        if ui.button("Cancel").clicked() {
                            self.new_group_name.clear();
                        }
                    });
                });
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            for kind in [
                SessionKind::Ssh,
                SessionKind::Local,
                SessionKind::Telnet,
                SessionKind::Serial,
                SessionKind::Ftp,
                SessionKind::Sftp,
            ] {
                let kind_profiles: Vec<_> = profiles.iter().filter(|p| p.kind == kind).collect();
                if kind_profiles.is_empty() {
                    continue;
                }
                ui.collapsing(kind_label(kind), |ui| {
                    for group in groups
                        .iter()
                        .filter(|g| g.kind == kind && g.parent_id.is_none())
                    {
                        let mut members: Vec<_> = kind_profiles
                            .iter()
                            .filter(|p| p.group_id.as_deref() == Some(group.id.as_str()))
                            .collect();
                        members.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
                        if members.is_empty() {
                            continue;
                        }
                        ui.collapsing(&group.name, |ui| {
                            for profile in members {
                                profile_tree_row(
                                    ui,
                                    profile,
                                    &groups,
                                    &mut open,
                                    &mut edit,
                                    &mut duplicate,
                                    &mut move_profile,
                                    &mut delete,
                                );
                            }
                        });
                    }
                    let mut ungrouped: Vec<_> = kind_profiles
                        .iter()
                        .filter(|p| p.group_id.is_none())
                        .collect();
                    ungrouped.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
                    for profile in ungrouped {
                        profile_tree_row(
                            ui,
                            profile,
                            &groups,
                            &mut open,
                            &mut edit,
                            &mut duplicate,
                            &mut move_profile,
                            &mut delete,
                        );
                    }
                });
            }
        });
        if let Some(name) = group_name.filter(|name| !name.trim().is_empty()) {
            let group = SessionGroup {
                id: String::new(),
                name,
                kind: group_kind,
                parent_id: None,
            };
            if let Err(error) = self.service.store.save_group(group) {
                self.error = Some(error.to_string());
            }
            self.groups = self.service.store.list_groups();
        }
        if let Some((id, group_id)) = move_profile {
            if let Some(mut profile) = self.profiles.iter().find(|p| p.id == id).cloned() {
                profile.group_id = group_id;
                if let Err(error) = self.service.store.save(profile) {
                    self.error = Some(error.to_string());
                }
                self.profiles = self.service.store.list();
            }
        }
        if let Some(id) = duplicate {
            match self.service.store.duplicate(&id) {
                Ok(copy) => {
                    self.profiles = self.service.store.list();
                    self.open_profile(copy);
                }
                Err(error) => self.error = Some(error.to_string()),
            }
        }
        if let Some(profile) = open {
            self.open_profile(profile);
        }
        if let Some(profile) = edit {
            self.profile_dialog = Some(ProfileDialog::edit(&profile));
        }
        if let Some(id) = delete {
            let name = self
                .profiles
                .iter()
                .find(|p| p.id == id)
                .map(|p| p.name.clone())
                .unwrap_or_default();
            self.confirm = Some((
                ConfirmDialog {
                    title: "Delete session?".into(),
                    message: format!("Delete saved session “{name}”? This cannot be undone."),
                    confirm: "Delete".into(),
                    dangerous: true,
                },
                ConfirmAction::DeleteProfile(id),
            ));
        }
        let _ = groups;
    }

    fn draw_sender(&mut self, ui: &mut egui::Ui) {
        ui.heading("Sender");
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut self.sender_ending,
                edgeterm_core::model::LineEnding::Lf,
                "LF",
            );
            ui.selectable_value(
                &mut self.sender_ending,
                edgeterm_core::model::LineEnding::Crlf,
                "CR",
            );
            ui.selectable_value(
                &mut self.sender_ending,
                edgeterm_core::model::LineEnding::None,
                "None",
            );
        });
        let mut send = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for command in &self.sender_commands {
                if ui
                    .button(&command.name)
                    .on_hover_text(&command.text)
                    .clicked()
                {
                    send = Some((command.text.clone(), command.ending.clone()));
                }
            }
        });
        ui.separator();
        let response = ui.add(
            egui::TextEdit::multiline(&mut self.command_input)
                .desired_rows(4)
                .hint_text("Command to send to the active session"),
        );
        if response.lost_focus()
            && ui.input(|i| i.key_pressed(Key::Enter) && i.modifiers.ctrl)
            && !self.command_input.is_empty()
        {
            send = Some((self.command_input.clone(), self.sender_ending.clone()));
        }
        if ui.button("Send").clicked() && !self.command_input.is_empty() {
            send = Some((self.command_input.clone(), self.sender_ending.clone()));
        }
        ui.horizontal(|ui| {
            if ui.button("Save as snippet").clicked() && !self.command_input.trim().is_empty() {
                let command = edgeterm_core::model::SavedCommand {
                    id: String::new(),
                    name: self
                        .command_input
                        .lines()
                        .next()
                        .unwrap_or("Command")
                        .chars()
                        .take(40)
                        .collect(),
                    text: self.command_input.clone(),
                    ending: self.sender_ending,
                    scope: edgeterm_core::model::CommandScope::Global,
                    color: None,
                };
                if let Err(error) = self.service.store.save_sender_command(command) {
                    self.error = Some(error.to_string());
                }
                self.sender_commands = self.service.store.list_sender_commands();
            }
            if ui.button("Clear history").clicked()
                && let Err(error) = self.service.store.clear_command_history()
            {
                self.error = Some(error.to_string());
            }
        });
        if let Some((text, ending)) = send {
            self.send_command(&text, ending);
        }
    }

    fn draw_workspace(&mut self, ui: &mut egui::Ui) {
        if self.settings.paste_warning
            && self.profile_dialog.is_none()
            && self.auth_dialog.is_none()
            && self.confirm.is_none()
        {
            let pastes: Vec<String> = ui.input(|input| {
                input
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        egui::Event::Paste(text) if text.lines().count() > 1 => Some(text.clone()),
                        _ => None,
                    })
                    .collect()
            });
            if let Some(text) = pastes.into_iter().next() {
                if let Some(index) = self.active {
                    if self.tabs[index].terminal_focused {
                        if self.tabs[index].runtime.is_some() {
                            let session_id = self.tabs[index].info.id.clone();
                            let line_count = text.lines().count();
                            self.confirm = Some((
                                ConfirmDialog {
                                    title: "Confirm multi-line paste".into(),
                                    message: format!(
                                        "Paste {line_count} lines into the terminal? This may execute commands."
                                    ),
                                    confirm: "Paste".into(),
                                    dangerous: true,
                                },
                                ConfirmAction::Paste { session_id, text },
                            ));
                            ui.ctx().input_mut(|input| {
                                input.events.retain(|event| {
                                    !matches!(event, egui::Event::Paste(text) if text.lines().count() > 1)
                                });
                            });
                        }
                    }
                }
            }
        }
        if self.tabs.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(80.0);
                ui.heading("EdgeTerm");
                ui.label("Native terminal · SSH · Telnet · Serial · FTP / SFTP");
                ui.add_space(20.0);
                if ui.button("Open local shell").clicked() {
                    self.open_profile(local_profile());
                }
                if ui.button("New SSH session").clicked() {
                    self.new_profile(SessionKind::Ssh);
                }
            });
            return;
        }
        let mut close = None;
        ui.horizontal(|ui| {
            for (index, tab) in self.tabs.iter().enumerate() {
                let selected = self.active == Some(index);
                let label = format!(
                    "{}  {}",
                    tab.info.name,
                    if tab.state == "connected" { "" } else { "●" }
                );
                let response = ui.selectable_label(selected, label);
                if response.clicked() {
                    self.active = Some(index);
                }
                if ui.small_button("×").clicked() {
                    close = Some(index);
                }
            }
        });
        ui.separator();
        if let Some(index) = close {
            self.close_tab(index, false);
        }
        let active = self.active.unwrap_or(0);
        let now = ui.input(|i| i.time);
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            if index == active {
                continue;
            }
            if let Some(runtime) = &mut tab.runtime {
                terminal::pump_hidden(runtime, now);
            }
        }
        if self.tabs.get(active).is_none() {
            return;
        }
        let mut reconnect = false;
        let mut terminal_notice = None;
        {
            let tab = &mut self.tabs[active];
            if tab.is_file_session() {
                ui.heading(format!("{} files", tab.info.name));
                ui.label(format!("{} · {}", tab.info.address, tab.state));
                if let Some(message) = &tab.message {
                    ui.colored_label(Color32::LIGHT_RED, message);
                }
            } else if let Some(runtime) = &mut tab.runtime {
                let response = runtime.show(ui);
                tab.terminal_focused = response.response.has_focus();
                if self.settings.copy_on_select
                    && response.response.drag_stopped()
                    && let Some(text) = runtime
                        .terminal()
                        .selection_text()
                        .filter(|text| !text.is_empty())
                {
                    ui.ctx().copy_text(text);
                }
                for event in response.events {
                    match event {
                        TerminalEvent::HyperlinkActivated { uri, .. } => {
                            let _ = opener::open(uri);
                        }
                        TerminalEvent::Notification { title, body } => {
                            terminal_notice = Some(if title.is_empty() {
                                body
                            } else {
                                format!("{title}: {body}")
                            });
                        }
                        TerminalEvent::CommandFinished { .. } => {}
                        _ => {}
                    }
                }
                if let Some(error) = runtime.take_io_error()
                    && !error.is_closed()
                {
                    tab.message = Some(error.to_string());
                }
            }
        }
        self.notice = terminal_notice.or(self.notice.take());
        let message = self.tabs[active].message.clone();
        let closed = matches!(self.tabs[active].state.as_str(), "closed" | "error");
        if closed {
            ui.horizontal(|ui| {
                if ui.button("Reconnect").clicked() {
                    reconnect = true;
                }
                if let Some(message) = message {
                    ui.colored_label(Color32::LIGHT_RED, message);
                }
            });
        }
        if reconnect {
            self.reconnect(active);
        }
    }

    fn draw_filer(&mut self, ui: &mut egui::Ui) {
        let Some(index) = self.active else {
            ui.label("Open a session to use the Filer.");
            return;
        };
        if !self.tabs[index].supports_remote() {
            ui.label("This session has no remote filesystem. Local transfers are still available.");
        }
        let available = ui.available_width();
        let columns = if available > 900.0 && self.tabs[index].supports_remote() {
            2
        } else {
            1
        };
        let mut actions = Vec::new();
        let mut open_paths = Vec::new();
        egui::ScrollArea::vertical()
            .id_salt("filer-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if columns == 2 {
                    ui.columns(2, |columns| {
                        let session_id = self.tabs[index].info.id.clone();
                        columns[0].heading("Local");
                        let key = FilerKey {
                            session_id: session_id.clone(),
                            kind: FilerKind::Local,
                        };
                        filer::file_table(
                            &mut columns[0],
                            &mut self.tabs[index].local,
                            false,
                            |event| match event {
                                filer::FileTableEvent::Open(entry) if entry.is_dir => {
                                    actions.push((key.clone(), FileAction::Go(entry.path.clone())))
                                }
                                filer::FileTableEvent::Open(entry) => {
                                    open_paths.push(entry.path.clone())
                                }
                                filer::FileTableEvent::Action(action) => {
                                    actions.push((key.clone(), action))
                                }
                            },
                        );
                        columns[1].heading("Remote");
                        let key = FilerKey {
                            session_id,
                            kind: FilerKind::Remote,
                        };
                        filer::file_table(
                            &mut columns[1],
                            &mut self.tabs[index].remote,
                            true,
                            |event| match event {
                                filer::FileTableEvent::Open(entry) if entry.is_dir => {
                                    actions.push((key.clone(), FileAction::Go(entry.path.clone())))
                                }
                                filer::FileTableEvent::Open(_) => {}
                                filer::FileTableEvent::Action(action) => {
                                    actions.push((key.clone(), action))
                                }
                            },
                        );
                    });
                } else {
                    ui.heading("Local");
                    let key = FilerKey {
                        session_id: self.tabs[index].info.id.clone(),
                        kind: FilerKind::Local,
                    };
                    filer::file_table(
                        ui,
                        &mut self.tabs[index].local,
                        false,
                        |event| match event {
                            filer::FileTableEvent::Open(entry) if entry.is_dir => {
                                actions.push((key.clone(), FileAction::Go(entry.path.clone())))
                            }
                            filer::FileTableEvent::Open(entry) => {
                                open_paths.push(entry.path.clone())
                            }
                            filer::FileTableEvent::Action(action) => {
                                actions.push((key.clone(), action))
                            }
                        },
                    );
                }
            });
        for path in open_paths {
            if let Err(error) = opener::open(path) {
                self.error = Some(error.to_string());
            }
        }
        for (key, action) in actions {
            self.file_action(key, action);
        }
    }

    fn file_action(&mut self, key: FilerKey, action: FileAction) {
        let Some(tab) = self.tabs.iter().find(|t| t.info.id == key.session_id) else {
            return;
        };
        let state = match key.kind {
            FilerKind::Local => &tab.local,
            FilerKind::Remote => &tab.remote,
        };
        let current = state.path.clone();
        let selected = state.selected.clone().filter(|selected| {
            state.entries.iter().any(|entry| {
                &entry.path == selected
                    && entry.parent_path_matches(&current, key.kind == FilerKind::Remote)
            })
        });
        match action {
            FileAction::Refresh => self.request_listing(key, current),
            FileAction::Parent => {
                let parent = match key.kind {
                    FilerKind::Local => edgeterm_core::fs_local::parent_of(&current),
                    FilerKind::Remote => remote_parent(&current),
                };
                self.request_listing(key, parent);
            }
            FileAction::Go(path) => self.request_listing(key, path),
            FileAction::Mkdir(name) => {
                let path = join_path(&current, &name, key.kind == FilerKind::Remote);
                let service = self.service.clone();
                let tx = self.tx.clone();
                let session_id = key.session_id.clone();
                let kind = key.kind;
                self.runtime.spawn(async move {
                    let result = match kind {
                        FilerKind::Local => service.local_mkdir(&path),
                        FilerKind::Remote => service.remote_mkdir(&session_id, path).await,
                    };
                    send_operation(tx, session_id, key, result)
                });
            }
            FileAction::Rename(name) => {
                let Some(from) = selected else { return };
                if name.contains(['/', '\\'])
                    || name == "."
                    || name == ".."
                    || name.trim().is_empty()
                {
                    self.error = Some("Enter a single valid name, not a path".into());
                    return;
                }
                let to = join_path(&current, &name, key.kind == FilerKind::Remote);
                let exists = state
                    .entries
                    .iter()
                    .any(|entry| entry.path == to && entry.path != from);
                if exists {
                    self.confirm_overwrite(
                        PendingTransfer::Rename {
                            key: key.clone(),
                            from: from.clone(),
                            to: to.clone(),
                        },
                        &to,
                    );
                    return;
                }
                self.rename_entry(key, from, to);
                return;
            }
            FileAction::Delete => {
                let Some(path) = selected else { return };
                let is_dir = state
                    .entries
                    .iter()
                    .find(|e| e.path == path)
                    .is_some_and(|e| e.is_dir);
                self.confirm = Some((
                    ConfirmDialog {
                        title: "Delete entry?".into(),
                        message: format!("Delete {path}? Folders are removed recursively."),
                        confirm: "Delete".into(),
                        dangerous: true,
                    },
                    ConfirmAction::DeleteEntry { key, path, is_dir },
                ));
            }
            FileAction::Upload => {
                if let Some(paths) = rfd::FileDialog::new().pick_files() {
                    for path in paths {
                        self.upload_selected(key.clone(), path.display().to_string());
                    }
                }
            }
            FileAction::UploadSelected(path) => self.upload_selected(key, path),
            FileAction::Download => {
                let Some(remote) = selected else { return };
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    self.download_selected(key, remote, folder.display().to_string());
                }
            }
        }
    }

    fn confirm_overwrite(&mut self, proceed: PendingTransfer, target: &str) {
        self.confirm = Some((
            ConfirmDialog {
                title: "Replace existing item?".into(),
                message: format!(
                    "{target} already exists. Replace it or merge a directory? Existing contents may be overwritten."
                ),
                confirm: "Replace".into(),
                dangerous: true,
            },
            ConfirmAction::Overwrite { proceed },
        ));
    }

    fn rename_entry(&mut self, key: FilerKey, from: String, to: String) {
        let service = self.service.clone();
        let tx = self.tx.clone();
        let session_id = key.session_id.clone();
        self.runtime.spawn(async move {
            let result = match key.kind {
                FilerKind::Local => service.local_rename(&from, &to),
                FilerKind::Remote => service.remote_rename(&session_id, from, to).await,
            };
            send_operation(tx, session_id, key, result);
        });
    }

    fn upload_selected(&mut self, key: FilerKey, local: String) {
        self.upload_selected_inner(key, local, false);
    }

    fn upload_selected_inner(&mut self, key: FilerKey, local: String, overwrite: bool) {
        let Some(tab) = self.tabs.iter().find(|t| t.info.id == key.session_id) else {
            return;
        };
        let remote_dir = tab.remote.path.clone();
        let name = std::path::Path::new(&local)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "upload".into());
        let remote = join_path(&remote_dir, &name, true);
        if !overwrite && tab.remote.entries.iter().any(|entry| entry.path == remote) {
            self.confirm_overwrite(PendingTransfer::Upload { key, local }, &remote);
            return;
        }
        self.service
            .grant_picked_path(std::path::PathBuf::from(&local), false);
        if let Err(error) = self.service.prepare_upload(&local) {
            self.error = Some(error.to_string());
            return;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let progress = Arc::new(UiProgress::new(self.tx.clone(), id.clone()));
        let directory = std::path::Path::new(&local).is_dir();
        self.run_transfer(key.session_id.clone(), id, move |cancel| {
            if directory {
                SftpRequest::UploadDirectory {
                    local,
                    remote,
                    progress,
                    cancel,
                }
            } else {
                SftpRequest::Upload {
                    local,
                    remote,
                    progress,
                    cancel,
                }
            }
        });
    }

    fn download_selected(&mut self, key: FilerKey, remote: String, folder: String) {
        self.download_selected_inner(key, remote, folder, false);
    }

    fn download_selected_inner(
        &mut self,
        key: FilerKey,
        remote: String,
        folder: String,
        overwrite: bool,
    ) {
        let name = remote.rsplit('/').next().unwrap_or("download").to_string();
        let local = std::path::Path::new(&folder)
            .join(&name)
            .display()
            .to_string();
        if !overwrite && std::path::Path::new(&local).exists() {
            self.confirm_overwrite(
                PendingTransfer::Download {
                    key,
                    remote,
                    folder,
                },
                &local,
            );
            return;
        }
        self.service
            .grant_picked_directory(std::path::PathBuf::from(&folder), true);
        if let Err(error) = self.service.prepare_download(&local) {
            self.error = Some(error.to_string());
            return;
        }
        let is_dir = self
            .tabs
            .iter()
            .find(|t| t.info.id == key.session_id)
            .and_then(|t| t.remote.entries.iter().find(|e| e.path == remote))
            .is_some_and(|e| e.is_dir);
        let id = uuid::Uuid::new_v4().to_string();
        let progress = Arc::new(UiProgress::new(self.tx.clone(), id.clone()));
        self.run_transfer(key.session_id.clone(), id, move |cancel| {
            if is_dir {
                SftpRequest::DownloadDirectory {
                    remote,
                    local,
                    progress,
                    cancel,
                }
            } else {
                SftpRequest::Download {
                    remote,
                    local,
                    progress,
                    cancel,
                }
            }
        });
    }

    fn run_transfer<F>(&self, session_id: String, id: String, build: F)
    where
        F: FnOnce(edgeterm_core::session::CancelFlag) -> SftpRequest + Send + 'static,
    {
        let service = self.service.clone();
        let tx = self.tx.clone();
        let task_id = id.clone();
        self.runtime.spawn(async move {
            let result = service
                .transfer(&session_id, Some(task_id.clone()), build)
                .await;
            let _ = tx.send(UiEvent::Job(JobResult {
                kind: JobKind::Transfer { id: task_id },
                result: result.map(|_| JobValue::Done).map_err(|e| e.to_string()),
            }));
        });
    }

    fn delete_entry(&mut self, key: FilerKey, path: String, is_dir: bool) {
        let service = self.service.clone();
        let tx = self.tx.clone();
        let session_id = key.session_id.clone();
        let transfer_id = uuid::Uuid::new_v4().to_string();
        let progress = Arc::new(UiProgress::new(tx.clone(), transfer_id.clone()));
        if key.kind == FilerKind::Local {
            if let Err(error) = service.local_scope.require_entry(&path) {
                self.error = Some(error.to_string());
                return;
            }
            self.runtime.spawn(async move {
                let result = service
                    .remove_with_cancel(path, is_dir, true, progress, transfer_id.clone())
                    .await;
                let _ = tx.send(UiEvent::Job(JobResult {
                    kind: JobKind::Transfer { id: transfer_id },
                    result: result
                        .as_ref()
                        .map(|_| JobValue::Done)
                        .map_err(|e| e.to_string()),
                }));
                send_operation(tx, session_id, key, result);
            });
        } else {
            self.runtime.spawn(async move {
                let result = service
                    .transfer(&session_id, Some(transfer_id.clone()), move |cancel| {
                        SftpRequest::Remove {
                            path,
                            is_dir,
                            recursive: true,
                            progress,
                            cancel,
                        }
                    })
                    .await;
                let _ = tx.send(UiEvent::Job(JobResult {
                    kind: JobKind::Transfer { id: transfer_id },
                    result: result
                        .as_ref()
                        .map(|_| JobValue::Done)
                        .map_err(|e| e.to_string()),
                }));
                send_operation(tx, session_id, key, result);
            });
        }
    }

    fn draw_transfers(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(format!("Transfers: {}", self.transfers.progress.len()));
            if ui.button("Refresh files").clicked()
                && let Some(tab) = self.active_tab()
            {
                let id = tab.info.id.clone();
                self.refresh_session_files(&id);
            }
        });
        for (id, (done, total)) in self.transfers.progress.clone() {
            let fraction = if total == 0 {
                None
            } else {
                Some(done as f32 / total as f32)
            };
            ui.horizontal(|ui| {
                ui.label(&id[..id.len().min(8)]);
                if let Some(fraction) = fraction {
                    ui.add(
                        egui::ProgressBar::new(fraction).text(format!("{:.0}%", fraction * 100.0)),
                    );
                } else {
                    ui.spinner();
                    ui.label(filer::human_size(done));
                }
                if ui.button("Cancel").clicked() {
                    self.service.cancel_transfer(&id);
                }
            });
        }
    }

    fn draw_dialogs(&mut self, ctx: &egui::Context) {
        if let Some(dialog) = &mut self.profile_dialog {
            if let Some(action) = dialog.show(
                ctx,
                &self
                    .groups
                    .iter()
                    .map(|g| (g.id.clone(), g.name.clone()))
                    .collect::<Vec<_>>(),
            ) {
                match action {
                    ProfileAction::Cancel => self.profile_dialog = None,
                    ProfileAction::Save(profile) => match self.service.store.save(profile) {
                        Ok(_) => {
                            self.profiles = self.service.store.list();
                            self.profile_dialog = None;
                        }
                        Err(error) => {
                            self.profile_dialog.as_mut().unwrap().error = Some(error.to_string())
                        }
                    },
                    ProfileAction::Connect(profile) => {
                        let saved = if profile.id.is_empty() {
                            // Connecting from the dialog keeps ad-hoc credentials in memory;
                            // Save persists them explicitly.
                            Ok(profile)
                        } else {
                            self.service.store.save(profile)
                        };
                        match saved {
                            Ok(profile) => {
                                self.profiles = self.service.store.list();
                                self.profile_dialog = None;
                                self.open_profile(profile);
                            }
                            Err(error) => self.error = Some(error.to_string()),
                        }
                    }
                }
            }
        }
        let mut auth_done = false;
        let mut auth_error = None;
        if let Some(dialog) = &mut self.auth_dialog {
            if let Some(answer) = dialog.show(ctx) {
                let id = dialog.prompt.id.clone();
                match answer {
                    None => {
                        let _ = self.service.answer_auth_prompt(&id, None);
                        auth_done = true;
                    }
                    Some(responses) => {
                        if let Err(error) = self.service.answer_auth_prompt(&id, Some(responses)) {
                            if error.to_string().contains("no longer waiting") {
                                auth_done = true;
                            } else {
                                auth_error = Some(error.to_string());
                            }
                        } else {
                            auth_done = true;
                        }
                    }
                }
            }
        }
        if auth_done {
            self.auth_dialog = None;
        } else if let Some(error) = auth_error
            && let Some(dialog) = &mut self.auth_dialog
        {
            dialog.error = Some(error);
        }
        if let Some((change, session_id, profile)) = self.host_key.clone() {
            let mut accept = None;
            egui::Window::new("Host key changed")
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.label(&change.message);
                    ui.label(format!(
                        "{}:{} · {}",
                        change.host, change.port, change.key_type
                    ));
                    ui.label(format!("Fingerprint: {}", change.fingerprint));
                    ui.label(format!(
                        "known_hosts: {}:{}",
                        change.known_hosts, change.line
                    ));
                    ui.horizontal(|ui| {
                        if ui.button("Accept and reconnect").clicked() {
                            accept = Some(true);
                        }
                        if ui.button("Cancel").clicked() {
                            accept = Some(false);
                        }
                    });
                });
            if let Some(accept) = accept {
                if accept {
                    if let Err(error) = self.service.accept_host_key(&change.id) {
                        self.error = Some(error.to_string());
                    } else {
                        let _ = self.service.close_session(&session_id, false);
                        if let Some(index) = self.tabs.iter().position(|t| t.info.id == session_id)
                        {
                            self.tabs[index].profile = profile;
                            self.reconnect(index);
                        } else {
                            self.open_profile(profile);
                        }
                    }
                }
                self.host_key = None;
            }
        }
        if self.show_settings {
            let mut close = false;
            egui::Window::new("Settings")
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.heading("Appearance");
                    egui::ComboBox::from_label("Theme")
                        .selected_text(self.settings.theme.label())
                        .show_ui(ui, |ui| {
                            for theme in ThemeMode::ALL {
                                ui.selectable_value(&mut self.settings.theme, theme, theme.label());
                            }
                        });
                    if ui
                        .add(
                            egui::Slider::new(&mut self.settings.terminal_font_size, 8.0..=32.0)
                                .text("Terminal font"),
                        )
                        .changed()
                    {
                        self.save_settings(ui.ctx());
                    }
                    if ui
                        .add(
                            egui::Slider::new(&mut self.settings.panel_font_size, 9.0..=18.0)
                                .text("Panel font"),
                        )
                        .changed()
                    {
                        self.save_settings(ui.ctx());
                    }
                    if ui
                        .add(
                            egui::Slider::new(&mut self.settings.scrollback, 0..=200_000)
                                .text("Scrollback lines"),
                        )
                        .changed()
                    {
                        self.save_settings(ui.ctx());
                    }
                    ui.checkbox(
                        &mut self.settings.paste_warning,
                        "Warn before multi-line paste",
                    );
                    ui.checkbox(
                        &mut self.settings.copy_on_select,
                        "Copy selection automatically",
                    );
                    ui.checkbox(
                        &mut self.settings.quit_confirm,
                        "Confirm closing sessions and quitting",
                    );
                    ui.checkbox(&mut self.settings.show_sender, "Show Sender");
                    ui.checkbox(&mut self.settings.show_filer, "Show Filer");
                    if ui.button("Save").clicked() {
                        self.save_settings(ctx);
                        close = true;
                    }
                });
            if close {
                self.show_settings = false;
            }
        }
        let mut confirmed = None;
        if let Some((dialog, _)) = &self.confirm {
            confirmed = dialog.show(ctx);
        }
        if let Some(answer) = confirmed {
            let (_, action) = self.confirm.take().unwrap();
            if !answer && matches!(action, ConfirmAction::Quit) {
                self.close_requested = false;
            }
            if answer {
                match action {
                    ConfirmAction::CloseTab(id) => {
                        if let Some(index) = self.tabs.iter().position(|tab| tab.info.id == id) {
                            self.close_tab(index, true);
                        }
                    }
                    ConfirmAction::Quit => {
                        self.close_requested = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    ConfirmAction::DeleteProfile(id) => {
                        if let Err(error) = self.service.store.delete(&id) {
                            self.error = Some(error.to_string());
                        }
                        self.profiles = self.service.store.list();
                    }
                    ConfirmAction::DeleteEntry { key, path, is_dir } => {
                        self.delete_entry(key, path, is_dir)
                    }
                    ConfirmAction::ImportData(data) => self.finish_import(data),
                    ConfirmAction::Paste { session_id, text } => {
                        if let Some(tab) =
                            self.tabs.iter_mut().find(|tab| tab.info.id == session_id)
                            && let Some(runtime) = &mut tab.runtime
                        {
                            let bytes = runtime.terminal().format_paste(&text);
                            if let Err(error) = runtime.input_mut().write_bytes(&bytes) {
                                self.error = Some(error.to_string());
                            }
                        }
                    }
                    ConfirmAction::Overwrite { proceed } => match proceed {
                        PendingTransfer::Upload { key, local } => {
                            self.upload_selected_inner(key, local, true)
                        }
                        PendingTransfer::Download {
                            key,
                            remote,
                            folder,
                        } => self.download_selected_inner(key, remote, folder, true),
                        PendingTransfer::Rename { key, from, to } => {
                            self.rename_entry(key, from, to)
                        }
                    },
                }
            }
        }
    }
}

fn send_operation(
    tx: Sender<UiEvent>,
    session_id: String,
    key: FilerKey,
    result: edgeterm_core::error::Result<()>,
) {
    let kind = match key.kind {
        FilerKind::Remote => JobKind::RemoteOperation { session_id },
        FilerKind::Local => JobKind::LocalOperation { key },
    };
    let job = JobResult {
        kind,
        result: result.map(|()| JobValue::Done).map_err(|e| e.to_string()),
    };
    let _ = tx.send(UiEvent::Job(job));
}

fn profile_tree_row(
    ui: &mut egui::Ui,
    profile: &SessionProfile,
    groups: &[SessionGroup],
    open: &mut Option<SessionProfile>,
    edit: &mut Option<SessionProfile>,
    duplicate: &mut Option<String>,
    move_profile: &mut Option<(String, Option<String>)>,
    delete: &mut Option<String>,
) {
    let label = if profile.name.is_empty() {
        profile.address()
    } else {
        profile.name.clone()
    };
    let response = ui.selectable_label(false, label);
    if response.double_clicked() {
        *open = Some(profile.clone());
    }
    response.context_menu(|ui| {
        if ui.button("Connect").clicked() {
            *open = Some(profile.clone());
            ui.close();
        }
        if ui.button("Edit").clicked() {
            *edit = Some(profile.clone());
            ui.close();
        }
        if ui.button("Duplicate").clicked() {
            *duplicate = Some(profile.id.clone());
            ui.close();
        }
        ui.menu_button("Move to group", |ui| {
            if ui.button("Ungrouped").clicked() {
                *move_profile = Some((profile.id.clone(), None));
                ui.close();
            }
            for group in groups.iter().filter(|g| g.kind == profile.kind) {
                if ui.button(&group.name).clicked() {
                    *move_profile = Some((profile.id.clone(), Some(group.id.clone())));
                    ui.close();
                }
            }
        });
        if ui.button("Delete").clicked() {
            *delete = Some(profile.id.clone());
            ui.close();
        }
    });
}

fn local_profile() -> SessionProfile {
    SessionProfile {
        name: "Local shell".into(),
        kind: SessionKind::Local,
        ..Default::default()
    }
}

fn terminal_config(settings: &Settings) -> TerminalConfig {
    TerminalConfig {
        font_size: settings.terminal_font_size,
        scrollback_limit: settings.scrollback,
        theme: match settings.theme {
            ThemeMode::Dark | ThemeMode::SerialxDark => Theme::dark(),
            ThemeMode::Light | ThemeMode::SerialxLight => Theme::light(),
        },
        idle_poll_interval_ms: 0,
        osc52_write_enabled: false,
        osc52_read_policy: Osc52ReadPolicy::Prompt,
        ..TerminalConfig::default()
    }
}

fn remote_parent(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rsplit_once('/') {
        Some((parent, _)) if parent.is_empty() => "/".into(),
        Some((parent, _)) => parent.into(),
        None => "/".into(),
    }
}

fn join_path(base: &str, name: &str, remote: bool) -> String {
    if remote {
        if base.is_empty() || base == "/" {
            format!("/{name}")
        } else if base.ends_with('/') {
            format!("{base}{name}")
        } else {
            format!("{base}/{name}")
        }
    } else {
        std::path::Path::new(base).join(name).display().to_string()
    }
}

pub fn install_fonts(ctx: &egui::Context, settings: &Settings) {
    let mut fonts = egui::FontDefinitions::default();
    let candidates = [
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        "/System/Library/Fonts/PingFang.ttc",
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\simsun.ttc",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                "cjk".into(),
                Arc::new(egui::FontData::from_owned(bytes).into()),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .push("cjk".into());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push("cjk".into());
            break;
        }
    }
    if let Some(family) = &settings.font_family {
        if let Some(path) = find_font_file(family)
            && let Ok(bytes) = std::fs::read(path)
        {
            fonts.font_data.insert(
                "selected".into(),
                Arc::new(egui::FontData::from_owned(bytes).into()),
            );
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .insert(0, "selected".into());
        }
    }
    ctx.set_fonts(fonts);
    let visuals = if settings.theme.is_light() {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    ctx.set_style_of(
        egui::Theme::Dark,
        egui::Style {
            visuals: visuals.clone(),
            ..(*ctx.style_of(egui::Theme::Dark)).clone()
        },
    );
    ctx.set_style_of(
        egui::Theme::Light,
        egui::Style {
            visuals: visuals.clone(),
            ..(*ctx.style_of(egui::Theme::Light)).clone()
        },
    );
    ctx.set_theme(if settings.theme.is_light() {
        egui::ThemePreference::Light
    } else {
        egui::ThemePreference::Dark
    });
    let mut style = (*ctx.global_style()).clone();
    if settings.theme == ThemeMode::SerialxDark {
        style.visuals.panel_fill = Color32::from_rgb(15, 17, 22);
        style.visuals.window_fill = Color32::from_rgb(15, 17, 22);
    } else if settings.theme == ThemeMode::SerialxLight {
        style.visuals.panel_fill = Color32::from_rgb(244, 244, 242);
        style.visuals.window_fill = Color32::from_rgb(244, 244, 242);
    }
    style.text_styles.iter_mut().for_each(|(style, font)| {
        font.size = match style {
            egui::TextStyle::Monospace => settings.terminal_font_size,
            egui::TextStyle::Body | egui::TextStyle::Button => settings.panel_font_size,
            _ => font.size,
        };
    });
    ctx.set_global_style(style.clone());
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
}

#[cfg(test)]
mod ui_tests {
    use super::*;

    #[test]
    fn full_shell_ui_renders_with_a_live_local_tab() {
        let ctx = egui::Context::default();
        let (tx, rx) = crate::terminal::event_channel();
        let host = Arc::new(QueueHost {
            queues: Arc::new(parking_lot::Mutex::new(Vec::new())),
            ctx: ctx.clone(),
            ui: tx.clone(),
        });
        let remote = Arc::new(RemoteBridge(tx.clone()));
        let service = Arc::new(edgeterm_core::AppService::new(host.clone(), remote));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let mut settings = Settings::default();
        settings.show_filer = false;
        settings.show_sender = false;
        let mut app = EdgeApp::new(runtime, settings, service, host, tx, rx);
        app.open_profile(local_profile());

        let mut frame = eframe::Frame::_new_kittest();
        for index in 0..20 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                time: Some(index as f64 * 0.05),
                focused: true,
                ..Default::default()
            };
            let output = ctx.run_ui(raw, |ui| {
                eframe::App::ui(&mut app, ui, &mut frame);
            });
            output.drop_without_applying_deltas();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(app.tabs.len(), 1);
        assert!(app.tabs[0].runtime.is_some());
        app.close_tab(0, true);
        assert!(app.tabs.is_empty());
    }
}

fn find_font_file(family: &str) -> Option<std::path::PathBuf> {
    let output = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", family])
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().into())
}
