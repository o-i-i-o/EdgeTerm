use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, TryRecvError};
use edgeterm_core::model::{
    CommandScope, FileEntry, HostKeyChange, LineEnding, OpenSessionOutcome, SavedCommand,
    SessionGroup, SessionInfo, SessionKind, SessionProfile,
};
use edgeterm_core::remote_edit::{RemoteEditEvent, RemoteEditSink};
use edgeterm_core::session::SftpRequest;
use eframe::egui::{self, Color32, Key};
use egui_xterm::{
    Osc52ReadPolicy, SelectionKind, TerminalConfig, TerminalEvent, TerminalInput, TerminalRuntime,
    Theme,
};

use crate::dialogs::{
    AuthDialog, ClipboardWriteAction, ClipboardWriteDialog, ConfirmDialog, GroupDialog,
    GroupDialogAction, PastePrompt, PastePromptAction, ProfileAction, ProfileDialog,
    SshImportAction, SshImportDialog,
};
use crate::filer::{self, FileAction, FilerKind, FilerState, TransferPanel};
use crate::i18n::{self, UiLanguage};
use crate::paste::{self, PastePlan};
use crate::sender as sender_ui;
use crate::settings::{
    BackgroundFit, GutterMode, PanelDock, PanelDocks, PanelName, ProgramClipboardMode,
    RightClickAction, Settings, ThemeMode,
};
use crate::shortcuts::{self, ShortcutBindings, ShortcutCommand};
use crate::suggestions::{self, CommandSuggestion};
use crate::terminal::{self, QueueHost, Runtime, UiProgress};
use crate::theme::{self, Palette, icons};
use crate::xmodem::{XmodemBlockSize, XmodemNoticeKind};
use crate::{FilerKey, JobKind, JobResult, JobValue, UiEvent};

pub struct RemoteBridge(pub Sender<UiEvent>);

impl RemoteEditSink for RemoteBridge {
    fn remote_edit_event(&self, event: RemoteEditEvent) {
        let _ = self.0.send(UiEvent::RemoteEdit(event));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabActivity {
    Idle,
    Running,
    Complete,
}

struct Tab {
    info: SessionInfo,
    profile: SessionProfile,
    runtime: Option<Runtime>,
    terminal_focused: bool,
    program_clipboard_allowed: bool,
    gutter: GutterState,
    suggestion_anchor: Option<(u64, u16)>,
    suggestion_dismissed: String,
    suggestion_input: String,
    suggestion_candidates: Vec<CommandSuggestion>,
    suggestion_index: Option<usize>,
    terminal_title: Option<String>,
    activity: TabActivity,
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
            program_clipboard_allowed: false,
            gutter: GutterState::default(),
            suggestion_anchor: None,
            suggestion_dismissed: String::new(),
            suggestion_input: String::new(),
            suggestion_candidates: Vec::new(),
            suggestion_index: None,
            terminal_title: None,
            activity: TabActivity::Idle,
            state: "connecting".into(),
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
    history_entries: Vec<edgeterm_core::model::CommandHistoryEntry>,
    profile_dialog: Option<ProfileDialog>,
    profile_dialog_tab: Option<String>,
    auth_dialog: Option<AuthDialog>,
    ssh_import_dialog: Option<SshImportDialog>,
    clipboard_prompt: Option<ClipboardWriteDialog>,
    paste_prompt: Option<PastePrompt>,
    refocus_terminal: bool,
    host_key: Option<(HostKeyChange, String, SessionProfile)>,
    confirm: Option<(ConfirmDialog, ConfirmAction)>,
    error: Option<String>,
    notice: Option<String>,
    command_input: String,
    session_filter: String,
    collapsed_groups: HashSet<String>,
    expanded_groups: HashSet<String>,
    sender_tag: String,
    sender_page: usize,
    sender_ending: LineEnding,
    sender_target: SenderTarget,
    sender_selected: Option<String>,
    sender_editing: Option<SavedCommand>,
    sender_draft: Option<(String, String, LineEnding)>,
    sender_running: bool,
    sender_stop: Option<Arc<AtomicBool>>,
    sender_send_token: u64,
    sender_repeat_open: bool,
    sender_picker_open: bool,
    sender_expanded: bool,
    sender_more_open: bool,
    sender_more_query: String,
    sender_focus: bool,
    sender_more_focus: bool,
    sender_schedule: Option<ScheduleUi>,
    sender_schedule_stop: Option<Arc<AtomicBool>>,
    sender_live_targets: Arc<parking_lot::Mutex<HashMap<String, bool>>>,
    settings_draft: Option<Settings>,
    show_shortcuts: bool,
    shortcut_draft: Option<ShortcutBindings>,
    shortcut_recording: Option<ShortcutCommand>,
    shortcut_notice: Option<String>,
    group_dialog: Option<GroupDialog>,
    close_requested: bool,
    tab_scroll: f32,
    tab_drag: Option<TabDrag>,
    split: Option<PaneSplit>,
    panel_drag: Option<PanelDrag>,
    dock_weights: HashMap<PanelName, f32>,
    dock_rects: HashMap<PanelDock, egui::Rect>,
    dock_slot_rects: HashMap<PanelName, egui::Rect>,
    body_rect: egui::Rect,
    background_texture: Option<BackgroundTexture>,
    settings_picked_image: Option<String>,
    settings_image_error: Option<String>,
    last_saved_settings: Instant,
    last_window_save: Instant,
    window_state_dirty: bool,
    last_window_title: String,
    transfers: TransferPanel,
    repaint_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SenderTarget {
    Current,
    All,
}

struct ScheduleUi {
    token: u64,
    text: String,
    ending: LineEnding,
    target: SenderTarget,
    every: u32,
    times: u32,
    sent: u32,
    next_at: Option<Instant>,
}

enum SavedPatch {
    Color(Option<String>),
    Ending(LineEnding),
    Scope(CommandScope),
}

#[derive(Default)]
struct TagActions {
    begin_edit: Option<SavedCommand>,
    patch: Option<(SavedCommand, SavedPatch)>,
    delete: Option<String>,
    repeat: Option<(String, LineEnding)>,
}

enum TabMenuAction {
    Close(usize),
    CloseOthers(usize),
    CloseLeft(usize),
    CloseRight(usize),
    CloseAll,
    Duplicate(usize),
    Reconnect(usize),
    Disconnect(usize),
    Save(usize),
}

struct TabDrag {
    id: String,
    grab_x: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SplitDirection {
    Right,
    Down,
}

#[derive(Debug, Clone)]
struct PaneSplit {
    direction: SplitDirection,
    ratio: f32,
    primary_tab: String,
    secondary_tab: String,
    focus_secondary: bool,
}

struct PanelDrag {
    panel: PanelName,
}

struct PanelDropTarget {
    dock: PanelDock,
    before: Option<PanelName>,
    area: egui::Rect,
    line: Option<egui::Rect>,
}

enum PanelCommand {
    Move {
        panel: PanelName,
        dock: PanelDock,
        before: Option<PanelName>,
    },
    Hide(PanelName),
}

struct BackgroundTexture {
    name: String,
    texture: egui::TextureHandle,
    width: usize,
    height: usize,
}

#[derive(Default)]
struct GutterState {
    line_times: HashMap<u64, std::time::SystemTime>,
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
    CloseTabs(Vec<String>),
    Quit,
    DeleteProfile(String),
    DeleteGroup(String),
    DeleteEntries {
        key: FilerKey,
        entries: Vec<(String, bool)>,
    },
    Overwrite {
        proceed: PendingTransfer,
    },
    ImportData(edgeterm_core::model::AppData),
    ImportSettings(serde_json::Value),
    ResetSettings,
    ClearCommandHistory,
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
        let history_entries = store.list_command_history();
        i18n::set_language(settings.language());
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
            history_entries,
            profile_dialog: None,
            profile_dialog_tab: None,
            auth_dialog: None,
            ssh_import_dialog: None,
            clipboard_prompt: None,
            paste_prompt: None,
            refocus_terminal: false,
            host_key: None,
            confirm: None,
            error: None,
            notice: None,
            command_input: String::new(),
            session_filter: String::new(),
            collapsed_groups: HashSet::new(),
            expanded_groups: HashSet::new(),
            sender_tag: String::new(),
            sender_page: 0,
            sender_ending: LineEnding::Lf,
            sender_target: SenderTarget::Current,
            sender_selected: None,
            sender_editing: None,
            sender_draft: None,
            sender_running: false,
            sender_stop: None,
            sender_send_token: 0,
            sender_repeat_open: false,
            sender_picker_open: false,
            sender_expanded: false,
            sender_more_open: false,
            sender_more_query: String::new(),
            sender_focus: false,
            sender_more_focus: false,
            sender_schedule: None,
            sender_schedule_stop: None,
            sender_live_targets: Arc::new(parking_lot::Mutex::new(HashMap::new())),
            settings_draft: None,
            show_shortcuts: false,
            shortcut_draft: None,
            shortcut_recording: None,
            shortcut_notice: None,
            group_dialog: None,
            close_requested: false,
            tab_scroll: 0.0,
            tab_drag: None,
            split: None,
            panel_drag: None,
            dock_weights: HashMap::new(),
            dock_rects: HashMap::new(),
            dock_slot_rects: HashMap::new(),
            body_rect: egui::Rect::NOTHING,
            background_texture: None,
            settings_picked_image: None,
            settings_image_error: None,
            last_saved_settings: Instant::now(),
            last_window_save: Instant::now(),
            window_state_dirty: false,
            last_window_title: String::new(),
            transfers: TransferPanel::default(),
            repaint_at: Instant::now(),
        }
    }

    fn new_profile(&mut self, kind: SessionKind) {
        let mut dialog = ProfileDialog::new_session(kind);
        dialog.confirm_close = self.settings.close_confirm_default;
        dialog.record = self.settings.record_default;
        self.profile_dialog = Some(dialog);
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
            Some(make_runtime(input, &self.settings))
        };
        let info = edgeterm_core::session::make_info(&session_id, &profile);
        self.tabs.push(Tab::new(info, profile.clone(), runtime));
        let new_index = self.tabs.len() - 1;
        if self.split.is_some() {
            self.bind_tab_to_focused_pane(new_index);
        } else {
            self.active = Some(new_index);
        }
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
        let active_id = self
            .active
            .and_then(|index| self.tabs.get(index))
            .map(|tab| tab.info.id.clone());
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.split = None;
            self.active = None;
        } else if let Some(split) = self.split.clone() {
            if split.primary_tab == id || split.secondary_tab == id {
                let remaining = if split.primary_tab == id {
                    split.secondary_tab
                } else {
                    split.primary_tab
                };
                self.split = None;
                self.active = self.tabs.iter().position(|tab| tab.info.id == remaining);
            } else {
                self.active = active_id.and_then(|active_id| {
                    self.tabs.iter().position(|tab| tab.info.id == active_id)
                });
            }
        } else {
            self.active = active_id
                .and_then(|active_id| self.tabs.iter().position(|tab| tab.info.id == active_id))
                .or_else(|| Some(index.min(self.tabs.len() - 1)));
        }
    }

    fn move_tab(&mut self, id: &str, target: usize) {
        let Some(from) = self.tabs.iter().position(|tab| tab.info.id == id) else {
            return;
        };
        let active_id = self
            .active
            .and_then(|index| self.tabs.get(index))
            .map(|tab| tab.info.id.clone());
        let tab = self.tabs.remove(from);
        let target = target.min(self.tabs.len());
        self.tabs.insert(target, tab);
        if let Some(active_id) = active_id {
            self.active = self.tabs.iter().position(|tab| tab.info.id == active_id);
        }
    }

    fn request_close_tabs(&mut self, ids: Vec<String>) {
        let mut direct = Vec::new();
        let mut ask = Vec::new();
        for id in ids {
            let Some(tab) = self.tabs.iter().find(|tab| tab.info.id == id) else {
                continue;
            };
            if matches!(tab.state.as_str(), "closed" | "error")
                || tab.profile.confirm_close == Some(false)
            {
                direct.push(id);
            } else {
                ask.push(id);
            }
        }
        for id in direct {
            if let Some(index) = self.tabs.iter().position(|tab| tab.info.id == id) {
                self.close_tab(index, true);
            }
        }
        if ask.is_empty() {
            return;
        }
        let tabs: Vec<_> = self
            .tabs
            .iter()
            .filter(|tab| ask.contains(&tab.info.id))
            .collect();
        let (title, message) = if tabs.len() == 1 {
            let tab = tabs[0];
            (
                "Close Session".to_string(),
                format!(
                    "Close {}?\n{} · {}\nThe session will be disconnected and its terminal output discarded.",
                    tab.info.name, tab.info.protocol, tab.info.address
                ),
            )
        } else {
            let mut lines = vec![format!("Close {} sessions?", tabs.len())];
            for tab in tabs.iter().take(6) {
                lines.push(format!(
                    "{} · {} · {}",
                    tab.info.name, tab.info.protocol, tab.info.address
                ));
            }
            if tabs.len() > 6 {
                lines.push(format!("… and {} more", tabs.len() - 6));
            }
            lines.push(
                "The sessions will be disconnected and their terminal output discarded."
                    .to_string(),
            );
            (format!("Close {} Sessions", tabs.len()), lines.join("\n"))
        };
        self.confirm = Some((
            ConfirmDialog {
                title,
                message,
                confirm: "Close".into(),
                dangerous: true,
            },
            ConfirmAction::CloseTabs(ask),
        ));
    }

    fn reconnect(&mut self, index: usize) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let profile = tab.profile.clone();
        let id = tab.info.id.clone();
        let encoding = edgeterm_core::session::encoding::terminal_encoding(&profile);
        tab.encoding = encoding;
        self.service.clear_closed(&id);
        let raw = self.host.register(&id);
        if !tab.is_file_session() {
            if let Some(runtime) = &mut tab.runtime {
                let (cols, rows) = runtime.terminal().size();
                runtime.input_mut().reconnect(
                    self.service.clone(),
                    raw,
                    encoding,
                    egui_xterm::TerminalSize::new(cols, rows),
                );
                write_terminal_notice(runtime, CURSOR_SHOW);
            } else {
                let input =
                    terminal::SessionInput::new(id.clone(), self.service.clone(), raw, encoding);
                tab.runtime = Some(make_runtime(input, &self.settings));
            }
        }
        tab.state = "connecting".into();
        tab.message = None;
        self.refocus_terminal = true;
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

    fn disconnect(&mut self, index: usize) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        if tab.state != "connected" {
            return;
        }
        let id = tab.info.id.clone();
        let failure = self
            .service
            .close_session(&id, false)
            .err()
            .map(|error| error.to_string());
        tab.state = "closed".into();
        tab.message = Some(failure.unwrap_or_else(|| "Disconnected".into()));
        if let Some(runtime) = &mut tab.runtime {
            runtime.input_mut().abandon_xmodem();
            write_terminal_notice(runtime, SESSION_CLOSED_NOTICE);
            write_terminal_notice(runtime, CURSOR_HIDE);
        }
        reset_suggestions(tab);
        if self
            .paste_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.session_id == id)
        {
            self.paste_prompt = None;
        }
        self.refocus_terminal = true;
    }

    fn process_events(&mut self, ctx: &egui::Context) {
        loop {
            match self.rx.try_recv() {
                Ok(UiEvent::SessionState { id, state, message }) => {
                    let mut locked = false;
                    if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.info.id == id) {
                        tab.state = state.clone();
                        tab.message = message.clone();
                        if matches!(state.as_str(), "closed" | "error") {
                            locked = true;
                            reset_suggestions(tab);
                            if let Some(runtime) = &mut tab.runtime {
                                runtime.input_mut().abandon_xmodem();
                                if state == "closed" {
                                    write_terminal_notice(runtime, SESSION_CLOSED_NOTICE);
                                } else if let Some(message) = &message {
                                    write_terminal_notice(
                                        runtime,
                                        &connection_failed_notice(message),
                                    );
                                }
                                write_terminal_notice(runtime, CURSOR_HIDE);
                            }
                        }
                    }
                    if locked
                        && self
                            .paste_prompt
                            .as_ref()
                            .is_some_and(|prompt| prompt.session_id == id)
                    {
                        self.paste_prompt = None;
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
                Ok(UiEvent::SenderDone { token }) => {
                    if token == self.sender_send_token {
                        self.sender_running = false;
                        self.sender_stop = None;
                    }
                    ctx.request_repaint();
                }
                Ok(UiEvent::ScheduleState {
                    token,
                    sent,
                    next_at,
                    done,
                }) => {
                    if self
                        .sender_schedule
                        .as_ref()
                        .is_some_and(|schedule| schedule.token == token)
                    {
                        if done {
                            self.sender_schedule = None;
                            self.sender_schedule_stop = None;
                        } else if let Some(schedule) = self.sender_schedule.as_mut() {
                            schedule.sent = sent;
                            schedule.next_at = next_at;
                        }
                    }
                    ctx.request_repaint();
                }
                Ok(UiEvent::Error(message)) => self.error = Some(message),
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
                        reset_suggestions(tab);
                        if let Some(runtime) = &mut tab.runtime {
                            runtime.input_mut().abandon_xmodem();
                            write_terminal_notice(runtime, &connection_failed_notice(&error));
                            write_terminal_notice(runtime, CURSOR_HIDE);
                        }
                    }
                    if self
                        .paste_prompt
                        .as_ref()
                        .is_some_and(|prompt| prompt.session_id == session_id)
                    {
                        self.paste_prompt = None;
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

    fn export_settings(&mut self) {
        let now = chrono::Utc::now();
        let Some(path) = rfd::FileDialog::new()
            .add_filter("EdgeTerm data", &["edgeterm"])
            .set_file_name(format!(
                "EdgeTerm-Settings-{}.edgeterm",
                now.format("%Y%m%d")
            ))
            .save_file()
        else {
            return;
        };
        let path = if path.extension().is_some_and(|e| e == "edgeterm") {
            path
        } else {
            path.with_extension("edgeterm")
        };
        let data = edgeterm_core::model::AppData {
            app: edgeterm_core::model::APP_DATA_APP.to_string(),
            format: edgeterm_core::model::APP_DATA_FORMAT,
            exported_at: Some(now.to_rfc3339()),
            settings: Some(self.settings.export_json()),
            profiles: Vec::new(),
            groups: Vec::new(),
            sender_commands: Vec::new(),
        };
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
            self.notice = Some(format!("Settings exported to {}", path.display()));
        }
    }

    fn import_settings(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("EdgeTerm data", &["edgeterm"])
            .pick_file()
        else {
            return;
        };
        match edgeterm_core::data::read_app_data(path.display().to_string()) {
            Ok(data) => {
                let settings = data
                    .settings
                    .filter(|value| value.as_object().is_some_and(|object| !object.is_empty()));
                let Some(settings) = settings else {
                    self.error = Some("This file contains no settings.".into());
                    return;
                };
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                self.confirm = Some((
                    ConfirmDialog {
                        title: "Import Settings".into(),
                        message: format!(
                            "Import settings from “{name}”?\n\nSettings in the file replace the current ones; saved sessions are not affected."
                        ),
                        confirm: "Import".into(),
                        dangerous: false,
                    },
                    ConfirmAction::ImportSettings(settings),
                ));
            }
            Err(error) => self.error = Some(error.to_string()),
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

    fn sender_target_ids(&self, target: SenderTarget) -> Vec<String> {
        if target == SenderTarget::All {
            return self
                .tabs
                .iter()
                .filter(|tab| !tab.is_file_session())
                .map(|tab| tab.info.id.clone())
                .collect();
        }
        self.active_tab()
            .filter(|tab| !tab.is_file_session())
            .map(|tab| vec![tab.info.id.clone()])
            .unwrap_or_default()
    }

    fn send_command_to_targets(&mut self, text: &str, ending: LineEnding, target: SenderTarget) {
        if self.sender_running {
            return;
        }
        let ids = self.sender_target_ids(target);
        let units = sender_ui::build_units(text, ending);
        if ids.is_empty() || units.is_empty() {
            return;
        }
        self.sender_send_token = self.sender_send_token.wrapping_add(1);
        let token = self.sender_send_token;
        let stop = Arc::new(AtomicBool::new(false));
        self.sender_stop = Some(stop.clone());
        self.sender_running = true;
        let service = self.service.clone();
        let tx = self.tx.clone();
        self.runtime.spawn(async move {
            for unit in units {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                for id in &ids {
                    let _ = service.write_text(id, &unit);
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            let _ = tx.send(UiEvent::SenderDone { token });
        });
    }

    fn stop_sender_send(&mut self) {
        if let Some(stop) = &self.sender_stop {
            stop.store(true, Ordering::Relaxed);
        }
    }

    fn update_live_targets(&self) {
        let mut targets = self.sender_live_targets.lock();
        *targets = self
            .tabs
            .iter()
            .filter(|tab| !tab.is_file_session())
            .map(|tab| (tab.info.id.clone(), tab.state == "connected"))
            .collect();
    }

    fn start_repeat(&mut self, text: String, ending: LineEnding, target: SenderTarget) {
        let every = self.settings.sender_repeat_every.clamp(1, 86_400);
        let times = self.settings.sender_repeat_times.min(100_000);
        self.settings.sender_repeat_every = every;
        self.settings.sender_repeat_times = times;
        let units = sender_ui::build_units(&text, ending);
        if units.is_empty() {
            self.error = Some("Enter a command before repeating it".into());
            return;
        }
        let pinned = if target == SenderTarget::Current {
            self.sender_target_ids(SenderTarget::Current)
                .into_iter()
                .next()
        } else {
            None
        };
        if target == SenderTarget::Current && pinned.is_none() {
            self.error = Some("No session selected".into());
            return;
        }
        self.stop_schedule();
        self.sender_send_token = self.sender_send_token.wrapping_add(1);
        let token = self.sender_send_token;
        let stop = Arc::new(AtomicBool::new(false));
        self.sender_schedule_stop = Some(stop.clone());
        self.sender_schedule = Some(ScheduleUi {
            token,
            text: text.clone(),
            ending,
            target,
            every,
            times,
            sent: 0,
            next_at: None,
        });
        self.sender_repeat_open = true;
        let live = self.sender_live_targets.clone();
        let service = self.service.clone();
        let tx = self.tx.clone();
        self.runtime.spawn(async move {
            let mut sent = 0_u32;
            loop {
                if stop.load(Ordering::Relaxed) {
                    let _ = tx.send(UiEvent::ScheduleState {
                        token,
                        sent,
                        next_at: None,
                        done: true,
                    });
                    return;
                }
                let (ids, gone) = {
                    let targets = live.lock();
                    match target {
                        SenderTarget::All => (
                            targets
                                .iter()
                                .filter_map(|(id, connected)| connected.then(|| id.clone()))
                                .collect::<Vec<_>>(),
                            false,
                        ),
                        SenderTarget::Current => match pinned.as_deref() {
                            None => (Vec::new(), true),
                            Some(id) => match targets.get(id) {
                                None => (Vec::new(), true),
                                Some(true) => (vec![id.to_string()], false),
                                Some(false) => (Vec::new(), false),
                            },
                        },
                    }
                };
                if gone {
                    let _ = tx.send(UiEvent::ScheduleState {
                        token,
                        sent,
                        next_at: None,
                        done: true,
                    });
                    return;
                }
                let _ = tx.send(UiEvent::ScheduleState {
                    token,
                    sent,
                    next_at: None,
                    done: false,
                });
                for unit in &units {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    for id in &ids {
                        let _ = service.write_text(id, unit);
                    }
                }
                sent += 1;
                if times > 0 && sent >= times {
                    let _ = tx.send(UiEvent::ScheduleState {
                        token,
                        sent,
                        next_at: None,
                        done: true,
                    });
                    return;
                }
                let next_at = Instant::now() + Duration::from_secs(every as u64);
                let _ = tx.send(UiEvent::ScheduleState {
                    token,
                    sent,
                    next_at: Some(next_at),
                    done: false,
                });
                loop {
                    if stop.load(Ordering::Relaxed) {
                        let _ = tx.send(UiEvent::ScheduleState {
                            token,
                            sent,
                            next_at: None,
                            done: true,
                        });
                        return;
                    }
                    if Instant::now() >= next_at {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        });
    }

    fn stop_schedule(&mut self) {
        if let Some(stop) = self.sender_schedule_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.sender_schedule = None;
    }

    fn reveal_cwd_active(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        if tab.is_file_session() {
            return;
        }
        let key = FilerKey {
            session_id: tab.info.id.clone(),
            kind: if tab.supports_remote() && tab.state == "connected" {
                FilerKind::Remote
            } else {
                FilerKind::Local
            },
        };
        self.file_action(ctx, key, FileAction::RevealCwd);
    }

    fn select_all_terminal(&mut self) {
        if let Some(tab) = self.active_tab_mut()
            && let Some(runtime) = &mut tab.runtime
        {
            let (cols, rows) = runtime.terminal().size();
            if cols > 0 && rows > 0 {
                runtime
                    .terminal_mut()
                    .selection_start(0, 0, SelectionKind::Stream);
                runtime
                    .terminal_mut()
                    .selection_update(rows.saturating_sub(1) as usize, cols as usize);
                runtime.terminal_mut().selection_finish();
            }
        }
    }

    fn clear_terminal(&mut self) {
        if let Some(tab) = self.active_tab_mut()
            && let Some(runtime) = &mut tab.runtime
        {
            runtime.terminal_mut().advance(b"\x1b[3J\x1b[2J\x1b[H");
        }
    }

    fn find_next(&mut self) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if tab.is_file_session() {
            return;
        }
        let Some(runtime) = &mut tab.runtime else {
            return;
        };
        if runtime.search_bar_mut().open {
            runtime.terminal_mut().next_search_match();
        } else {
            runtime.open_search();
        }
    }

    fn copy_selection(&self, ctx: &egui::Context) {
        if let Some(text) = self
            .active_tab()
            .and_then(|tab| tab.runtime.as_ref())
            .and_then(|runtime| runtime.terminal().selection_text())
        {
            ctx.copy_text(text);
        }
    }

    fn modal_open(&self) -> bool {
        self.profile_dialog.is_some()
            || self.auth_dialog.is_some()
            || self.confirm.is_some()
            || self.host_key.is_some()
            || self.ssh_import_dialog.is_some()
            || self.paste_prompt.is_some()
            || self.group_dialog.is_some()
            || self.settings_draft.is_some()
            || self.show_shortcuts
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.active.and_then(|index| self.tabs.get(index))
    }

    fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.active.and_then(|index| self.tabs.get_mut(index))
    }

    fn active_terminal_can_transfer(&self) -> bool {
        self.active_tab().is_some_and(|tab| {
            !tab.is_file_session() && tab.state == "connected" && tab.runtime.is_some()
        })
    }

    fn active_has_xmodem_transfer(&mut self) -> bool {
        self.active_tab_mut()
            .and_then(|tab| tab.runtime.as_mut())
            .is_some_and(|runtime| runtime.input_mut().has_xmodem_transfer())
    }

    fn start_xmodem_send(&mut self, block_size: XmodemBlockSize) {
        if !self.active_terminal_can_transfer() {
            return;
        }
        let Some(path) = rfd::FileDialog::new().pick_file() else {
            return;
        };
        let path_string = path.to_string_lossy().to_string();
        self.service.grant_picked_path(&path_string, false);
        if let Err(error) = self.service.prepare_upload(&path_string) {
            self.error = Some(error.to_string());
            return;
        }
        let result = self
            .active_tab_mut()
            .and_then(|tab| tab.runtime.as_mut())
            .map(|runtime| runtime.input_mut().start_xmodem_send(path, block_size))
            .unwrap_or_else(|| Err("This session has no terminal.".into()));
        if let Err(error) = result {
            self.error = Some(error);
        }
    }

    fn start_xmodem_receive(&mut self) {
        if !self.active_terminal_can_transfer() {
            return;
        }
        let Some(path) = rfd::FileDialog::new().save_file() else {
            return;
        };
        let path_string = path.to_string_lossy().to_string();
        self.service.grant_picked_path(&path_string, true);
        if let Err(error) = self.service.prepare_download(&path_string) {
            self.error = Some(error.to_string());
            return;
        }
        let result = self
            .active_tab_mut()
            .and_then(|tab| tab.runtime.as_mut())
            .map(|runtime| runtime.input_mut().start_xmodem_receive(path))
            .unwrap_or_else(|| Err("This session has no terminal.".into()));
        if let Err(error) = result {
            self.error = Some(error);
        }
    }

    fn cancel_xmodem(&mut self) {
        if let Some(runtime) = self.active_tab_mut().and_then(|tab| tab.runtime.as_mut()) {
            runtime.input_mut().cancel_xmodem();
        }
    }

    fn sync_window_state(&mut self, ctx: &egui::Context) {
        let (maximized, inner_rect, outer_rect) = ctx.input(|input| {
            let viewport = input.viewport();
            (viewport.maximized, viewport.inner_rect, viewport.outer_rect)
        });
        let mut changed = false;
        if let Some(maximized) = maximized
            && self.settings.window_maximized != maximized
        {
            self.settings.window_maximized = maximized;
            changed = true;
        }
        if !self.settings.window_maximized {
            if let Some(inner) = inner_rect
                && inner.width() >= 300.0
                && inner.height() >= 200.0
            {
                let width = inner.width().round();
                let height = inner.height().round();
                if self.settings.window_width != Some(width) {
                    self.settings.window_width = Some(width);
                    changed = true;
                }
                if self.settings.window_height != Some(height) {
                    self.settings.window_height = Some(height);
                    changed = true;
                }
            }
            if let Some(outer) = outer_rect {
                let x = outer.min.x.round();
                let y = outer.min.y.round();
                if x.is_finite() && y.is_finite() {
                    if self.settings.window_x != Some(x) {
                        self.settings.window_x = Some(x);
                        changed = true;
                    }
                    if self.settings.window_y != Some(y) {
                        self.settings.window_y = Some(y);
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.window_state_dirty = true;
        }
        if self.window_state_dirty {
            if self.last_window_save.elapsed() >= Duration::from_millis(400) {
                if let Err(error) = self.settings.save() {
                    self.error = Some(format!("Could not save window state: {error}"));
                }
                self.window_state_dirty = false;
                self.last_window_save = Instant::now();
            } else {
                ctx.request_repaint_after(Duration::from_millis(450));
            }
        }
        let title = match self.active_tab() {
            Some(tab) => match tab.terminal_title.as_deref() {
                Some(title) => format!("{title} — EdgeTerm"),
                None => format!("{} — EdgeTerm", tab.info.name),
            },
            None => "EdgeTerm".to_string(),
        };
        if title != self.last_window_title {
            self.last_window_title = title.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }

    fn save_settings(&mut self, ctx: &egui::Context) {
        i18n::set_language(self.settings.language());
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

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.modal_open() {
            return;
        }
        let terminal_focused = self.active_tab().is_some_and(|tab| tab.terminal_focused);
        if ctx.egui_wants_keyboard_input() && !terminal_focused {
            return;
        }
        let bindings = self.settings.shortcut_bindings();
        let mut commands = Vec::new();
        let mut tab_digit = None;
        ctx.input(|input| {
            for event in &input.events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } = event
                {
                    if let Some(command) = shortcuts::match_shortcut(&bindings, *key, *modifiers) {
                        commands.push(command);
                    } else if let Some(index) = shortcuts::tab_number_shortcut(*key, *modifiers) {
                        tab_digit = Some(index);
                    }
                }
            }
        });
        if let Some(index) = tab_digit
            && index < self.tabs.len()
        {
            self.bind_tab_to_focused_pane(index);
        }
        for command in commands {
            match command {
                ShortcutCommand::NewSession => self.new_profile(SessionKind::Ssh),
                ShortcutCommand::CloseSession => {
                    if let Some(id) = self.active_tab().map(|tab| tab.info.id.clone()) {
                        self.request_close_tabs(vec![id]);
                    }
                }
                ShortcutCommand::PrevTab => self.activate_relative_tab(-1),
                ShortcutCommand::NextTab => self.activate_relative_tab(1),
                ShortcutCommand::Find => {
                    if let Some(tab) = self.active_tab_mut()
                        && !tab.is_file_session()
                        && let Some(runtime) = &mut tab.runtime
                    {
                        if runtime.search_bar_mut().open {
                            runtime.close_search();
                        } else {
                            runtime.open_search();
                        }
                    }
                }
                ShortcutCommand::FindNext => self.find_next(),
                ShortcutCommand::Clear => self.clear_terminal(),
                ShortcutCommand::RevealCwd => self.reveal_cwd_active(ctx),
                ShortcutCommand::Copy => self.copy_selection(ctx),
                ShortcutCommand::Paste => {
                    if let Some(tab) = self.active_tab_mut()
                        && let Some(runtime) = &mut tab.runtime
                    {
                        runtime.request_clipboard_paste(ctx);
                    }
                }
                ShortcutCommand::SelectAll => self.select_all_terminal(),
                ShortcutCommand::PanelSessions => {
                    self.settings.show_sessions = !self.settings.show_sessions;
                    self.save_settings(ctx);
                }
                ShortcutCommand::PanelFiler => {
                    self.settings.show_filer = !self.settings.show_filer;
                    self.save_settings(ctx);
                }
                ShortcutCommand::PanelSender => {
                    self.settings.show_sender = !self.settings.show_sender;
                    self.save_settings(ctx);
                }
                ShortcutCommand::SplitRight => self.split_session(SplitDirection::Right),
                ShortcutCommand::SplitDown => self.split_session(SplitDirection::Down),
                ShortcutCommand::PrevPane | ShortcutCommand::NextPane => self.focus_other_pane(),
            }
        }
    }

    fn shortcut_accel(&self, command: ShortcutCommand) -> String {
        let bindings = self.settings.shortcut_bindings();
        let binding = bindings.get(&command).cloned().flatten();
        let label = shortcuts::chord_label(&binding);
        if label.is_empty() {
            String::new()
        } else {
            format!("\t{label}")
        }
    }
}

impl eframe::App for EdgeApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        self.process_events(ctx);
        self.update_live_targets();
        self.sync_window_state(ctx);
        if self.last_saved_settings.elapsed().as_secs() > 2 {
            self.last_saved_settings = Instant::now();
        }
        self.handle_shortcuts(ctx);
        self.ensure_background_texture(ctx);
        let palette = theme::palette(self.settings.theme);
        self.draw_menu(ui, ctx);
        egui::Panel::bottom("status-bar")
            .exact_size(23.0)
            .frame(
                egui::Frame::NONE
                    .fill(palette.app)
                    .inner_margin(egui::Margin::symmetric(10, 0)),
            )
            .show(ui, |ui| self.draw_status_bar(ui, palette));
        let body_rect = ui.available_rect_before_wrap();
        self.body_rect = body_rect;
        self.dock_rects.clear();
        self.dock_slot_rects.clear();
        let background_active = self.background_active();
        if background_active {
            self.paint_background(ctx, body_rect);
        }
        let panel_fill = if background_active {
            with_alpha(palette.app, 228)
        } else {
            palette.app
        };
        if !self.dock_panels(PanelDock::Bottom).is_empty() {
            if self.bottom_sender_compact() {
                egui::Panel::bottom("dock-bottom")
                    .exact_size(42.0)
                    .resizable(false)
                    .frame(egui::Frame::NONE.fill(panel_fill))
                    .show(ui, |ui| self.draw_dock(ui, PanelDock::Bottom));
            } else {
                egui::Panel::bottom("dock-bottom")
                    .default_size(160.0)
                    .min_size(80.0)
                    .max_size(600.0)
                    .resizable(true)
                    .frame(egui::Frame::NONE.fill(panel_fill))
                    .show(ui, |ui| self.draw_dock(ui, PanelDock::Bottom));
            }
        }
        if !self.transfers.progress.is_empty() {
            egui::Panel::bottom("transfer-panel")
                .default_size(72.0)
                .resizable(false)
                .frame(egui::Frame::NONE.fill(if background_active {
                    with_alpha(palette.panel_alt, 228)
                } else {
                    palette.panel_alt
                }))
                .show(ui, |ui| self.draw_transfers(ui));
        }
        if !self.dock_panels(PanelDock::Left).is_empty() {
            egui::Panel::left("dock-left")
                .default_size(236.0)
                .min_size(150.0)
                .max_size(720.0)
                .resizable(true)
                .frame(egui::Frame::NONE.fill(panel_fill))
                .show(ui, |ui| self.draw_dock(ui, PanelDock::Left));
        }
        if !self.dock_panels(PanelDock::Right).is_empty() {
            egui::Panel::right("dock-right")
                .default_size(286.0)
                .min_size(150.0)
                .max_size(720.0)
                .resizable(true)
                .frame(egui::Frame::NONE.fill(panel_fill))
                .show(ui, |ui| self.draw_dock(ui, PanelDock::Right));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(if background_active {
                Color32::TRANSPARENT
            } else {
                palette.terminal
            }))
            .show(ui, |ui| self.draw_workspace(ui));
        self.update_panel_drag(ctx);
        self.draw_dialogs(ctx);
        if let Some(error) = self.error.clone() {
            egui::Window::new("Error")
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.label(error);
                    if ui.button(i18n::tr("Dismiss")).clicked() {
                        self.error = None;
                    }
                });
        }
        if let Some(notice) = self.notice.clone() {
            egui::Area::new(egui::Id::unique(egui::IdSalt::new("notice")))
                .anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -40.0])
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.horizontal_top(|ui| {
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
        let palette = theme::palette(self.settings.theme);
        egui::Panel::top("menu")
            .exact_size(28.0)
            .frame(
                egui::Frame::NONE
                    .fill(palette.app)
                    .stroke(egui::Stroke::new(1.0, palette.border))
                    .inner_margin(egui::Margin::symmetric(6, 0)),
            )
            .show(ui, |ui| {
                ui.style_mut().spacing.button_padding = egui::vec2(8.0, 2.0);
                ui.horizontal_top(|ui| {
                    ui.add_space(2.0);
                    theme::icon(ui, icons::TERMINAL);
                    ui.add_space(4.0);
                    egui::MenuBar::new().ui(ui, |ui| {
                        ui.menu_button(i18n::tr("Session"), |ui| {
                            if ui
                                .button(format!("{}{}", i18n::tr("New Session…"), self.shortcut_accel(ShortcutCommand::NewSession)))
                                .clicked()
                            {
                                self.new_profile(SessionKind::Ssh);
                                ui.close();
                            }
                            ui.separator();
                            if ui
                                .button(format!("{}{}", i18n::tr("Previous Session"), self.shortcut_accel(ShortcutCommand::PrevTab)))
                                .clicked()
                            {
                                self.activate_relative_tab(-1);
                                ui.close();
                            }
                            if ui
                                .button(format!("{}{}", i18n::tr("Next Session"), self.shortcut_accel(ShortcutCommand::NextTab)))
                                .clicked()
                            {
                                self.activate_relative_tab(1);
                                ui.close();
                            }
                            ui.separator();
                            let reconnect = self.active_tab().is_some_and(|tab| {
                                matches!(tab.state.as_str(), "closed" | "error")
                            });
                            if ui
                                .add_enabled(
                                    self.active.is_some(),
                                    egui::Button::new(if reconnect {
                                        i18n::tr("Reconnect Session")
                                    } else {
                                        i18n::tr("Disconnect Session")
                                    }),
                                )
                                .clicked()
                            {
                                if let Some(index) = self.active {
                                    if reconnect {
                                        self.reconnect(index);
                                    } else {
                                        self.disconnect(index);
                                    }
                                }
                                ui.close();
                            }
                            if ui
                                .add_enabled(
                                    self.active.is_some(),
                                    egui::Button::new(format!("{}{}", i18n::tr("Close Session"), self.shortcut_accel(ShortcutCommand::CloseSession))),
                                )
                                .clicked()
                            {
                                if let Some(index) = self.active {
                                    self.close_tab(index, false);
                                }
                                ui.close();
                            }
                            ui.menu_button(i18n::tr("File Transfer"), |ui| {
                                let ready = self.active_terminal_can_transfer();
                                let transferring = self.active_has_xmodem_transfer();
                                if ui
                                    .add_enabled(
                                        ready && !transferring,
                                        egui::Button::new(i18n::tr("Send via XMODEM…")),
                                    )
                                    .clicked()
                                {
                                    self.start_xmodem_send(XmodemBlockSize::Xmodem128);
                                    ui.close();
                                }
                                if ui
                                    .add_enabled(
                                        ready && !transferring,
                                        egui::Button::new(i18n::tr("Send with 1K Blocks…")),
                                    )
                                    .clicked()
                                {
                                    self.start_xmodem_send(XmodemBlockSize::Xmodem1K);
                                    ui.close();
                                }
                                if ui
                                    .add_enabled(
                                        ready && !transferring,
                                        egui::Button::new(i18n::tr("Receive via XMODEM…")),
                                    )
                                    .clicked()
                                {
                                    self.start_xmodem_receive();
                                    ui.close();
                                }
                                if ui
                                    .add_enabled(
                                        transferring,
                                        egui::Button::new(i18n::tr("Cancel Transfer")),
                                    )
                                    .clicked()
                                {
                                    self.cancel_xmodem();
                                    ui.close();
                                }
                            });
                            ui.separator();
                            ui.menu_button(i18n::tr("Timestamp & Line"), |ui| {
                                for mode in [
                                    GutterMode::Both,
                                    GutterMode::Line,
                                    GutterMode::Time,
                                    GutterMode::Off,
                                ] {
                                    if ui
                                        .radio(self.settings.gutter_mode == mode, mode.label())
                                        .clicked()
                                    {
                                        self.settings.gutter_mode = mode;
                                        self.save_settings(ctx);
                                        ui.close();
                                    }
                                }
                            });
                            ui.separator();
                            if ui.button(i18n::tr("Export Sessions…")).clicked() {
                                self.export_sessions();
                                ui.close();
                            }
                            if ui.button(i18n::tr("Import Sessions…")).clicked() {
                                self.import_sessions();
                                ui.close();
                            }
                            if ui.button(i18n::tr("Import OpenSSH Config…")).clicked() {
                                self.import_ssh_config();
                                ui.close();
                            }
                        });
                        ui.menu_button(i18n::tr("Edit"), |ui| {
                            if ui
                                .button(format!("{}{}", i18n::tr("Copy"), self.shortcut_accel(ShortcutCommand::Copy)))
                                .clicked()
                            {
                                self.copy_selection(ctx);
                                ui.close();
                            }
                            if ui
                                .button(format!("{}{}", i18n::tr("Paste"), self.shortcut_accel(ShortcutCommand::Paste)))
                                .clicked()
                            {
                                if let Some(tab) = self.active_tab_mut()
                                    && let Some(runtime) = &mut tab.runtime
                                {
                                    runtime.request_clipboard_paste(ctx);
                                }
                                ui.close();
                            }
                            if ui
                                .button(format!("{}{}", i18n::tr("Select All"), self.shortcut_accel(ShortcutCommand::SelectAll)))
                                .clicked()
                            {
                                self.select_all_terminal();
                                ui.close();
                            }
                            ui.separator();
                            if ui
                                .checkbox(&mut self.settings.copy_on_select, i18n::tr("Copy on Select"))
                                .changed()
                            {
                                self.save_settings(ctx);
                            }
                            if ui
                                .checkbox(
                                    &mut self.settings.paste_warning,
                                    "Warn Before Multi-line Paste",
                                )
                                .changed()
                            {
                                self.save_settings(ctx);
                            }
                            if !cfg!(target_os = "macos") {
                                ui.menu_button(i18n::tr("Right Click"), |ui| {
                                    if ui
                                        .radio(
                                            self.settings.right_click_action
                                                == RightClickAction::Menu,
                                            "Show Menu",
                                        )
                                        .clicked()
                                    {
                                        self.settings.right_click_action =
                                            RightClickAction::Menu;
                                        self.save_settings(ctx);
                                        ui.close();
                                    }
                                    let copy_paste_label = if self.settings.copy_on_select {
                                        "Paste"
                                    } else {
                                        "Copy or Paste"
                                    };
                                    if ui
                                        .radio(
                                            self.settings.right_click_action
                                                == RightClickAction::CopyPaste,
                                            copy_paste_label,
                                        )
                                        .clicked()
                                    {
                                        self.settings.right_click_action =
                                            RightClickAction::CopyPaste;
                                        self.save_settings(ctx);
                                        ui.close();
                                    }
                                });
                            }
                            ui.menu_button(i18n::tr("Programs Can Set Clipboard"), |ui| {
                                for mode in ProgramClipboardMode::ALL {
                                    if ui
                                        .radio(self.settings.program_clipboard == mode, mode.label())
                                        .clicked()
                                    {
                                        self.settings.program_clipboard = mode;
                                        self.save_settings(ctx);
                                        ui.close();
                                    }
                                }
                            });
                            ui.separator();
                            if ui
                                .button(format!("{}{}", i18n::tr("Clear Buffer"), self.shortcut_accel(ShortcutCommand::Clear)))
                                .clicked()
                            {
                                self.clear_terminal();
                                ui.close();
                            }
                            ui.separator();
                            if ui
                                .checkbox(
                                    &mut self.settings.suggestions_enabled,
                                    "Command Suggestions",
                                )
                                .changed()
                            {
                                self.save_settings(ctx);
                            }
                            if ui.button(i18n::tr("Clear Command History…")).clicked() {
                                self.confirm = Some((
                                    ConfirmDialog {
                                        title: "Clear Command History".into(),
                                        message: "Delete the recorded command history used for inline suggestions?".into(),
                                        confirm: "Clear".into(),
                                        dangerous: true,
                                    },
                                    ConfirmAction::ClearCommandHistory,
                                ));
                                ui.close();
                            }
                        });
                        ui.menu_button(i18n::tr("Search"), |ui| {
                            if ui
                                .button(format!("{}{}", i18n::tr("Find…"), self.shortcut_accel(ShortcutCommand::Find)))
                                .clicked()
                            {
                                if let Some(tab) = self.active_tab_mut()
                                    && !tab.is_file_session()
                                    && let Some(runtime) = &mut tab.runtime
                                {
                                    runtime.open_search();
                                }
                                ui.close();
                            }
                            if ui
                                .button(format!("{}{}", i18n::tr("Find Next"), self.shortcut_accel(ShortcutCommand::FindNext)))
                                .clicked()
                            {
                                self.find_next();
                                ui.close();
                            }
                        });
                        ui.menu_button(i18n::tr("View"), |ui| {
                            let sessions_label = format!(
                                "Sessions{}",
                                self.shortcut_accel(ShortcutCommand::PanelSessions)
                            );
                            if ui
                                .checkbox(&mut self.settings.show_sessions, sessions_label)
                                .changed()
                            {
                                self.save_settings(ctx);
                            }
                            let filer_label = format!("{}{}", i18n::tr("Filer"), self.shortcut_accel(ShortcutCommand::PanelFiler));
                            if ui
                                .checkbox(&mut self.settings.show_filer, filer_label)
                                .changed()
                            {
                                self.save_settings(ctx);
                            }
                            let sender_label = format!("{}{}", i18n::tr("Sender"), self.shortcut_accel(ShortcutCommand::PanelSender));
                            if ui
                                .checkbox(&mut self.settings.show_sender, sender_label)
                                .changed()
                            {
                                self.save_settings(ctx);
                            }
                            ui.separator();
                            if ui
                                .button(format!("{}{}", i18n::tr("Split Right"), self.shortcut_accel(ShortcutCommand::SplitRight)))
                                .clicked()
                            {
                                self.split_session(SplitDirection::Right);
                                ui.close();
                            }
                            if ui
                                .button(format!("{}{}", i18n::tr("Split Down"), self.shortcut_accel(ShortcutCommand::SplitDown)))
                                .clicked()
                            {
                                self.split_session(SplitDirection::Down);
                                ui.close();
                            }
                            if ui
                                .add_enabled(
                                    self.split.is_some(),
                                    egui::Button::new(format!("{}{}", i18n::tr("Next Pane"), self.shortcut_accel(ShortcutCommand::NextPane))),
                                )
                                .clicked()
                            {
                                self.focus_other_pane();
                                ui.close();
                            }
                            if ui
                                .add_enabled(
                                    self.split.is_some(),
                                    egui::Button::new(format!("{}{}", i18n::tr("Previous Pane"), self.shortcut_accel(ShortcutCommand::PrevPane))),
                                )
                                .clicked()
                            {
                                self.focus_other_pane();
                                ui.close();
                            }
                            ui.separator();
                            ui.menu_button(i18n::tr("Panel Layout"), |ui| {
                                for (index, panel) in PanelName::ALL.into_iter().enumerate() {
                                    if index > 0 {
                                        ui.separator();
                                    }
                                    let current = self.settings.panel_docks.dock_of(panel);
                                    for dock in PanelDock::ALL {
                                        let label =
                                            format!("{} on {}", panel.label(), dock.label());
                                        if ui.radio(current == dock, label).clicked() {
                                            self.settings.panel_docks.move_panel(
                                                panel,
                                                dock,
                                                None,
                                            );
                                            self.set_panel_visible(panel, true);
                                            self.save_settings(ctx);
                                            ui.close();
                                        }
                                    }
                                }
                                ui.separator();
                                if ui.button(i18n::tr("Reset Panel Layout")).clicked() {
                                    self.settings.panel_docks = PanelDocks::default();
                                    self.save_settings(ctx);
                                    ui.close();
                                }
                            });
                            ui.separator();
                            let can_reveal =
                                self.active_tab().is_some_and(|tab| !tab.is_file_session());
                            if ui
                                .add_enabled(
                                    can_reveal,
                                    egui::Button::new(format!("{}{}", i18n::tr("Reveal Working Directory in Filer"), self.shortcut_accel(ShortcutCommand::RevealCwd))),
                                )
                                .clicked()
                            {
                                self.reveal_cwd_active(ctx);
                                ui.close();
                            }
                            ui.separator();
                            ui.menu_button(i18n::tr("Theme"), |ui| {
                                for theme in ThemeMode::ALL {
                                    if ui
                                        .radio(self.settings.theme == theme, theme.label())
                                        .clicked()
                                    {
                                        self.settings.theme = theme;
                                        self.save_settings(ctx);
                                    }
                                }
                            });
                            ui.menu_button(i18n::tr("Language"), |ui| {
                                for language in UiLanguage::ALL {
                                    if ui
                                        .radio(self.settings.language() == language, language.label())
                                        .clicked()
                                    {
                                        self.settings.ui_language = language.code().to_string();
                                        i18n::set_language(language);
                                        self.save_settings(ctx);
                                        ui.close();
                                    }
                                }
                            });
                            ui.separator();
                            if ui
                                .checkbox(
                                    &mut self.settings.quit_confirm,
                                    "Confirm Before Quitting",
                                )
                                .changed()
                            {
                                self.save_settings(ctx);
                            }
                            if ui.button(i18n::tr("Display Settings…")).clicked() {
                                self.open_display_settings();
                                ui.close();
                            }
                        });
                        ui.menu_button(i18n::tr("Help"), |ui| {
                            if ui.button(i18n::tr("Check for Updates…")).clicked() {
                                let _ = opener::open(
                                    "https://github.com/o-i-i-o/EdgeTerm/releases/latest",
                                );
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(i18n::tr("Keyboard Shortcuts…")).clicked() {
                                self.shortcut_draft = Some(self.settings.shortcut_bindings());
                                self.shortcut_recording = None;
                                self.shortcut_notice = None;
                                self.show_shortcuts = true;
                                ui.close();
                            }
                            if ui.button(i18n::tr("Tutorial")).clicked() {
                                let _ = opener::open(
                                    "https://miskin-lee.github.io/EdgeTerm/tutorial.html",
                                );
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(i18n::tr("Export Settings…")).clicked() {
                                self.export_settings();
                                ui.close();
                            }
                            if ui.button(i18n::tr("Import Settings…")).clicked() {
                                self.import_settings();
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(i18n::tr("Restore Default Settings…")).clicked() {
                                self.confirm = Some((
                                    ConfirmDialog {
                                        title: "Restore Default Settings".into(),
                                        message: "Restore panel visibility and layout, timestamp and line display, theme, font sizes, scrollback, command suggestions, mouse copy / paste, compatibility mode, and the confirmation prompts to their defaults?".into(),
                                        confirm: "Restore".into(),
                                        dangerous: true,
                                    },
                                    ConfirmAction::ResetSettings,
                                ));
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(i18n::tr("About EdgeTerm")).clicked() {
                                self.notice = Some(format!(
                                    "EdgeTerm {} · Rust + egui",
                                    env!("CARGO_PKG_VERSION")
                                ));
                                ui.close();
                            }
                        });
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                        if ui.small_button("□").on_hover_text(i18n::tr("Panels")).clicked() {
                            self.settings.show_sessions = !self.settings.show_sessions;
                            self.settings.show_filer = !self.settings.show_filer;
                            self.save_settings(ctx);
                        }
                    });
                });
            });
    }

    fn paint_splitter(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        direction: SplitDirection,
        available: &egui::Rect,
    ) {
        let p = theme::palette(self.settings.theme);
        ui.painter().rect_filled(rect, 0.0, p.border);
        let response = ui.interact(
            rect,
            ui.scope_id().with("pane-splitter"),
            egui::Sense::drag(),
        );
        if response.dragged() {
            if let Some(split) = self.split.as_mut() {
                let pointer = ui.input(|input| input.pointer.interact_pos());
                if let Some(pointer) = pointer {
                    let ratio = match direction {
                        SplitDirection::Right => {
                            (pointer.x - available.left()) / available.width().max(1.0)
                        }
                        SplitDirection::Down => {
                            (pointer.y - available.top()) / available.height().max(1.0)
                        }
                    };
                    split.ratio = ratio.clamp(0.15, 0.85);
                }
            }
        }
        let _ = response;
    }

    fn activate_relative_tab(&mut self, direction: isize) {
        if self.tabs.is_empty() {
            return;
        }
        let current = self.active.unwrap_or(0) as isize;
        let len = self.tabs.len() as isize;
        let target = ((current + direction).rem_euclid(len)) as usize;
        self.bind_tab_to_focused_pane(target);
    }

    fn sync_active_to_pane(&mut self) {
        let Some(split) = self.split.clone() else {
            return;
        };
        let target = if split.focus_secondary {
            &split.secondary_tab
        } else {
            &split.primary_tab
        };
        match self.tabs.iter().position(|tab| tab.info.id == *target) {
            Some(index) => self.active = Some(index),
            None => self.split = None,
        }
    }

    fn bind_tab_to_focused_pane(&mut self, index: usize) {
        let Some(new_id) = self.tabs.get(index).map(|tab| tab.info.id.clone()) else {
            return;
        };
        let Some(split) = self.split.as_mut() else {
            self.active = Some(index);
            return;
        };
        let old_focused = if split.focus_secondary {
            split.secondary_tab.clone()
        } else {
            split.primary_tab.clone()
        };
        if split.focus_secondary {
            let other = split.primary_tab.clone();
            split.secondary_tab = new_id.clone();
            if other == new_id && old_focused != new_id {
                split.primary_tab = old_focused;
            }
        } else {
            let other = split.secondary_tab.clone();
            split.primary_tab = new_id.clone();
            if other == new_id && old_focused != new_id {
                split.secondary_tab = old_focused;
            }
        }
        self.active = Some(index);
        self.refocus_terminal = true;
    }

    fn split_session(&mut self, direction: SplitDirection) {
        if let Some(split) = self.split.as_mut() {
            split.direction = direction;
            return;
        }
        let Some(active) = self.active else {
            return;
        };
        let Some(primary_id) = self.tabs.get(active).map(|tab| tab.info.id.clone()) else {
            return;
        };
        let profile = self.tabs[active].profile.clone();
        self.open_profile(profile);
        let Some(new_index) = self.active else {
            return;
        };
        let Some(secondary_id) = self.tabs.get(new_index).map(|tab| tab.info.id.clone()) else {
            return;
        };
        self.split = Some(PaneSplit {
            direction,
            ratio: 0.5,
            primary_tab: primary_id,
            secondary_tab: secondary_id,
            focus_secondary: true,
        });
        self.refocus_terminal = true;
    }

    fn focus_other_pane(&mut self) {
        let Some(split) = self.split.as_mut() else {
            return;
        };
        split.focus_secondary = !split.focus_secondary;
        self.refocus_terminal = true;
        self.sync_active_to_pane();
    }

    fn panel_visible(&self, panel: PanelName) -> bool {
        match panel {
            PanelName::Sessions => self.settings.show_sessions,
            PanelName::Filer => self.settings.show_filer,
            PanelName::Sender => self.settings.show_sender,
        }
    }

    fn set_panel_visible(&mut self, panel: PanelName, visible: bool) {
        match panel {
            PanelName::Sessions => self.settings.show_sessions = visible,
            PanelName::Filer => self.settings.show_filer = visible,
            PanelName::Sender => self.settings.show_sender = visible,
        }
    }

    fn dock_panels(&self, dock: PanelDock) -> Vec<PanelName> {
        self.settings
            .panel_docks
            .panels(dock)
            .iter()
            .copied()
            .filter(|panel| self.panel_visible(*panel))
            .collect()
    }

    fn sender_can_compact(&self) -> bool {
        self.dock_panels(PanelDock::Bottom) == [PanelName::Sender]
    }

    fn bottom_sender_compact(&self) -> bool {
        self.sender_can_compact() && !self.sender_expanded
    }

    fn apply_panel_command(&mut self, command: PanelCommand) {
        match command {
            PanelCommand::Move {
                panel,
                dock,
                before,
            } => {
                self.settings.panel_docks.move_panel(panel, dock, before);
                self.set_panel_visible(panel, true);
            }
            PanelCommand::Hide(panel) => {
                self.set_panel_visible(panel, false);
            }
        }
    }

    fn draw_dock(&mut self, ui: &mut egui::Ui, dock: PanelDock) {
        let panels = self.dock_panels(dock);
        if panels.is_empty() {
            return;
        }
        let ctx = ui.ctx().clone();
        let palette = theme::palette(self.settings.theme);
        let rect = ui.available_rect_before_wrap();
        self.dock_rects.insert(dock, rect);
        let side = dock != PanelDock::Bottom;
        let compact_sender = dock == PanelDock::Bottom && self.bottom_sender_compact();
        let splitter = 4.0;
        let extent = if side { rect.height() } else { rect.width() };
        let usable = (extent - splitter * panels.len().saturating_sub(1) as f32).max(1.0);
        let min_slot = 72.0_f32.min(usable / panels.len().max(1) as f32);
        let weights: Vec<f32> = panels
            .iter()
            .map(|panel| {
                self.dock_weights
                    .get(panel)
                    .copied()
                    .unwrap_or(1.0)
                    .max(0.05)
            })
            .collect();
        let total_weight: f32 = weights.iter().sum::<f32>().max(0.01);
        let sizes = dock_slot_sizes(&weights, usable, min_slot);
        let mut commands = Vec::new();
        let mut splitter_updates = Vec::new();
        let mut cursor = if side { rect.top() } else { rect.left() };
        for (index, panel) in panels.iter().enumerate() {
            let size = sizes[index];
            let slot_rect = if side {
                egui::Rect::from_min_size(
                    egui::pos2(rect.left(), cursor),
                    egui::vec2(rect.width(), size),
                )
            } else {
                egui::Rect::from_min_size(
                    egui::pos2(cursor, rect.top()),
                    egui::vec2(size, rect.height()),
                )
            };
            self.dock_slot_rects.insert(*panel, slot_rect);
            let header_height: f32 = if compact_sender && *panel == PanelName::Sender {
                42.0
            } else {
                28.0
            };
            let header_rect = egui::Rect::from_min_size(
                slot_rect.min,
                egui::vec2(slot_rect.width(), header_height.min(slot_rect.height())),
            );
            let header = ui.interact(
                header_rect,
                egui::Id::unique(("panel-header", panel_key(*panel))),
                egui::Sense::click_and_drag(),
            );
            if header.drag_started() {
                self.panel_drag = Some(PanelDrag { panel: *panel });
            }
            if self.panel_drag.is_some() && ui.rect_contains_pointer(slot_rect) {
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            let panel_docks = self.settings.panel_docks.clone();
            header.context_menu(|ui| {
                let current = panel_docks.dock_of(*panel);
                for target in PanelDock::ALL {
                    if ui
                        .radio(current == target, format!("Dock {}", target.label()))
                        .clicked()
                    {
                        commands.push(PanelCommand::Move {
                            panel: *panel,
                            dock: target,
                            before: None,
                        });
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button(format!("Hide {}", panel.label())).clicked() {
                    commands.push(PanelCommand::Hide(*panel));
                    ui.close();
                }
            });
            let child_clip = slot_rect.intersect(ui.clip_rect());
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(slot_rect)
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            child.set_clip_rect(child_clip);
            match panel {
                PanelName::Sessions => self.draw_sessions(&mut child),
                PanelName::Filer => self.draw_filer(&mut child),
                PanelName::Sender => self.draw_sender(&mut child),
            }
            cursor += size;
            if index + 1 < panels.len() {
                let split_rect = if side {
                    egui::Rect::from_min_size(
                        egui::pos2(rect.left(), cursor),
                        egui::vec2(rect.width(), splitter),
                    )
                } else {
                    egui::Rect::from_min_size(
                        egui::pos2(cursor, rect.top()),
                        egui::vec2(splitter, rect.height()),
                    )
                };
                let split_response = ui.interact(
                    split_rect,
                    egui::Id::unique(("dock-split", dock_key(dock), index)),
                    egui::Sense::drag(),
                );
                if split_response.hovered() || split_response.dragged() {
                    ctx.set_cursor_icon(if side {
                        egui::CursorIcon::ResizeVertical
                    } else {
                        egui::CursorIcon::ResizeHorizontal
                    });
                    ui.painter()
                        .rect_filled(split_rect, 0.0, with_alpha(palette.accent, 90));
                }
                if split_response.dragged() {
                    let delta = if side {
                        split_response.drag_delta().y
                    } else {
                        split_response.drag_delta().x
                    };
                    if delta != 0.0 {
                        let a = panels[index];
                        let b = panels[index + 1];
                        let per_weight = usable / total_weight.max(0.001);
                        let min_weight = min_slot / per_weight.max(0.001);
                        let wa = weights[index];
                        let wb = weights[index + 1];
                        let change =
                            (delta / per_weight.max(0.001)).clamp(min_weight - wa, wb - min_weight);
                        if change != 0.0 {
                            splitter_updates.push((a, b, wa + change, wb - change));
                        }
                    }
                }
                cursor += splitter;
            }
        }
        for (a, b, weight_a, weight_b) in splitter_updates {
            self.dock_weights.insert(a, weight_a.max(0.05));
            self.dock_weights.insert(b, weight_b.max(0.05));
        }
        if !commands.is_empty() {
            for command in commands {
                self.apply_panel_command(command);
            }
            self.save_settings(&ctx);
        }
    }

    fn panel_drop_target(&self, panel: PanelName, pointer: egui::Pos2) -> Option<PanelDropTarget> {
        for dock in PanelDock::ALL {
            let Some(rect) = self.dock_rects.get(&dock).copied() else {
                continue;
            };
            if !rect.contains(pointer) {
                continue;
            }
            let side = dock != PanelDock::Bottom;
            let panels = self.dock_panels(dock);
            let mut before = None;
            let mut edge = if side { rect.bottom() } else { rect.right() };
            for other in &panels {
                if *other == panel {
                    continue;
                }
                if let Some(slot) = self.dock_slot_rects.get(other) {
                    let midpoint = if side {
                        slot.center().y
                    } else {
                        slot.center().x
                    };
                    let coordinate = if side { pointer.y } else { pointer.x };
                    if coordinate < midpoint {
                        before = Some(*other);
                        edge = if side { slot.top() } else { slot.left() };
                        break;
                    }
                }
            }
            let line = if panels.iter().all(|other| *other == panel) {
                None
            } else if side {
                Some(egui::Rect::from_min_size(
                    egui::pos2(rect.left(), edge - 1.0),
                    egui::vec2(rect.width(), 3.0),
                ))
            } else {
                Some(egui::Rect::from_min_size(
                    egui::pos2(edge - 1.0, rect.top()),
                    egui::vec2(3.0, rect.height()),
                ))
            };
            return Some(PanelDropTarget {
                dock,
                before,
                area: rect,
                line,
            });
        }
        if !self.body_rect.contains(pointer) || self.body_rect.width() <= 0.0 {
            return None;
        }
        let distances = [
            (
                PanelDock::Left,
                (pointer.x - self.body_rect.left()) / self.body_rect.width(),
            ),
            (
                PanelDock::Right,
                (self.body_rect.right() - pointer.x) / self.body_rect.width(),
            ),
            (
                PanelDock::Bottom,
                (self.body_rect.bottom() - pointer.y) / self.body_rect.height(),
            ),
        ];
        let mut best: Option<(PanelDock, f32)> = None;
        for (dock, distance) in distances {
            if distance <= 0.25 && best.is_none_or(|(_, current)| distance < current) {
                best = Some((dock, distance));
            }
        }
        let (dock, _) = best?;
        if let Some(rect) = self.dock_rects.get(&dock).copied() {
            let side = dock != PanelDock::Bottom;
            let line = if side {
                Some(egui::Rect::from_min_size(
                    egui::pos2(rect.left(), rect.bottom() - 2.0),
                    egui::vec2(rect.width(), 3.0),
                ))
            } else {
                Some(egui::Rect::from_min_size(
                    egui::pos2(rect.right() - 2.0, rect.top()),
                    egui::vec2(3.0, rect.height()),
                ))
            };
            return Some(PanelDropTarget {
                dock,
                before: None,
                area: rect,
                line,
            });
        }
        let width = (self.body_rect.width() * 0.3).min(240.0);
        let height = (self.body_rect.height() * 0.35).min(180.0);
        let area = match dock {
            PanelDock::Left => egui::Rect::from_min_size(
                self.body_rect.min,
                egui::vec2(width, self.body_rect.height()),
            ),
            PanelDock::Right => egui::Rect::from_min_size(
                egui::pos2(self.body_rect.right() - width, self.body_rect.top()),
                egui::vec2(width, self.body_rect.height()),
            ),
            PanelDock::Bottom => egui::Rect::from_min_size(
                egui::pos2(self.body_rect.left(), self.body_rect.bottom() - height),
                egui::vec2(self.body_rect.width(), height),
            ),
        };
        Some(PanelDropTarget {
            dock,
            before: None,
            area,
            line: None,
        })
    }

    fn update_panel_drag(&mut self, ctx: &egui::Context) {
        let Some(panel) = self.panel_drag.as_ref().map(|drag| drag.panel) else {
            return;
        };
        if ctx.input(|input| input.key_pressed(Key::Escape)) {
            self.panel_drag = None;
            return;
        }
        let (pointer, down) =
            ctx.input(|input| (input.pointer.latest_pos(), input.pointer.primary_down()));
        let Some(pointer) = pointer else {
            if !down {
                self.panel_drag = None;
            }
            return;
        };
        let target = self.panel_drop_target(panel, pointer);
        if down {
            if let Some(target) = target {
                let palette = theme::palette(self.settings.theme);
                let painter = ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::unique("panel-drop-overlay"),
                ));
                painter.rect_filled(target.area, 0.0, with_alpha(palette.accent, 36));
                painter.rect_stroke(
                    target.area,
                    0.0,
                    egui::Stroke::new(1.0, with_alpha(palette.accent, 180)),
                    egui::StrokeKind::Inside,
                );
                if let Some(line) = target.line {
                    painter.rect_filled(line, 0.0, palette.accent);
                }
            }
        } else {
            self.panel_drag = None;
            if let Some(target) = target {
                self.apply_panel_command(PanelCommand::Move {
                    panel,
                    dock: target.dock,
                    before: target.before,
                });
                self.save_settings(ctx);
            }
        }
    }

    fn background_active(&self) -> bool {
        !self.settings.compatibility_mode
            && !self.settings.terminal_background_image.is_empty()
            && self.background_texture.is_some()
    }

    fn ensure_background_texture(&mut self, ctx: &egui::Context) {
        if self.settings.compatibility_mode || self.settings.terminal_background_image.is_empty() {
            self.background_texture = None;
            return;
        }
        let name = self.settings.terminal_background_image.clone();
        if self
            .background_texture
            .as_ref()
            .is_some_and(|background| background.name == name)
        {
            return;
        }
        match load_background_texture(ctx, &name) {
            Ok(texture) => self.background_texture = Some(texture),
            Err(_) => {
                self.background_texture = None;
                self.settings.terminal_background_image.clear();
                self.save_settings(ctx);
            }
        }
    }

    fn paint_background(&self, ctx: &egui::Context, rect: egui::Rect) {
        let Some(background) = &self.background_texture else {
            return;
        };
        let width = background.width.max(1) as f32;
        let height = background.height.max(1) as f32;
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Background,
            egui::Id::unique("terminal-background-layer"),
        ));
        match self.settings.terminal_background_fit {
            BackgroundFit::Cover => {
                let scale = (rect.width() / width).max(rect.height() / height);
                let visible_width = (rect.width() / scale).min(width);
                let visible_height = (rect.height() / scale).min(height);
                let u0 = (width - visible_width) * 0.5 / width;
                let v0 = (height - visible_height) * 0.5 / height;
                let uv =
                    egui::Rect::from_min_max(egui::pos2(u0, v0), egui::pos2(1.0 - u0, 1.0 - v0));
                painter.image(background.texture.id(), rect, uv, Color32::WHITE);
            }
            BackgroundFit::Contain => {
                let scale = (rect.width() / width).min(rect.height() / height);
                let size = egui::vec2(width * scale, height * scale);
                let image_rect = egui::Rect::from_center_size(rect.center(), size);
                painter.image(
                    background.texture.id(),
                    image_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            BackgroundFit::Repeat => {
                let uv = egui::Rect::from_min_max(
                    egui::pos2(0.0, 0.0),
                    egui::pos2(rect.width() / width, rect.height() / height),
                );
                painter.image(background.texture.id(), rect, uv, Color32::WHITE);
            }
        }
    }

    fn open_display_settings(&mut self) {
        self.settings_picked_image = None;
        self.settings_image_error = None;
        self.settings_draft = Some(self.settings.clone());
    }

    fn choose_background_image(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Choose a background image")
            .add_filter("Images", &["png", "jpg", "jpeg", "bmp"])
            .pick_file()
        else {
            return;
        };
        let keep = self.settings.terminal_background_image.clone();
        match save_background_image_copy(&path, (!keep.is_empty()).then_some(keep.as_str())) {
            Ok(name) => {
                self.settings_picked_image = Some(name.clone());
                if let Some(draft) = self.settings_draft.as_mut() {
                    draft.terminal_background_image = name;
                    if draft.terminal_background_opacity >= 100 {
                        draft.terminal_background_opacity = 85;
                    }
                }
                self.settings_image_error = None;
            }
            Err(error) => self.settings_image_error = Some(error),
        }
    }

    fn import_ssh_config(&mut self) {
        let context = edgeterm_core::ssh_config::Context::from_environment();
        let mut picker = rfd::FileDialog::new()
            .set_title("Import OpenSSH Config")
            .set_file_name("config");
        if let Some(directory) = context.default_config_path().parent() {
            picker = picker.set_directory(directory);
        }
        let Some(path) = picker.pick_file() else {
            return;
        };
        match self.service_store_read_ssh(&path) {
            Ok(preview) => {
                self.ssh_import_dialog = Some(SshImportDialog::new(preview));
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn finish_ssh_import(
        &mut self,
        path: &str,
        aliases: &[String],
        group_id: Option<String>,
    ) -> Result<edgeterm_core::ssh_config::SshImportSummary, String> {
        let context = edgeterm_core::ssh_config::Context::from_environment();
        let entries = edgeterm_core::ssh_config::parse_file(std::path::Path::new(path), &context)
            .map_err(|error| error.to_string())?;
        let summary = edgeterm_core::ssh_config::import(
            &self.service.store,
            &entries,
            aliases,
            group_id,
            &context,
        )
        .map_err(|error| error.to_string())?;
        self.profiles = self.service.store.list();
        Ok(summary)
    }

    fn draw_sessions(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(self.settings.theme);
        let connected = self
            .active_tab()
            .is_some_and(|tab| tab.state == "connected");
        panel_header(ui, "SESSION", icons::SERVER, p.session, Some(""), |ui| {
            let active_state = self.active_tab().map(|tab| tab.state.clone());
            let power_title = match active_state.as_deref() {
                Some("connected") => "Disconnect",
                Some("connecting") => "Connecting…",
                Some("closed") | Some("error") => "Reconnect",
                _ => "No active session",
            };
            let power = icon_button(ui, icons::PLUG, power_title, connected);
            if power.clicked()
                && let Some(index) = self.active
            {
                match active_state.as_deref() {
                    Some("connecting") => {}
                    Some("connected") => self.disconnect(index),
                    Some("closed") | Some("error") => self.reconnect(index),
                    _ => {}
                }
            }
            if icon_button(ui, icons::ADD, "New session", false).clicked() {
                self.new_profile(SessionKind::Ssh);
            }
        });
        ui.add_space(2.0);
        ui.horizontal_top(|ui| {
            ui.add_space(10.0);
            let field_width = (ui.available_width() - 18.0).max(80.0);
            egui::Frame::NONE
                .fill(p.field)
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(8, 3))
                .show(ui, |ui| {
                    ui.set_width(field_width);
                    ui.horizontal_top(|ui| {
                        theme::icon(ui, icons::SEARCH);
                        ui.add(
                            egui::TextEdit::singleline(&mut self.session_filter)
                                .frame(egui::Frame::NONE)
                                .desired_width(field_width - 30.0)
                                .hint_text(i18n::tr("Filter sessions")),
                        );
                    });
                });
        });
        ui.add_space(5.0);

        let profiles = self.profiles.clone();
        let groups = self.groups.clone();
        let local = local_profile();
        let filter = self.session_filter.trim().to_lowercase();
        let mut open: Option<SessionProfile> = None;
        let mut edit: Option<SessionProfile> = None;
        let mut delete: Option<String> = None;
        let mut duplicate: Option<String> = None;
        let mut move_profile: Option<(String, Option<String>)> = None;
        let mut new_group: Option<(SessionKind, Option<String>)> = None;
        let mut rename_group: Option<SessionGroup> = None;
        let mut delete_group: Option<SessionGroup> = None;
        let mut new_session_in_group: Option<(SessionKind, String)> = None;
        let mut import_ssh = false;
        let mut toggle_section = None;
        let mut toggle_group = None;
        let active_profile = self
            .active_tab()
            .and_then(|tab| tab.info.profile_id.clone());
        let active_local = self.active_tab().is_some_and(|tab| {
            tab.info.profile_id.is_none() && tab.info.kind == SessionKind::Local
        });
        let mut visible_total = 0_usize;
        let filtering = !filter.is_empty();

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (kind, kinds, label) in [
                    (
                        SessionKind::Ssh,
                        &[SessionKind::Ssh, SessionKind::Telnet][..],
                        "SSH / Telnet Sessions",
                    ),
                    (
                        SessionKind::Ftp,
                        &[SessionKind::Ftp, SessionKind::Sftp][..],
                        "(S)FTP Sessions",
                    ),
                    (
                        SessionKind::Serial,
                        &[SessionKind::Serial][..],
                        "Serial Sessions",
                    ),
                    (
                        SessionKind::Local,
                        &[SessionKind::Local][..],
                        "Shell Sessions",
                    ),
                ] {
                    let mut kind_profiles: Vec<SessionProfile> = profiles
                        .iter()
                        .filter(|profile| kinds.contains(&profile.kind))
                        .filter(|profile| {
                            filter.is_empty() || profile.name.to_lowercase().contains(&filter)
                        })
                        .cloned()
                        .collect();
                    if kind == SessionKind::Local
                        && (filter.is_empty() || "local shell".contains(&filter))
                    {
                        kind_profiles.push(local.clone());
                    }
                    let mut by_group: HashMap<Option<String>, Vec<SessionProfile>> = HashMap::new();
                    for profile in kind_profiles {
                        let group_id = effective_group_id(&groups, &profile);
                        by_group.entry(group_id).or_default().push(profile);
                    }
                    for members in by_group.values_mut() {
                        members.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
                    }
                    let mut rows = Vec::new();
                    let count = walk_session_groups(
                        &groups,
                        kind,
                        None,
                        1,
                        &by_group,
                        &self.expanded_groups,
                        filtering,
                        &mut rows,
                    );
                    if filtering && count == 0 {
                        continue;
                    }
                    visible_total += count;
                    let collapsed = filter.is_empty()
                        && self.collapsed_groups.contains(&format!("kind:{kind:?}"));
                    let row = tree_row(ui, 0, 16.0, p, |ui| {
                        theme::icon(
                            ui,
                            if collapsed {
                                icons::CHEVRON_RIGHT
                            } else {
                                icons::CHEVRON_DOWN
                            },
                        );
                        ui.label(
                            egui::RichText::new(label)
                                .size(self.settings.panel_font_size)
                                .color(p.dim)
                                .strong(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                            ui.label(
                                egui::RichText::new(count.to_string())
                                    .small()
                                    .color(p.faint),
                            );
                        });
                    });
                    if row.clicked() {
                        toggle_section = Some(kind);
                    }
                    row.on_hover_text(i18n::tr("Right-click to add a group"))
                        .context_menu(|ui| {
                            if ui.button(i18n::tr("New Group…")).clicked() {
                                new_group = Some((kind, None));
                                ui.close();
                            }
                            if kind == SessionKind::Ssh {
                                ui.separator();
                                if ui.button(i18n::tr("Import OpenSSH Config…")).clicked() {
                                    import_ssh = true;
                                    ui.close();
                                }
                            }
                        });
                    if collapsed {
                        continue;
                    }

                    for item in rows {
                        match item {
                            SessionRow::Group {
                                group,
                                depth,
                                count,
                                collapsed,
                            } => {
                                let location = describe_group_location(
                                    &groups,
                                    group.kind,
                                    group.parent_id.as_deref(),
                                );
                                let row = tree_row(ui, depth, 16.0, p, |ui| {
                                    theme::icon(
                                        ui,
                                        if collapsed {
                                            icons::CHEVRON_RIGHT
                                        } else {
                                            icons::CHEVRON_DOWN
                                        },
                                    );
                                    theme::icon(
                                        ui,
                                        if collapsed {
                                            icons::FOLDER
                                        } else {
                                            icons::FOLDER_OPENED
                                        },
                                    );
                                    ui.label(egui::RichText::new(&group.name).color(p.dim));
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::TOP),
                                        |ui| {
                                            ui.label(
                                                egui::RichText::new(count.to_string())
                                                    .small()
                                                    .color(p.faint),
                                            );
                                        },
                                    );
                                });
                                if row.clicked() {
                                    toggle_group = Some(group.id.clone());
                                }
                                row.on_hover_text(format!("{location} · right-click for options"))
                                    .context_menu(|ui| {
                                        if ui.button(i18n::tr("New Session…")).clicked() {
                                            new_session_in_group =
                                                Some((group.kind, group.id.clone()));
                                            ui.close();
                                        }
                                        if ui.button(i18n::tr("New Subgroup…")).clicked() {
                                            new_group = Some((group.kind, Some(group.id.clone())));
                                            ui.close();
                                        }
                                        ui.separator();
                                        if ui.button(i18n::tr("Rename Group…")).clicked() {
                                            rename_group = Some(group.clone());
                                            ui.close();
                                        }
                                        if ui.button(i18n::tr("Delete Group…")).clicked() {
                                            delete_group = Some(group.clone());
                                            ui.close();
                                        }
                                    });
                            }
                            SessionRow::Profile {
                                profile,
                                depth,
                                is_local,
                            } => {
                                let selected = active_profile.as_deref()
                                    == Some(profile.id.as_str())
                                    || (is_local && active_local);
                                let jump = profile.jump_profile_id.as_deref().and_then(|id| {
                                    profiles.iter().find(|candidate| candidate.id == id)
                                });
                                let tooltip = describe_profile(&profile, jump);
                                let row = profile_tree_row(
                                    ui,
                                    &profile,
                                    &groups,
                                    depth,
                                    selected,
                                    p,
                                    &mut open,
                                    &mut edit,
                                    &mut duplicate,
                                    &mut move_profile,
                                    &mut delete,
                                    is_local,
                                );
                                row.on_hover_text(tooltip);
                            }
                        }
                    }
                }
                if filtering && visible_total == 0 {
                    ui.add_space(16.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "No sessions match “{}”.",
                                self.session_filter.trim()
                            ))
                            .color(p.faint),
                        );
                    });
                }
            });

        if let Some(kind) = toggle_section {
            let key = format!("kind:{kind:?}");
            toggle_collapsed(&mut self.collapsed_groups, key);
        }
        if let Some(id) = toggle_group {
            toggle_collapsed(&mut self.expanded_groups, id);
        }
        if let Some((kind, parent_id)) = new_group {
            let location = describe_group_location(&groups, kind, parent_id.as_deref());
            self.group_dialog = Some(GroupDialog::create(kind, parent_id, location));
        }
        if let Some(group) = rename_group {
            let location = describe_group_location(&groups, group.kind, group.parent_id.as_deref());
            self.group_dialog = Some(GroupDialog::rename(group, location));
        }
        if let Some((kind, group_id)) = new_session_in_group {
            let mut dialog = ProfileDialog::new_session_in_group(kind, group_id);
            dialog.confirm_close = self.settings.close_confirm_default;
            dialog.record = self.settings.record_default;
            self.profile_dialog = Some(dialog);
        }
        if import_ssh {
            self.import_ssh_config();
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
                    self.profile_dialog = Some(ProfileDialog::edit(&copy));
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
            let profile = self.profiles.iter().find(|p| p.id == id).cloned();
            let name = profile.as_ref().map(|p| p.name.clone()).unwrap_or_default();
            let scoped = self
                .sender_commands
                .iter()
                .filter(|command| {
                    matches!(&command.scope, CommandScope::Profile { id: profile_id } if profile_id == &id)
                })
                .count();
            let mut message = format!("Delete saved session “{name}”? This cannot be undone.");
            if scoped > 0 {
                message.push_str(&format!(
                    " {scoped} saved Sender command(s) scoped to it will be deleted with it."
                ));
            }
            self.confirm = Some((
                ConfirmDialog {
                    title: "Delete session?".into(),
                    message,
                    confirm: "Delete".into(),
                    dangerous: true,
                },
                ConfirmAction::DeleteProfile(id),
            ));
        }
        if let Some(group) = delete_group {
            let inside_profiles = self
                .profiles
                .iter()
                .filter(|profile| {
                    effective_group_id(&groups, profile)
                        .is_some_and(|id| group_in_subtree(&groups, &id, &group.id))
                })
                .count();
            let scoped = self
                .sender_commands
                .iter()
                .filter(|command| match &command.scope {
                    CommandScope::Group { id } => group_in_subtree(&groups, id, &group.id),
                    CommandScope::Profile { id } => self.profiles.iter().any(|profile| {
                        profile.id == *id
                            && effective_group_id(&groups, profile)
                                .is_some_and(|gid| group_in_subtree(&groups, &gid, &group.id))
                    }),
                    _ => false,
                })
                .count();
            let mut contents = Vec::new();
            if inside_profiles > 0 {
                contents.push(if inside_profiles == 1 {
                    "1 session".to_string()
                } else {
                    format!("{inside_profiles} sessions")
                });
            }
            if scoped > 0 {
                contents.push(if scoped == 1 {
                    "1 saved Sender command".to_string()
                } else {
                    format!("{scoped} saved Sender commands")
                });
            }
            let consequence = if contents.is_empty() {
                "It contains no sessions.".to_string()
            } else {
                format!(
                    "Its subgroups, {} will be deleted with it. This cannot be undone.",
                    contents.join(" and ")
                )
            };
            self.confirm = Some((
                ConfirmDialog {
                    title: "Delete Group".into(),
                    message: format!(
                        "Delete the group “{}” and everything in it? {consequence}",
                        group.name
                    ),
                    confirm: "Delete".into(),
                    dangerous: true,
                },
                ConfirmAction::DeleteGroup(group.id),
            ));
        }
    }

    fn draw_sender(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(self.settings.theme);
        let theme_mode = self.settings.theme;
        let profiles = self.profiles.clone();
        let groups = self.groups.clone();
        let active_kind = self.active_tab().map(|tab| tab.info.kind);
        let active_profile_id = self
            .active_tab()
            .and_then(|tab| tab.info.profile_id.clone());
        let chain: Vec<CommandScope> = sender_ui::scope_chain(
            active_kind,
            active_profile_id.as_deref(),
            &profiles,
            &groups,
        );
        let commands = self.sender_commands.clone();
        let editing = self.sender_editing.clone();
        let ending = self.sender_ending;
        let target = self.sender_target;
        let running = self.sender_running;
        let panel_font = self.settings.panel_font_size;
        let compact = self.sender_can_compact() && !self.sender_expanded;
        let mut command_text = std::mem::take(&mut self.command_input);
        let mut tag_name = std::mem::take(&mut self.sender_tag);
        let mut next_ending = ending;
        let mut next_target = target;
        let mut repeat_every = self.settings.sender_repeat_every;
        let mut repeat_times = self.settings.sender_repeat_times;
        let mut page = self.sender_page;
        let mut picker_open = self.sender_picker_open;
        let schedule_view = self.sender_schedule.as_ref().map(|schedule| {
            (
                sender_ui::first_line(&schedule.text),
                schedule.ending,
                schedule.target,
                schedule.every,
                schedule.times,
                schedule.sent,
                schedule.next_at,
            )
        });

        let mut submit = false;
        let mut clear_text = false;
        let mut text_changed = false;
        let mut cancel_edit = false;
        let mut save_submit = false;
        let mut picked_scope: Option<CommandScope> = None;
        let mut toggle_repeat = false;
        let mut start_repeat = false;
        let mut stop_schedule = false;
        let mut stop_send = false;
        let mut send_now = false;
        let mut library_send: Option<SavedCommand> = None;
        let mut tag_actions = TagActions::default();
        let mut select_id: Option<Option<String>> = None;
        let mut expand_requested = false;
        let mut collapse_requested = false;
        let mut focus_compose = false;
        let mut more_open = self.sender_more_open;
        let mut more_query = std::mem::take(&mut self.sender_more_query);
        let mut more_focus = self.sender_more_focus;
        let focus_now = self.sender_focus;

        let chain_keys: HashSet<String> = chain.iter().map(sender_ui::scope_key).collect();
        let mut visible: Vec<SavedCommand> = commands
            .iter()
            .filter(|command| chain_keys.contains(&sender_ui::scope_key(&command.scope)))
            .cloned()
            .collect();
        visible.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        let page_size = 24_usize;
        let page_count = visible.len().div_ceil(page_size).max(1);
        if page >= page_count {
            page = page_count - 1;
        }
        let page_commands: Vec<SavedCommand> = visible
            .iter()
            .skip(page * page_size)
            .take(page_size)
            .cloned()
            .collect();

        if !compact {
            // Header: ending, targets and saved count.
            ui.horizontal_top(|ui| {
                ui.add_space(8.0);
                sender_badge(ui, p);
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(i18n::tr("Ending"))
                        .small()
                        .color(p.faint),
                );
                egui::ComboBox::from_id_salt("sender-ending")
                    .width(96.0)
                    .selected_text(match ending {
                        LineEnding::None => "None",
                        LineEnding::Lf => "LF (\\n)",
                        LineEnding::Crlf => "CRLF (\\r\\n)",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut next_ending, LineEnding::None, "None");
                        ui.selectable_value(&mut next_ending, LineEnding::Lf, "LF (\\n)");
                        ui.selectable_value(&mut next_ending, LineEnding::Crlf, "CRLF (\\r\\n)");
                    });
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(i18n::tr("Targets"))
                        .small()
                        .color(p.faint),
                );
                let terminal_count = self
                    .tabs
                    .iter()
                    .filter(|tab| !tab.is_file_session())
                    .count();
                egui::ComboBox::from_id_salt("sender-targets")
                    .width(150.0)
                    .selected_text(match target {
                        SenderTarget::Current => "Current Session".to_string(),
                        SenderTarget::All => format!("All Sessions ({terminal_count})"),
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut next_target,
                            SenderTarget::Current,
                            "Current Session",
                        );
                        ui.selectable_value(
                            &mut next_target,
                            SenderTarget::All,
                            format!("All Sessions ({terminal_count})"),
                        );
                    });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    ui.add_space(10.0);
                    if self.sender_can_compact()
                        && icon_button_sized(
                            ui,
                            icons::ARROW_DOWN,
                            "Show saved commands in one row",
                            false,
                            22.0,
                        )
                        .clicked()
                    {
                        collapse_requested = true;
                    }
                    ui.label(
                        egui::RichText::new(format!("{} saved", commands.len()))
                            .small()
                            .color(p.faint),
                    );
                });
            });
            ui.add_space(2.0);

            // Compose row: command box, run/stop, repeat toggle, tag and save.
            ui.horizontal_top(|ui| {
                ui.add_space(8.0);
                let controls = 26.0
                    + 26.0
                    + 14.0
                    + 160.0
                    + 54.0
                    + if editing.is_some() { 58.0 } else { 0.0 }
                    + 44.0;
                let command_width = (ui.available_width() - controls).max(140.0);
                egui::Frame::NONE
                    .fill(p.field)
                    .corner_radius(7)
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.set_width(command_width);
                        ui.horizontal_top(|ui| {
                            let placeholder = format!(
                                "Type a command ({}); Shift+Enter adds a line",
                                sender_ui::ending_label(ending)
                            );
                            let response = ui.add(
                                egui::TextEdit::multiline(&mut command_text)
                                    .desired_rows(1)
                                    .desired_width((command_width - 26.0).max(80.0))
                                    .frame(egui::Frame::NONE)
                                    .hint_text(placeholder),
                            );
                            if focus_now {
                                response.request_focus();
                                focus_compose = true;
                            }
                            if response.changed() {
                                text_changed = true;
                            }
                            if response.has_focus()
                                && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift)
                            {
                                submit = true;
                            }
                            if response.has_focus()
                                && ui.input(|i| i.key_pressed(Key::Escape))
                                && editing.is_some()
                            {
                                cancel_edit = true;
                            }
                            if !command_text.is_empty()
                                && icon_button_sized(ui, icons::CLOSE, "Clear command", false, 18.0)
                                    .clicked()
                            {
                                clear_text = true;
                            }
                        });
                    });
                if running {
                    if icon_button_sized(ui, icons::STOP, "Stop after the current line", true, 26.0)
                        .clicked()
                    {
                        stop_send = true;
                    }
                } else if icon_button_sized(
                    ui,
                    icons::RUN_COMPACT,
                    "Run command (Enter)",
                    true,
                    26.0,
                )
                .clicked()
                {
                    send_now = true;
                }
                let repeat_response = icon_button_sized(
                    ui,
                    icons::WATCH,
                    if schedule_view.is_some() {
                        "A command is repeating on a timer"
                    } else {
                        "Repeat on a timer"
                    },
                    schedule_view.is_some() || self.sender_repeat_open,
                    26.0,
                );
                if repeat_response.clicked() {
                    toggle_repeat = true;
                }
                let (divider, _) =
                    ui.allocate_exact_size(egui::vec2(1.0, 22.0), egui::Sense::hover());
                ui.painter()
                    .rect_filled(divider.shrink2(egui::vec2(0.0, 3.0)), 0, p.border);
                let tag_response = ui.add(
                    egui::TextEdit::singleline(&mut tag_name)
                        .desired_width(160.0)
                        .hint_text(i18n::tr("Tag name (optional)")),
                );
                if tag_response.changed() {
                    tag_name = tag_name
                        .replace(['\r', '\n'], "")
                        .chars()
                        .take(80)
                        .collect();
                }
                if tag_response.has_focus() {
                    if ui.input(|i| i.key_pressed(Key::Enter)) {
                        save_submit = true;
                    }
                    if ui.input(|i| i.key_pressed(Key::Escape)) && editing.is_some() {
                        cancel_edit = true;
                    }
                }
                let save_enabled = !command_text.is_empty();
                let save_label = if editing.is_some() { "Update" } else { "Save" };
                let save_response = ui.add_enabled(save_enabled, egui::Button::new(save_label));
                let save_response = save_response.on_hover_text(if let Some(editing) = &editing {
                    format!("Update \"{}\" — asks where to list it", editing.name)
                } else {
                    "Save the command — asks where to list it".to_string()
                });
                if save_response.clicked() {
                    picker_open = !picker_open;
                }
                if save_submit && save_enabled {
                    picker_open = true;
                }
                if !save_enabled {
                    picker_open = false;
                }
                let popup = egui::Popup::from_response(&save_response)
                    .kind(egui::PopupKind::Menu)
                    .open_bool(&mut picker_open);
                popup.show(|ui| {
                    ui.label(
                        egui::RichText::new(if editing.is_some() {
                            "Update and list under"
                        } else {
                            "Save and list under"
                        })
                        .small()
                        .strong(),
                    );
                    let preselected = if let Some(editing) = &editing {
                        editing.scope.clone()
                    } else {
                        sender_ui::scope_for_level(&chain, &self.settings.sender_save_level).clone()
                    };
                    for scope in &chain {
                        if ui
                            .radio(
                                sender_ui::same_scope(scope, &preselected),
                                sender_ui::scope_label(scope, &profiles, &groups),
                            )
                            .clicked()
                        {
                            picked_scope = Some(scope.clone());
                            ui.close();
                        }
                    }
                });
                if picked_scope.is_some() {
                    picker_open = false;
                }
                if editing.is_some() && ui.button(i18n::tr("Cancel")).clicked() {
                    cancel_edit = true;
                }
            });
            self.sender_picker_open = picker_open;

            // Repeat strip.
            if self.sender_repeat_open || schedule_view.is_some() {
                ui.add_space(2.0);
                ui.horizontal_top(|ui| {
                ui.add_space(10.0);
                theme::icon(ui, icons::WATCH);
                if let Some((text, _ending, target, every, times, sent, next_at)) = schedule_view {
                    let target_label = match target {
                        SenderTarget::All => "all sessions",
                        SenderTarget::Current => "one session",
                    };
                    let count = if times > 0 {
                        format!("sent {sent} of {times}")
                    } else {
                        format!("sent {sent}")
                    };
                    let next = match next_at {
                        Some(next_at) => {
                            let seconds = next_at
                                .saturating_duration_since(Instant::now())
                                .as_secs_f64();
                            format!(" · next in {} s", seconds.ceil() as u64)
                        }
                        None => " · sending…".to_string(),
                    };
                    ui.label(format!(
                        "Repeating {text} every {} · {target_label} · {count}{next}",
                        sender_ui::describe_every(every)
                    ));
                    if ui.button(i18n::tr("Stop")).clicked() {
                        stop_schedule = true;
                    }
                } else {
                    ui.label(egui::RichText::new(i18n::tr("Every")).small().color(p.faint));
                    ui.add(
                        egui::DragValue::new(&mut repeat_every)
                            .range(1..=86_400)
                            .speed(1),
                    );
                    ui.label(egui::RichText::new("s").small().color(p.faint));
                    ui.label(egui::RichText::new(i18n::tr("Times")).small().color(p.faint));
                    ui.add(
                        egui::DragValue::new(&mut repeat_times)
                            .range(0..=100_000)
                            .speed(1),
                    );
                    ui.label(
                        egui::RichText::new(i18n::tr("0 = until stopped"))
                            .small()
                            .color(p.faint),
                    );
                    ui.label(
                        egui::RichText::new(
                            "Sends the command to the chosen targets on a timer, e.g. to keep a session alive.",
                        )
                        .small()
                        .color(p.faint),
                    );
                    if ui
                        .add_enabled(!command_text.is_empty(), egui::Button::new("Start"))
                        .clicked()
                    {
                        start_repeat = true;
                    }
                }
            });
            }

            // Saved command library.
            ui.add_space(2.0);
            if page_count > 1 {
                ui.horizontal_top(|ui| {
                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new(format!("{} saved commands", visible.len()))
                            .small()
                            .color(p.faint),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                        ui.add_space(10.0);
                        if icon_button_sized(ui, icons::CHEVRON_RIGHT, "Next page", false, 18.0)
                            .clicked()
                            && page + 1 < page_count
                        {
                            page += 1;
                        }
                        ui.label(
                            egui::RichText::new(format!("{} / {}", page + 1, page_count))
                                .small()
                                .color(p.faint),
                        );
                        if icon_button_sized(ui, icons::CHEVRON_LEFT, "Previous page", false, 18.0)
                            .clicked()
                            && page > 0
                        {
                            page -= 1;
                        }
                    });
                });
            }
            egui::ScrollArea::vertical()
            .id_salt("sender-library")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if page_commands.is_empty() {
                    ui.add_space(4.0);
                    ui.horizontal_top(|ui| {
                        ui.add_space(10.0);
                        let message = if commands.is_empty() {
                            "Save a command to add it here."
                        } else {
                            "No saved commands apply to this session; they are listed under the sessions, groups or kinds they were saved to."
                        };
                        ui.label(egui::RichText::new(message).small().color(p.faint));
                    });
                    return;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(8.0);
                    for command in &page_commands {
                        let selected = self.sender_selected.as_deref() == Some(command.id.as_str());
                        let editing_this = editing
                            .as_ref()
                            .is_some_and(|current| current.id == command.id);
                        let response = sender_tag_button(
                            ui,
                            command,
                            selected,
                            editing_this,
                            p,
                            theme_mode,
                            panel_font,
                            false,
                            &chain,
                            &profiles,
                            &groups,
                            &mut tag_actions,
                        );
                        if response.clicked() && !running {
                            library_send = Some(command.clone());
                            select_id = Some(Some(command.id.clone()));
                        }
                    }
                });
            });
        } else {
            let controls_width = 26.0
                + if editing.is_some() { 112.0 } else { 54.0 }
                + 140.0
                + 62.0
                + if running { 108.0 } else { 0.0 }
                + if schedule_view.is_some() { 96.0 } else { 0.0 }
                + 42.0;
            ui.add_space(5.0);
            ui.horizontal_top(|ui| {
                ui.add_space(8.0);
                sender_badge(ui, p);
                ui.add_space(4.0);
                let tag_width = (ui.available_width() - controls_width).max(100.0);
                egui::ScrollArea::horizontal()
                    .id_salt("sender-quick-tags")
                    .max_width(tag_width)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            if visible.is_empty() {
                                let message = if commands.is_empty() {
                                    "Save a command to add it here."
                                } else {
                                    "No saved commands apply to this session; they are listed under the sessions, groups or kinds they were saved to."
                                };
                                ui.label(
                                    egui::RichText::new(message).small().color(p.faint),
                                );
                            } else {
                                for command in &visible {
                                    let selected = self.sender_selected.as_deref()
                                        == Some(command.id.as_str());
                                    let editing_this = editing
                                        .as_ref()
                                        .is_some_and(|current| current.id == command.id);
                                    let response = sender_tag_button(
                                        ui,
                                        command,
                                        selected,
                                        editing_this,
                                        p,
                                        theme_mode,
                                        panel_font,
                                        true,
                                        &chain,
                                        &profiles,
                                        &groups,
                                        &mut tag_actions,
                                    );
                                    if response.clicked() && !running {
                                        library_send = Some(command.clone());
                                        select_id = Some(Some(command.id.clone()));
                                    }
                                }
                            }
                        });
                    });
                let more_response = ui.add(
                    egui::Button::new(format!("More {}", visible.len()))
                        .min_size(egui::vec2(0.0, 26.0)),
                );
                if more_response.clicked() {
                    more_open = !more_open;
                    if more_open {
                        more_query.clear();
                        more_focus = true;
                    }
                }
                let mut close_more = false;
                {
                    let popup = egui::Popup::from_response(&more_response)
                        .open_bool(&mut more_open)
                        .gap(4.0);
                    popup.show(|ui| {
                        ui.set_width(340.0);
                        ui.horizontal_top(|ui| {
                            theme::icon(ui, icons::SEARCH);
                            let search = ui.add(
                                egui::TextEdit::singleline(&mut more_query)
                                    .frame(egui::Frame::NONE)
                                    .desired_width(290.0)
                                    .hint_text(i18n::tr("Find a saved command")),
                            );
                            if more_focus {
                                search.request_focus();
                                more_focus = false;
                            }
                        });
                        ui.separator();
                        let query = more_query.trim().to_lowercase();
                        let matches: Vec<&SavedCommand> = visible
                            .iter()
                            .filter(|command| {
                                query.is_empty() || command.name.to_lowercase().contains(&query)
                            })
                            .collect();
                        egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                            if matches.is_empty() {
                                ui.label(
                                    egui::RichText::new(i18n::tr("No matching commands"))
                                        .small()
                                        .color(p.faint),
                                );
                            }
                            for command in matches.iter().take(100) {
                                let color = command
                                    .color
                                    .as_deref()
                                    .and_then(|name| theme::tag_color(theme_mode, name))
                                    .unwrap_or(p.sender);
                                let row = ui
                                    .add_enabled(
                                        !running,
                                        egui::Button::new(
                                            egui::RichText::new(format!(
                                                "{}    {}",
                                                command.name,
                                                sender_ui::scope_label(
                                                    &command.scope,
                                                    &profiles,
                                                    &groups
                                                )
                                            ))
                                            .color(color),
                                        )
                                        .frame(false)
                                        .min_size(egui::vec2(330.0, 28.0)),
                                    )
                                    .on_hover_text(&command.text);
                                if row.clicked() {
                                    library_send = Some((*command).clone());
                                    select_id = Some(Some(command.id.clone()));
                                    close_more = true;
                                }
                            }
                            if matches.len() > 100 {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Showing 100 of {}; type to narrow",
                                        matches.len()
                                    ))
                                    .small()
                                    .color(p.faint),
                                );
                            }
                        });
                        if ui.input(|i| i.key_pressed(Key::Escape)) {
                            close_more = true;
                        }
                    });
                }
                if close_more {
                    more_open = false;
                }
                if running
                    && ui
                        .add(egui::Button::new("Stop sending").min_size(egui::vec2(0.0, 26.0)))
                        .clicked()
                {
                    stop_send = true;
                }
                if schedule_view.is_some()
                    && ui
                        .add(egui::Button::new("Stop repeat").min_size(egui::vec2(0.0, 26.0)))
                        .clicked()
                {
                    stop_schedule = true;
                }
                let terminal_count = self
                    .tabs
                    .iter()
                    .filter(|tab| !tab.is_file_session())
                    .count();
                egui::ComboBox::from_id_salt("sender-quick-target")
                    .width(132.0)
                    .selected_text(match target {
                        SenderTarget::Current => "Current Session".to_string(),
                        SenderTarget::All => format!("All Sessions ({terminal_count})"),
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut next_target,
                            SenderTarget::Current,
                            "Current Session",
                        );
                        ui.selectable_value(
                            &mut next_target,
                            SenderTarget::All,
                            format!("All Sessions ({terminal_count})"),
                        );
                    });
                let new_label = if editing.is_some() {
                    "Continue editing"
                } else {
                    "New"
                };
                if ui
                    .add(egui::Button::new(new_label).min_size(egui::vec2(0.0, 26.0)))
                    .clicked()
                {
                    expand_requested = true;
                }
                if icon_button_sized(ui, icons::ARROW_UP, "Expand Sender", false, 26.0).clicked() {
                    expand_requested = true;
                }
            });
        }

        // Apply the collected state and actions.
        self.sender_more_open = more_open;
        self.sender_more_query = more_query;
        self.sender_more_focus = more_focus;
        if focus_compose {
            self.sender_focus = false;
        }
        if expand_requested {
            self.sender_expanded = true;
            self.sender_focus = true;
        }
        if collapse_requested {
            self.sender_expanded = false;
            self.sender_more_open = false;
            picker_open = false;
        }
        self.sender_picker_open = picker_open;
        self.sender_ending = next_ending;
        self.sender_target = next_target;
        self.settings.sender_repeat_every = repeat_every.clamp(1, 86_400);
        self.settings.sender_repeat_times = repeat_times.min(100_000);
        self.sender_page = page;
        if clear_text {
            command_text.clear();
            select_id = Some(None);
        }
        if text_changed && editing.is_none() {
            select_id = Some(None);
        }
        if submit || send_now {
            if submit && command_text.ends_with('\n') {
                command_text.pop();
                if command_text.ends_with('\r') {
                    command_text.pop();
                }
            }
            if !command_text.trim().is_empty() {
                self.send_command_to_targets(&command_text, ending, target);
            }
        }
        if stop_send {
            self.stop_sender_send();
        }
        if toggle_repeat {
            self.sender_repeat_open = !self.sender_repeat_open;
        }
        if stop_schedule {
            self.stop_schedule();
        }
        if start_repeat && !command_text.trim().is_empty() {
            self.start_repeat(command_text.clone(), ending, target);
        }
        if let Some((text, ending)) = tag_actions.repeat {
            self.start_repeat(text, ending, target);
        }
        if cancel_edit {
            self.cancel_sender_edit(&mut command_text, &mut tag_name);
            next_ending = self.sender_ending;
        }
        if let Some(scope) = picked_scope {
            self.settings.sender_save_level = sender_ui::level_of(&scope).to_string();
            let name = if tag_name.trim().is_empty() {
                sender_ui::first_line(&command_text)
            } else {
                tag_name.trim().to_string()
            };
            if let Some(mut command) = editing.clone() {
                command.name = name;
                command.text = command_text.clone();
                command.ending = ending;
                command.scope = scope;
                match self.service.store.save_sender_command(command) {
                    Ok(saved) => {
                        self.sender_commands = self.service.store.list_sender_commands();
                        self.sender_selected = Some(saved.id);
                        self.sender_editing = None;
                        self.sender_draft = None;
                        tag_name.clear();
                    }
                    Err(error) => self.error = Some(error.to_string()),
                }
            } else {
                let command = SavedCommand {
                    id: String::new(),
                    name,
                    text: command_text.clone(),
                    ending,
                    scope,
                    color: None,
                };
                match self.service.store.save_sender_command(command) {
                    Ok(saved) => {
                        self.sender_commands = self.service.store.list_sender_commands();
                        self.sender_selected = Some(saved.id);
                        tag_name.clear();
                    }
                    Err(error) => self.error = Some(error.to_string()),
                }
            }
            self.save_settings(ui.ctx());
        }
        if let Some(command) = tag_actions.begin_edit {
            self.begin_sender_edit(command, &mut command_text, &mut tag_name, &mut next_ending);
            if !self.sender_expanded {
                self.sender_expanded = true;
                self.sender_focus = true;
            }
        }
        if let Some(command) = library_send {
            self.sender_selected = Some(command.id.clone());
            self.send_command_to_targets(&command.text, command.ending, target);
        }
        if let Some((command, patch)) = tag_actions.patch {
            let mut updated = command;
            match patch {
                SavedPatch::Color(color) => updated.color = color,
                SavedPatch::Ending(value) => updated.ending = value,
                SavedPatch::Scope(scope) => updated.scope = scope,
            }
            match self.service.store.save_sender_command(updated) {
                Ok(saved) => {
                    self.sender_commands = self.service.store.list_sender_commands();
                    if self
                        .sender_editing
                        .as_ref()
                        .is_some_and(|editing| editing.id == saved.id)
                    {
                        self.sender_editing = Some(saved.clone());
                        next_ending = saved.ending;
                    }
                }
                Err(error) => self.error = Some(error.to_string()),
            }
        }
        if let Some(id) = tag_actions.delete {
            let was_editing = self
                .sender_editing
                .as_ref()
                .is_some_and(|command| command.id == id);
            if was_editing {
                self.cancel_sender_edit(&mut command_text, &mut tag_name);
                next_ending = self.sender_ending;
            }
            match self.service.store.delete_sender_command(&id) {
                Ok(()) => {
                    self.sender_commands = self.service.store.list_sender_commands();
                    if self.sender_selected.as_deref() == Some(id.as_str()) {
                        self.sender_selected = None;
                    }
                }
                Err(error) => self.error = Some(error.to_string()),
            }
        }
        if let Some(selection) = select_id {
            self.sender_selected = selection;
        }
        self.sender_ending = next_ending;
        self.command_input = command_text;
        self.sender_tag = tag_name;
    }

    fn begin_sender_edit(
        &mut self,
        command: SavedCommand,
        command_text: &mut String,
        tag_name: &mut String,
        ending: &mut LineEnding,
    ) {
        if self.sender_editing.is_none() {
            self.sender_draft = Some((command_text.clone(), tag_name.clone(), *ending));
        }
        self.sender_selected = Some(command.id.clone());
        *command_text = command.text.clone();
        *tag_name = if command.name == command.text
            || command.name == sender_ui::first_line(&command.text)
        {
            String::new()
        } else {
            command.name.clone()
        };
        *ending = command.ending;
        self.sender_ending = command.ending;
        self.sender_editing = Some(command);
    }

    fn cancel_sender_edit(&mut self, command_text: &mut String, tag_name: &mut String) {
        if let Some((text, tag, ending)) = self.sender_draft.take() {
            *command_text = text;
            *tag_name = tag;
            self.sender_ending = ending;
        }
        self.sender_editing = None;
    }

    fn draw_status_bar(&mut self, ui: &mut egui::Ui, p: Palette) {
        let top = ui.max_rect().top();
        ui.painter().line_segment(
            [
                egui::pos2(ui.max_rect().left(), top + 0.5),
                egui::pos2(ui.max_rect().right(), top + 0.5),
            ],
            egui::Stroke::new(1.0, p.border),
        );
        let filer_path = self.active_tab().map(|tab| tab.local.path.clone());
        ui.horizontal_top(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "Filer: {}",
                    filer_path.unwrap_or_else(|| "—".into())
                ))
                .size(11.0)
                .color(p.faint),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                let protocol = self
                    .active_tab()
                    .map(|tab| tab.info.protocol.as_str())
                    .unwrap_or("shell");
                ui.label(
                    egui::RichText::new(format!(
                        "{}    {}",
                        protocol,
                        chrono::Local::now().format("%Y/%m/%d %H:%M")
                    ))
                    .size(11.0)
                    .color(p.faint),
                );
            });
        });
    }

    fn draw_workspace(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(self.settings.theme);
        if self.split.is_some() {
            self.sync_active_to_pane();
        }
        if self.tabs.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(90.0);
                ui.label(
                    egui::RichText::new(icons::TERMINAL)
                        .family(egui::FontFamily::Name(theme::ICON_FONT.into()))
                        .size(34.0)
                        .color(p.faint),
                );
                ui.add_space(8.0);
                ui.heading(i18n::tr("EdgeTerm"));
                ui.label(
                    egui::RichText::new(
                        "Press Alt+N for a new session, or pick one from the Session panel.",
                    )
                    .color(p.dim),
                );
                ui.add_space(18.0);
                if ui.button(i18n::tr("New Session")).clicked() {
                    self.new_profile(SessionKind::Ssh);
                }
            });
            return;
        }
        let mut close_ids: Option<Vec<String>> = None;
        let mut tab_menu: Option<TabMenuAction> = None;
        let tab_bar_height = 35.0;
        let tab_width = 190.0;
        let (tab_rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), tab_bar_height),
            egui::Sense::hover(),
        );
        ui.painter().rect_filled(tab_rect, 0.0, p.panel_alt);
        ui.painter().line_segment(
            [
                egui::pos2(tab_rect.left(), tab_rect.bottom() - 0.5),
                egui::pos2(tab_rect.right(), tab_rect.bottom() - 0.5),
            ],
            egui::Stroke::new(1.0, p.border),
        );
        let max_scroll = (self.tabs.len() as f32 * tab_width - tab_rect.width()).max(0.0);
        if self.tab_drag.is_none() {
            if let Some(active) = self.active {
                let start = active as f32 * tab_width;
                let end = start + tab_width;
                if start < self.tab_scroll {
                    self.tab_scroll = start;
                } else if end > self.tab_scroll + tab_rect.width() {
                    self.tab_scroll = end - tab_rect.width();
                }
            }
        }
        if max_scroll > 0.0 && ui.rect_contains_pointer(tab_rect) {
            let delta = ui.input(|i| i.smooth_scroll_delta.y);
            if delta != 0.0 {
                self.tab_scroll = (self.tab_scroll - delta).clamp(0.0, max_scroll);
            }
        }
        self.tab_scroll = self.tab_scroll.clamp(0.0, max_scroll);
        let tab_layout = egui::Layout::left_to_right(egui::Align::Center);
        let mut tab_ui = ui.new_child(egui::UiBuilder::new().max_rect(tab_rect).layout(tab_layout));
        tab_ui.set_clip_rect(tab_rect);
        let tab_count = self.tabs.len();
        let mut clicked_tab: Option<usize> = None;
        for (index, tab) in self.tabs.iter().enumerate() {
            let full_rect = egui::Rect::from_min_size(
                tab_rect.min + egui::vec2(index as f32 * tab_width - self.tab_scroll, 0.0),
                egui::vec2(tab_width, tab_bar_height),
            );
            let rect = full_rect.intersect(tab_rect);
            if rect.width() <= 0.0 {
                continue;
            }
            let selected = self.active == Some(index);
            let session_color = tab
                .info
                .color
                .as_deref()
                .and_then(theme::parse_css_color)
                .unwrap_or_else(|| session_color(&tab.info.id));
            let response = tab_ui.allocate_rect(rect, egui::Sense::click_and_drag());
            if response.clicked() {
                clicked_tab = Some(index);
            }
            if response.drag_started() {
                if let Some(pointer) = tab_ui.input(|i| i.pointer.interact_pos()) {
                    self.tab_drag = Some(TabDrag {
                        id: tab.info.id.clone(),
                        grab_x: (pointer.x - full_rect.left()).clamp(0.0, tab_width),
                    });
                }
            }
            let title: String = tab.info.name.chars().take(24).collect();
            let state_color = match tab.activity {
                TabActivity::Running => Color32::from_rgb(96, 165, 250),
                TabActivity::Complete => Color32::from_rgb(74, 222, 128),
                TabActivity::Idle => match tab.state.as_str() {
                    "connected" => session_color,
                    "connecting" => p.yellow,
                    _ => p.faint,
                },
            };
            let dragging = self
                .tab_drag
                .as_ref()
                .is_some_and(|drag| drag.id == tab.info.id);
            if dragging {
                if let Some(drag) = self.tab_drag.as_ref() {
                    let pointer_x = tab_ui
                        .input(|i| i.pointer.latest_pos())
                        .map(|pointer| pointer.x)
                        .unwrap_or(full_rect.left() + drag.grab_x);
                    let desired_left = pointer_x - drag.grab_x;
                    let max_left = (tab_rect.right() - tab_width).max(tab_rect.left());
                    let visual_rect = egui::Rect::from_min_size(
                        egui::pos2(
                            desired_left.clamp(tab_rect.left(), max_left),
                            full_rect.top(),
                        ),
                        full_rect.size(),
                    );
                    let painter = ui.ctx().layer_painter(egui::LayerId::new(
                        egui::Order::Tooltip,
                        egui::Id::unique("tab-drag-ghost"),
                    ));
                    paint_tab_surface(
                        &painter,
                        visual_rect,
                        index,
                        &title,
                        session_color,
                        selected,
                        false,
                        state_color,
                        self.settings.panel_font_size,
                        &p,
                    );
                    painter.text(
                        egui::pos2(visual_rect.right() - 22.0, visual_rect.center().y),
                        egui::Align2::CENTER_CENTER,
                        icons::CLOSE,
                        egui::FontId::new(12.0, egui::FontFamily::Name(theme::ICON_FONT.into())),
                        p.faint,
                    );
                }
                continue;
            }
            paint_tab_surface(
                tab_ui.painter(),
                full_rect,
                index,
                &title,
                session_color,
                selected,
                response.hovered(),
                state_color,
                self.settings.panel_font_size,
                &p,
            );
            let close_rect = egui::Rect::from_center_size(
                egui::pos2(full_rect.right() - 22.0, full_rect.center().y),
                egui::vec2(20.0, 20.0),
            );
            let close_visible = close_rect.intersect(tab_rect);
            if close_visible.width() > 0.0 {
                let close_response = tab_ui.allocate_rect(close_visible, egui::Sense::click());
                if close_response.hovered() {
                    tab_ui
                        .painter()
                        .circle_filled(close_rect.center(), 9.0, p.hover);
                }
                tab_ui.painter().text(
                    close_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    icons::CLOSE,
                    egui::FontId::new(12.0, egui::FontFamily::Name(theme::ICON_FONT.into())),
                    p.faint,
                );
                if close_response.clicked() {
                    close_ids = Some(vec![tab.info.id.clone()]);
                }
            }
            response.context_menu(|ui| {
                if ui.button(i18n::tr("Save Session…")).clicked() {
                    tab_menu = Some(TabMenuAction::Save(index));
                    ui.close();
                }
                if ui.button(i18n::tr("Duplicate Tab")).clicked() {
                    tab_menu = Some(TabMenuAction::Duplicate(index));
                    ui.close();
                }
                ui.separator();
                if ui.button(i18n::tr("Close Session")).clicked() {
                    tab_menu = Some(TabMenuAction::Close(index));
                    ui.close();
                }
                if tab_count > 1 {
                    if ui.button(i18n::tr("Close Other Sessions")).clicked() {
                        tab_menu = Some(TabMenuAction::CloseOthers(index));
                        ui.close();
                    }
                    if index > 0 && ui.button(i18n::tr("Close Sessions to the Left")).clicked() {
                        tab_menu = Some(TabMenuAction::CloseLeft(index));
                        ui.close();
                    }
                    if index + 1 < tab_count
                        && ui.button(i18n::tr("Close Sessions to the Right")).clicked()
                    {
                        tab_menu = Some(TabMenuAction::CloseRight(index));
                        ui.close();
                    }
                    if ui.button(i18n::tr("Close All Sessions")).clicked() {
                        tab_menu = Some(TabMenuAction::CloseAll);
                        ui.close();
                    }
                }
                ui.separator();
                if matches!(tab.state.as_str(), "closed" | "error") {
                    if ui.button(i18n::tr("Reconnect")).clicked() {
                        tab_menu = Some(TabMenuAction::Reconnect(index));
                        ui.close();
                    }
                } else if ui.button(i18n::tr("Disconnect")).clicked() {
                    tab_menu = Some(TabMenuAction::Disconnect(index));
                    ui.close();
                }
            });
        }
        if let Some(index) = clicked_tab {
            self.bind_tab_to_focused_pane(index);
        }
        if self.tab_drag.is_some() {
            let (pointer, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
            if !down {
                self.tab_drag = None;
            } else if let (Some(pointer), Some((id, grab_x))) = (
                pointer,
                self.tab_drag
                    .as_ref()
                    .map(|drag| (drag.id.clone(), drag.grab_x)),
            ) {
                if pointer.x < tab_rect.left() + 24.0 {
                    self.tab_scroll = (self.tab_scroll - 10.0).clamp(0.0, max_scroll);
                } else if pointer.x > tab_rect.right() - 24.0 {
                    self.tab_scroll = (self.tab_scroll + 10.0).clamp(0.0, max_scroll);
                }
                if let Some(current) = self.tabs.iter().position(|tab| tab.info.id == id) {
                    let centre = pointer.x - grab_x + tab_width / 2.0;
                    let mut target = 0;
                    for index in 0..self.tabs.len() {
                        if index == current {
                            continue;
                        }
                        let other_left =
                            tab_rect.left() + index as f32 * tab_width - self.tab_scroll;
                        if centre > other_left + tab_width / 2.0 {
                            target += 1;
                        }
                    }
                    if target != current {
                        self.move_tab(&id, target);
                    }
                }
            }
        }
        if let Some(ids) = close_ids {
            self.request_close_tabs(ids);
        }
        if let Some(action) = tab_menu {
            match action {
                TabMenuAction::Close(index) => {
                    let id = self.tabs[index].info.id.clone();
                    self.request_close_tabs(vec![id]);
                }
                TabMenuAction::CloseOthers(index) => {
                    let ids: Vec<String> = self
                        .tabs
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i != index)
                        .map(|(_, tab)| tab.info.id.clone())
                        .collect();
                    self.request_close_tabs(ids);
                }
                TabMenuAction::CloseLeft(index) => {
                    let ids: Vec<String> = self.tabs[..index]
                        .iter()
                        .map(|tab| tab.info.id.clone())
                        .collect();
                    self.request_close_tabs(ids);
                }
                TabMenuAction::CloseRight(index) => {
                    let ids: Vec<String> = self.tabs[index + 1..]
                        .iter()
                        .map(|tab| tab.info.id.clone())
                        .collect();
                    self.request_close_tabs(ids);
                }
                TabMenuAction::CloseAll => {
                    let ids: Vec<String> =
                        self.tabs.iter().map(|tab| tab.info.id.clone()).collect();
                    self.request_close_tabs(ids);
                }
                TabMenuAction::Duplicate(index) => {
                    let profile = self.tabs[index].profile.clone();
                    self.open_profile(profile);
                }
                TabMenuAction::Reconnect(index) => self.reconnect(index),
                TabMenuAction::Disconnect(index) => self.disconnect(index),
                TabMenuAction::Save(index) => {
                    let profile = self.tabs[index].profile.clone();
                    self.profile_dialog_tab = Some(self.tabs[index].info.id.clone());
                    self.profile_dialog = Some(ProfileDialog::edit(&profile));
                }
            }
        }
        let refocus = self.refocus_terminal;
        self.refocus_terminal = false;
        if self.split.is_some() {
            self.sync_active_to_pane();
        }
        if let Some(split) = self.split.clone() {
            let primary = self
                .tabs
                .iter()
                .position(|tab| tab.info.id == split.primary_tab);
            let secondary = self
                .tabs
                .iter()
                .position(|tab| tab.info.id == split.secondary_tab);
            if let (Some(primary), Some(secondary)) = (primary, secondary) {
                let available = ui.available_rect_before_wrap();
                let gap = 5.0;
                let (first, second, splitter) = match split.direction {
                    SplitDirection::Right => {
                        let width = (available.width() - gap).max(0.0);
                        let first_width = width * split.ratio;
                        let first = egui::Rect::from_min_max(
                            available.min,
                            egui::pos2(available.left() + first_width, available.bottom()),
                        );
                        let splitter = egui::Rect::from_min_max(
                            egui::pos2(first.right(), available.top()),
                            egui::pos2(first.right() + gap, available.bottom()),
                        );
                        let second = egui::Rect::from_min_max(
                            egui::pos2(splitter.right(), available.top()),
                            available.max,
                        );
                        (first, second, splitter)
                    }
                    SplitDirection::Down => {
                        let height = (available.height() - gap).max(0.0);
                        let first_height = height * split.ratio;
                        let first = egui::Rect::from_min_max(
                            available.min,
                            egui::pos2(available.right(), available.top() + first_height),
                        );
                        let splitter = egui::Rect::from_min_max(
                            egui::pos2(available.left(), first.bottom()),
                            egui::pos2(available.right(), first.bottom() + gap),
                        );
                        let second = egui::Rect::from_min_max(
                            egui::pos2(available.left(), splitter.bottom()),
                            available.max,
                        );
                        (first, second, splitter)
                    }
                };
                let mut focus_change: Option<bool> = None;
                for (rect, index, is_secondary) in
                    [(first, primary, false), (second, secondary, true)]
                {
                    let focused = split.focus_secondary == is_secondary;
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(rect)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    child.set_clip_rect(rect);
                    let clicked =
                        self.draw_workspace_body(&mut child, index, focused, refocus && focused);
                    if clicked && !focused {
                        focus_change = Some(is_secondary);
                    }
                }
                self.paint_splitter(ui, splitter, split.direction, &available);
                if let Some(secondary_focus) = focus_change {
                    if let Some(active_split) = self.split.as_mut() {
                        active_split.focus_secondary = secondary_focus;
                    }
                    self.refocus_terminal = true;
                    self.sync_active_to_pane();
                }
                return;
            } else {
                self.split = None;
            }
        }
        let active = self.active.unwrap_or(0);
        self.draw_workspace_body(ui, active, true, refocus);
    }

    fn draw_workspace_body(
        &mut self,
        ui: &mut egui::Ui,
        active: usize,
        pane_focused: bool,
        refocus: bool,
    ) -> bool {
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
            return false;
        }
        let mut clicked = false;
        let mut reconnect = false;
        let mut terminal_notice = None;
        let clipboard_mode = self.settings.program_clipboard;
        let gutter_mode = self.settings.gutter_mode;
        let gutter_font_size = (self.settings.terminal_font_size - 1.0).max(8.0);
        let gutter_palette = theme::palette(self.settings.theme);
        let gutter_bg_alpha = if self.background_active() {
            self.settings.terminal_background_opacity
        } else {
            255
        };
        let mut clipboard_prompt: Option<(String, String)> = None;
        let suggestions_enabled = self.settings.suggestions_enabled;
        let paste_warning = self.settings.paste_warning;
        let modal_open = self.modal_open();
        let mut pending_paste: Option<(String, String)> = None;
        let history_entries = std::mem::take(&mut self.history_entries);
        let mut record_request: Option<(String, String)> = None;
        let mut forget_request: Option<String> = None;
        {
            let tab = &mut self.tabs[active];
            if pane_focused && tab.activity == TabActivity::Complete {
                tab.activity = TabActivity::Idle;
            }
            if tab.is_file_session() {
                ui.heading(format!("{} files", tab.info.name));
                ui.label(format!("{} · {}", tab.info.address, tab.state));
                if let Some(message) = &tab.message {
                    ui.colored_label(Color32::LIGHT_RED, message);
                }
                return false;
            } else if let Some(runtime) = &mut tab.runtime {
                let locked = matches!(tab.state.as_str(), "closed" | "error");
                if locked {
                    if pane_focused
                        && tab.terminal_focused
                        && ui.input(|input| input.events.iter().any(is_plain_enter))
                    {
                        reconnect = true;
                    }
                    ui.ctx().input_mut(|input| {
                        input.events.retain(|event| {
                            !matches!(
                                event,
                                egui::Event::Key { .. }
                                    | egui::Event::Text(_)
                                    | egui::Event::Paste(_)
                                    | egui::Event::MiddleClickPaste { .. }
                            )
                        });
                    });
                }
                let mut transfer_active = runtime.input_mut().has_xmodem_transfer();
                if pane_focused
                    && !locked
                    && tab.state == "connected"
                    && tab.terminal_focused
                    && ui.input(|input| input.events.iter().any(is_enter_press))
                {
                    tab.activity = TabActivity::Running;
                }
                if suggestions_enabled && pane_focused && !modal_open && !locked && !transfer_active
                {
                    if runtime.search_bar_mut().open {
                        tab.suggestion_candidates.clear();
                        tab.suggestion_index = None;
                    } else if tab.terminal_focused {
                        let snapshot = runtime.terminal().active_snapshot();
                        let alt_screen = snapshot.is_alt_screen;
                        let cursor_abs = snapshot.top_abs_line.0 + u64::from(snapshot.cursor.row);
                        let cursor_col = snapshot.cursor.col;
                        let current_input = tab
                            .suggestion_anchor
                            .and_then(|anchor| suggestion_input_from_snapshot(&snapshot, anchor));
                        drop(snapshot);
                        if alt_screen {
                            tab.suggestion_anchor = None;
                            tab.suggestion_dismissed.clear();
                            tab.suggestion_input.clear();
                            tab.suggestion_candidates.clear();
                            tab.suggestion_index = None;
                        } else {
                            let candidates_len = tab.suggestion_candidates.len();
                            let candidate_commands: Vec<String> = tab
                                .suggestion_candidates
                                .iter()
                                .map(|candidate| candidate.command.clone())
                                .collect();
                            let mut popup_index = tab.suggestion_index;
                            let mut dismiss = false;
                            let mut accept_key = None;
                            let mut forget_index = None;
                            let mut typed_data = false;
                            let mut enter_pressed = false;
                            let mut ctrl_c = false;
                            let mut multi_line = false;
                            ui.ctx().input_mut(|input| {
                                input.events.retain(|event| {
                                    match event {
                                        egui::Event::Key {
                                            key,
                                            pressed: true,
                                            repeat: false,
                                            modifiers,
                                            ..
                                        } => {
                                            let plain = !modifiers.ctrl
                                                && !modifiers.alt
                                                && !modifiers.mac_cmd
                                                && !modifiers.shift;
                                            if candidates_len > 0 && plain {
                                                match key {
                                                    egui::Key::Escape => {
                                                        dismiss = true;
                                                        return false;
                                                    }
                                                    egui::Key::ArrowDown => {
                                                        popup_index = Some(match popup_index {
                                                            Some(index) => {
                                                                (index + 1).min(candidates_len - 1)
                                                            }
                                                            None => 0,
                                                        });
                                                        return false;
                                                    }
                                                    egui::Key::ArrowUp if popup_index.is_some() => {
                                                        popup_index = Some(
                                                            popup_index
                                                                .unwrap_or(0)
                                                                .saturating_sub(1),
                                                        );
                                                        return false;
                                                    }
                                                    egui::Key::Enter | egui::Key::Tab
                                                        if popup_index.is_some() =>
                                                    {
                                                        accept_key = popup_index;
                                                        return false;
                                                    }
                                                    _ => {}
                                                }
                                            }
                                            if popup_index.is_some()
                                                && modifiers.shift
                                                && !modifiers.ctrl
                                                && !modifiers.alt
                                                && !modifiers.mac_cmd
                                                && (*key == egui::Key::Delete
                                                    || (cfg!(target_os = "macos")
                                                        && *key == egui::Key::Backspace))
                                            {
                                                forget_index = popup_index;
                                                return false;
                                            }
                                            match key {
                                                egui::Key::Enter
                                                    if !modifiers.ctrl
                                                        && !modifiers.alt
                                                        && !modifiers.mac_cmd
                                                        && !modifiers.shift =>
                                                {
                                                    enter_pressed = true;
                                                }
                                                egui::Key::Backspace
                                                | egui::Key::Delete
                                                | egui::Key::Tab
                                                | egui::Key::ArrowLeft
                                                | egui::Key::ArrowRight
                                                | egui::Key::ArrowUp
                                                | egui::Key::ArrowDown
                                                | egui::Key::Home
                                                | egui::Key::End => {
                                                    typed_data = true;
                                                }
                                                egui::Key::C
                                                    if modifiers.ctrl
                                                        && !modifiers.shift
                                                        && !modifiers.alt
                                                        && !modifiers.mac_cmd =>
                                                {
                                                    ctrl_c = true;
                                                }
                                                _ => {}
                                            }
                                        }
                                        egui::Event::Text(text) => {
                                            if !text.is_empty() {
                                                typed_data = true;
                                                if text.contains('\r') || text.contains('\n') {
                                                    multi_line = true;
                                                }
                                            }
                                        }
                                        egui::Event::Paste(text) => {
                                            if text.contains('\r') || text.contains('\n') {
                                                typed_data = true;
                                                multi_line = true;
                                            } else if !text.is_empty() {
                                                typed_data = true;
                                            }
                                        }
                                        _ => {}
                                    }
                                    true
                                });
                            });
                            if dismiss {
                                tab.suggestion_dismissed = tab.suggestion_input.clone();
                                tab.suggestion_candidates.clear();
                                tab.suggestion_index = None;
                            } else if let Some(index) = accept_key {
                                if let Some(candidate) =
                                    tab.suggestion_candidates.get(index).cloned()
                                {
                                    accept_suggestion_data(
                                        runtime,
                                        &tab.suggestion_input,
                                        &candidate,
                                        tab.profile.backspace.as_deref() == Some("controlH"),
                                    );
                                    tab.suggestion_dismissed = candidate.command.clone();
                                    tab.suggestion_candidates.clear();
                                    tab.suggestion_index = None;
                                }
                            } else if let Some(index) = forget_index {
                                if let Some(command) = candidate_commands.get(index).cloned() {
                                    tab.suggestion_candidates
                                        .retain(|candidate| candidate.command != command);
                                    if tab.suggestion_candidates.is_empty() {
                                        tab.suggestion_index = None;
                                    } else if let Some(selected) = tab.suggestion_index.as_mut() {
                                        if *selected >= tab.suggestion_candidates.len() {
                                            *selected = tab.suggestion_candidates.len() - 1;
                                        }
                                    }
                                    forget_request = Some(command);
                                }
                            } else {
                                tab.suggestion_index = popup_index;
                            }
                            if ctrl_c || multi_line {
                                tab.suggestion_anchor = None;
                                tab.suggestion_dismissed.clear();
                                tab.suggestion_input.clear();
                                tab.suggestion_candidates.clear();
                                tab.suggestion_index = None;
                            } else if enter_pressed {
                                if let Some(command) = current_input
                                    .as_deref()
                                    .and_then(suggestions::clean_command)
                                {
                                    let host =
                                        format!("{}:{}", tab.info.protocol, tab.info.address);
                                    record_request = Some((command, host));
                                }
                                tab.suggestion_anchor = None;
                                tab.suggestion_dismissed.clear();
                                tab.suggestion_input.clear();
                                tab.suggestion_candidates.clear();
                                tab.suggestion_index = None;
                            } else if typed_data && tab.suggestion_anchor.is_none() {
                                tab.suggestion_anchor = Some((cursor_abs, cursor_col));
                            }
                        }
                    }
                } else {
                    tab.suggestion_candidates.clear();
                    tab.suggestion_index = None;
                }
                let response = show_terminal_with_gutter(
                    ui,
                    runtime,
                    &mut tab.gutter,
                    gutter_mode,
                    gutter_font_size,
                    &gutter_palette,
                    gutter_bg_alpha,
                );
                if refocus {
                    response.response.request_focus();
                }
                if !pane_focused
                    && response.response.hovered()
                    && ui.input(|input| input.pointer.primary_pressed())
                {
                    clicked = true;
                }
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
                        TerminalEvent::TitleChanged(title) => {
                            tab.terminal_title = if title.trim().is_empty() {
                                None
                            } else {
                                Some(title)
                            };
                        }
                        TerminalEvent::Notification { title, body } => {
                            terminal_notice = Some(if title.is_empty() {
                                body
                            } else {
                                format!("{title}: {body}")
                            });
                        }
                        TerminalEvent::ClipboardWrite(text) => match clipboard_mode {
                            ProgramClipboardMode::Ask if tab.program_clipboard_allowed => {
                                ui.ctx().copy_text(text);
                            }
                            ProgramClipboardMode::Ask => {
                                clipboard_prompt = Some((tab.info.id.clone(), text));
                            }
                            _ => {}
                        },
                        TerminalEvent::CommandFinished { .. } => {
                            tab.activity = if pane_focused {
                                TabActivity::Idle
                            } else {
                                TabActivity::Complete
                            };
                        }
                        _ => {}
                    }
                }
                if let Some(error) = runtime.take_io_error()
                    && !error.is_closed()
                {
                    tab.message = Some(error.to_string());
                }
                let transfer_notices = runtime.input_mut().take_xmodem_notices();
                if let Some(notice) = transfer_notices.last() {
                    terminal_notice = Some(notice.message.clone());
                    if notice.kind == XmodemNoticeKind::Error {
                        tab.message = Some(notice.message.clone());
                    }
                }
                transfer_active = runtime.input_mut().has_xmodem_transfer();
                if transfer_active {
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                }
                let blocked_pastes = runtime.take_blocked_pastes();
                if !modal_open && !locked && !transfer_active {
                    for text in blocked_pastes {
                        match paste::plan_paste(&text, paste_warning, true) {
                            PastePlan::Paste(text) => {
                                if let Some(error) = paste_into_runtime(runtime, &text) {
                                    tab.message = Some(error);
                                }
                            }
                            PastePlan::Confirm => {
                                if pending_paste.is_none() {
                                    pending_paste = Some((tab.info.id.clone(), text));
                                }
                            }
                        }
                    }
                }
                if suggestions_enabled
                    && pane_focused
                    && !modal_open
                    && !locked
                    && !transfer_active
                    && !runtime.search_bar_mut().open
                {
                    let snapshot = runtime.terminal().active_snapshot();
                    let mut input_now = None;
                    let mut hide = false;
                    if snapshot.is_alt_screen {
                        hide = true;
                        tab.suggestion_anchor = None;
                    } else if let Some(anchor) = tab.suggestion_anchor {
                        input_now = suggestion_input_from_snapshot(&snapshot, anchor)
                            .filter(|input| !input.is_empty());
                        if input_now.is_none() {
                            hide = true;
                        }
                    } else {
                        hide = true;
                    }
                    if let Some(input) = input_now {
                        if input == tab.suggestion_dismissed {
                            hide = true;
                        } else if input != tab.suggestion_input {
                            tab.suggestion_input = input.clone();
                            let host = format!("{}:{}", tab.info.protocol, tab.info.address);
                            tab.suggestion_candidates =
                                suggestions::suggest(&history_entries, &input, &host);
                            tab.suggestion_index = None;
                        }
                    }
                    if hide {
                        tab.suggestion_candidates.clear();
                        tab.suggestion_index = None;
                    }
                    let mut clicked = None;
                    let mut remove_clicked = None;
                    if !tab.suggestion_candidates.is_empty()
                        && let Some(anchor) = tab.suggestion_anchor
                    {
                        let anchor_row = anchor.0.checked_sub(snapshot.top_abs_line.0);
                        if let Some(anchor_row) =
                            anchor_row.filter(|row| *row < u64::from(snapshot.rows))
                        {
                            let screen_rect = response.response.rect;
                            let cell_width = response.cell_size.x.max(1.0);
                            let cell_height = response.cell_size.y.max(1.0);
                            let max_chars = tab
                                .suggestion_candidates
                                .iter()
                                .map(|candidate| candidate.command.chars().count())
                                .max()
                                .unwrap_or(0);
                            let max_width = (screen_rect.width() - 12.0).max(120.0);
                            let width = (max_chars as f32 * 7.2 + 36.0).max(180.0).min(max_width);
                            let height = tab.suggestion_candidates.len() as f32 * 22.0 + 8.0;
                            let left = (screen_rect.left() + f32::from(anchor.1) * cell_width)
                                .clamp(
                                    screen_rect.left(),
                                    (screen_rect.right() - width - 6.0).max(screen_rect.left()),
                                );
                            let mut top = screen_rect.top()
                                + (f32::from(snapshot.cursor.row) + 1.0) * cell_height
                                + 2.0;
                            if top + height > screen_rect.bottom() {
                                let above = screen_rect.top()
                                    + f32::from(snapshot.cursor.row) * cell_height
                                    - height
                                    - 2.0;
                                if above >= screen_rect.top() {
                                    top = above;
                                }
                            }
                            let _ = anchor_row;
                            let palette = gutter_palette;
                            let selected = tab.suggestion_index;
                            let input = tab.suggestion_input.clone();
                            egui::Area::new(egui::Id::unique(("term-suggest", &tab.info.id)))
                                .order(egui::Order::Foreground)
                                .movable(false)
                                .fixed_pos(egui::pos2(left, top))
                                .show(ui.ctx(), |ui| {
                                    egui::Frame::NONE
                                        .fill(with_alpha(palette.panel_alt, 235))
                                        .stroke(egui::Stroke::new(
                                            1.0,
                                            with_alpha(palette.border_strong, 180),
                                        ))
                                        .corner_radius(6)
                                        .inner_margin(3)
                                        .show(ui, |ui| {
                                            ui.set_width(width - 6.0);
                                            for (index, candidate) in
                                                tab.suggestion_candidates.iter().enumerate()
                                            {
                                                let (rect, row_response) = ui.allocate_exact_size(
                                                    egui::vec2(width - 6.0, 22.0),
                                                    egui::Sense::click(),
                                                );
                                                let is_selected = selected == Some(index);
                                                if is_selected || row_response.hovered() {
                                                    ui.painter().rect_filled(
                                                        rect,
                                                        4.0,
                                                        if is_selected {
                                                            with_alpha(palette.accent, 50)
                                                        } else {
                                                            with_alpha(palette.fg, 18)
                                                        },
                                                    );
                                                }
                                                let match_end = candidate.match_start + input.len();
                                                let mut job = egui::text::LayoutJob::default();
                                                job.wrap.max_width = width - 34.0;
                                                job.wrap.max_rows = 1;
                                                job.wrap.break_anywhere = true;
                                                for (text, color) in [
                                                    (
                                                        &candidate.command[..candidate.match_start],
                                                        palette.fg,
                                                    ),
                                                    (
                                                        &candidate.command
                                                            [candidate.match_start..match_end],
                                                        palette.accent,
                                                    ),
                                                    (&candidate.command[match_end..], palette.fg),
                                                ] {
                                                    if !text.is_empty() {
                                                        job.append(
                                                            text,
                                                            0.0,
                                                            egui::TextFormat {
                                                                font_id: egui::FontId::monospace(
                                                                    12.0,
                                                                ),
                                                                color,
                                                                ..Default::default()
                                                            },
                                                        );
                                                    }
                                                }
                                                let galley =
                                                    ui.fonts_mut(|fonts| fonts.layout_job(job));
                                                ui.painter().galley(
                                                    egui::pos2(
                                                        rect.left() + 8.0,
                                                        rect.center().y - galley.size().y * 0.5,
                                                    ),
                                                    galley,
                                                    palette.fg,
                                                );
                                                let remove_rect = egui::Rect::from_center_size(
                                                    egui::pos2(
                                                        rect.right() - 10.0,
                                                        rect.center().y,
                                                    ),
                                                    egui::vec2(16.0, 16.0),
                                                );
                                                let remove_response = ui.interact(
                                                    remove_rect,
                                                    ui.scope_id().with(("suggest-remove", index)),
                                                    egui::Sense::click(),
                                                );
                                                if is_selected || row_response.hovered() {
                                                    ui.painter().text(
                                                        remove_rect.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        "×",
                                                        egui::FontId::proportional(12.0),
                                                        if remove_response.hovered() {
                                                            palette.fg
                                                        } else {
                                                            palette.dim
                                                        },
                                                    );
                                                }
                                                if remove_response.clicked() {
                                                    remove_clicked = Some(index);
                                                } else if row_response.clicked() {
                                                    clicked = Some(index);
                                                }
                                            }
                                        });
                                });
                        }
                    }
                    drop(snapshot);
                    if let Some(index) = remove_clicked {
                        if let Some(candidate) = tab.suggestion_candidates.get(index).cloned() {
                            tab.suggestion_candidates
                                .retain(|entry| entry.command != candidate.command);
                            if tab.suggestion_candidates.is_empty() {
                                tab.suggestion_index = None;
                            } else if let Some(selected) = tab.suggestion_index.as_mut() {
                                if *selected >= tab.suggestion_candidates.len() {
                                    *selected = tab.suggestion_candidates.len() - 1;
                                }
                            }
                            forget_request = Some(candidate.command);
                        }
                    } else if let Some(index) = clicked {
                        if let Some(candidate) = tab.suggestion_candidates.get(index).cloned() {
                            accept_suggestion_data(
                                runtime,
                                &tab.suggestion_input,
                                &candidate,
                                tab.profile.backspace.as_deref() == Some("controlH"),
                            );
                            tab.suggestion_dismissed = candidate.command.clone();
                            tab.suggestion_candidates.clear();
                            tab.suggestion_index = None;
                        }
                    }
                }
            }
        }
        self.history_entries = history_entries;
        if let Some((session_id, text)) = pending_paste {
            self.paste_prompt = Some(PastePrompt::new(session_id, text));
        }
        if let Some((command, host)) = record_request {
            let _ = self.service.store.record_command(&command, &host);
            self.history_entries = self.service.store.list_command_history();
        }
        if let Some(command) = forget_request {
            let _ = self.service.store.delete_command_history(&command);
            self.history_entries = self.service.store.list_command_history();
        }
        if let Some((session_id, text)) = clipboard_prompt {
            let session = self
                .tabs
                .iter()
                .find(|tab| tab.info.id == session_id)
                .map(|tab| tab.info.name.clone())
                .unwrap_or_else(|| "a session".into());
            self.clipboard_prompt = Some(ClipboardWriteDialog {
                session_id,
                session,
                text,
                always: false,
            });
        }
        self.notice = terminal_notice.or(self.notice.take());
        let message = self.tabs[active].message.clone();
        let closed = matches!(self.tabs[active].state.as_str(), "closed" | "error");
        if closed {
            ui.horizontal_top(|ui| {
                if ui.button(i18n::tr("Reconnect")).clicked() {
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
        clicked
    }

    fn draw_filer(&mut self, ui: &mut egui::Ui) {
        let panel_rect = ui.max_rect();
        let Some(index) = self.active else {
            ui.add_space(12.0);
            ui.label(i18n::tr("Open a session to use the Filer."));
            return;
        };
        let p = theme::palette(self.settings.theme);
        let (remote, protocol) = {
            let tab = &self.tabs[index];
            (
                tab.supports_remote() && tab.state == "connected",
                tab.info.protocol.clone(),
            )
        };
        let badge = if remote { protocol.as_str() } else { "local" };
        panel_header(ui, "FILER", icons::FOLDER, p.filer, Some(badge), |_| {});
        if !remote {
            ui.add_space(4.0);
        }
        let key = FilerKey {
            session_id: self.tabs[index].info.id.clone(),
            kind: if remote {
                FilerKind::Remote
            } else {
                FilerKind::Local
            },
        };
        let mut actions = Vec::new();
        let mut open_paths = Vec::new();
        let mut open_remote = Vec::new();
        let open_with_apps = self.settings.open_with_apps.clone();
        let current_path = {
            let tab = &mut self.tabs[index];
            let state = if remote {
                &mut tab.remote
            } else {
                &mut tab.local
            };
            filer::file_table(ui, state, remote, p, &open_with_apps, |event| match event {
                filer::FileTableEvent::Open(entry) if entry.is_dir => {
                    actions.push((key.clone(), FileAction::Go(entry.path.clone())))
                }
                filer::FileTableEvent::Open(entry) if !remote => {
                    open_paths.push(entry.path.clone())
                }
                filer::FileTableEvent::Open(entry) => open_remote.push(entry.clone()),
                filer::FileTableEvent::Action(action) => actions.push((key.clone(), action)),
            });
            let summary = filer::entry_summary(&state.entries);
            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                ui.add_space(3.0);
                ui.horizontal_top(|ui| {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(summary).size(10.0).color(p.faint));
                });
            });
            state.path.clone()
        };
        let (dropped_paths, hovering) = ui.input(|i| {
            let over = i
                .pointer
                .latest_pos()
                .is_some_and(|pointer| panel_rect.contains(pointer));
            let dropped = if over {
                i.raw
                    .dropped_files
                    .iter()
                    .map(|file| file.path().display().to_string())
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            (dropped, over && !i.raw.hovered_files.is_empty())
        });
        if hovering {
            let painter = ui.painter();
            painter.rect_filled(panel_rect, 0.0, theme::tint(p.accent, 24));
            painter.rect_stroke(
                panel_rect.shrink(1.0),
                0.0,
                egui::Stroke::new(1.5, p.accent),
                egui::StrokeKind::Inside,
            );
            painter.text(
                panel_rect.center(),
                egui::Align2::CENTER_CENTER,
                if remote {
                    "Drop to upload"
                } else {
                    "Drop to copy here"
                },
                egui::FontId::proportional(self.settings.panel_font_size + 1.0),
                p.fg,
            );
        }
        if !dropped_paths.is_empty() {
            self.handle_filer_drop(key.clone(), remote, current_path, dropped_paths);
        }
        for path in open_paths {
            if let Err(error) = opener::open(path) {
                self.error = Some(error.to_string());
            }
        }
        for entry in open_remote {
            self.open_remote_entry(key.clone(), entry);
        }
        for (key, action) in actions {
            let ctx = ui.ctx().clone();
            self.file_action(&ctx, key, action);
        }
    }

    fn handle_filer_drop(
        &mut self,
        key: FilerKey,
        remote: bool,
        destination: String,
        paths: Vec<String>,
    ) {
        if destination.is_empty() {
            self.error = Some("No folder is open yet".into());
            return;
        }
        if remote {
            for path in paths {
                self.upload_selected(key.clone(), path);
            }
            return;
        }
        for source in paths {
            let service = self.service.clone();
            let tx = self.tx.clone();
            let key = key.clone();
            let destination = destination.clone();
            let session_id = key.session_id.clone();
            self.runtime.spawn(async move {
                match service.local_copy_into(source, destination).await {
                    Ok(summary) => {
                        send_operation(tx.clone(), session_id, key, Ok(()));
                        if summary.files == 0 && summary.skipped > 0 {
                            let _ = tx.send(UiEvent::Error("Already in this folder".into()));
                        }
                    }
                    Err(error) => {
                        send_operation(tx, session_id, key, Err(error));
                    }
                }
            });
        }
    }

    fn file_action(&mut self, ctx: &egui::Context, key: FilerKey, action: FileAction) {
        let Some(tab) = self.tabs.iter().find(|t| t.info.id == key.session_id) else {
            return;
        };
        let state = match key.kind {
            FilerKind::Local => &tab.local,
            FilerKind::Remote => &tab.remote,
        };
        let current = state.path.clone();
        let selected_entries = state.selected_entries();
        let selected = selected_entries.first().cloned();
        let entries_snapshot = state.entries.clone();
        let session_name = tab.info.name.clone();
        match action {
            FileAction::Refresh => self.request_listing(key, current),
            FileAction::RevealCwd => {
                let service = self.service.clone();
                let tx = self.tx.clone();
                let session_id = key.session_id.clone();
                let task_key = key.clone();
                self.runtime.spawn(async move {
                    let result = service.sessions.query_cwd(&session_id).await;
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
            FileAction::CreateFile(name) => {
                let path = join_path(&current, &name, key.kind == FilerKind::Remote);
                if key.kind == FilerKind::Local {
                    if let Err(error) = self.service.local_create_file(&path) {
                        self.error = Some(error.to_string());
                    }
                    self.request_listing(key, current);
                } else {
                    let service = self.service.clone();
                    let tx = self.tx.clone();
                    let session_id = key.session_id.clone();
                    self.runtime.spawn(async move {
                        let result = service
                            .sftp(&session_id, SftpRequest::CreateFile { path })
                            .await
                            .map(|_| ());
                        send_operation(tx, session_id, key, result)
                    });
                }
            }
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
                let Some(from_entry) = selected else { return };
                let from = from_entry.path;
                if name.contains(['/', '\\'])
                    || name == "."
                    || name == ".."
                    || name.trim().is_empty()
                {
                    self.error = Some("Enter a single valid name, not a path".into());
                    return;
                }
                let to = join_path(&current, &name, key.kind == FilerKind::Remote);
                let exists = entries_snapshot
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
            }
            FileAction::OpenWith { path, program } => {
                let Some(entry) = entries_snapshot
                    .iter()
                    .find(|entry| entry.path == path)
                    .cloned()
                else {
                    return;
                };
                let program = match program {
                    Some(program) => Some(program),
                    None => match pick_open_with_program(&entry.name) {
                        Some(program) => Some(program),
                        None => return,
                    },
                };
                let Some(program) = program else {
                    return;
                };
                self.open_entry_with(ctx, key, entry, program);
            }
            FileAction::DeleteSelected => {
                if selected_entries.is_empty() {
                    return;
                }
                let location = if key.kind == FilerKind::Local {
                    "local".to_string()
                } else {
                    session_name
                };
                let entries: Vec<(String, bool)> = selected_entries
                    .iter()
                    .map(|entry| (entry.path.clone(), entry.is_dir))
                    .collect();
                let has_folder = selected_entries
                    .iter()
                    .any(|entry| entry.is_dir && !entry.is_symlink);
                let (title, message) = if let Some(entry) = selected_entries.first()
                    && selected_entries.len() == 1
                {
                    let kind = if entry.is_symlink {
                        "link"
                    } else if entry.is_dir {
                        "folder"
                    } else {
                        "file"
                    };
                    let title = match kind {
                        "folder" => "Delete Folder",
                        "link" => "Delete Link",
                        _ => "Delete File",
                    };
                    let hint = match kind {
                        "folder" => {
                            "The folder and everything inside it will be removed. This cannot be undone."
                        }
                        "link" => {
                            "Only the link itself is removed; what it points to is left alone. This cannot be undone."
                        }
                        _ => "The file will be removed. This cannot be undone.",
                    };
                    (
                        title.to_string(),
                        format!(
                            "Delete {kind} {}?\n{location} · {}\n{hint}",
                            entry.name, entry.path
                        ),
                    )
                } else {
                    let mut lines = vec![format!("Delete {} items?", selected_entries.len())];
                    for entry in selected_entries.iter().take(5) {
                        lines.push(entry.name.clone());
                    }
                    if selected_entries.len() > 5 {
                        lines.push(format!("… and {} more", selected_entries.len() - 5));
                    }
                    lines.push(
                        if has_folder {
                            "The selected items will be removed, including everything inside their folders. This cannot be undone."
                        } else {
                            "The selected files will be removed. This cannot be undone."
                        }
                        .to_string(),
                    );
                    (
                        format!("Delete {} Items", selected_entries.len()),
                        lines.join("\n"),
                    )
                };
                self.confirm = Some((
                    ConfirmDialog {
                        title,
                        message,
                        confirm: "Delete".into(),
                        dangerous: true,
                    },
                    ConfirmAction::DeleteEntries { key, entries },
                ));
            }
            FileAction::UploadFiles => {
                if let Some(paths) = rfd::FileDialog::new().pick_files() {
                    for path in paths {
                        self.upload_selected(key.clone(), path.display().to_string());
                    }
                }
            }
            FileAction::UploadFolder => {
                if let Some(path) = rfd::FileDialog::new().pick_folder() {
                    self.upload_selected(key, path.display().to_string());
                }
            }
            FileAction::DownloadSelected => {
                if selected_entries.is_empty() {
                    return;
                }
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    let folder = folder.display().to_string();
                    for entry in selected_entries {
                        self.download_selected(key.clone(), entry.path, folder.clone());
                    }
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

    fn open_entry_with(
        &mut self,
        ctx: &egui::Context,
        key: FilerKey,
        entry: FileEntry,
        program: String,
    ) {
        if key.kind == FilerKind::Local {
            match launch_with(&program, &entry.path) {
                Ok(()) => self.remember_open_with_app(ctx, &program),
                Err(error) => self.error = Some(error),
            }
            return;
        }
        self.remember_open_with_app(ctx, &program);
        self.open_remote_entry_with(key, entry, Some(program));
    }

    fn remember_open_with_app(&mut self, ctx: &egui::Context, program: &str) {
        let mut apps = vec![program.to_string()];
        apps.extend(
            self.settings
                .open_with_apps
                .iter()
                .filter(|known| known.as_str() != program)
                .cloned(),
        );
        apps.truncate(6);
        self.settings.open_with_apps = apps;
        self.save_settings(ctx);
    }

    fn open_remote_entry(&mut self, key: FilerKey, entry: FileEntry) {
        self.open_remote_entry_with(key, entry, None);
    }

    fn open_remote_entry_with(&mut self, key: FilerKey, entry: FileEntry, program: Option<String>) {
        if key.kind != FilerKind::Remote || entry.is_dir {
            return;
        }
        let target = match self
            .service
            .remote_edit_path(&key.session_id, &entry.path, &entry.name)
        {
            Ok(target) => target,
            Err(error) => {
                self.error = Some(error.to_string());
                return;
            }
        };
        if target.reuse {
            let result = match &program {
                Some(program) => launch_with(program, &target.path),
                None => opener::open(&target.path).map_err(|error| error.to_string()),
            };
            if let Err(error) = result {
                self.error = Some(error);
            }
            return;
        }
        if let Err(error) = self.service.prepare_download(&target.path) {
            self.error = Some(error.to_string());
            return;
        }
        let session_id = key.session_id.clone();
        let local = target.path.clone();
        let remote = entry.path.clone();
        let id = uuid::Uuid::new_v4().to_string();
        let progress = Arc::new(UiProgress::new(self.tx.clone(), id.clone()));
        let service = self.service.clone();
        let tx = self.tx.clone();
        let task_id = id.clone();
        let download_local = local.clone();
        let download_remote = remote.clone();
        self.runtime.spawn(async move {
            let result = service
                .transfer(&session_id, Some(task_id.clone()), move |cancel| {
                    SftpRequest::Download {
                        remote: download_remote,
                        local: download_local,
                        progress,
                        cancel,
                    }
                })
                .await;
            match &result {
                Ok(_) => {
                    if let Err(error) =
                        service.watch_remote_edit(session_id.clone(), local.clone(), remote)
                    {
                        let _ =
                            tx.send(UiEvent::Error(format!("Cannot watch remote file: {error}")));
                    } else {
                        let opened = match &program {
                            Some(program) => launch_with(program, &local),
                            None => opener::open(&local).map_err(|error| error.to_string()),
                        };
                        if let Err(error) = opened {
                            let _ = tx.send(UiEvent::Error(error));
                        }
                    }
                }
                Err(error) => {
                    let _ = tx.send(UiEvent::Error(format!(
                        "Could not download remote file: {error}"
                    )));
                }
            }
            let _ = tx.send(UiEvent::Job(JobResult {
                kind: JobKind::Transfer { id: task_id },
                result: result.map(|_| JobValue::Done).map_err(|e| e.to_string()),
            }));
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
        ui.horizontal_top(|ui| {
            ui.label(format!("Transfers: {}", self.transfers.progress.len()));
            if ui.button(i18n::tr("Refresh files")).clicked()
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
            ui.horizontal_top(|ui| {
                ui.label(&id[..id.len().min(8)]);
                if let Some(fraction) = fraction {
                    ui.add(
                        egui::ProgressBar::new(fraction).text(format!("{:.0}%", fraction * 100.0)),
                    );
                } else {
                    ui.spinner();
                    ui.label(filer::human_size(done));
                }
                if ui.button(i18n::tr("Cancel")).clicked() {
                    self.service.cancel_transfer(&id);
                }
            });
        }
    }

    fn draw_dialogs(&mut self, ctx: &egui::Context) {
        if let Some(action) = self
            .paste_prompt
            .as_mut()
            .and_then(|dialog| dialog.show(ctx))
        {
            let prompt = self.paste_prompt.take().expect("paste prompt");
            match action {
                PastePromptAction::Confirm { remember } => {
                    if remember && self.settings.paste_warning {
                        self.settings.paste_warning = false;
                        self.save_settings(ctx);
                    }
                    if let Some(tab) = self
                        .tabs
                        .iter_mut()
                        .find(|tab| tab.info.id == prompt.session_id)
                        && let Some(runtime) = &mut tab.runtime
                        && let Some(error) = paste_into_runtime(runtime, &prompt.text)
                    {
                        tab.message = Some(error);
                    }
                }
                PastePromptAction::Cancel => {}
            }
            self.refocus_terminal = true;
            ctx.request_repaint();
        }
        if let Some(action) = self
            .clipboard_prompt
            .as_mut()
            .and_then(|dialog| dialog.show(ctx))
        {
            let dialog = self.clipboard_prompt.take().expect("clipboard dialog");
            match action {
                ClipboardWriteAction::Allow { always } => {
                    if always {
                        self.settings.program_clipboard = ProgramClipboardMode::Allow;
                        self.save_settings(ctx);
                    }
                    if let Some(tab) = self
                        .tabs
                        .iter_mut()
                        .find(|tab| tab.info.id == dialog.session_id)
                    {
                        tab.program_clipboard_allowed = true;
                    }
                    ctx.copy_text(dialog.text);
                }
                ClipboardWriteAction::Deny => {}
            }
        }
        if let Some(group_action) = self
            .group_dialog
            .as_mut()
            .and_then(|dialog| dialog.show(ctx))
        {
            match group_action {
                GroupDialogAction::Cancel => {
                    self.group_dialog = None;
                }
                GroupDialogAction::Save {
                    id,
                    name,
                    kind,
                    parent_id,
                } => {
                    let creating = id.is_empty();
                    let group = SessionGroup {
                        id,
                        name,
                        kind,
                        parent_id: parent_id.clone(),
                    };
                    match self.service.store.save_group(group) {
                        Ok(saved) => {
                            self.groups = self.service.store.list_groups();
                            if creating {
                                if let Some(parent) = parent_id {
                                    self.expanded_groups.insert(parent);
                                }
                                self.expanded_groups.insert(saved.id);
                                self.collapsed_groups.remove(&format!("kind:{kind:?}"));
                            }
                            self.group_dialog = None;
                        }
                        Err(error) => {
                            if let Some(dialog) = self.group_dialog.as_mut() {
                                dialog.error = Some(error.to_string());
                            }
                        }
                    }
                }
            }
        }
        let mut session_defaults_changed = false;
        if let Some(dialog) = &mut self.profile_dialog {
            let pending_action = dialog.show(ctx, &self.groups, &self.profiles);
            if let Some(confirm_close) = dialog.close_default_update.take() {
                self.settings.close_confirm_default = confirm_close;
                session_defaults_changed = true;
            }
            if let Some(record) = dialog.record_default_update.take() {
                self.settings.record_default = record;
                session_defaults_changed = true;
            }
            if let Some(action) = pending_action {
                match action {
                    ProfileAction::Cancel => {
                        self.profile_dialog = None;
                        self.profile_dialog_tab = None;
                    }
                    ProfileAction::Save(profile) => match self.service.store.save(profile) {
                        Ok(saved) => {
                            self.profiles = self.service.store.list();
                            if let Some(tab_id) = self.profile_dialog_tab.take()
                                && let Some(tab) =
                                    self.tabs.iter_mut().find(|tab| tab.info.id == tab_id)
                            {
                                tab.profile = saved.clone();
                                tab.info.profile_id = Some(saved.id.clone());
                                tab.info.name = saved.name.clone();
                                tab.info.color = saved.color.clone();
                            }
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
                                self.profile_dialog_tab = None;
                                self.open_profile(profile);
                            }
                            Err(error) => self.error = Some(error.to_string()),
                        }
                    }
                }
            }
        }
        if session_defaults_changed {
            self.save_settings(ctx);
        }
        let groups = self.groups.clone();
        if let Some(action) = self
            .ssh_import_dialog
            .as_mut()
            .and_then(|dialog| dialog.show(ctx, &groups))
        {
            match action {
                SshImportAction::Cancel => self.ssh_import_dialog = None,
                SshImportAction::Import {
                    path,
                    aliases,
                    group_id,
                } => match self.finish_ssh_import(&path, &aliases, group_id) {
                    Ok(summary) => {
                        self.ssh_import_dialog = None;
                        let mut message = format!(
                            "Imported {} SSH hosts ({} updated)",
                            summary.added, summary.updated
                        );
                        if summary.jump_hosts > 0 {
                            message.push_str(&format!(", {} jump hosts", summary.jump_hosts));
                        }
                        if summary.jumps_ignored > 0 {
                            message.push_str(&format!(
                                ", {} multi-hop jumps ignored",
                                summary.jumps_ignored
                            ));
                        }
                        self.notice = Some(message);
                    }
                    Err(error) => {
                        if let Some(dialog) = self.ssh_import_dialog.as_mut() {
                            dialog.error = Some(error);
                        }
                    }
                },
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
                    ui.horizontal_top(|ui| {
                        if ui.button(i18n::tr("Accept and reconnect")).clicked() {
                            accept = Some(true);
                        }
                        if ui.button(i18n::tr("Cancel")).clicked() {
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
        if self.show_shortcuts {
            let mut open = true;
            let mut close = false;
            let mut draft = self
                .shortcut_draft
                .take()
                .unwrap_or_else(|| self.settings.shortcut_bindings());
            let mut recording = self.shortcut_recording.take();
            let mut notice = self.shortcut_notice.take();
            let was_recording = recording.is_some();
            if let Some(recording_command) = recording {
                ctx.input(|input| {
                    for event in &input.events {
                        let egui::Event::Key {
                            key,
                            pressed: true,
                            repeat: false,
                            modifiers,
                            ..
                        } = event
                        else {
                            continue;
                        };
                        if *key == egui::Key::Escape {
                            recording = None;
                            break;
                        }
                        let Some(chord) = shortcuts::chord_from_egui(*key, *modifiers) else {
                            continue;
                        };
                        if let Some(problem) = shortcuts::chord_problem(&chord) {
                            notice = Some(problem);
                            break;
                        }
                        let taken = ShortcutCommand::ALL.into_iter().find(|command| {
                            *command != recording_command
                                && shortcuts::same_chord(
                                    draft.get(command).unwrap_or(&None),
                                    &Some(chord.clone()),
                                )
                        });
                        draft.insert(recording_command, Some(chord.clone()));
                        if let Some(taken_command) = taken {
                            draft.insert(taken_command, None);
                        }
                        notice = taken.map(|taken_command| {
                            format!(
                                "{} was taken from {}.",
                                shortcuts::chord_label(&Some(chord.clone())),
                                taken_command.label()
                            )
                        });
                        recording = None;
                        break;
                    }
                });
            }
            if !was_recording
                && recording.is_none()
                && ctx.input(|input| input.key_pressed(egui::Key::Escape))
            {
                close = true;
            }
            let mut start_recording: Option<Option<ShortcutCommand>> = None;
            let mut clear_command = None;
            let mut reset = false;
            let mut apply = false;
            let mut cancel = false;
            egui::Window::new(i18n::tr("Keyboard Shortcuts"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(560.0)
                .show(ctx, |ui| {
                    ui.set_min_width(520.0);
                    egui::ScrollArea::vertical()
                        .max_height(430.0)
                        .show(ui, |ui| {
                            for command in ShortcutCommand::ALL {
                                ui.horizontal_top(|ui| {
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(310.0, 36.0),
                                        egui::Layout::top_down(egui::Align::LEFT),
                                        |ui| {
                                            ui.label(egui::RichText::new(command.label()).strong());
                                            ui.label(
                                                egui::RichText::new(command.hint())
                                                    .small()
                                                    .color(ui.visuals().weak_text_color()),
                                            );
                                        },
                                    );
                                    let armed = recording == Some(command);
                                    let binding = draft.get(&command).cloned().flatten();
                                    let has_binding = binding.is_some();
                                    let text = if armed {
                                        "Press keys…".to_string()
                                    } else {
                                        let label = shortcuts::chord_label(&binding);
                                        if label.is_empty() {
                                            "Unassigned".to_string()
                                        } else {
                                            label
                                        }
                                    };
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new(text).monospace(),
                                            )
                                            .min_size(egui::vec2(150.0, 24.0)),
                                        )
                                        .clicked()
                                    {
                                        if armed {
                                            start_recording = Some(None);
                                        } else {
                                            notice = None;
                                            start_recording = Some(Some(command));
                                        }
                                    }
                                    if ui
                                        .add_enabled(
                                            has_binding,
                                            egui::Button::new("×").min_size(egui::vec2(22.0, 24.0)),
                                        )
                                        .on_hover_text(i18n::tr("Remove shortcut"))
                                        .clicked()
                                    {
                                        clear_command = Some(command);
                                    }
                                });
                                ui.add_space(4.0);
                            }
                        });
                    if let Some(command) = clear_command {
                        draft.insert(command, None);
                        recording = None;
                        notice = None;
                    }
                    if let Some(command) = start_recording {
                        recording = command;
                        notice = None;
                    }
                    ui.add_space(4.0);
                    let status = if let Some(message) = &notice {
                        (message.clone(), egui::Color32::LIGHT_RED)
                    } else if recording.is_some() {
                        (
                            "Press the combination, or Esc to keep the current one.".into(),
                            ui.visuals().weak_text_color(),
                        )
                    } else {
                        (String::new(), ui.visuals().weak_text_color())
                    };
                    ui.label(egui::RichText::new(status.0).small().color(status.1));
                    ui.add_space(4.0);
                    ui.separator();
                    ui.label(egui::RichText::new(i18n::tr("Fixed")).strong());
                    ui.horizontal(|ui| {
                        let keys = if cfg!(target_os = "macos") {
                            "⌘1–⌘9"
                        } else {
                            "Alt+1–Alt+9"
                        };
                        ui.label(egui::RichText::new(keys).monospace());
                        ui.label(i18n::tr("Switch to tab N"));
                    });
                    ui.add_space(8.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(i18n::tr("Apply")).clicked() {
                            apply = true;
                        }
                        if ui.button(i18n::tr("Cancel")).clicked() {
                            cancel = true;
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            if ui.button(i18n::tr("Reset Defaults")).clicked() {
                                reset = true;
                            }
                        });
                    });
                });
            if reset {
                draft = shortcuts::defaults();
                recording = None;
                notice = None;
            }
            if apply {
                self.settings.set_shortcut_bindings(&draft);
                self.save_settings(ctx);
                close = true;
            }
            if close || cancel || !open {
                self.show_shortcuts = false;
                self.shortcut_draft = None;
                self.shortcut_recording = None;
                self.shortcut_notice = None;
            } else {
                self.shortcut_draft = Some(draft);
                self.shortcut_recording = recording;
                self.shortcut_notice = notice;
            }
        }
        if self.settings_draft.is_some() {
            let mut apply = false;
            let mut cancel = false;
            let mut reset = false;
            let mut choose_image = false;
            let mut remove_image = false;
            let image_error = self.settings_image_error.clone();
            let width = 560.0;
            if let Some(draft) = self.settings_draft.as_mut() {
                egui::Window::new(i18n::tr("Display Settings"))
                    .collapsible(false)
                    .resizable(true)
                    .default_width(width)
                    .show(ctx, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(540.0)
                            .show(ui, |ui| {
                                ui.label(egui::RichText::new(i18n::tr("Panels")).strong());
                                ui.label(
                                    egui::RichText::new(i18n::tr("Filer, Session, and Sender panels"))
                                        .small()
                                        .color(ui.visuals().weak_text_color()),
                                );
                                ui.horizontal_top(|ui| {
                                    ui.add(
                                        egui::Slider::new(&mut draft.panel_font_size, 9.0..=18.0)
                                            .show_value(false)
                                            .text("Panel font size"),
                                    );
                                    ui.add(
                                        egui::DragValue::new(&mut draft.panel_font_size)
                                            .speed(0.1)
                                            .range(9.0..=18.0),
                                    );
                                    ui.label("px");
                                });
                                ui.label(egui::RichText::new(i18n::tr("Interface font")).strong());
                                ui.label(
                                    egui::RichText::new(i18n::tr("Menus, tabs, panels and dialogs"))
                                        .small()
                                        .color(ui.visuals().weak_text_color()),
                                );
                                let mut family =
                                    draft.panel_font_family.clone().unwrap_or_default();
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut family)
                                            .desired_width(360.0)
                                            .hint_text("Platform default"),
                                    )
                                    .changed()
                                {
                                    let trimmed = family.trim().to_string();
                                    draft.panel_font_family =
                                        (!trimmed.is_empty()).then_some(trimmed);
                                }
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(i18n::tr("Buffer")).strong());
                                ui.label(
                                    egui::RichText::new(i18n::tr("Terminal output and its gutter"))
                                        .small()
                                        .color(ui.visuals().weak_text_color()),
                                );
                                ui.horizontal_top(|ui| {
                                    ui.add(
                                        egui::Slider::new(
                                            &mut draft.terminal_font_size,
                                            8.0..=32.0,
                                        )
                                        .show_value(false)
                                        .text("Buffer font size"),
                                    );
                                    ui.add(
                                        egui::DragValue::new(&mut draft.terminal_font_size)
                                            .speed(0.1)
                                            .range(8.0..=32.0),
                                    );
                                    ui.label("px");
                                });
                                ui.label(egui::RichText::new(i18n::tr("Buffer font")).strong());
                                ui.label(
                                    egui::RichText::new(i18n::tr("Terminal typeface; pick a monospaced one"))
                                        .small()
                                        .color(ui.visuals().weak_text_color()),
                                );
                                let mut family = draft.font_family.clone().unwrap_or_default();
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut family)
                                            .desired_width(360.0)
                                            .hint_text("Platform default"),
                                    )
                                    .changed()
                                {
                                    let trimmed = family.trim().to_string();
                                    draft.font_family = (!trimmed.is_empty()).then_some(trimmed);
                                }
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(i18n::tr("Cursor")).strong());
                                ui.label(
                                    egui::RichText::new(i18n::tr("Shape of the terminal cursor"))
                                        .small()
                                        .color(ui.visuals().weak_text_color()),
                                );
                                ui.horizontal_top(|ui| {
                                    egui::ComboBox::from_id_salt("settings-cursor-style")
                                        .selected_text(draft.cursor_shape.label())
                                        .width(120.0)
                                        .show_ui(ui, |ui| {
                                            for shape in [
                                                crate::settings::CursorStyleSetting::Block,
                                                crate::settings::CursorStyleSetting::Underline,
                                                crate::settings::CursorStyleSetting::Bar,
                                            ] {
                                                ui.selectable_value(
                                                    &mut draft.cursor_shape,
                                                    shape,
                                                    shape.label(),
                                                );
                                            }
                                        });
                                    ui.checkbox(&mut draft.cursor_blink, i18n::tr("Blink"));
                                });
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(i18n::tr("Scrollback")).strong());
                                ui.label(
                                    egui::RichText::new(i18n::tr("Terminal history retained per session"))
                                        .small()
                                        .color(ui.visuals().weak_text_color()),
                                );
                                ui.horizontal_top(|ui| {
                                    ui.add(
                                        egui::DragValue::new(&mut draft.scrollback)
                                            .range(0..=200_000)
                                            .speed(1000),
                                    );
                                    ui.label(i18n::tr("lines"));
                                });
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(i18n::tr("Background image")).strong());
                                ui.label(
                                    egui::RichText::new(i18n::tr("A picture behind the terminal"))
                                        .small()
                                        .color(ui.visuals().weak_text_color()),
                                );
                                let has_image = !draft.terminal_background_image.is_empty();
                                ui.horizontal_top(|ui| {
                                    ui.label(if has_image { "Image selected" } else { "None" });
                                    if ui.button(i18n::tr("Choose Image…")).clicked() {
                                        choose_image = true;
                                    }
                                    if has_image && ui.button(i18n::tr("Remove")).clicked() {
                                        remove_image = true;
                                    }
                                });
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(i18n::tr("Background opacity")).strong());
                                ui.label(
                                    egui::RichText::new(
                                        "100% hides the image; lower values show it through the terminal color",
                                    )
                                    .small()
                                    .color(ui.visuals().weak_text_color()),
                                );
                                ui.add_enabled_ui(has_image, |ui| {
                                    ui.horizontal_top(|ui| {
                                        ui.add(
                                            egui::Slider::new(
                                                &mut draft.terminal_background_opacity,
                                                0..=100,
                                            )
                                            .show_value(false),
                                        );
                                        ui.add(
                                            egui::DragValue::new(
                                                &mut draft.terminal_background_opacity,
                                            )
                                            .speed(1)
                                            .range(0..=100),
                                        );
                                        ui.label("%");
                                    });
                                });
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(i18n::tr("Image fit")).strong());
                                ui.label(
                                    egui::RichText::new(i18n::tr("How the picture fills the terminal area"))
                                        .small()
                                        .color(ui.visuals().weak_text_color()),
                                );
                                ui.add_enabled_ui(has_image, |ui| {
                                    egui::ComboBox::from_id_salt("settings-background-fit")
                                        .selected_text(draft.terminal_background_fit.label())
                                        .width(120.0)
                                        .show_ui(ui, |ui| {
                                            for fit in BackgroundFit::ALL {
                                                ui.selectable_value(
                                                    &mut draft.terminal_background_fit,
                                                    fit,
                                                    fit.label(),
                                                );
                                            }
                                        });
                                });
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(i18n::tr("Compatibility mode")).strong());
                                ui.label(
                                    egui::RichText::new(
                                        "Reduces transparency, blur, shadows and animation; after a successful save, native graphics changes apply on the next launch",
                                    )
                                    .small()
                                    .color(ui.visuals().weak_text_color()),
                                );
                                let compatibility_label =
                                    if draft.compatibility_mode { "On" } else { "Off" };
                                ui.checkbox(&mut draft.compatibility_mode, compatibility_label);
                                if let Some(error) = &image_error {
                                    ui.colored_label(
                                        theme::palette(self.settings.theme).red,
                                        error,
                                    );
                                }
                            });
                        ui.separator();
                        ui.horizontal_top(|ui| {
                            if ui.button(i18n::tr("Reset Defaults")).clicked() {
                                reset = true;
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                                if ui.button(i18n::tr("Apply")).clicked() {
                                    apply = true;
                                }
                                if ui.button(i18n::tr("Cancel")).clicked() {
                                    cancel = true;
                                }
                            });
                        });
                    });
            }
            if choose_image {
                self.choose_background_image();
            }
            if remove_image && let Some(draft) = self.settings_draft.as_mut() {
                draft.terminal_background_image.clear();
                self.settings_image_error = None;
            }
            if reset && let Some(draft) = self.settings_draft.as_mut() {
                let defaults = Settings::default();
                draft.panel_font_size = defaults.panel_font_size;
                draft.terminal_font_size = defaults.terminal_font_size;
                draft.panel_font_family = defaults.panel_font_family;
                draft.font_family = defaults.font_family;
                draft.scrollback = defaults.scrollback;
                draft.cursor_shape = defaults.cursor_shape;
                draft.cursor_blink = defaults.cursor_blink;
                draft.terminal_background_image = defaults.terminal_background_image;
                draft.terminal_background_opacity = defaults.terminal_background_opacity;
                draft.terminal_background_fit = defaults.terminal_background_fit;
                draft.compatibility_mode = defaults.compatibility_mode;
                self.settings_image_error = None;
            }
            if apply {
                if let Some(draft) = self.settings_draft.take() {
                    let old_image = self.settings.terminal_background_image.clone();
                    let picked = self.settings_picked_image.take();
                    if draft.terminal_background_image.is_empty()
                        && let Some(picked) = picked
                    {
                        let _ = delete_background_image_file(&picked);
                    }
                    if !old_image.is_empty() && old_image != draft.terminal_background_image {
                        let _ = delete_background_image_file(&old_image);
                    }
                    self.settings = draft;
                    self.background_texture = None;
                    self.settings_image_error = None;
                    self.save_settings(ctx);
                    self.ensure_background_texture(ctx);
                }
            } else if cancel {
                if let Some(picked) = self.settings_picked_image.take()
                    && picked != self.settings.terminal_background_image
                {
                    let _ = delete_background_image_file(&picked);
                }
                self.settings_draft = None;
                self.settings_image_error = None;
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
                    ConfirmAction::CloseTabs(ids) => {
                        for id in ids {
                            if let Some(index) = self.tabs.iter().position(|tab| tab.info.id == id)
                            {
                                self.close_tab(index, true);
                            }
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
                        self.groups = self.service.store.list_groups();
                        self.sender_commands = self.service.store.list_sender_commands();
                    }
                    ConfirmAction::DeleteGroup(id) => {
                        if let Err(error) = self.service.store.delete_group(&id) {
                            self.error = Some(error.to_string());
                        }
                        self.profiles = self.service.store.list();
                        self.groups = self.service.store.list_groups();
                        self.sender_commands = self.service.store.list_sender_commands();
                        let valid: HashSet<String> =
                            self.groups.iter().map(|group| group.id.clone()).collect();
                        self.expanded_groups.retain(|id| valid.contains(id));
                    }
                    ConfirmAction::DeleteEntries { key, entries } => {
                        for (path, is_dir) in entries {
                            self.delete_entry(key.clone(), path, is_dir);
                        }
                    }
                    ConfirmAction::ImportData(data) => self.finish_import(data),
                    ConfirmAction::ImportSettings(settings) => {
                        let old_image = self.settings.terminal_background_image.clone();
                        self.settings.apply_json(&settings);
                        if !old_image.is_empty()
                            && old_image != self.settings.terminal_background_image
                        {
                            let _ = delete_background_image_file(&old_image);
                        }
                        self.background_texture = None;
                        self.save_settings(ctx);
                        self.notice = Some("Settings imported".into());
                    }
                    ConfirmAction::ResetSettings => {
                        let old_image = self.settings.terminal_background_image.clone();
                        let open_with_apps = std::mem::take(&mut self.settings.open_with_apps);
                        self.settings = Settings::default();
                        self.settings.open_with_apps = open_with_apps;
                        if !old_image.is_empty() {
                            let _ = delete_background_image_file(&old_image);
                        }
                        self.background_texture = None;
                        self.save_settings(ctx);
                        self.notice = Some("Settings restored to defaults".into());
                    }
                    ConfirmAction::ClearCommandHistory => {
                        match self.service.store.clear_command_history() {
                            Ok(()) => {
                                self.history_entries.clear();
                                for tab in &mut self.tabs {
                                    tab.suggestion_candidates.clear();
                                    tab.suggestion_index = None;
                                }
                                self.notice = Some("Command history cleared".into());
                            }
                            Err(error) => self.error = Some(error.to_string()),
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

enum SessionRow {
    Group {
        group: SessionGroup,
        depth: usize,
        count: usize,
        collapsed: bool,
    },
    Profile {
        profile: SessionProfile,
        depth: usize,
        is_local: bool,
    },
}

#[allow(clippy::too_many_arguments)]
fn profile_tree_row(
    ui: &mut egui::Ui,
    profile: &SessionProfile,
    groups: &[SessionGroup],
    depth: usize,
    selected: bool,
    palette: Palette,
    open: &mut Option<SessionProfile>,
    edit: &mut Option<SessionProfile>,
    duplicate: &mut Option<String>,
    move_profile: &mut Option<(String, Option<String>)>,
    delete: &mut Option<String>,
    is_local: bool,
) -> egui::Response {
    let label = if profile.name.is_empty() {
        profile.address()
    } else {
        profile.name.clone()
    };
    let color = profile
        .color
        .as_deref()
        .and_then(theme::parse_css_color)
        .unwrap_or_else(|| session_color(&profile.id));
    let response = tree_row(ui, depth, 18.0, palette, |ui| {
        dot(ui, color);
        ui.add(
            egui::Label::new(egui::RichText::new(label).color(if selected {
                palette.fg
            } else {
                palette.dim
            }))
            .selectable(false),
        );
        if profile.kind == SessionKind::Telnet {
            ui.label(egui::RichText::new("telnet").size(9.5).color(palette.faint));
        }
        if !is_local && !profile.id.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                ui.add_space(4.0);
                if icon_button_sized(ui, icons::CLOSE, "Delete", false, 18.0).clicked() {
                    *delete = Some(profile.id.clone());
                }
                if icon_button_sized(ui, icons::EDIT, "Edit", false, 18.0).clicked() {
                    *edit = Some(profile.clone());
                }
            });
        }
    });
    if response.double_clicked() {
        *open = Some(profile.clone());
    }
    if !is_local && !profile.id.is_empty() {
        let current_group = effective_group_id(groups, profile);
        response.context_menu(|ui| {
            if ui.button(i18n::tr("Connect")).clicked() {
                *open = Some(profile.clone());
                ui.close();
            }
            if ui.button(i18n::tr("Edit…")).clicked() {
                *edit = Some(profile.clone());
                ui.close();
            }
            if ui.button(i18n::tr("Duplicate")).clicked() {
                *duplicate = Some(profile.id.clone());
                ui.close();
            }
            ui.menu_button(i18n::tr("Move to Group"), |ui| {
                let section = sender_ui::kind_label(profile.kind);
                if ui
                    .radio(current_group.is_none(), format!("{section} (no group)"))
                    .clicked()
                {
                    *move_profile = Some((profile.id.clone(), None));
                    ui.close();
                }
                let groups_in_section = flatten_groups(groups, profile.kind);
                if groups_in_section.is_empty() {
                    ui.add_enabled(false, egui::Button::new("No groups yet"));
                } else {
                    ui.separator();
                    for (group, depth) in groups_in_section {
                        let indent = "  ".repeat(depth.saturating_sub(1));
                        let selected = current_group.as_deref() == Some(group.id.as_str());
                        if ui
                            .radio(selected, format!("{indent}{}", group.name))
                            .clicked()
                        {
                            *move_profile = Some((profile.id.clone(), Some(group.id.clone())));
                            ui.close();
                        }
                    }
                }
            });
            ui.separator();
            if ui.button(i18n::tr("Delete…")).clicked() {
                *delete = Some(profile.id.clone());
                ui.close();
            }
        });
    } else {
        response.context_menu(|ui| {
            if ui.button(i18n::tr("Connect")).clicked() {
                *open = Some(profile.clone());
                ui.close();
            }
        });
    }
    response
}

fn panel_header(
    ui: &mut egui::Ui,
    title: &str,
    icon: char,
    color: Color32,
    badge: Option<&str>,
    add_actions: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal_top(|ui| {
        ui.add_space(4.0);
        ui.add_space(2.0);
        egui::Frame::NONE
            .fill(theme::tint(color, 28))
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.label(
                        egui::RichText::new(icon)
                            .family(egui::FontFamily::Name(theme::ICON_FONT.into()))
                            .size(13.0)
                            .color(color),
                    );
                    ui.label(egui::RichText::new(title).size(11.0).strong().color(color));
                    if let Some(badge) = badge.filter(|badge| !badge.is_empty()) {
                        ui.label(egui::RichText::new(badge).size(10.0).color(color));
                    }
                });
            });
        let mut actions_rect = ui.available_rect_before_wrap();
        actions_rect.min.y = ui.min_rect().top();
        actions_rect.max.y = actions_rect.min.y + 24.0;
        let mut actions_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(actions_rect)
                .layout(egui::Layout::right_to_left(egui::Align::TOP)),
        );
        add_actions(&mut actions_ui);
    });
    ui.add_space(2.0);
}

fn icon_button(ui: &mut egui::Ui, icon: char, hint: &str, active: bool) -> egui::Response {
    icon_button_sized(ui, icon, hint, active, 22.0)
}

fn icon_button_sized(
    ui: &mut egui::Ui,
    icon: char,
    hint: &str,
    active: bool,
    size: f32,
) -> egui::Response {
    let color = if active {
        ui.visuals().hyperlink_color
    } else {
        ui.visuals().weak_text_color.unwrap_or(Color32::GRAY)
    };
    ui.add(
        egui::Button::new(
            egui::RichText::new(icon)
                .family(egui::FontFamily::Name(theme::ICON_FONT.into()))
                .size(14.0)
                .color(color),
        )
        .frame(false)
        .min_size(egui::vec2(size, size)),
    )
    .on_hover_text(hint)
}

#[allow(clippy::too_many_arguments)]
fn sender_tag_button(
    ui: &mut egui::Ui,
    command: &SavedCommand,
    selected: bool,
    editing_this: bool,
    p: Palette,
    theme_mode: ThemeMode,
    panel_font: f32,
    compact: bool,
    chain: &[CommandScope],
    profiles: &[SessionProfile],
    groups: &[SessionGroup],
    actions: &mut TagActions,
) -> egui::Response {
    let color = command
        .color
        .as_deref()
        .and_then(|name| theme::tag_color(theme_mode, name))
        .unwrap_or(p.sender);
    let fill = if selected {
        theme::tint(color, 70)
    } else if editing_this {
        theme::tint(color, 40)
    } else if command.color.is_some() {
        theme::tint(color, 28)
    } else {
        theme::tint(color, 22)
    };
    let stroke = if selected {
        egui::Stroke::new(1.2, color)
    } else if command.color.is_some() || editing_this {
        egui::Stroke::new(1.0, theme::tint(color, 110))
    } else {
        egui::Stroke::NONE
    };
    let mut button = egui::Button::new(
        egui::RichText::new(&command.name)
            .size((panel_font - 1.0).max(9.0))
            .color(if selected { Color32::WHITE } else { color }),
    )
    .fill(fill)
    .stroke(stroke)
    .corner_radius(5);
    if compact {
        button = button.min_size(egui::vec2(0.0, 26.0));
    }
    let response = ui.add(button).on_hover_ui(|ui| {
        ui.label(egui::RichText::new(&command.text).monospace());
        ui.label(
            egui::RichText::new(sender_ui::scope_label(&command.scope, profiles, groups))
                .small()
                .color(p.faint),
        );
    });
    response.context_menu(|ui| {
        if ui.button(i18n::tr("Edit")).clicked() {
            actions.begin_edit = Some(command.clone());
            ui.close();
        }
        if ui.button(i18n::tr("Send repeatedly")).clicked() {
            actions.repeat = Some((command.text.clone(), command.ending));
            ui.close();
        }
        ui.menu_button(i18n::tr("Color"), |ui| {
            if ui
                .radio(command.color.is_none(), i18n::tr("None"))
                .clicked()
            {
                actions.patch = Some((command.clone(), SavedPatch::Color(None)));
                ui.close();
            }
            for (value, label) in sender_ui::SENDER_COLORS {
                let swatch = theme::tag_color(theme_mode, value).unwrap_or(p.sender);
                ui.horizontal(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), 4.0, swatch);
                    if ui
                        .radio(command.color.as_deref() == Some(value), label)
                        .clicked()
                    {
                        actions.patch =
                            Some((command.clone(), SavedPatch::Color(Some(value.to_string()))));
                        ui.close();
                    }
                });
            }
        });
        ui.menu_button(i18n::tr("Line ending"), |ui| {
            for (value, label) in [
                (LineEnding::None, "None"),
                (LineEnding::Lf, "LF (\\n)"),
                (LineEnding::Crlf, "CRLF (\\r\\n)"),
            ] {
                if ui.radio(command.ending == value, label).clicked() {
                    actions.patch = Some((command.clone(), SavedPatch::Ending(value)));
                    ui.close();
                }
            }
        });
        ui.menu_button(i18n::tr("Scope"), |ui| {
            for scope in chain {
                if ui
                    .radio(
                        sender_ui::same_scope(scope, &command.scope),
                        sender_ui::scope_label(scope, profiles, groups),
                    )
                    .clicked()
                {
                    actions.patch = Some((command.clone(), SavedPatch::Scope(scope.clone())));
                    ui.close();
                }
            }
        });
        ui.separator();
        if ui.button(i18n::tr("Delete")).clicked() {
            actions.delete = Some(command.id.clone());
            ui.close();
        }
    });
    response
}

fn sender_badge(ui: &mut egui::Ui, p: Palette) {
    egui::Frame::NONE
        .fill(theme::tint(p.sender, 28))
        .corner_radius(7)
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.label(
                    egui::RichText::new(icons::PLAY)
                        .family(egui::FontFamily::Name(theme::ICON_FONT.into()))
                        .size(12.0)
                        .color(p.sender),
                );
                ui.label(
                    egui::RichText::new("SENDER")
                        .size(11.0)
                        .strong()
                        .color(p.sender),
                );
            });
        });
}

fn tree_row(
    ui: &mut egui::Ui,
    depth: usize,
    extra_indent: f32,
    p: Palette,
    content: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let available = ui.available_width();
    let frame = egui::Frame::NONE
        .fill(Color32::TRANSPARENT)
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(6, 0));
    let response = frame
        .show(ui, |ui| {
            ui.set_min_size(egui::vec2(available - 10.0, 24.0));
            ui.horizontal_top(|ui| {
                ui.add_space(6.0 + depth as f32 * 15.0 + extra_indent - 16.0);
                content(ui);
            });
        })
        .response;
    let response = response.interact(egui::Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(response.rect, 6, theme::tint(p.hover, 150));
    }
    response
}

fn dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 18.0), egui::Sense::hover());
    let center = egui::pos2(rect.center().x, rect.center().y);
    ui.painter().circle_filled(center, 4.0, color);
}

fn toggle_collapsed(set: &mut HashSet<String>, key: String) {
    if !set.remove(&key) {
        set.insert(key);
    }
}

fn group_category(kind: SessionKind) -> SessionKind {
    match kind {
        SessionKind::Sftp => SessionKind::Ftp,
        SessionKind::Telnet => SessionKind::Ssh,
        other => other,
    }
}

fn effective_parent_id(groups: &[SessionGroup], group: &SessionGroup) -> Option<String> {
    let parent_id = group.parent_id.as_deref()?;
    if parent_id == group.id {
        return None;
    }
    groups
        .iter()
        .find(|candidate| {
            candidate.id == parent_id
                && group_category(candidate.kind) == group_category(group.kind)
        })
        .map(|candidate| candidate.id.clone())
}

fn effective_group_id(groups: &[SessionGroup], profile: &SessionProfile) -> Option<String> {
    let group_id = profile.group_id.as_deref()?;
    groups
        .iter()
        .find(|group| {
            group.id == group_id && group_category(group.kind) == group_category(profile.kind)
        })
        .map(|group| group.id.clone())
}

fn flatten_groups(groups: &[SessionGroup], kind: SessionKind) -> Vec<(SessionGroup, usize)> {
    fn walk(
        groups: &[SessionGroup],
        category: SessionKind,
        parent: Option<&str>,
        depth: usize,
        rows: &mut Vec<(SessionGroup, usize)>,
    ) {
        let mut children: Vec<&SessionGroup> = groups
            .iter()
            .filter(|group| {
                group_category(group.kind) == category
                    && effective_parent_id(groups, group).as_deref() == parent
            })
            .collect();
        children.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        for group in children {
            rows.push((group.clone(), depth));
            walk(groups, category, Some(&group.id), depth + 1, rows);
        }
    }
    let mut rows = Vec::new();
    walk(groups, kind, None, 1, &mut rows);
    rows
}

fn group_in_subtree(groups: &[SessionGroup], candidate: &str, root: &str) -> bool {
    let mut cursor = Some(candidate.to_string());
    let mut seen = HashSet::new();
    while let Some(id) = cursor {
        if id == root {
            return true;
        }
        if !seen.insert(id.clone()) {
            break;
        }
        cursor = groups
            .iter()
            .find(|group| group.id == id)
            .and_then(|group| effective_parent_id(groups, group));
    }
    false
}

fn describe_group_location(
    groups: &[SessionGroup],
    kind: SessionKind,
    parent_id: Option<&str>,
) -> String {
    let mut parts = vec![sender_ui::kind_label(kind).to_string()];
    parts.extend(sender_ui::group_path(groups, parent_id));
    parts.join(" / ")
}

#[allow(clippy::too_many_arguments)]
fn walk_session_groups(
    groups: &[SessionGroup],
    section_kind: SessionKind,
    parent: Option<&str>,
    depth: usize,
    by_group: &HashMap<Option<String>, Vec<SessionProfile>>,
    expanded: &HashSet<String>,
    filtering: bool,
    rows: &mut Vec<SessionRow>,
) -> usize {
    let mut count = 0_usize;
    let mut children: Vec<&SessionGroup> = groups
        .iter()
        .filter(|group| {
            group_category(group.kind) == section_kind
                && effective_parent_id(groups, group).as_deref() == parent
        })
        .collect();
    children.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    for group in children {
        let mut nested = Vec::new();
        let nested_count = walk_session_groups(
            groups,
            section_kind,
            Some(&group.id),
            depth + 1,
            by_group,
            expanded,
            filtering,
            &mut nested,
        );
        if filtering && nested_count == 0 {
            continue;
        }
        let collapsed = !filtering && !expanded.contains(&group.id);
        rows.push(SessionRow::Group {
            group: group.clone(),
            depth,
            count: nested_count,
            collapsed,
        });
        if !collapsed {
            rows.extend(nested);
        }
        count += nested_count;
    }
    if let Some(members) = by_group.get(&parent.map(str::to_string)) {
        for profile in members {
            rows.push(SessionRow::Profile {
                profile: profile.clone(),
                depth,
                is_local: profile.id.is_empty(),
            });
            count += 1;
        }
    }
    count
}

fn describe_profile(profile: &SessionProfile, jump: Option<&SessionProfile>) -> String {
    let mut lines = vec![profile.address()];
    if let Some(jump) = jump {
        lines.push(format!("Via {}", jump.name));
    }
    if profile.kind == SessionKind::Serial
        && let Some(port) = &profile.port_name
    {
        lines.push(format!(
            "{port} · {} baud",
            profile.baud_rate.unwrap_or(115_200)
        ));
    }
    lines.join("\n")
}

fn session_color(seed: &str) -> Color32 {
    const COLORS: [u32; 8] = [
        0x4ea1f3, 0x3fb950, 0xe3b341, 0xf85149, 0xbc8cff, 0x39c5cf, 0xf0883e, 0xdb61a2,
    ];
    let hash = seed.bytes().fold(0u32, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(byte as u32)
    });
    theme::rgb(COLORS[hash as usize % COLORS.len()])
}

fn local_profile() -> SessionProfile {
    SessionProfile {
        name: "Local Shell".into(),
        kind: SessionKind::Local,
        color: Some("#3fb950".into()),
        ..Default::default()
    }
}

fn panel_key(panel: PanelName) -> &'static str {
    match panel {
        PanelName::Sessions => "sessions",
        PanelName::Filer => "filer",
        PanelName::Sender => "sender",
    }
}

fn dock_key(dock: PanelDock) -> &'static str {
    match dock {
        PanelDock::Left => "left",
        PanelDock::Right => "right",
        PanelDock::Bottom => "bottom",
    }
}

fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

fn dock_slot_sizes(weights: &[f32], usable: f32, min_slot: f32) -> Vec<f32> {
    let mut sizes = vec![0.0; weights.len()];
    let mut active = vec![true; weights.len()];
    let mut remaining = usable;
    loop {
        let total: f32 = weights
            .iter()
            .zip(&active)
            .filter(|(_, active)| **active)
            .map(|(weight, _)| *weight)
            .sum();
        if total <= 0.0 || remaining <= 0.0 {
            break;
        }
        let mut clamped = false;
        for (index, weight) in weights.iter().enumerate() {
            if !active[index] {
                continue;
            }
            let size = remaining * weight / total;
            if size < min_slot {
                sizes[index] = min_slot;
                active[index] = false;
                remaining = (remaining - min_slot).max(0.0);
                clamped = true;
            }
        }
        if !clamped {
            for (index, weight) in weights.iter().enumerate() {
                if active[index] {
                    sizes[index] = remaining * weight / total;
                }
            }
            break;
        }
    }
    sizes
}

const BACKGROUND_MAX_BYTES: u64 = 8 * 1024 * 1024;
const BACKGROUND_PREFIX: &str = "background-";

fn background_image_dir() -> std::path::PathBuf {
    edgeterm_core::store::config_dir().join("backgrounds")
}

fn background_extension(path: &std::path::Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some("png"),
        "jpg" | "jpeg" => Some("jpg"),
        "bmp" => Some("bmp"),
        _ => None,
    }
}

fn checked_background_path(name: &str) -> Result<std::path::PathBuf, String> {
    let path = std::path::Path::new(name);
    if !name.starts_with(BACKGROUND_PREFIX)
        || path.file_name().and_then(|part| part.to_str()) != Some(name)
    {
        return Err("invalid background image name".into());
    }
    Ok(background_image_dir().join(name))
}

fn save_background_image_copy(
    source: &std::path::Path,
    keep: Option<&str>,
) -> Result<String, String> {
    let extension =
        background_extension(source).ok_or_else(|| "unsupported image format".to_string())?;
    let metadata =
        std::fs::metadata(source).map_err(|error| format!("cannot read image: {error}"))?;
    if !metadata.is_file() {
        return Err("not a file".into());
    }
    if metadata.len() > BACKGROUND_MAX_BYTES {
        return Err("image is larger than 8 MB".into());
    }
    let dir = background_image_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("cannot create image directory: {error}"))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let name = format!("{BACKGROUND_PREFIX}{stamp}.{extension}");
    std::fs::copy(source, dir.join(&name))
        .map_err(|error| format!("cannot copy image: {error}"))?;
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let other = entry.file_name();
            let other = other.to_string_lossy();
            let in_use = keep == Some(other.as_ref());
            if other.starts_with(BACKGROUND_PREFIX) && other != name && !in_use {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    Ok(name)
}

fn delete_background_image_file(name: &str) -> Result<(), String> {
    match std::fs::remove_file(checked_background_path(name)?) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("cannot remove image: {error}")),
    }
}

fn load_background_texture(ctx: &egui::Context, name: &str) -> Result<BackgroundTexture, String> {
    let path = checked_background_path(name)?;
    let format = match background_extension(&path) {
        Some("png") => image::ImageFormat::Png,
        Some("jpg") => image::ImageFormat::Jpeg,
        Some("bmp") => image::ImageFormat::Bmp,
        _ => return Err("unsupported image format".into()),
    };
    let bytes = std::fs::read(&path).map_err(|error| format!("cannot read image: {error}"))?;
    if bytes.len() as u64 > BACKGROUND_MAX_BYTES {
        return Err("image is larger than 8 MB".into());
    }
    let decoded = image::load_from_memory_with_format(&bytes, format)
        .map_err(|error| format!("cannot read image: {error}"))?
        .to_rgba8();
    let (width, height) = decoded.dimensions();
    let color = egui::ColorImage::from_rgba_unmultiplied(
        [width as usize, height as usize],
        decoded.as_raw(),
    );
    let mut options = egui::TextureOptions::LINEAR;
    options.wrap_mode = egui::TextureWrapMode::Repeat;
    let texture = ctx.load_texture(format!("background:{name}"), color, options);
    Ok(BackgroundTexture {
        name: name.to_string(),
        texture,
        width: width as usize,
        height: height as usize,
    })
}

fn pick_open_with_program(file_name: &str) -> Option<String> {
    let mut picker = rfd::FileDialog::new().set_title(format!("Open “{file_name}” with…"));
    if cfg!(target_os = "macos") {
        picker = picker
            .set_directory("/Applications")
            .add_filter("Applications", &["app"]);
    } else if !cfg!(target_os = "windows") {
        picker = picker.set_directory("/usr/bin");
    }
    picker.pick_file().map(|path| path.display().to_string())
}

fn launch_with(program: &str, path: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-a")
            .arg(program)
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::process::Command::new(program)
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

fn suggestion_input_from_snapshot(
    snapshot: &egui_xterm::RenderSnapshot<'_>,
    anchor: (u64, u16),
) -> Option<String> {
    if snapshot.is_alt_screen || snapshot.display_offset != 0 {
        return None;
    }
    let anchor_row = anchor.0.checked_sub(snapshot.top_abs_line.0)?;
    let cursor_row = u64::from(snapshot.cursor.row);
    if anchor_row != cursor_row || anchor_row >= u64::from(snapshot.rows) {
        return None;
    }
    let start = usize::from(anchor.1);
    let end = usize::from(snapshot.cursor.col);
    if start > end {
        return None;
    }
    let line = snapshot.line_text(snapshot.cursor.row)?;
    let chars: Vec<char> = line.chars().collect();
    let mut text = String::new();
    for column in start..end {
        text.push(*chars.get(column).unwrap_or(&' '));
    }
    Some(text)
}

fn accept_suggestion_data(
    runtime: &mut Runtime,
    input: &str,
    candidate: &CommandSuggestion,
    backspace_control_h: bool,
) {
    let data = if candidate.command.starts_with(input) {
        candidate.command[input.len()..].to_string()
    } else {
        let erase = if backspace_control_h {
            '\u{8}'
        } else {
            '\u{7f}'
        };
        format!(
            "{}{}",
            erase.to_string().repeat(input.chars().count()),
            candidate.command
        )
    };
    if !data.is_empty() {
        let _ = runtime.input_mut().write_bytes(data.as_bytes());
    }
}

fn format_gutter_time(time: std::time::SystemTime) -> String {
    let local: chrono::DateTime<chrono::Local> = time.into();
    local.format("[%H:%M:%S%.3f]").to_string()
}

fn show_terminal_with_gutter(
    ui: &mut egui::Ui,
    runtime: &mut Runtime,
    gutter: &mut GutterState,
    mode: GutterMode,
    font_size: f32,
    palette: &theme::Palette,
    background_alpha: u8,
) -> egui_xterm::TerminalResponse {
    if mode == GutterMode::Off {
        return runtime.show(ui);
    }
    let full_rect = ui.available_rect_before_wrap();
    if full_rect.width() <= 2.0 || full_rect.height() <= 2.0 {
        return runtime.show(ui);
    }
    let font_id = egui::FontId::monospace(font_size);
    let char_width = ui
        .fonts_mut(|fonts| {
            fonts
                .layout_no_wrap("0000000000".into(), font_id.clone(), palette.fg)
                .size()
                .x
                / 10.0
        })
        .max(1.0);
    let has_time = matches!(mode, GutterMode::Time | GutterMode::Both);
    let has_line = matches!(mode, GutterMode::Line | GutterMode::Both);
    let time_width = 14.0 * char_width;
    let line_width = 32.0_f32.max(4.0 * char_width);
    let gap = if has_time && has_line { 8.0 } else { 0.0 };
    let wanted = 14.0
        + if has_time { time_width } else { 0.0 }
        + gap
        + if has_line { line_width } else { 0.0 };
    let gutter_width = wanted.ceil().min(full_rect.width() * 0.45);
    let gutter_rect =
        egui::Rect::from_min_size(full_rect.min, egui::vec2(gutter_width, full_rect.height()));
    let terminal_rect = egui::Rect::from_min_max(
        egui::pos2(full_rect.left() + gutter_width, full_rect.top()),
        full_rect.max,
    );
    let _ = ui.allocate_rect(full_rect, egui::Sense::hover());
    let mut terminal_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(terminal_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    terminal_ui.set_clip_rect(terminal_rect.intersect(ui.clip_rect()));
    let response = runtime.show(&mut terminal_ui);

    let snapshot = runtime.terminal().active_snapshot();
    let total_rows = usize::from(snapshot.rows);
    let alt_screen = snapshot.is_alt_screen;
    let mut content_end = 0usize;
    if !alt_screen && total_rows > 0 {
        for row in 0..total_rows {
            if snapshot
                .line_text(row as u16)
                .is_some_and(|line| !line.trim().is_empty())
            {
                content_end = row;
            }
        }
        if snapshot.display_offset == 0 && usize::from(snapshot.cursor.row) < total_rows {
            content_end = content_end.max(usize::from(snapshot.cursor.row));
        }
    }
    let first_line =
        1u64 + (snapshot.scrollback_len as u64).saturating_sub(snapshot.display_offset as u64);
    let now = std::time::SystemTime::now();
    if !alt_screen && total_rows > 0 {
        for row in 0..=content_end.min(total_rows - 1) {
            gutter
                .line_times
                .entry(first_line + row as u64)
                .or_insert(now);
        }
        if gutter.line_times.len() > 50_000 {
            let cutoff = first_line.saturating_sub(1_000);
            gutter.line_times.retain(|line, _| *line >= cutoff);
        }
    }

    let painter = ui.painter_at(gutter_rect);
    painter.rect_filled(
        gutter_rect,
        0.0,
        with_alpha(palette.terminal, background_alpha),
    );
    painter.rect_filled(
        egui::Rect::from_min_size(
            egui::pos2(gutter_rect.right() - 1.0, gutter_rect.top()),
            egui::vec2(1.0, gutter_rect.height()),
        ),
        0.0,
        palette.border,
    );
    if !alt_screen && total_rows > 0 {
        let top = response.response.rect.top();
        let cell_height = response.cell_size.y.max(1.0);
        let visible_rows = total_rows.min(usize::from(response.rows));
        let cursor_row = usize::from(snapshot.cursor.row);
        let show_cursor = snapshot.display_offset == 0;
        for row in 0..=content_end.min(visible_rows.saturating_sub(1)) {
            let y = top + row as f32 * cell_height;
            let row_rect = egui::Rect::from_min_size(
                egui::pos2(gutter_rect.left(), y),
                egui::vec2(gutter_rect.width(), cell_height),
            );
            let is_cursor = show_cursor && row == cursor_row;
            if is_cursor {
                painter.rect_filled(row_rect, 0.0, with_alpha(palette.accent, 26));
            }
            let line_number = first_line + row as u64;
            let center_y = y + cell_height * 0.5;
            if has_time {
                if let Some(time) = gutter.line_times.get(&line_number) {
                    painter.text(
                        egui::pos2(gutter_rect.left() + 6.0, center_y),
                        egui::Align2::LEFT_CENTER,
                        format_gutter_time(*time),
                        font_id.clone(),
                        if is_cursor {
                            palette.accent
                        } else {
                            palette.faint
                        },
                    );
                }
            }
            if has_line {
                painter.text(
                    egui::pos2(gutter_rect.right() - 8.0, center_y),
                    egui::Align2::RIGHT_CENTER,
                    line_number.to_string(),
                    font_id.clone(),
                    if is_cursor {
                        palette.accent
                    } else {
                        palette.dim
                    },
                );
            }
        }
    }
    response
}

fn make_runtime(input: terminal::SessionInput, settings: &Settings) -> Runtime {
    let mut runtime = TerminalRuntime::with_config(input, terminal_config(settings));
    runtime.set_paste_gate(Some(Box::new(|_| egui_xterm::PasteAction::Block)));
    runtime
}

const SESSION_CLOSED_NOTICE: &str =
    "\r\n\x1b[33m[session closed]\x1b[0m Press Enter to reconnect.\r\n";
const CURSOR_HIDE: &str = "\x1b[?25l";
const CURSOR_SHOW: &str = "\x1b[?25h";

fn connection_failed_notice(message: &str) -> String {
    let sanitized: String = message
        .chars()
        .map(|character| {
            let code = character as u32;
            if code < 0x20 || code == 0x7f {
                ' '
            } else {
                character
            }
        })
        .collect();
    format!("\r\n\x1b[31m[connection failed: {sanitized}]\x1b[0m Press Enter to retry.\r\n")
}

fn write_terminal_notice(runtime: &mut Runtime, text: &str) {
    runtime.terminal_mut().advance(text.as_bytes());
}

fn reset_suggestions(tab: &mut Tab) {
    tab.suggestion_anchor = None;
    tab.suggestion_dismissed.clear();
    tab.suggestion_input.clear();
    tab.suggestion_candidates.clear();
    tab.suggestion_index = None;
}

fn is_enter_press(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Key {
            key: Key::Enter,
            pressed: true,
            repeat: false,
            ..
        }
    )
}

fn is_plain_enter(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Key {
            key: Key::Enter,
            pressed: true,
            repeat: false,
            modifiers,
            ..
        } if !modifiers.ctrl
            && !modifiers.alt
            && !modifiers.mac_cmd
            && !modifiers.command
            && !modifiers.shift
    )
}

fn paste_into_runtime(runtime: &mut Runtime, text: &str) -> Option<String> {
    let bytes = runtime.terminal().format_paste(text);
    runtime
        .input_mut()
        .write_bytes(&bytes)
        .err()
        .map(|error| error.to_string())
}

fn terminal_config(settings: &Settings) -> TerminalConfig {
    TerminalConfig {
        font_size: settings.terminal_font_size,
        scrollback_limit: settings.scrollback,
        cursor_shape: settings.cursor_shape.shape(),
        cursor_blink: settings.cursor_blink,
        theme: match settings.theme {
            ThemeMode::Dark | ThemeMode::SerialxDark => Theme::dark(),
            ThemeMode::Light | ThemeMode::SerialxLight => Theme::light(),
        },
        background_opacity: if !settings.compatibility_mode
            && !settings.terminal_background_image.is_empty()
        {
            settings.terminal_background_opacity as f32 / 100.0
        } else {
            1.0
        },
        idle_poll_interval_ms: 0,
        osc52_write_enabled: settings.program_clipboard == ProgramClipboardMode::Allow,
        osc52_read_policy: Osc52ReadPolicy::Prompt,
        right_click_action: match settings.right_click_action {
            RightClickAction::Menu => egui_xterm::RightClickAction::Menu,
            RightClickAction::CopyPaste => egui_xterm::RightClickAction::CopyPaste,
        },
        copy_on_select: settings.copy_on_select,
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
    if let Some(family) = &settings.panel_font_family {
        if let Some(path) = find_font_file(family)
            && let Ok(bytes) = std::fs::read(path)
        {
            fonts.font_data.insert(
                "selected-ui".into(),
                Arc::new(egui::FontData::from_owned(bytes).into()),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "selected-ui".into());
        }
    }
    fonts.font_data.insert(
        theme::ICON_FONT.into(),
        Arc::new(egui::FontData::from_static(include_bytes!(
            "../assets/codicon.ttf"
        ))),
    );
    fonts
        .families
        .entry(egui::FontFamily::Name(theme::ICON_FONT.into()))
        .or_default()
        .push(theme::ICON_FONT.into());
    ctx.set_fonts(fonts);
    theme::apply(ctx, settings.theme, settings.panel_font_size);
}

#[allow(clippy::too_many_arguments)]
fn paint_tab_surface(
    painter: &egui::Painter,
    rect: egui::Rect,
    index: usize,
    title: &str,
    session_color: Color32,
    selected: bool,
    hovered: bool,
    state_color: Color32,
    font_size: f32,
    p: &Palette,
) {
    if selected {
        painter.rect_filled(rect, 0.0, p.app);
        painter.rect_filled(
            egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), 2.0)),
            0.0,
            session_color,
        );
    } else if hovered {
        painter.rect_filled(rect, 0.0, theme::tint(p.hover, 120));
    }
    painter.line_segment(
        [
            egui::pos2(rect.right() - 0.5, rect.top() + 7.0),
            egui::pos2(rect.right() - 0.5, rect.bottom() - 7.0),
        ],
        egui::Stroke::new(1.0, p.border),
    );
    painter.text(
        rect.min + egui::vec2(10.0, 10.0),
        egui::Align2::LEFT_TOP,
        format!("{}.", index + 1),
        egui::FontId::proportional(11.0),
        if selected { p.fg } else { p.faint },
    );
    painter.circle_filled(
        egui::pos2(rect.min.x + 34.0, rect.center().y),
        4.0,
        state_color,
    );
    painter.text(
        rect.min + egui::vec2(45.0, 10.0),
        egui::Align2::LEFT_TOP,
        title,
        egui::FontId::proportional(font_size),
        if selected { p.fg } else { p.dim },
    );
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
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let mut settings = Settings::default();
        settings.show_filer = true;
        settings.show_sender = true;
        let temp = tempfile::tempdir().expect("test tempdir");
        let store = Arc::new(edgeterm_core::store::Store::load_from(
            temp.path().join("sessions.json"),
        ));
        let remote = Arc::new(RemoteBridge(tx.clone()));
        let mut service = edgeterm_core::AppService::new(host.clone(), remote);
        service.store = store.clone();
        let service = Arc::new(service);
        let mut app = EdgeApp::with_store(runtime, settings, service, host, tx, rx, store);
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
        app.settings.panel_docks = PanelDocks {
            left: vec![PanelName::Sessions, PanelName::Sender],
            right: Vec::new(),
            bottom: vec![PanelName::Filer],
        };
        app.settings.gutter_mode = GutterMode::Both;
        app.settings.right_click_action = RightClickAction::CopyPaste;
        for index in 20..26 {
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
        }
        app.ssh_import_dialog = Some(SshImportDialog::new(
            edgeterm_core::ssh_config::SshConfigPreview {
                path: "/tmp/ssh_config".into(),
                entries: vec![edgeterm_core::ssh_config::SshConfigEntry {
                    alias: "prod".into(),
                    host: "prod.internal".into(),
                    port: 22,
                    username: "deploy".into(),
                    auth: edgeterm_core::model::AuthKind::Agent,
                    private_key_path: None,
                    jumps: vec!["bastion".into()],
                    existing_id: None,
                    existing_name: None,
                }],
            },
        ));
        for index in 26..28 {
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
        }
        app.ssh_import_dialog = None;
        app.show_shortcuts = true;
        app.shortcut_draft = Some(app.settings.shortcut_bindings());
        app.shortcut_recording = Some(ShortcutCommand::Find);
        for index in 28..30 {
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
        }
        app.show_shortcuts = false;
        app.shortcut_draft = None;
        app.shortcut_recording = None;
        app.settings.panel_docks = PanelDocks::default();
        app.close_tab(0, true);
        assert!(app.tabs.is_empty());
    }

    #[test]
    fn session_notices_and_enter_filter_follow_original_rules() {
        assert_eq!(
            SESSION_CLOSED_NOTICE,
            "\r\n\x1b[33m[session closed]\x1b[0m Press Enter to reconnect.\r\n"
        );
        assert_eq!(
            connection_failed_notice("denied\x1b[31m\n"),
            "\r\n\x1b[31m[connection failed: denied [31m ]\x1b[0m Press Enter to retry.\r\n"
        );
        let key = |modifiers: egui::Modifiers, repeat: bool| egui::Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers,
        };
        assert!(is_plain_enter(&key(egui::Modifiers::NONE, false)));
        assert!(!is_plain_enter(&key(egui::Modifiers::NONE, true)));
        assert!(!is_plain_enter(&key(
            egui::Modifiers {
                shift: true,
                ..egui::Modifiers::NONE
            },
            false
        )));
        assert!(!is_plain_enter(&key(
            egui::Modifiers {
                ctrl: true,
                ..egui::Modifiers::NONE
            },
            false
        )));
    }

    #[test]
    fn ended_session_locks_terminal_and_enter_reconnects() {
        let ctx = egui::Context::default();
        let (tx, rx) = crate::terminal::event_channel();
        let host = Arc::new(QueueHost {
            queues: Arc::new(parking_lot::Mutex::new(Vec::new())),
            ctx: ctx.clone(),
            ui: tx.clone(),
        });
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let temp = tempfile::tempdir().expect("test tempdir");
        let store = Arc::new(edgeterm_core::store::Store::load_from(
            temp.path().join("sessions.json"),
        ));
        let remote = Arc::new(RemoteBridge(tx.clone()));
        let mut service = edgeterm_core::AppService::new(host.clone(), remote);
        service.store = store.clone();
        let service = Arc::new(service);
        let mut app = EdgeApp::with_store(
            runtime,
            Settings::default(),
            service.clone(),
            host.clone(),
            tx.clone(),
            rx,
            store,
        );
        let profile = local_profile();
        let id = "ended-test-session".to_string();
        let raw = host.register(&id);
        let encoding = edgeterm_core::session::encoding::terminal_encoding(&profile);
        let input = terminal::SessionInput::new(id.clone(), service, raw, encoding);
        let info = edgeterm_core::session::make_info(&id, &profile);
        app.tabs.push(Tab::new(
            info,
            profile,
            Some(make_runtime(input, &app.settings)),
        ));
        app.active = Some(0);

        tx.send(UiEvent::SessionState {
            id: id.clone(),
            state: "closed".into(),
            message: None,
        })
        .expect("send state");
        app.process_events(&ctx);
        assert_eq!(app.tabs[0].state, "closed");
        let runtime = app.tabs[0].runtime.as_mut().expect("runtime");
        assert!(!runtime.terminal().cursor_visible());
        let snapshot = runtime.terminal().active_snapshot();
        let lines: Vec<String> = (0..snapshot.rows)
            .filter_map(|row| snapshot.line_text(row))
            .collect();
        drop(snapshot);
        assert!(
            lines.iter().any(|line| line.contains("[session closed]")),
            "missing closed notice in {lines:?}"
        );

        app.tabs[0].terminal_focused = true;
        let mut frame = eframe::Frame::_new_kittest();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            time: Some(0.05),
            focused: true,
            events: vec![is_plain_enter_event()],
            ..Default::default()
        };
        let output = ctx.run_ui(raw, |ui| {
            eframe::App::ui(&mut app, ui, &mut frame);
        });
        output.drop_without_applying_deltas();
        assert_eq!(app.tabs[0].state, "connecting");
        assert!(
            app.tabs[0]
                .runtime
                .as_ref()
                .is_some_and(|runtime| runtime.terminal().cursor_visible())
        );
        app.close_tab(0, true);
    }

    fn is_plain_enter_event() -> egui::Event {
        egui::Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn dock_slot_sizes_keep_minimum_and_fill_available_space() {
        let sizes = dock_slot_sizes(&[1.0, 1.0], 400.0, 72.0);
        assert!((sizes.iter().sum::<f32>() - 400.0).abs() < 0.01);
        assert!(sizes.iter().all(|size| *size >= 71.99));
        let sizes = dock_slot_sizes(&[10.0, 1.0], 400.0, 72.0);
        assert!(sizes[1] >= 71.99);
        assert!((sizes.iter().sum::<f32>() - 400.0).abs() < 0.01);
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
