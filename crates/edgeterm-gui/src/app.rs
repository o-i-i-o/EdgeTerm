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
    SshImportAction, SshImportDialog, dialog_button, dialog_combo, dialog_danger_button,
    dialog_error, dialog_footer, dialog_header, dialog_modal, dialog_number_box,
    dialog_primary_button, dialog_section, dialog_width,
};
use crate::filer::{self, FileAction, FilerKind, FilerState, TransferPanel};
use crate::i18n::{self, UiLanguage};
use crate::layout::{LayoutNode, Side};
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
    ai_session: bool,
    ai_turn: bool,
    ai_output_at: Option<Instant>,
    ai_damage_epoch: u64,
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
            ai_session: false,
            ai_turn: false,
            ai_output_at: None,
            ai_damage_epoch: 0,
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
    tab_drag: Option<TabDrag>,
    layout: LayoutNode,
    pane_tabs: HashMap<String, Vec<String>>,
    pane_active: HashMap<String, String>,
    active_pane: String,
    pane_scroll: HashMap<String, f32>,
    pane_counter: u64,
    about_open: bool,
    window_checked: bool,
    font_families: Vec<String>,
    tmux: HashMap<String, crate::tmux::TmuxSession>,
    tmux_events: crate::tmux_protocol::TmuxEventQueue,
    tmux_ids: Arc<parking_lot::Mutex<HashSet<String>>>,
    tmux_writes: Arc<parking_lot::Mutex<Vec<(String, String)>>>,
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
    activation: crate::single_instance::ActivationFlag,
    single_instance: Option<crate::single_instance::SingleInstance>,
    crash_report: Option<String>,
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
    Close(String),
    CloseOthers(String),
    CloseLeft(String),
    CloseRight(String),
    CloseAll(String),
    Duplicate(String),
    Reconnect(String),
    Disconnect(String),
    Save(String),
}

#[derive(Clone)]
struct TabDrag {
    id: String,
    grab_x: f32,
}

#[derive(Debug, Clone, PartialEq)]
enum TabDropTarget {
    Strip { pane: String, index: usize },
    Center { pane: String },
    Split { pane: String, side: Side },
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
    last_cursor_line: Option<u64>,
    was_alt_screen: bool,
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
    BatchTransfer {
        direction: crate::file_session::TransferDirection,
        session_id: String,
        folder: String,
        items: Vec<FileEntry>,
    },
    CloseTmuxPane(String),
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
            tab_drag: None,
            layout: LayoutNode::leaf("pane-1"),
            pane_tabs: HashMap::from([(String::from("pane-1"), Vec::new())]),
            pane_active: HashMap::new(),
            active_pane: "pane-1".into(),
            pane_scroll: HashMap::new(),
            pane_counter: 1,
            about_open: false,
            window_checked: false,
            font_families: installed_font_families(),
            tmux: HashMap::new(),
            tmux_events: Arc::new(parking_lot::Mutex::new(std::collections::VecDeque::new())),
            tmux_ids: Arc::new(parking_lot::Mutex::new(HashSet::new())),
            tmux_writes: Arc::new(parking_lot::Mutex::new(Vec::new())),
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
            activation: crate::single_instance::ActivationFlag::default(),
            single_instance: None,
            crash_report: crate::crash::take_pending_report(),
        }
    }

    /// Keeps the single-instance socket alive and starts its listener thread.
    pub fn attach_single_instance(
        &mut self,
        mut instance: Option<crate::single_instance::SingleInstance>,
        ctx: &egui::Context,
    ) {
        if let Some(instance) = instance.as_mut() {
            instance.spawn_listener(ctx.clone(), self.activation.clone());
        }
        self.single_instance = instance;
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
        let mut input =
            terminal::SessionInput::new(session_id.clone(), self.service.clone(), raw, encoding);
        input.set_tmux_sink(self.tmux_events.clone());
        let runtime = if matches!(profile.kind, SessionKind::Ftp | SessionKind::Sftp) {
            None
        } else {
            Some(make_runtime(input, &self.settings))
        };
        let (initial_cols, initial_rows) = runtime
            .as_ref()
            .map(|runtime| runtime.terminal().size())
            .unwrap_or((80, 24));
        let info = edgeterm_core::session::make_info(&session_id, &profile);
        self.tabs.push(Tab::new(info, profile.clone(), runtime));
        let new_index = self.tabs.len() - 1;
        let pane = if self
            .layout
            .pane_ids()
            .iter()
            .any(|id| id == &self.active_pane)
        {
            self.active_pane.clone()
        } else {
            self.layout
                .pane_ids()
                .first()
                .cloned()
                .unwrap_or_else(|| "pane-1".into())
        };
        self.pane_tabs
            .entry(pane.clone())
            .or_default()
            .push(session_id.clone());
        self.pane_active.insert(pane.clone(), session_id.clone());
        self.active_pane = pane;
        self.active = Some(new_index);
        self.refocus_terminal = true;
        self.error = None;
        let service = self.service.clone();
        let tx = self.tx.clone();
        let sid = session_id.clone();
        self.runtime.spawn(async move {
            let result = service
                .open_session(profile, sid.clone(), None, initial_cols, initial_rows)
                .await;
            let job = match result {
                Ok(OpenSessionOutcome::Connected { info }) => JobResult {
                    kind: JobKind::Open { session_id: sid },
                    result: Ok(JobValue::Opened {
                        info: Some(Box::new(info)),
                        host_key: None,
                    }),
                },
                Ok(OpenSessionOutcome::HostKeyChanged { change }) => JobResult {
                    kind: JobKind::Open { session_id: sid },
                    result: Ok(JobValue::Opened {
                        info: None,
                        host_key: Some(Box::new(change)),
                    }),
                },
                Err(error) => JobResult {
                    kind: JobKind::Open { session_id: sid },
                    result: Err(error.to_string()),
                },
            };
            let _ = tx.send(UiEvent::Job(Box::new(job)));
        });
    }

    fn close_tab(&mut self, index: usize, force: bool) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        if !force && tab.profile.confirm_close != Some(false) && tab.state == "connected" {
            self.confirm = Some((
                ConfirmDialog {
                    title: i18n::tr("Close session?"),
                    message: i18n::tr_with(
                        "Close “{name}” and terminate its remote process?",
                        &[("name", tab.info.name.clone())],
                    ),
                    confirm: i18n::tr("Close"),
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
        self.tmux.remove(&id);
        self.tmux_ids.lock().remove(&id);
        self.tabs.remove(index);
        if self.tab_drag.as_ref().is_some_and(|drag| drag.id == id) {
            self.tab_drag = None;
        }
        self.detach_tab_from_panes(&id);
        if self.tabs.is_empty() {
            self.reset_layout();
            self.active = None;
        } else {
            self.ensure_layout();
            self.active = self.focused_tab_index();
        }
    }

    fn reset_layout(&mut self) {
        self.layout = LayoutNode::leaf("pane-1");
        self.pane_tabs.clear();
        self.pane_tabs.insert("pane-1".into(), Vec::new());
        self.pane_active.clear();
        self.pane_scroll.clear();
        self.active_pane = "pane-1".into();
    }

    /// Keeps pane tables consistent with the open tabs and the layout tree.
    fn ensure_layout(&mut self) {
        if self.layout.pane_ids().is_empty() {
            self.reset_layout();
        }
        let pane_ids = self.layout.pane_ids();
        let known_ids: HashSet<String> = self.tabs.iter().map(|tab| tab.info.id.clone()).collect();
        for pane in &pane_ids {
            let list = self.pane_tabs.entry(pane.clone()).or_default();
            list.retain(|id| known_ids.contains(id));
            let active_valid = self
                .pane_active
                .get(pane)
                .is_some_and(|active| list.contains(active));
            if !active_valid {
                if let Some(last) = list.last().cloned() {
                    self.pane_active.insert(pane.clone(), last);
                } else {
                    self.pane_active.remove(pane);
                }
            }
        }
        let mut assigned: HashSet<String> = HashSet::new();
        for (pane, list) in &self.pane_tabs {
            if !pane_ids.contains(pane) {
                continue;
            }
            for id in list {
                assigned.insert(id.clone());
            }
        }
        for tab in &self.tabs {
            if assigned.contains(&tab.info.id) {
                continue;
            }
            let pane = if pane_ids.contains(&self.active_pane) {
                self.active_pane.clone()
            } else {
                pane_ids.first().cloned().unwrap_or_else(|| "pane-1".into())
            };
            self.pane_tabs
                .entry(pane.clone())
                .or_default()
                .push(tab.info.id.clone());
            self.pane_active
                .entry(pane)
                .or_insert_with(|| tab.info.id.clone());
        }
        if !pane_ids.contains(&self.active_pane)
            && let Some(pane) = pane_ids
                .iter()
                .find(|pane| self.pane_active.contains_key(*pane))
                .or_else(|| pane_ids.first())
        {
            self.active_pane = pane.clone();
        }
    }

    fn focused_tab_index(&self) -> Option<usize> {
        let active_id = self.pane_active.get(&self.active_pane)?;
        self.tabs.iter().position(|tab| &tab.info.id == active_id)
    }

    fn pane_of_tab(&self, id: &str) -> Option<String> {
        self.pane_tabs
            .iter()
            .find(|(_, list)| list.iter().any(|tab_id| tab_id == id))
            .map(|(pane, _)| pane.clone())
    }

    fn detach_tab_from_panes(&mut self, id: &str) {
        let mut removed_from = Vec::new();
        let panes: Vec<String> = self.pane_tabs.keys().cloned().collect();
        for pane in panes {
            let Some(list) = self.pane_tabs.get_mut(&pane) else {
                continue;
            };
            if let Some(position) = list.iter().position(|tab_id| tab_id == id) {
                list.remove(position);
                removed_from.push(pane.clone());
            }
            if list.is_empty() && self.layout.pane_count() > 1 {
                self.pane_tabs.remove(&pane);
                self.pane_active.remove(&pane);
                self.pane_scroll.remove(&pane);
                if let Some(remaining) = self.layout.remove_pane(&pane) {
                    self.layout = remaining;
                }
                if self.active_pane == pane {
                    self.active_pane = self
                        .layout
                        .pane_ids()
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "pane-1".into());
                }
            } else if self
                .pane_active
                .get(&pane)
                .is_some_and(|active| active == id)
            {
                if let Some(next) = self
                    .pane_tabs
                    .get(&pane)
                    .and_then(|list| list.last())
                    .cloned()
                {
                    self.pane_active.insert(pane.clone(), next);
                } else {
                    self.pane_active.remove(&pane);
                }
            }
        }
        if removed_from.is_empty() {
            return;
        }
        if self
            .pane_tabs
            .get(&self.active_pane)
            .is_none_or(|list| list.is_empty())
            && let Some(pane) = self.layout.pane_ids().into_iter().find(|pane| {
                self.pane_tabs
                    .get(pane)
                    .is_some_and(|list| !list.is_empty())
            })
        {
            self.active_pane = pane;
        }
    }

    fn select_tab(&mut self, pane: &str, id: &str) {
        if !self.layout.pane_ids().iter().any(|pane_id| pane_id == pane) {
            return;
        }
        if !self.tabs.iter().any(|tab| tab.info.id == id) {
            return;
        }
        let Some(pane) = self.pane_of_tab(id).or_else(|| Some(pane.to_string())) else {
            return;
        };
        if !self
            .pane_tabs
            .get(&pane)
            .is_some_and(|list| list.iter().any(|tab_id| tab_id == id))
        {
            return;
        }
        self.pane_active.insert(pane.clone(), id.to_string());
        self.active_pane = pane;
        self.active = self.tabs.iter().position(|tab| tab.info.id == id);
        self.refocus_terminal = true;
    }

    fn move_tab_to_pane(&mut self, id: &str, target_pane: &str, index: Option<usize>) {
        if !self
            .layout
            .pane_ids()
            .iter()
            .any(|pane| pane == target_pane)
        {
            return;
        }
        if self.pane_of_tab(id).as_deref() == Some(target_pane)
            && let Some(list) = self.pane_tabs.get_mut(target_pane)
        {
            if let Some(from) = list.iter().position(|tab_id| tab_id == id) {
                let tab_id = list.remove(from);
                let target = index.unwrap_or(list.len()).min(list.len());
                list.insert(target, tab_id);
            }
            return;
        }
        self.detach_tab_from_panes(id);
        if !self
            .layout
            .pane_ids()
            .iter()
            .any(|pane| pane == target_pane)
        {
            return;
        }
        let list = self.pane_tabs.entry(target_pane.to_string()).or_default();
        let target = index.unwrap_or(list.len()).min(list.len());
        list.insert(target, id.to_string());
        self.pane_active
            .insert(target_pane.to_string(), id.to_string());
        self.active_pane = target_pane.to_string();
        self.active = self.tabs.iter().position(|tab| tab.info.id == id);
        self.refocus_terminal = true;
    }

    fn split_tab_to_pane(&mut self, id: &str, target_pane: &str, side: Side) {
        if !self
            .layout
            .pane_ids()
            .iter()
            .any(|pane| pane == target_pane)
        {
            return;
        }
        let source = self.pane_of_tab(id);
        if let Some(source_pane) = &source
            && let Some(list) = self.pane_tabs.get_mut(source_pane)
        {
            list.retain(|tab_id| tab_id != id);
            if self
                .pane_active
                .get(source_pane)
                .is_some_and(|active| active == id)
            {
                if let Some(next) = list.last().cloned() {
                    self.pane_active.insert(source_pane.clone(), next);
                } else {
                    self.pane_active.remove(source_pane);
                }
            }
        }
        self.pane_counter += 1;
        let new_pane = format!("pane-{}", self.pane_counter);
        self.layout = self.layout.split_pane(target_pane, side, &new_pane);
        self.pane_tabs
            .insert(new_pane.clone(), vec![id.to_string()]);
        self.pane_active.insert(new_pane.clone(), id.to_string());
        if let Some(source_pane) = source
            && self
                .pane_tabs
                .get(&source_pane)
                .is_some_and(|list| list.is_empty())
            && self.layout.pane_count() > 1
        {
            if let Some(remaining) = self.layout.remove_pane(&source_pane) {
                self.layout = remaining;
            }
            self.pane_tabs.remove(&source_pane);
            self.pane_active.remove(&source_pane);
            self.pane_scroll.remove(&source_pane);
        }
        if !self.layout.pane_ids().iter().any(|pane| pane == &new_pane) {
            self.ensure_layout();
            return;
        }
        self.active_pane = new_pane;
        self.active = self.tabs.iter().position(|tab| tab.info.id == id);
        self.refocus_terminal = true;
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
                i18n::tr("Close Session"),
                i18n::tr_with(
                    "Close {name}?\n{protocol} · {address}\nThe session will be disconnected and its terminal output discarded.",
                    &[
                        ("name", tab.info.name.clone()),
                        ("protocol", tab.info.protocol.clone()),
                        ("address", tab.info.address.clone()),
                    ],
                ),
            )
        } else {
            let mut lines = vec![i18n::tr_with(
                "Close {count} sessions?",
                &[("count", tabs.len().to_string())],
            )];
            for tab in tabs.iter().take(6) {
                lines.push(format!(
                    "{} · {} · {}",
                    tab.info.name, tab.info.protocol, tab.info.address
                ));
            }
            if tabs.len() > 6 {
                lines.push(i18n::tr_with(
                    "… and {count} more",
                    &[("count", (tabs.len() - 6).to_string())],
                ));
            }
            lines.push(i18n::tr(
                "The sessions will be disconnected and their terminal output discarded.",
            ));
            (
                i18n::tr_with(
                    "Close {count} Sessions",
                    &[("count", tabs.len().to_string())],
                ),
                lines.join("\n"),
            )
        };
        self.confirm = Some((
            ConfirmDialog {
                title,
                message,
                confirm: i18n::tr("Close"),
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
        self.tmux.remove(&id);
        self.tmux_ids.lock().remove(&id);
        let raw = self.host.register(&id);
        let tmux_events = self.tmux_events.clone();
        let mut initial_size = (80u16, 24u16);
        if !tab.is_file_session() {
            if let Some(runtime) = &mut tab.runtime {
                let (cols, rows) = runtime.terminal().size();
                initial_size = (cols, rows);
                runtime.input_mut().reconnect(
                    self.service.clone(),
                    raw,
                    encoding,
                    egui_xterm::TerminalSize::new(cols, rows),
                );
                runtime.input_mut().set_tmux_sink(tmux_events);
                write_terminal_notice(runtime, CURSOR_SHOW);
            } else {
                let mut input =
                    terminal::SessionInput::new(id.clone(), self.service.clone(), raw, encoding);
                input.set_tmux_sink(tmux_events);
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
                .open_session(profile, id.clone(), None, initial_size.0, initial_size.1)
                .await;
            let job = match result {
                Ok(OpenSessionOutcome::Connected { info }) => JobResult {
                    kind: JobKind::Open { session_id: id },
                    result: Ok(JobValue::Opened {
                        info: Some(Box::new(info)),
                        host_key: None,
                    }),
                },
                Ok(OpenSessionOutcome::HostKeyChanged { change }) => JobResult {
                    kind: JobKind::Open { session_id: id },
                    result: Ok(JobValue::Opened {
                        info: None,
                        host_key: Some(Box::new(change)),
                    }),
                },
                Err(error) => JobResult {
                    kind: JobKind::Open { session_id: id },
                    result: Err(error.to_string()),
                },
            };
            let _ = tx.send(UiEvent::Job(Box::new(job)));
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
        tab.message = Some(failure.unwrap_or_else(|| i18n::tr("Disconnected")));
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

    fn process_tmux_events(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let events: Vec<crate::tmux_protocol::TmuxQueueEvent> = {
            let mut queue = self.tmux_events.lock();
            queue.drain(..).collect()
        };
        for queued in events {
            let session_id = queued.session_id;
            match queued.event {
                crate::tmux_protocol::TmuxStreamEvent::Start => {
                    let config = terminal_config(&self.settings);
                    let mut session = crate::tmux::TmuxSession::new(
                        self.service.clone(),
                        session_id.clone(),
                        config,
                    );
                    session.start(now);
                    self.tmux.insert(session_id.clone(), session);
                    self.tmux_ids.lock().insert(session_id.clone());
                    let active_id = self
                        .active
                        .and_then(|index| self.tabs.get(index))
                        .map(|tab| tab.info.id.clone());
                    if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.info.id == session_id) {
                        tab.ai_session = false;
                        tab.ai_turn = false;
                        tab.activity = TabActivity::Idle;
                        tab.suggestion_candidates.clear();
                        tab.suggestion_index = None;
                        tab.suggestion_anchor = None;
                        tab.terminal_focused = true;
                    }
                    if active_id.as_deref() == Some(session_id.as_str()) {
                        self.refocus_terminal = true;
                    }
                    ctx.request_repaint();
                }
                crate::tmux_protocol::TmuxStreamEvent::Line(bytes) => {
                    if let Some(session) = self.tmux.get_mut(&session_id) {
                        session.on_line(&bytes, now);
                    }
                }
                crate::tmux_protocol::TmuxStreamEvent::End => {
                    self.tmux_ids.lock().remove(&session_id);
                    if self.tmux.remove(&session_id).is_some()
                        && let Some(tab) =
                            self.tabs.iter_mut().find(|tab| tab.info.id == session_id)
                        && let Some(runtime) = &mut tab.runtime
                    {
                        write_terminal_notice(
                            runtime,
                            "\r\n[tmux detached — reattach with tmux -CC attach]\r\n",
                        );
                        tab.terminal_focused = false;
                    }
                    let active_id = self
                        .active
                        .and_then(|index| self.tabs.get(index))
                        .map(|tab| tab.info.id.clone());
                    if active_id.as_deref() == Some(session_id.as_str()) {
                        self.refocus_terminal = true;
                    }
                    ctx.request_repaint();
                }
                crate::tmux_protocol::TmuxStreamEvent::Error(message) => {
                    if let Some(session) = self.tmux.get_mut(&session_id) {
                        session.fail(&message);
                    }
                    let stream_active = self
                        .tabs
                        .iter_mut()
                        .find(|tab| tab.info.id == session_id)
                        .and_then(|tab| tab.runtime.as_mut())
                        .is_some_and(|runtime| runtime.input().tmux_stream_active());
                    if stream_active {
                        let _ = self.service.write_binary(&session_id, b"\n");
                    }
                    ctx.request_repaint();
                }
                crate::tmux_protocol::TmuxStreamEvent::Data(_) => {}
            }
        }
        self.tick_tmux(ctx, now);
    }

    fn tick_tmux(&mut self, ctx: &egui::Context, now: Instant) {
        let queued: Vec<(String, String)> = {
            let mut writes = self.tmux_writes.lock();
            writes.drain(..).collect()
        };
        for (session_id, text) in queued {
            if let Some(session) = self.tmux.get_mut(&session_id) {
                session.write_active_text(&text);
            }
        }
        if self.tmux.is_empty() {
            return;
        }
        let mut pending_timer = false;
        for session in self.tmux.values_mut() {
            session.tick(now);
            if session.has_timer() {
                pending_timer = true;
            }
        }
        if pending_timer {
            ctx.request_repaint_after(Duration::from_millis(25));
        }
    }

    fn process_events(&mut self, ctx: &egui::Context) {
        self.process_tmux_events(ctx);
        loop {
            match self.rx.try_recv() {
                Ok(UiEvent::SessionState { id, state, message }) => {
                    let mut locked = false;
                    if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.info.id == id) {
                        tab.state = state.clone();
                        tab.message = message.clone();
                        if matches!(state.as_str(), "closed" | "error") {
                            locked = true;
                            tab.ai_session = false;
                            tab.ai_turn = false;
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
                    if state == "connecting" {
                        self.tmux.remove(&id);
                        self.tmux_ids.lock().remove(&id);
                    } else if matches!(state.as_str(), "closed" | "error")
                        && let Some(tmux) = self.tmux.get_mut(&id)
                    {
                        tmux.connection_closed();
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
                    name,
                }) => {
                    self.transfers.progress.insert(
                        id,
                        filer::TransferInfo {
                            transferred,
                            total,
                            name,
                        },
                    );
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
                Ok(UiEvent::Job(job)) => self.handle_job(*job),
                Ok(UiEvent::Output { .. }) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }
    }

    fn handle_job(&mut self, job: JobResult) {
        let JobResult { kind, result } = job;
        match kind {
            JobKind::Open { session_id } => match result {
                Ok(JobValue::Opened {
                    info: Some(info), ..
                }) => {
                    let mut size = None;
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.info.id == session_id) {
                        tab.info = *info;
                        tab.state = "connected".into();
                        tab.message = None;
                        size = tab.runtime.as_ref().map(|runtime| runtime.terminal().size());
                        self.start_initial_listing(session_id.clone());
                    }
                    if let Some((cols, rows)) = size
                        && cols > 0
                        && rows > 0
                    {
                        let _ = self.service.resize(&session_id, cols, rows);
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
                        self.host_key = Some((*change, session_id, profile));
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
                let listing = match result {
                    Ok(JobValue::Listing(listing)) => Ok(listing),
                    Ok(_) => Err(i18n::tr("unexpected listing result")),
                    Err(error) => Err(error),
                };
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.info.id == key.session_id) {
                    let state = match key.kind {
                        FilerKind::Local => &mut tab.local,
                        FilerKind::Remote => &mut tab.remote,
                    };
                    state.loading = false;
                    match listing {
                        Ok(listing) => filer::apply_listing(state, listing),
                        Err(error) => state.error = Some(error),
                    }
                }
            }
            JobKind::Home { key } => {
                if let Ok(JobValue::Path(path)) = result {
                    self.request_listing(key, path);
                } else if let Err(error) = result {
                    self.error = Some(error);
                }
            }
            JobKind::RemoteOperation { session_id } => {
                if let Err(error) = result {
                    self.error = Some(error);
                }
                self.refresh_session_files(&session_id);
            }
            JobKind::LocalOperation { key } => {
                if let Err(error) = result {
                    self.error = Some(error);
                }
                self.request_listing(key.clone(), self.local_path(&key.session_id));
            }
            JobKind::Transfer { id } => {
                self.transfers.progress.remove(&id);
                match result {
                    Ok(_) => self.notice = Some(i18n::tr("Transfer complete")),
                    Err(error) if error.contains("cancelled") => {
                        self.notice = Some(i18n::tr("Transfer cancelled"))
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
            .unwrap_or_else(edgeterm_core::fs_local::home)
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
            let _ = tx.send(UiEvent::Job(Box::new(job)));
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
            let _ = tx.send(UiEvent::Job(Box::new(job)));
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
            .add_filter(i18n::tr("EdgeTerm data"), &["edgeterm"])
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
            self.notice = Some(i18n::tr_with(
                "Sessions exported to {path}",
                &[("path", path.display().to_string())],
            ));
        }
    }

    fn export_settings(&mut self) {
        let now = chrono::Utc::now();
        let Some(path) = rfd::FileDialog::new()
            .add_filter(i18n::tr("EdgeTerm data"), &["edgeterm"])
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
            self.notice = Some(i18n::tr_with(
                "Settings exported to {path}",
                &[("path", path.display().to_string())],
            ));
        }
    }

    fn import_settings(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter(i18n::tr("EdgeTerm data"), &["edgeterm"])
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
                    self.error = Some(i18n::tr("This file contains no settings."));
                    return;
                };
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                self.confirm = Some((
                    ConfirmDialog {
                        title: i18n::tr("Import Settings"),
                        message: i18n::tr_with(
                            "Import settings from “{name}”?\n\nSettings in the file replace the current ones; saved sessions are not affected.",
                            &[("name", name)],
                        ),
                        confirm: i18n::tr("Import"),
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
            .add_filter(i18n::tr("EdgeTerm data"), &["edgeterm"])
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
                            title: i18n::tr("Replace imported sessions?"),
                            message: i18n::tr_with(
                                "{count} session(s) have the same id and will be replaced. Saved credentials for changed endpoints may be removed. Continue?",
                                &[("count", conflicts.to_string())],
                            ),
                            confirm: i18n::tr("Import"),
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
                self.notice = Some(i18n::tr_with(
                    "Imported {count} sessions",
                    &[("count", summary.profiles.to_string())],
                ));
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
        let tmux_ids = self.tmux_ids.clone();
        let tmux_writes = self.tmux_writes.clone();
        let wake = self.host.ctx.clone();
        self.runtime.spawn(async move {
            for unit in units {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                for id in &ids {
                    write_session_unit(&service, &tmux_ids, &tmux_writes, &wake, id, &unit);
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
            self.error = Some(i18n::tr("Enter a command before repeating it"));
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
            self.error = Some(i18n::tr("No session selected"));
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
        let tmux_ids = self.tmux_ids.clone();
        let tmux_writes = self.tmux_writes.clone();
        let wake = self.host.ctx.clone();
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
                                .filter(|(_, connected)| **connected)
                                .map(|(id, _)| id.clone())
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
                        write_session_unit(&service, &tmux_ids, &tmux_writes, &wake, id, unit);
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
            open_search_with_selection(runtime);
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
            || self.clipboard_prompt.is_some()
            || self.group_dialog.is_some()
            || self.settings_draft.is_some()
            || self.show_shortcuts
            || self.about_open
            || self.crash_report.is_some()
            || self.error.is_some()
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
            .unwrap_or_else(|| Err(i18n::tr("This session has no terminal.")));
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
            .unwrap_or_else(|| Err(i18n::tr("This session has no terminal.")));
        if let Err(error) = result {
            self.error = Some(error);
        }
    }

    fn cancel_xmodem(&mut self) {
        if let Some(runtime) = self.active_tab_mut().and_then(|tab| tab.runtime.as_mut()) {
            runtime.input_mut().cancel_xmodem();
        }
    }

    /// Keeps a restored window inside the monitor it came up on, the way
    /// `window_state.rs` clamps saved geometry to the work area.
    fn clamp_window_to_monitor(&self, ctx: &egui::Context) {
        let (monitor, inner, outer, maximized) = ctx.input(|input| {
            let viewport = input.viewport();
            (
                viewport.monitor_size,
                viewport.inner_rect,
                viewport.outer_rect,
                viewport.maximized.unwrap_or(false),
            )
        });
        if maximized {
            return;
        }
        let Some(monitor) = monitor else {
            return;
        };
        if monitor.x <= 1.0 || monitor.y <= 1.0 {
            return;
        }
        if let Some(inner) = inner {
            let max_width = (monitor.x - 40.0).max(300.0);
            let max_height = (monitor.y - 80.0).max(200.0);
            if inner.width() > max_width || inner.height() > max_height {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                    inner.width().min(max_width),
                    inner.height().min(max_height),
                )));
            }
        }
        if let Some(outer) = outer {
            let max_x = (monitor.x - outer.width()).max(0.0);
            let max_y = (monitor.y - outer.height()).max(0.0);
            let clamped_x = outer.min.x.clamp(0.0, max_x);
            let clamped_y = outer.min.y.clamp(0.0, max_y);
            if (clamped_x - outer.min.x).abs() > 1.0 || (clamped_y - outer.min.y).abs() > 1.0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(
                    clamped_x, clamped_y,
                )));
            }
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
                    self.error = Some(i18n::tr_with(
                        "Could not save window state: {error}",
                        &[("error", error.to_string())],
                    ));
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
            self.error = Some(i18n::tr_with(
                "Could not save settings: {error}",
                &[("error", error.to_string())],
            ));
        }
        install_fonts(ctx, &self.settings);
        let config = terminal_config(&self.settings);
        for tab in &mut self.tabs {
            if let Some(runtime) = &mut tab.runtime {
                *runtime.config_mut() = config.clone();
            }
        }
        for session in self.tmux.values_mut() {
            session.update_config(config.clone());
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
                            open_search_with_selection(runtime);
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
                ShortcutCommand::SplitRight => self.split_session(Side::Right),
                ShortcutCommand::SplitDown => self.split_session(Side::Down),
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
        if self.activation.take() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
            ctx.request_repaint();
        }
        self.process_events(ctx);
        self.update_live_targets();
        if !self.window_checked {
            self.window_checked = true;
            self.clamp_window_to_monitor(ctx);
        }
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
            .show_separator_line(false)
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
            self.paint_background(ui, body_rect);
        }
        let panel_fill = if background_active {
            with_alpha(palette.app, opacity_alpha(78))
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
                    with_alpha(palette.panel_alt, opacity_alpha(78))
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
        self.draw_window_resize_edges(ui, ctx);
        self.draw_dialogs(ctx);
        if self.about_open {
            let mut close = false;
            let title = i18n::tr("About EdgeTerm");
            let width = dialog_width(ctx, 380.0);
            let dim = palette.dim;
            let response = dialog_modal(ctx, "about-dialog").show(ctx, |ui| {
                ui.set_width(width);
                dialog_header(ui, &title, &mut close);
                dialog_section(ui, egui::Margin::symmetric(16, 14), |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(icons::TERMINAL)
                                .family(egui::FontFamily::Name(theme::ICON_FONT.into()))
                                .size(28.0)
                                .color(palette.accent),
                        );
                        ui.heading("EdgeTerm");
                        ui.label(format!(
                            "{} {}",
                            i18n::tr("Version"),
                            env!("CARGO_PKG_VERSION")
                        ));
                        ui.label(
                            egui::RichText::new(i18n::tr("Rust + egui"))
                                .small()
                                .color(dim),
                        );
                        ui.add_space(8.0);
                        ui.add(
                            egui::Label::new(i18n::tr(
                                "Terminal emulator, SSH / SFTP / FTP / serial client",
                            ))
                            .wrap(),
                        );
                        ui.add_space(8.0);
                        if ui.button(i18n::tr("Open Releases Page")).clicked() {
                            let _ =
                                opener::open("https://github.com/o-i-i-o/EdgeTerm/releases/latest");
                        }
                    });
                });
                dialog_footer(ui, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(i18n::tr("Close")).clicked() {
                            close = true;
                        }
                    });
                });
            });
            if close || response.should_close() {
                self.about_open = false;
            }
        }
        if let Some(error) = self.error.clone() {
            let mut close = false;
            let title = i18n::tr("Error");
            let width = dialog_width(ctx, 460.0);
            let body_height = (ctx.content_rect().height() - 180.0).max(100.0);
            let response = dialog_modal(ctx, "error-dialog").show(ctx, |ui| {
                ui.set_width(width);
                dialog_header(ui, &title, &mut close);
                dialog_section(ui, egui::Margin::symmetric(16, 12), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("error-dialog-body")
                        .max_height(body_height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(egui::RichText::new(&error))
                                    .selectable(true)
                                    .wrap(),
                            );
                        });
                });
                dialog_footer(ui, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if dialog_primary_button(ui, &i18n::tr("Dismiss")).clicked() {
                            close = true;
                        }
                    });
                });
            });
            if close || response.should_close() {
                self.error = None;
            }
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
                        title: i18n::tr("Quit EdgeTerm?"),
                        message: i18n::tr_with(
                            "{count} session(s) are open. Close them and quit?",
                            &[("count", self.tabs.len().to_string())],
                        ),
                        confirm: i18n::tr("Quit"),
                        dangerous: true,
                    },
                    ConfirmAction::Quit,
                ));
            } else {
                self.close_requested = true;
            }
        }
        self.tick_tmux(ctx, Instant::now());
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
    fn draw_window_resize_edges(&self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (maximized, fullscreen) = ctx.input(|input| {
            let viewport = input.viewport();
            (
                viewport.maximized.unwrap_or(false),
                viewport.fullscreen.unwrap_or(false),
            )
        });
        if maximized || fullscreen {
            return;
        }
        let screen = ctx.content_rect();
        let edge = 4.0;
        let corner = 8.0;
        let left = screen.left();
        let right = screen.right();
        let top = screen.top();
        let bottom = screen.bottom();
        let zones = [
            (
                egui::Rect::from_min_max(
                    egui::pos2(left + corner, top),
                    egui::pos2(right - 3.0 * WINDOW_CONTROL_WIDTH, top + edge),
                ),
                egui::viewport::ResizeDirection::North,
                egui::CursorIcon::ResizeNorth,
            ),
            (
                egui::Rect::from_min_max(
                    egui::pos2(left + corner, bottom - edge),
                    egui::pos2(right - corner, bottom),
                ),
                egui::viewport::ResizeDirection::South,
                egui::CursorIcon::ResizeSouth,
            ),
            (
                egui::Rect::from_min_max(
                    egui::pos2(left, top + corner),
                    egui::pos2(left + edge, bottom - corner),
                ),
                egui::viewport::ResizeDirection::West,
                egui::CursorIcon::ResizeWest,
            ),
            (
                egui::Rect::from_min_max(
                    egui::pos2(right - edge, top + corner),
                    egui::pos2(right, bottom - corner),
                ),
                egui::viewport::ResizeDirection::East,
                egui::CursorIcon::ResizeEast,
            ),
            (
                egui::Rect::from_min_max(
                    egui::pos2(left, top),
                    egui::pos2(left + corner, top + corner),
                ),
                egui::viewport::ResizeDirection::NorthWest,
                egui::CursorIcon::ResizeNorthWest,
            ),
            (
                egui::Rect::from_min_max(
                    egui::pos2(left, bottom - corner),
                    egui::pos2(left + corner, bottom),
                ),
                egui::viewport::ResizeDirection::SouthWest,
                egui::CursorIcon::ResizeSouthWest,
            ),
            (
                egui::Rect::from_min_max(
                    egui::pos2(right - corner, bottom - corner),
                    egui::pos2(right, bottom),
                ),
                egui::viewport::ResizeDirection::SouthEast,
                egui::CursorIcon::ResizeSouthEast,
            ),
        ];
        for (index, (rect, direction, cursor)) in zones.into_iter().enumerate() {
            let response = ui.interact(
                rect,
                ui.scope_id().with(("window-resize", index)),
                egui::Sense::drag(),
            );
            let response = response.on_hover_cursor(cursor);
            if response.drag_started() {
                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(direction));
            }
        }
    }

    fn draw_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let palette = theme::palette(self.settings.theme);
        let maximized = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
        let title = self.last_window_title.clone();
        egui::Panel::top("menu")
            .exact_size(28.0)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(palette.app).inner_margin(egui::Margin::same(0)))
            .show(ui, |ui| {
                let bar_rect = ui.max_rect();
                let drag = ui.interact(
                    bar_rect,
                    ui.scope_id().with("titlebar-drag"),
                    egui::Sense::click_and_drag(),
                );
                if drag.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                if drag.double_clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                }
                let right_width = 3.0 * WINDOW_CONTROL_WIDTH + 40.0;
                let right_rect = egui::Rect::from_min_max(
                    egui::pos2(bar_rect.right() - right_width, bar_rect.top()),
                    bar_rect.max,
                );
                let left_rect = egui::Rect::from_min_max(
                    bar_rect.min,
                    egui::pos2(right_rect.left(), bar_rect.bottom()),
                );
                let left_used_right = ui
                    .scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(left_rect)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        |ui| {
                            ui.style_mut().spacing.button_padding = egui::vec2(8.0, 2.0);
                            ui.add_space(8.0);
                            theme::icon(ui, icons::TERMINAL);
                            ui.add_space(2.0);
                            let mut menu_right = ui.cursor().left();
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
                                        .radio(
                                            self.settings.gutter_mode == mode,
                                            i18n::tr(mode.label()),
                                        )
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
                                    i18n::tr("Warn Before Multi-line Paste"),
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
                                            i18n::tr("Show Menu"),
                                        )
                                        .clicked()
                                    {
                                        self.settings.right_click_action =
                                            RightClickAction::Menu;
                                        self.save_settings(ctx);
                                        ui.close();
                                    }
                                    let copy_paste_label = if self.settings.copy_on_select {
                                        i18n::tr("Paste")
                                    } else {
                                        i18n::tr("Copy or Paste")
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
                                        .radio(
                                            self.settings.program_clipboard == mode,
                                            i18n::tr(mode.label()),
                                        )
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
                                    i18n::tr("Command Suggestions"),
                                )
                                .changed()
                            {
                                self.save_settings(ctx);
                            }
                            if ui.button(i18n::tr("Clear Command History…")).clicked() {
                                self.confirm = Some((
                                    ConfirmDialog {
                                        title: i18n::tr("Clear Command History"),
                                        message: i18n::tr("Delete the recorded command history used for inline suggestions?"),
                                        confirm: i18n::tr("Clear"),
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
                                    open_search_with_selection(runtime);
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
                                "{}{}",
                                i18n::tr("Sessions"),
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
                                self.split_session(Side::Right);
                                ui.close();
                            }
                            if ui
                                .button(format!("{}{}", i18n::tr("Split Down"), self.shortcut_accel(ShortcutCommand::SplitDown)))
                                .clicked()
                            {
                                self.split_session(Side::Down);
                                ui.close();
                            }
                            let multi_pane = self.layout.pane_count() > 1;
                            if ui
                                .add_enabled(
                                    multi_pane,
                                    egui::Button::new(format!("{}{}", i18n::tr("Next Pane"), self.shortcut_accel(ShortcutCommand::NextPane))),
                                )
                                .clicked()
                            {
                                self.focus_pane_step(1);
                                ui.close();
                            }
                            if ui
                                .add_enabled(
                                    multi_pane,
                                    egui::Button::new(format!("{}{}", i18n::tr("Previous Pane"), self.shortcut_accel(ShortcutCommand::PrevPane))),
                                )
                                .clicked()
                            {
                                self.focus_pane_step(-1);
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
                                        let label = i18n::tr_with(
                                            "{panel} on {dock}",
                                            &[
                                                ("panel", i18n::tr(panel.label())),
                                                ("dock", i18n::tr(dock.label())),
                                            ],
                                        );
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
                                        .radio(
                                            self.settings.theme == theme,
                                            i18n::tr(theme.label()),
                                        )
                                        .clicked()
                                    {
                                        self.settings.theme = theme;
                                        self.save_settings(ctx);
                                    }
                                }
                            });
                            ui.menu_button(i18n::tr("Language"), |ui| {
                                for language in UiLanguage::all() {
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
                                    i18n::tr("Confirm Before Quitting"),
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
                        let help_menu = ui.menu_button(i18n::tr("Help"), |ui| {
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
                                        title: i18n::tr("Restore Default Settings"),
                                        message: i18n::tr("Restore panel visibility and layout, timestamp and line display, theme, font sizes, scrollback, command suggestions, mouse copy / paste, and the confirmation prompts to their defaults?"),
                                        confirm: i18n::tr("Restore"),
                                        dangerous: true,
                                    },
                                    ConfirmAction::ResetSettings,
                                ));
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(i18n::tr("About EdgeTerm")).clicked() {
                                self.about_open = true;
                                ui.close();
                            }
                        });
                        menu_right = help_menu.response.rect.right();
                            });
                            menu_right
                        },
                    )
                    .inner;
                let right_used_left = ui
                    .scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(right_rect)
                            .layout(egui::Layout::right_to_left(egui::Align::Center)),
                        |ui| {
                            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                            if window_control_button(ui, WindowControl::Close, &palette) {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            if window_control_button(
                                ui,
                                WindowControl::Maximize { maximized },
                                &palette,
                            ) {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(
                                    !maximized,
                                ));
                            }
                            if window_control_button(ui, WindowControl::Minimize, &palette) {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                            }
                            ui.add_space(4.0);
                            if ui
                                .add_sized([24.0, 24.0], egui::Button::new("□"))
                                .on_hover_text(i18n::tr("Panels"))
                                .clicked()
                            {
                                self.settings.show_sessions = !self.settings.show_sessions;
                                self.settings.show_filer = !self.settings.show_filer;
                                self.save_settings(ctx);
                            }
                            ui.add_space(4.0);
                            ui.min_rect().left()
                        },
                    )
                    .inner;
                let left_edge = left_used_right + 8.0;
                let right_edge = right_used_left - 8.0;
                let avail_width = (right_edge - left_edge).min(bar_rect.width() * 0.6);
                if avail_width > 24.0 {
                    let title_rect = egui::Rect::from_center_size(
                        bar_rect.center(),
                        egui::vec2(avail_width, bar_rect.height()),
                    )
                    .intersect(egui::Rect::from_min_max(
                        egui::pos2(left_edge, bar_rect.top()),
                        egui::pos2(right_edge, bar_rect.bottom()),
                    ));
                    if title_rect.width() > 24.0 {
                        ui.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(title_rect)
                                .layout(egui::Layout::centered_and_justified(
                                    egui::Direction::TopDown,
                                )),
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&title)
                                            .size(12.0)
                                            .color(palette.dim),
                                    )
                                    .truncate()
                                    .selectable(false),
                                );
                            },
                        );
                    }
                }
                ui.painter().line_segment(
                    [
                        egui::pos2(bar_rect.left(), bar_rect.bottom() - 0.5),
                        egui::pos2(bar_rect.right(), bar_rect.bottom() - 0.5),
                    ],
                    egui::Stroke::new(1.0, palette.border),
                );
            });
    }

    fn activate_relative_tab(&mut self, direction: isize) {
        if self.tabs.is_empty() {
            return;
        }
        self.ensure_layout();
        let pane = self.active_pane.clone();
        let ids = self.pane_tabs.get(&pane).cloned().unwrap_or_default();
        if ids.is_empty() {
            return;
        }
        let current = self
            .pane_active
            .get(&pane)
            .and_then(|active| ids.iter().position(|id| id == active))
            .unwrap_or(0) as isize;
        let target = ((current + direction).rem_euclid(ids.len() as isize)) as usize;
        let id = ids[target].clone();
        self.select_tab(&pane, &id);
    }

    fn bind_tab_to_focused_pane(&mut self, index: usize) {
        let Some(id) = self.tabs.get(index).map(|tab| tab.info.id.clone()) else {
            return;
        };
        let pane = self
            .pane_of_tab(&id)
            .unwrap_or_else(|| self.active_pane.clone());
        self.select_tab(&pane, &id);
    }

    fn split_session(&mut self, side: Side) {
        let Some(active) = self.active else {
            return;
        };
        let profile = self.tabs[active].profile.clone();
        self.ensure_layout();
        let target_pane = if self
            .layout
            .pane_ids()
            .iter()
            .any(|pane| pane == &self.active_pane)
        {
            self.active_pane.clone()
        } else {
            self.layout
                .pane_ids()
                .first()
                .cloned()
                .unwrap_or_else(|| "pane-1".into())
        };
        self.pane_counter += 1;
        let new_pane = format!("pane-{}", self.pane_counter);
        self.layout = self.layout.split_pane(&target_pane, side, &new_pane);
        self.pane_tabs.insert(new_pane.clone(), Vec::new());
        self.pane_active.remove(&new_pane);
        self.active_pane = new_pane;
        self.open_profile(profile);
        self.refocus_terminal = true;
    }

    fn focus_other_pane(&mut self) {
        self.focus_pane_step(1);
    }

    fn focus_pane_step(&mut self, step: isize) {
        self.ensure_layout();
        let Some(target) = self.layout.adjacent_pane(&self.active_pane, step) else {
            return;
        };
        if self
            .pane_tabs
            .get(&target)
            .is_none_or(|list| list.is_empty())
        {
            return;
        }
        self.active_pane = target;
        self.active = self.focused_tab_index();
        self.refocus_terminal = true;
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
        ui.take_available_space();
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
                        .radio(
                            current == target,
                            i18n::tr_with("Dock {dock}", &[("dock", i18n::tr(target.label()))]),
                        )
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
                if ui
                    .button(i18n::tr_with(
                        "Hide {panel}",
                        &[("panel", i18n::tr(panel.label()))],
                    ))
                    .clicked()
                {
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
        !self.settings.terminal_background_image.is_empty() && self.background_texture.is_some()
    }

    fn ensure_background_texture(&mut self, ctx: &egui::Context) {
        if self.settings.terminal_background_image.is_empty() {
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

    fn paint_background(&self, ui: &egui::Ui, rect: egui::Rect) {
        let Some(background) = &self.background_texture else {
            return;
        };
        let width = background.width.max(1) as f32;
        let height = background.height.max(1) as f32;
        let painter = ui.painter().with_clip_rect(rect);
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
            .set_title(i18n::tr("Choose a background image"))
            .add_filter(i18n::tr("Images"), &["png", "jpg", "jpeg", "bmp"])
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
            .set_title(i18n::tr("Import OpenSSH Config"))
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
        panel_header(
            ui,
            &i18n::tr("SESSION"),
            icons::SERVER,
            p.session,
            Some(""),
            |ui| {
                let active_state = self.active_tab().map(|tab| tab.state.clone());
                let power_title = match active_state.as_deref() {
                    Some("connected") => i18n::tr("Disconnect"),
                    Some("connecting") => i18n::tr("Connecting…"),
                    Some("closed") | Some("error") => i18n::tr("Reconnect"),
                    _ => i18n::tr("No active session"),
                };
                let power = icon_button(ui, icons::PLUG, &power_title, connected);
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
                if icon_button(ui, icons::ADD, &i18n::tr("New session"), false).clicked() {
                    self.new_profile(SessionKind::Ssh);
                }
            },
        );
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            let field_width = (ui.available_width() - 18.0).max(80.0);
            egui::Frame::NONE
                .fill(p.field)
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(8, 3))
                .show(ui, |ui| {
                    ui.set_width(field_width);
                    ui.horizontal(|ui| {
                        theme::icon(ui, icons::SEARCH);
                        ui.add(
                            egui::TextEdit::singleline(&mut self.session_filter)
                                .frame(egui::Frame::NONE)
                                .align(egui::Align2::LEFT_CENTER)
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
                    let local_label = i18n::tr("Local shell").to_lowercase();
                    if kind == SessionKind::Local
                        && (filter.is_empty()
                            || "local shell".contains(&filter)
                            || local_label.contains(&filter))
                    {
                        kind_profiles.push(local.clone());
                    }
                    let mut by_group: HashMap<Option<String>, Vec<SessionProfile>> = HashMap::new();
                    for profile in kind_profiles {
                        let group_id = effective_group_id(&groups, &profile);
                        by_group.entry(group_id).or_default().push(profile);
                    }
                    for members in by_group.values_mut() {
                        members.sort_by_key(|profile| profile.name.to_lowercase());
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
                            egui::RichText::new(i18n::tr(label))
                                .size(self.settings.panel_font_size)
                                .color(p.dim)
                                .strong(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
                                        egui::Layout::right_to_left(egui::Align::Center),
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
                                row.on_hover_text(i18n::tr_with(
                                    "{location} · right-click for options",
                                    &[("location", location)],
                                ))
                                .context_menu(|ui| {
                                    if ui.button(i18n::tr("New Session…")).clicked() {
                                        new_session_in_group = Some((group.kind, group.id.clone()));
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
        if let Some((id, group_id)) = move_profile
            && let Some(mut profile) = self.profiles.iter().find(|p| p.id == id).cloned()
        {
            profile.group_id = group_id;
            if let Err(error) = self.service.store.save(profile) {
                self.error = Some(error.to_string());
            }
            self.profiles = self.service.store.list();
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
            let mut message = i18n::tr_with(
                "Delete saved session “{name}”? This cannot be undone.",
                &[("name", name.clone())],
            );
            if scoped > 0 {
                message.push_str(&i18n::tr_with(
                    " {count} saved Sender command(s) scoped to it will be deleted with it.",
                    &[("count", scoped.to_string())],
                ));
            }
            self.confirm = Some((
                ConfirmDialog {
                    title: i18n::tr("Delete session?"),
                    message,
                    confirm: i18n::tr("Delete"),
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
                    i18n::tr("1 session")
                } else {
                    i18n::tr_with(
                        "{count} sessions",
                        &[("count", inside_profiles.to_string())],
                    )
                });
            }
            if scoped > 0 {
                contents.push(if scoped == 1 {
                    i18n::tr("1 saved Sender command")
                } else {
                    i18n::tr_with(
                        "{count} saved Sender commands",
                        &[("count", scoped.to_string())],
                    )
                });
            }
            let consequence = if contents.is_empty() {
                i18n::tr("It contains no sessions.")
            } else {
                i18n::tr_with(
                    "Its subgroups, {contents} will be deleted with it. This cannot be undone.",
                    &[("contents", contents.join(&i18n::tr(" and ")))],
                )
            };
            self.confirm = Some((
                ConfirmDialog {
                    title: i18n::tr("Delete Group"),
                    message: i18n::tr_with(
                        "Delete the group “{name}” and everything in it? {consequence}",
                        &[("name", group.name.clone()), ("consequence", consequence)],
                    ),
                    confirm: i18n::tr("Delete"),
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
        visible.sort_by_key(|command| command.name.to_lowercase());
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
            ui.horizontal(|ui| {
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
                        LineEnding::None => i18n::tr("None"),
                        LineEnding::Lf => i18n::tr("LF (\\n)"),
                        LineEnding::Crlf => i18n::tr("CRLF (\\r\\n)"),
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut next_ending, LineEnding::None, i18n::tr("None"));
                        ui.selectable_value(&mut next_ending, LineEnding::Lf, i18n::tr("LF (\\n)"));
                        ui.selectable_value(
                            &mut next_ending,
                            LineEnding::Crlf,
                            i18n::tr("CRLF (\\r\\n)"),
                        );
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
                        SenderTarget::Current => i18n::tr("Current Session"),
                        SenderTarget::All => i18n::tr_with(
                            "All Sessions ({count})",
                            &[("count", terminal_count.to_string())],
                        ),
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut next_target,
                            SenderTarget::Current,
                            i18n::tr("Current Session"),
                        );
                        ui.selectable_value(
                            &mut next_target,
                            SenderTarget::All,
                            i18n::tr_with(
                                "All Sessions ({count})",
                                &[("count", terminal_count.to_string())],
                            ),
                        );
                    });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(10.0);
                    if self.sender_can_compact()
                        && icon_button_sized(
                            ui,
                            icons::ARROW_DOWN,
                            &i18n::tr("Show saved commands in one row"),
                            false,
                            22.0,
                        )
                        .clicked()
                    {
                        collapse_requested = true;
                    }
                    ui.label(
                        egui::RichText::new(i18n::tr_with(
                            "{count} saved",
                            &[("count", commands.len().to_string())],
                        ))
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
                            let placeholder = i18n::tr_with(
                                "Type a command ({ending}); Shift+Enter adds a line",
                                &[("ending", i18n::tr(sender_ui::ending_label(ending)))],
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
                                && icon_button_sized(
                                    ui,
                                    icons::CLOSE,
                                    &i18n::tr("Clear command"),
                                    false,
                                    18.0,
                                )
                                .clicked()
                            {
                                clear_text = true;
                            }
                        });
                    });
                if running {
                    if icon_button_sized(
                        ui,
                        icons::STOP,
                        &i18n::tr("Stop after the current line"),
                        true,
                        26.0,
                    )
                    .clicked()
                    {
                        stop_send = true;
                    }
                } else if icon_button_sized(
                    ui,
                    icons::RUN_COMPACT,
                    &i18n::tr("Run command (Enter)"),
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
                    &if schedule_view.is_some() {
                        i18n::tr("A command is repeating on a timer")
                    } else {
                        i18n::tr("Repeat on a timer")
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
                let save_label = if editing.is_some() {
                    i18n::tr("Update")
                } else {
                    i18n::tr("Save")
                };
                let save_response = ui.add_enabled(save_enabled, egui::Button::new(save_label));
                let save_response = save_response.on_hover_text(if let Some(editing) = &editing {
                    i18n::tr_with(
                        "Update \"{name}\" — asks where to list it",
                        &[("name", editing.name.clone())],
                    )
                } else {
                    i18n::tr("Save the command — asks where to list it")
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
                            i18n::tr("Update and list under")
                        } else {
                            i18n::tr("Save and list under")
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
                        SenderTarget::All => i18n::tr("all sessions"),
                        SenderTarget::Current => i18n::tr("one session"),
                    };
                    let count = if times > 0 {
                        i18n::tr_with(
                            "sent {sent} of {times}",
                            &[("sent", sent.to_string()), ("times", times.to_string())],
                        )
                    } else {
                        i18n::tr_with("sent {sent}", &[("sent", sent.to_string())])
                    };
                    let next = match next_at {
                        Some(next_at) => {
                            let seconds = next_at
                                .saturating_duration_since(Instant::now())
                                .as_secs_f64();
                            i18n::tr_with(
                                " · next in {seconds} s",
                                &[("seconds", (seconds.ceil() as u64).to_string())],
                            )
                        }
                        None => i18n::tr(" · sending…"),
                    };
                    ui.label(i18n::tr_with(
                        "Repeating {text} every {every} · {target} · {count}{next}",
                        &[
                            ("text", text),
                            ("every", sender_ui::describe_every(every)),
                            ("target", target_label),
                            ("count", count),
                            ("next", next),
                        ],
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
                        egui::RichText::new(i18n::tr(
                            "Sends the command to the chosen targets on a timer, e.g. to keep a session alive.",
                        ))
                        .small()
                        .color(p.faint),
                    );
                    if ui
                        .add_enabled(
                            !command_text.is_empty(),
                            egui::Button::new(i18n::tr("Start")),
                        )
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
                        egui::RichText::new(i18n::tr_with(
                            "{count} saved commands",
                            &[("count", visible.len().to_string())],
                        ))
                        .small()
                        .color(p.faint),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                        ui.add_space(10.0);
                        if icon_button_sized(
                            ui,
                            icons::CHEVRON_RIGHT,
                            &i18n::tr("Next page"),
                            false,
                            18.0,
                        )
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
                        if icon_button_sized(
                            ui,
                            icons::CHEVRON_LEFT,
                            &i18n::tr("Previous page"),
                            false,
                            18.0,
                        )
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
                            i18n::tr("Save a command to add it here.")
                        } else {
                            i18n::tr("No saved commands apply to this session; they are listed under the sessions, groups or kinds they were saved to.")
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
            let row_height = ui.available_height().max(40.0);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), row_height),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                ui.add_space(8.0);
                sender_badge(ui, p);
                ui.add_space(8.0);
                let tag_width = (ui.available_width() - controls_width).max(100.0);
                egui::ScrollArea::horizontal()
                    .id_salt("sender-quick-tags")
                    .max_width(tag_width)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if visible.is_empty() {
                                let message = if commands.is_empty() {
                                    i18n::tr("Save a command to add it here.")
                                } else {
                                    i18n::tr("No saved commands apply to this session; they are listed under the sessions, groups or kinds they were saved to.")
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
                    egui::Button::new(i18n::tr_with(
                        "More {count}",
                        &[("count", visible.len().to_string())],
                    ))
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
                                    egui::RichText::new(i18n::tr_with(
                                        "Showing 100 of {count}; type to narrow",
                                        &[("count", matches.len().to_string())],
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
                        .add(
                            egui::Button::new(i18n::tr("Stop sending"))
                                .min_size(egui::vec2(0.0, 26.0)),
                        )
                        .clicked()
                {
                    stop_send = true;
                }
                if schedule_view.is_some()
                    && ui
                        .add(
                            egui::Button::new(i18n::tr("Stop repeat"))
                                .min_size(egui::vec2(0.0, 26.0)),
                        )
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
                        SenderTarget::Current => i18n::tr("Current Session"),
                        SenderTarget::All => i18n::tr_with(
                            "All Sessions ({count})",
                            &[("count", terminal_count.to_string())],
                        ),
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut next_target,
                            SenderTarget::Current,
                            i18n::tr("Current Session"),
                        );
                        ui.selectable_value(
                            &mut next_target,
                            SenderTarget::All,
                            i18n::tr_with(
                                "All Sessions ({count})",
                                &[("count", terminal_count.to_string())],
                            ),
                        );
                    });
                let new_label = if editing.is_some() {
                    i18n::tr("Continue editing")
                } else {
                    i18n::tr("New")
                };
                if ui
                    .add(egui::Button::new(new_label).min_size(egui::vec2(0.0, 26.0)))
                    .clicked()
                {
                    expand_requested = true;
                }
                if icon_button_sized(ui, icons::ARROW_UP, &i18n::tr("Expand Sender"), false, 26.0)
                    .clicked()
                {
                    expand_requested = true;
                }
                },
            );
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
        let width = ui.available_width();
        let height = ui.available_height();
        ui.allocate_ui_with_layout(
            egui::vec2(width, height),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "Filer: {}",
                        filer_path.unwrap_or_else(|| "—".into())
                    ))
                    .size(11.0)
                    .color(p.faint),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
            },
        );
    }

    fn draw_workspace(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(self.settings.theme);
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
                    egui::RichText::new(i18n::tr(
                        "Press Alt+N for a new session, or pick one from the Session panel.",
                    ))
                    .color(p.dim),
                );
                ui.add_space(18.0);
                if ui.button(i18n::tr("New Session")).clicked() {
                    self.new_profile(SessionKind::Ssh);
                }
            });
            return;
        }
        self.ensure_layout();
        self.active = self.focused_tab_index().or(self.active);
        let available = ui.available_rect_before_wrap();
        if available.width() <= 2.0 || available.height() <= 2.0 {
            return;
        }
        let now = ui.input(|i| i.time);
        let pane_ids = self.layout.pane_ids();
        let layout_rects = self.layout.layout_rects();

        let visible_ids: HashSet<String> = pane_ids
            .iter()
            .filter_map(|pane| self.pane_active.get(pane).cloned())
            .collect();
        for tab in self.tabs.iter_mut() {
            if visible_ids.contains(&tab.info.id) {
                continue;
            }
            if let Some(runtime) = &mut tab.runtime {
                terminal::pump_hidden(runtime, now);
            }
        }

        let tab_bar_height = 35.0_f32;
        let tab_width = 190.0_f32;
        let mut close_ids: Option<Vec<String>> = None;
        let mut tab_menu: Option<TabMenuAction> = None;
        let mut focus_clicked: Option<String> = None;
        let mut pane_visuals: Vec<(String, egui::Rect)> = Vec::new();
        let refocus_all = std::mem::take(&mut self.refocus_terminal);

        for pane_id in &pane_ids {
            let Some(frac) = layout_rects.panes.get(pane_id) else {
                continue;
            };
            let rect = egui::Rect::from_min_max(
                egui::pos2(
                    available.left() + available.width() * frac.x,
                    available.top() + available.height() * frac.y,
                ),
                egui::pos2(
                    available.left() + available.width() * (frac.x + frac.w),
                    available.top() + available.height() * (frac.y + frac.h),
                ),
            );
            if rect.width() <= 1.0 || rect.height() <= 1.0 {
                continue;
            }
            pane_visuals.push((pane_id.clone(), rect));
            let focused = *pane_id == self.active_pane;
            let strip_rect =
                egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), tab_bar_height));
            self.draw_pane_strip(ui, pane_id, strip_rect, &p, &mut close_ids, &mut tab_menu);
            let body_rect = egui::Rect::from_min_max(
                egui::pos2(rect.left(), rect.top() + tab_bar_height),
                rect.max,
            );
            let active_id = self.pane_active.get(pane_id).cloned();
            match active_id
                .as_deref()
                .and_then(|id| self.tabs.iter().position(|tab| tab.info.id == id))
            {
                Some(index) => {
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(body_rect)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    child.set_clip_rect(body_rect.intersect(ui.clip_rect()));
                    let clicked = self.draw_workspace_body(
                        &mut child,
                        index,
                        focused,
                        refocus_all && focused,
                    );
                    if clicked && !focused {
                        focus_clicked = Some(pane_id.clone());
                    }
                }
                None => {
                    if !self.background_active() {
                        ui.painter().rect_filled(body_rect, 0.0, p.terminal);
                    }
                    ui.painter().text(
                        body_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        i18n::tr("Empty pane"),
                        egui::FontId::proportional(12.0),
                        p.faint,
                    );
                }
            }
        }

        // Splitters overlay the boundaries between panes.
        for splitter in layout_rects.splitters.clone() {
            let line = egui::Rect::from_min_max(
                egui::pos2(
                    available.left() + available.width() * splitter.rect.x,
                    available.top() + available.height() * splitter.rect.y,
                ),
                egui::pos2(
                    available.left() + available.width() * (splitter.rect.x + splitter.rect.w),
                    available.top() + available.height() * (splitter.rect.y + splitter.rect.h),
                ),
            );
            let row = splitter.direction == crate::layout::SplitDirection::Row;
            let hit = if row {
                egui::Rect::from_center_size(line.center(), egui::vec2(7.0, line.height().max(1.0)))
            } else {
                egui::Rect::from_center_size(line.center(), egui::vec2(line.width().max(1.0), 7.0))
            };
            let id = ui
                .scope_id()
                .with(("pane-splitter", &splitter.path, splitter.index));
            let response = ui.interact(hit, id, egui::Sense::drag());
            let color = if response.hovered() || response.dragged() {
                p.accent
            } else {
                p.border
            };
            if row {
                ui.painter().rect_filled(
                    egui::Rect::from_center_size(line.center(), egui::vec2(1.0, line.height())),
                    0.0,
                    color,
                );
            } else {
                ui.painter().rect_filled(
                    egui::Rect::from_center_size(line.center(), egui::vec2(line.width(), 1.0)),
                    0.0,
                    color,
                );
            }
            if response.hovered() || response.dragged() {
                ui.ctx().set_cursor_icon(if row {
                    egui::CursorIcon::ResizeHorizontal
                } else {
                    egui::CursorIcon::ResizeVertical
                });
            }
            if response.dragged() {
                let delta = response.drag_delta();
                let delta_px = if row { delta.x } else { delta.y };
                let extent_px = if row {
                    available.width() * splitter.extent
                } else {
                    available.height() * splitter.extent
                };
                if extent_px > 1.0 && delta_px != 0.0 {
                    let delta_fraction = delta_px / extent_px;
                    let min_fraction = 120.0 / extent_px;
                    self.layout = self.layout.resize_split(
                        &splitter.path,
                        splitter.index,
                        delta_fraction,
                        min_fraction,
                    );
                }
            }
        }

        // Tab dragging: live reordering inside the owning strip, and a drop
        // target everywhere else.
        if let Some(drag) = self.tab_drag.clone() {
            let (pointer, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
            if let Some(pointer) = pointer {
                let target = self.tab_drop_target(
                    &drag.id,
                    pointer,
                    &pane_visuals,
                    tab_width,
                    tab_bar_height,
                );
                if down {
                    if let Some(TabDropTarget::Strip { pane, index }) = &target
                        && self.pane_of_tab(&drag.id).as_deref() == Some(pane.as_str())
                        && let Some(list) = self.pane_tabs.get_mut(pane)
                        && let Some(from) = list.iter().position(|id| id == &drag.id)
                    {
                        let moved = list.remove(from);
                        let clamped = (*index).min(list.len());
                        list.insert(clamped, moved);
                    }
                    self.paint_tab_drag_overlay(
                        ui,
                        &drag,
                        pointer,
                        target.as_ref(),
                        &pane_visuals,
                        tab_width,
                        tab_bar_height,
                        &p,
                    );
                } else {
                    if let Some(target) = target {
                        match target {
                            TabDropTarget::Strip { pane, index } => {
                                self.move_tab_to_pane(&drag.id, &pane, Some(index));
                            }
                            TabDropTarget::Center { pane } => {
                                self.move_tab_to_pane(&drag.id, &pane, None);
                            }
                            TabDropTarget::Split { pane, side } => {
                                self.split_tab_to_pane(&drag.id, &pane, side);
                            }
                        }
                    }
                    self.tab_drag = None;
                }
            } else if !down {
                self.tab_drag = None;
            }
        }

        self.finish_workspace_actions(close_ids, tab_menu, focus_clicked);
    }

    fn finish_workspace_actions(
        &mut self,
        close_ids: Option<Vec<String>>,
        tab_menu: Option<TabMenuAction>,
        focus_clicked: Option<String>,
    ) {
        if let Some(pane) = focus_clicked {
            if let Some(active) = self.pane_active.get(&pane).cloned() {
                self.select_tab(&pane, &active);
            } else {
                self.active_pane = pane;
                self.active = self.focused_tab_index();
                self.refocus_terminal = true;
            }
        }
        if let Some(ids) = close_ids {
            self.request_close_tabs(ids);
        }
        if let Some(action) = tab_menu {
            match action {
                TabMenuAction::Close(id) => self.request_close_tabs(vec![id]),
                TabMenuAction::CloseOthers(id) => {
                    let pane = self.pane_of_tab(&id);
                    let ids: Vec<String> = self
                        .tabs
                        .iter()
                        .filter(|tab| tab.info.id != id)
                        .filter(|tab| {
                            pane.as_ref().is_none_or(|pane| {
                                self.pane_tabs
                                    .get(pane)
                                    .is_some_and(|list| list.contains(&tab.info.id))
                            })
                        })
                        .map(|tab| tab.info.id.clone())
                        .collect();
                    self.request_close_tabs(ids);
                }
                TabMenuAction::CloseLeft(id) => {
                    let ids = self.pane_tabs_relative_to(&id, true);
                    self.request_close_tabs(ids);
                }
                TabMenuAction::CloseRight(id) => {
                    let ids = self.pane_tabs_relative_to(&id, false);
                    self.request_close_tabs(ids);
                }
                TabMenuAction::CloseAll(id) => {
                    let ids = self
                        .pane_of_tab(&id)
                        .and_then(|pane| self.pane_tabs.get(&pane).cloned())
                        .unwrap_or_else(|| {
                            self.tabs.iter().map(|tab| tab.info.id.clone()).collect()
                        });
                    self.request_close_tabs(ids);
                }
                TabMenuAction::Duplicate(id) => {
                    if let Some(index) = self.tabs.iter().position(|tab| tab.info.id == id) {
                        let profile = self.tabs[index].profile.clone();
                        self.open_profile(profile);
                    }
                }
                TabMenuAction::Reconnect(id) => {
                    if let Some(index) = self.tabs.iter().position(|tab| tab.info.id == id) {
                        self.reconnect(index);
                    }
                }
                TabMenuAction::Disconnect(id) => {
                    if let Some(index) = self.tabs.iter().position(|tab| tab.info.id == id) {
                        self.disconnect(index);
                    }
                }
                TabMenuAction::Save(id) => {
                    if let Some(index) = self.tabs.iter().position(|tab| tab.info.id == id) {
                        let profile = self.tabs[index].profile.clone();
                        self.profile_dialog_tab = Some(id);
                        self.profile_dialog = Some(ProfileDialog::edit(&profile));
                    }
                }
            }
        }
    }

    /// Tab ids in the same pane as `id`, left or right of it in strip order.
    fn pane_tabs_relative_to(&self, id: &str, left: bool) -> Vec<String> {
        let Some(pane) = self.pane_of_tab(id) else {
            return Vec::new();
        };
        let Some(list) = self.pane_tabs.get(&pane) else {
            return Vec::new();
        };
        let Some(position) = list.iter().position(|entry| entry == id) else {
            return Vec::new();
        };
        if left {
            list[..position].to_vec()
        } else {
            list[position + 1..].to_vec()
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pane_strip(
        &mut self,
        ui: &mut egui::Ui,
        pane_id: &str,
        rect: egui::Rect,
        p: &Palette,
        close_ids: &mut Option<Vec<String>>,
        tab_menu: &mut Option<TabMenuAction>,
    ) {
        let tab_bar_height = rect.height();
        let tab_width = 190.0_f32;
        ui.painter().rect_filled(rect, 0.0, p.panel_alt);
        ui.painter().line_segment(
            [
                egui::pos2(rect.left(), rect.bottom() - 0.5),
                egui::pos2(rect.right(), rect.bottom() - 0.5),
            ],
            egui::Stroke::new(1.0, p.border),
        );
        let ids = self.pane_tabs.get(pane_id).cloned().unwrap_or_default();
        let active_id = self.pane_active.get(pane_id).cloned();
        let overflow_width = 26.0_f32;
        let tabs_area_width = (rect.width() - overflow_width).max(0.0);
        let mut scroll = self.pane_scroll.get(pane_id).copied().unwrap_or(0.0);
        let max_scroll = (ids.len() as f32 * tab_width - tabs_area_width).max(0.0);
        if self.tab_drag.is_none()
            && let Some(active_id) = active_id.as_deref()
            && let Some(index) = ids.iter().position(|id| id == active_id)
        {
            let start = index as f32 * tab_width;
            let end = start + tab_width;
            if start < scroll {
                scroll = start;
            } else if end > scroll + tabs_area_width {
                scroll = end - tabs_area_width;
            }
        }
        let tabs_rect =
            egui::Rect::from_min_size(rect.min, egui::vec2(tabs_area_width, tab_bar_height));
        if max_scroll > 0.0 && ui.rect_contains_pointer(tabs_rect) {
            let delta = ui.input(|i| i.smooth_scroll_delta.y);
            if delta != 0.0 {
                scroll = (scroll - delta).clamp(0.0, max_scroll);
            }
        }
        scroll = scroll.clamp(0.0, max_scroll);
        self.pane_scroll.insert(pane_id.to_string(), scroll);

        let mut clicked_id: Option<String> = None;
        {
            let mut tab_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(tabs_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            tab_ui.set_clip_rect(tabs_rect);
            let tab_count = ids.len();
            for (position, tab_id) in ids.iter().enumerate() {
                let Some((name, address, info_color, state, activity, ai_session)) = self
                    .tabs
                    .iter()
                    .find(|tab| &tab.info.id == tab_id)
                    .map(|tab| {
                        (
                            tab.info.name.clone(),
                            tab.info.address.clone(),
                            tab.info.color.clone(),
                            tab.state.clone(),
                            tab.activity,
                            tab.ai_session,
                        )
                    })
                else {
                    continue;
                };
                let full_rect = egui::Rect::from_min_size(
                    egui::pos2(
                        rect.left() + position as f32 * tab_width - scroll,
                        rect.top(),
                    ),
                    egui::vec2(tab_width, tab_bar_height),
                );
                let visible = full_rect.intersect(tabs_rect);
                if visible.width() <= 0.0 {
                    continue;
                }
                let selected = active_id.as_deref() == Some(tab_id.as_str());
                let tab_color = info_color
                    .as_deref()
                    .and_then(theme::parse_css_color)
                    .unwrap_or_else(|| session_color(tab_id));
                let title: String = name.chars().take(24).collect();
                let state_color = match activity {
                    TabActivity::Running => Color32::from_rgb(96, 165, 250),
                    TabActivity::Complete => Color32::from_rgb(74, 222, 128),
                    TabActivity::Idle => match state.as_str() {
                        "connected" => tab_color,
                        "connecting" => p.yellow,
                        _ => p.faint,
                    },
                };
                let dragging = self
                    .tab_drag
                    .as_ref()
                    .is_some_and(|drag| drag.id == *tab_id);
                let response = tab_ui.allocate_rect(visible, egui::Sense::click_and_drag());
                let hover = if ai_session {
                    format!("{name} · {address} · AI")
                } else {
                    format!("{name} · {address}")
                };
                let response = response.on_hover_text(hover);
                if !dragging {
                    paint_tab_surface(
                        tab_ui.painter(),
                        full_rect,
                        position,
                        &title,
                        tab_color,
                        selected,
                        response.hovered(),
                        state_color,
                        self.settings.panel_font_size,
                        p,
                    );
                    let close_rect = egui::Rect::from_center_size(
                        egui::pos2(full_rect.right() - 22.0, full_rect.center().y),
                        egui::vec2(20.0, 20.0),
                    );
                    let close_visible = close_rect.intersect(tabs_rect);
                    if close_visible.width() > 0.0 {
                        let close_response =
                            tab_ui.allocate_rect(close_visible, egui::Sense::click());
                        if close_response.hovered() {
                            tab_ui
                                .painter()
                                .circle_filled(close_rect.center(), 9.0, p.hover);
                        }
                        tab_ui.painter().text(
                            close_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            icons::CLOSE,
                            egui::FontId::new(
                                12.0,
                                egui::FontFamily::Name(theme::ICON_FONT.into()),
                            ),
                            p.faint,
                        );
                        if close_response.clicked() {
                            *close_ids = Some(vec![tab_id.clone()]);
                        }
                    }
                }
                if response.clicked() {
                    clicked_id = Some(tab_id.clone());
                }
                if response.drag_started() {
                    if let Some(pointer) = tab_ui.input(|i| i.pointer.interact_pos()) {
                        self.tab_drag = Some(TabDrag {
                            id: tab_id.clone(),
                            grab_x: (pointer.x - full_rect.left()).clamp(0.0, tab_width),
                        });
                    }
                    clicked_id = Some(tab_id.clone());
                }
                response.context_menu(|ui| {
                    if ui.button(i18n::tr("Save Session…")).clicked() {
                        *tab_menu = Some(TabMenuAction::Save(tab_id.clone()));
                        ui.close();
                    }
                    if ui.button(i18n::tr("Duplicate Tab")).clicked() {
                        *tab_menu = Some(TabMenuAction::Duplicate(tab_id.clone()));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(i18n::tr("Close Session")).clicked() {
                        *tab_menu = Some(TabMenuAction::Close(tab_id.clone()));
                        ui.close();
                    }
                    if tab_count > 1 {
                        if ui.button(i18n::tr("Close Other Sessions")).clicked() {
                            *tab_menu = Some(TabMenuAction::CloseOthers(tab_id.clone()));
                            ui.close();
                        }
                        if position > 0
                            && ui.button(i18n::tr("Close Sessions to the Left")).clicked()
                        {
                            *tab_menu = Some(TabMenuAction::CloseLeft(tab_id.clone()));
                            ui.close();
                        }
                        if position + 1 < tab_count
                            && ui.button(i18n::tr("Close Sessions to the Right")).clicked()
                        {
                            *tab_menu = Some(TabMenuAction::CloseRight(tab_id.clone()));
                            ui.close();
                        }
                        if ui.button(i18n::tr("Close All Sessions")).clicked() {
                            *tab_menu = Some(TabMenuAction::CloseAll(tab_id.clone()));
                            ui.close();
                        }
                    }
                    ui.separator();
                    if matches!(state.as_str(), "closed" | "error") {
                        if ui.button(i18n::tr("Reconnect")).clicked() {
                            *tab_menu = Some(TabMenuAction::Reconnect(tab_id.clone()));
                            ui.close();
                        }
                    } else if ui.button(i18n::tr("Disconnect")).clicked() {
                        *tab_menu = Some(TabMenuAction::Disconnect(tab_id.clone()));
                        ui.close();
                    }
                });
            }
        }
        let overflow_rect = egui::Rect::from_min_max(
            egui::pos2(rect.right() - overflow_width, rect.top()),
            rect.max,
        );
        let overflow_response = ui.allocate_rect(overflow_rect, egui::Sense::click());
        if overflow_response.hovered() {
            ui.painter().rect_filled(overflow_rect, 0.0, p.hover);
        }
        ui.painter().text(
            overflow_rect.center(),
            egui::Align2::CENTER_CENTER,
            "▾",
            egui::FontId::proportional(12.0),
            if max_scroll > 0.0 { p.dim } else { p.faint },
        );
        let mut overflow_pick: Option<String> = None;
        egui::Popup::menu(&overflow_response).show(|ui| {
            ui.set_min_width(200.0);
            if ids.is_empty() {
                ui.label(
                    egui::RichText::new(i18n::tr("No sessions in this pane"))
                        .small()
                        .color(p.faint),
                );
            }
            for tab_id in &ids {
                let Some(name) = self
                    .tabs
                    .iter()
                    .find(|tab| &tab.info.id == tab_id)
                    .map(|tab| tab.info.name.clone())
                else {
                    continue;
                };
                let selected = active_id.as_deref() == Some(tab_id.as_str());
                if ui.selectable_label(selected, name).clicked() {
                    overflow_pick = Some(tab_id.clone());
                    ui.close();
                }
            }
        });
        if let Some(tab_id) = overflow_pick {
            clicked_id = Some(tab_id);
        }
        if let Some(tab_id) = clicked_id {
            self.select_tab(pane_id, &tab_id);
        }
    }

    fn tab_drop_target(
        &self,
        drag_id: &str,
        pointer: egui::Pos2,
        pane_visuals: &[(String, egui::Rect)],
        tab_width: f32,
        tab_bar_height: f32,
    ) -> Option<TabDropTarget> {
        let own_pane = self.pane_of_tab(drag_id);
        const SPLIT_ZONE: f32 = 0.25;
        for (pane, rect) in pane_visuals {
            if !rect.contains(pointer) {
                continue;
            }
            let strip_bottom = rect.top() + tab_bar_height;
            if pointer.y < strip_bottom {
                let scroll = self.pane_scroll.get(pane).copied().unwrap_or(0.0);
                let relative = pointer.x - rect.left() + scroll;
                let index = (relative / tab_width).round().max(0.0) as usize;
                return Some(TabDropTarget::Strip {
                    pane: pane.clone(),
                    index,
                });
            }
            let body_top = strip_bottom;
            let body_h = (rect.bottom() - body_top).max(1.0);
            let body_w = rect.width().max(1.0);
            let px = (pointer.x - rect.left()) / body_w;
            let py = (pointer.y - body_top) / body_h;
            let nearest = px.min(1.0 - px).min(py).min(1.0 - py);
            if nearest > SPLIT_ZONE {
                if own_pane.as_deref() == Some(pane.as_str()) {
                    return None;
                }
                return Some(TabDropTarget::Center { pane: pane.clone() });
            }
            let side = if nearest == px {
                Side::Left
            } else if nearest == 1.0 - px {
                Side::Right
            } else if nearest == py {
                Side::Up
            } else {
                Side::Down
            };
            return Some(TabDropTarget::Split {
                pane: pane.clone(),
                side,
            });
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_tab_drag_overlay(
        &self,
        ui: &egui::Ui,
        drag: &TabDrag,
        pointer: egui::Pos2,
        target: Option<&TabDropTarget>,
        pane_visuals: &[(String, egui::Rect)],
        tab_width: f32,
        tab_bar_height: f32,
        p: &Palette,
    ) {
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("tab-drag-overlay"),
        ));
        if let Some(target) = target {
            match target {
                TabDropTarget::Strip { pane, index } => {
                    if let Some((_, rect)) = pane_visuals.iter().find(|(id, _)| id == pane) {
                        let scroll = self.pane_scroll.get(pane).copied().unwrap_or(0.0);
                        let x = (rect.left() + *index as f32 * tab_width - scroll)
                            .clamp(rect.left(), rect.right() - 1.0);
                        painter.rect_filled(
                            egui::Rect::from_min_size(
                                egui::pos2(x - 1.0, rect.top()),
                                egui::vec2(2.0, tab_bar_height),
                            ),
                            0.0,
                            p.accent,
                        );
                    }
                }
                TabDropTarget::Center { pane } => {
                    if let Some((_, rect)) = pane_visuals.iter().find(|(id, _)| id == pane) {
                        painter.rect_stroke(
                            rect.shrink(2.0),
                            4.0,
                            egui::Stroke::new(2.0, p.accent),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
                TabDropTarget::Split { pane, side } => {
                    if let Some((_, rect)) = pane_visuals.iter().find(|(id, _)| id == pane) {
                        let body = egui::Rect::from_min_max(
                            egui::pos2(rect.left(), rect.top() + tab_bar_height),
                            rect.max,
                        );
                        let zone = match side {
                            Side::Left => egui::Rect::from_min_max(
                                body.min,
                                egui::pos2(body.left() + body.width() * 0.5, body.bottom()),
                            ),
                            Side::Right => egui::Rect::from_min_max(
                                egui::pos2(body.left() + body.width() * 0.5, body.top()),
                                body.max,
                            ),
                            Side::Up => egui::Rect::from_min_max(
                                body.min,
                                egui::pos2(body.right(), body.top() + body.height() * 0.5),
                            ),
                            Side::Down => egui::Rect::from_min_max(
                                egui::pos2(body.left(), body.top() + body.height() * 0.5),
                                body.max,
                            ),
                        };
                        painter.rect_filled(zone, 0.0, theme::tint(p.accent, 40));
                        painter.rect_stroke(
                            zone.shrink(1.0),
                            0.0,
                            egui::Stroke::new(2.0, p.accent),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
            }
        }
        if let Some(total) = self
            .tabs
            .iter()
            .find(|tab| tab.info.id == drag.id)
            .map(|tab| {
                (
                    tab.info.name.chars().take(24).collect::<String>(),
                    tab.info
                        .color
                        .as_deref()
                        .and_then(theme::parse_css_color)
                        .unwrap_or_else(|| session_color(&tab.info.id)),
                )
            })
        {
            let (title, color) = total;
            let rect = egui::Rect::from_min_size(
                egui::pos2(pointer.x - drag.grab_x, pointer.y - tab_bar_height * 0.5),
                egui::vec2(tab_width, tab_bar_height),
            );
            paint_tab_surface(
                &painter,
                rect,
                0,
                &title,
                color,
                true,
                false,
                p.faint,
                self.settings.panel_font_size,
                p,
            );
        }
    }
    fn draw_workspace_body(
        &mut self,
        ui: &mut egui::Ui,
        active: usize,
        pane_focused: bool,
        refocus: bool,
    ) -> bool {
        if self.tabs.get(active).is_none() {
            return false;
        }
        let tmux_split_right_hint = self.shortcut_accel(ShortcutCommand::SplitRight);
        let tmux_split_down_hint = self.shortcut_accel(ShortcutCommand::SplitDown);
        let mut clicked = false;
        let mut file_events: Vec<crate::file_session::FileSessionEvent> = Vec::new();
        let mut reconnect = false;
        let mut terminal_notice = None;
        let clipboard_mode = self.settings.program_clipboard;
        let gutter_mode = self.settings.gutter_mode;
        let gutter_font_size = (self.settings.terminal_font_size - 1.0).max(8.0);
        let gutter_palette = theme::palette(self.settings.theme);
        let gutter_bg_alpha = if self.background_active() {
            opacity_alpha(self.settings.terminal_background_opacity)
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
                let protocol = tab.info.protocol.clone();
                let address = tab.info.address.clone();
                let state = tab.state.clone();
                let message = tab.message.clone();
                let session_id = tab.info.id.clone();
                let view = crate::file_session::FileSessionView {
                    protocol: &protocol,
                    address: &address,
                    state: &state,
                    message: message.as_deref(),
                    remote: &mut tab.remote,
                    local: &mut tab.local,
                    remote_key: FilerKey {
                        session_id: session_id.clone(),
                        kind: FilerKind::Remote,
                    },
                    local_key: FilerKey {
                        session_id,
                        kind: FilerKind::Local,
                    },
                    palette: gutter_palette,
                };
                crate::file_session::show(ui, view, &mut file_events);
            } else if let Some(runtime) = &mut tab.runtime {
                if let Some(tmux) = self.tmux.get_mut(&tab.info.id) {
                    terminal::pump_hidden_locked(runtime, ui.input(|input| input.time));
                    let tmux_refocus = (refocus && pane_focused && tab.terminal_focused)
                        || tmux.take_focus_pending();
                    let tmux_response = crate::tmux::render_workspace(
                        ui,
                        tmux,
                        &gutter_palette,
                        pane_focused && tab.terminal_focused,
                        tmux_refocus,
                        &tmux_split_right_hint,
                        &tmux_split_down_hint,
                    );
                    if tmux_response.clicked {
                        clicked = true;
                    }
                    if !modal_open {
                        tab.terminal_focused = tmux_response.focused;
                    }
                    if let Some((session_id, pane)) = tmux_response.close_pane_request {
                        self.confirm = Some((
                            ConfirmDialog {
                                title: i18n::tr("Close tmux Pane"),
                                message: i18n::tr_with(
                                    "Close tmux pane {pane}?",
                                    &[("pane", pane)],
                                ),
                                confirm: i18n::tr("Close Pane"),
                                dangerous: true,
                            },
                            ConfirmAction::CloseTmuxPane(session_id),
                        ));
                    }
                    if tmux_response.reconnect {
                        reconnect = true;
                    }
                } else {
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
                    let enter_pressed = pane_focused
                        && !locked
                        && tab.state == "connected"
                        && tab.terminal_focused
                        && ui.input(|input| input.events.iter().any(is_enter_press));
                    if enter_pressed && !transfer_active {
                        let entered = {
                            let snapshot = runtime.terminal().active_snapshot();
                            if snapshot.is_alt_screen {
                                None
                            } else {
                                snapshot
                                    .line_text(snapshot.cursor.row)
                                    .map(|line| submitted_command_text(&line).to_string())
                            }
                        };
                        if let Some(command) = entered.as_deref() {
                            tab.ai_session = crate::ai_tools::is_ai_session_command(command);
                            tab.ai_turn = false;
                        }
                        tab.activity = if tab.ai_session {
                            TabActivity::Idle
                        } else {
                            TabActivity::Running
                        };
                    }
                    if tab.ai_session
                        && pane_focused
                        && !locked
                        && !modal_open
                        && !transfer_active
                        && !enter_pressed
                    {
                        let typed = ui.input(|input| {
                            input.events.iter().any(|event| match event {
                                egui::Event::Text(text) => !text.is_empty(),
                                egui::Event::Paste(_) | egui::Event::MiddleClickPaste { .. } => {
                                    true
                                }
                                egui::Event::Key {
                                    key, pressed: true, ..
                                } => *key == Key::Enter || *key == Key::Backspace,
                                _ => false,
                            })
                        });
                        if typed {
                            tab.ai_turn = true;
                            tab.ai_output_at = Some(Instant::now());
                            tab.activity = TabActivity::Running;
                            tab.ai_damage_epoch = runtime.terminal().active_snapshot().damage_epoch;
                        }
                    }
                    if suggestions_enabled
                        && pane_focused
                        && !modal_open
                        && !locked
                        && !transfer_active
                    {
                        if runtime.search_bar_mut().open {
                            tab.suggestion_candidates.clear();
                            tab.suggestion_index = None;
                        } else if tab.terminal_focused {
                            let snapshot = runtime.terminal().active_snapshot();
                            let alt_screen = snapshot.is_alt_screen;
                            let cursor_abs =
                                snapshot.top_abs_line.0 + u64::from(snapshot.cursor.row);
                            let cursor_col = snapshot.cursor.col;
                            let current_input = tab.suggestion_anchor.and_then(|anchor| {
                                suggestion_input_from_snapshot(&snapshot, anchor)
                            });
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
                                                                Some(index) => (index + 1)
                                                                    .min(candidates_len - 1),
                                                                None => 0,
                                                            });
                                                            return false;
                                                        }
                                                        egui::Key::ArrowUp
                                                            if popup_index.is_some() =>
                                                        {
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
                                        } else if let Some(selected) = tab.suggestion_index.as_mut()
                                        {
                                            *selected = (*selected)
                                                .min(tab.suggestion_candidates.len() - 1);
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
                                tab.ai_session = false;
                                tab.ai_turn = false;
                                tab.activity = if pane_focused {
                                    TabActivity::Idle
                                } else {
                                    TabActivity::Complete
                                };
                            }
                            _ => {}
                        }
                    }
                    if tab.ai_session {
                        let epoch = runtime.terminal().active_snapshot().damage_epoch;
                        if epoch != tab.ai_damage_epoch {
                            tab.ai_damage_epoch = epoch;
                            if tab.ai_turn && epoch != 0 {
                                tab.ai_output_at = Some(Instant::now());
                            }
                        }
                        if tab.ai_turn {
                            let quiet = tab.ai_output_at.map(|at| at.elapsed()).unwrap_or_default();
                            if quiet >= Duration::from_millis(2_000) {
                                tab.ai_turn = false;
                                tab.activity = if pane_focused {
                                    TabActivity::Idle
                                } else {
                                    TabActivity::Complete
                                };
                            } else {
                                ui.ctx().request_repaint_after(Duration::from_millis(200));
                            }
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
                                let width =
                                    (max_chars as f32 * 7.2 + 36.0).max(180.0).min(max_width);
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
                                                    let (rect, row_response) = ui
                                                        .allocate_exact_size(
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
                                                    let match_end =
                                                        candidate.match_start + input.len();
                                                    let mut job = egui::text::LayoutJob::default();
                                                    job.wrap.max_width = width - 34.0;
                                                    job.wrap.max_rows = 1;
                                                    job.wrap.break_anywhere = true;
                                                    for (text, color) in [
                                                        (
                                                            &candidate.command
                                                                [..candidate.match_start],
                                                            palette.fg,
                                                        ),
                                                        (
                                                            &candidate.command
                                                                [candidate.match_start..match_end],
                                                            palette.accent,
                                                        ),
                                                        (
                                                            &candidate.command[match_end..],
                                                            palette.fg,
                                                        ),
                                                    ] {
                                                        if !text.is_empty() {
                                                            job.append(
                                                                text,
                                                                0.0,
                                                                egui::TextFormat {
                                                                    font_id:
                                                                        egui::FontId::monospace(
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
                                                        ui.scope_id()
                                                            .with(("suggest-remove", index)),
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
                                    *selected =
                                        (*selected).min(tab.suggestion_candidates.len() - 1);
                                }
                                forget_request = Some(candidate.command);
                            }
                        } else if let Some(index) = clicked
                            && let Some(candidate) = tab.suggestion_candidates.get(index).cloned()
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
                    }
                }
            }
        }
        if !file_events.is_empty() {
            let ctx = ui.ctx().clone();
            for event in file_events {
                match event {
                    crate::file_session::FileSessionEvent::Action { key, action } => {
                        self.file_action(&ctx, key, action);
                    }
                    crate::file_session::FileSessionEvent::Open { key, entry } => {
                        if key.kind == FilerKind::Local {
                            if let Err(error) = opener::open(&entry.path) {
                                self.error = Some(error.to_string());
                            }
                        } else {
                            self.open_remote_entry(key, entry);
                        }
                    }
                    crate::file_session::FileSessionEvent::Transfer { direction } => {
                        self.transfer_selection(&ctx, active, direction);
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
                .unwrap_or_else(|| i18n::tr("a session"));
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
            ui.vertical_centered(|ui| {
                ui.add_space(12.0);
                ui.label(i18n::tr("Open a session to use the Filer."));
            });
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
        panel_header(
            ui,
            &i18n::tr("FILER"),
            icons::FOLDER,
            p.filer,
            Some(badge),
            |_| {},
        );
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
                    i18n::tr("Drop to upload")
                } else {
                    i18n::tr("Drop to copy here")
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
            self.error = Some(i18n::tr("No folder is open yet"));
            return;
        }
        if remote {
            let items: Vec<FileEntry> = paths
                .iter()
                .map(|path| local_entry_from_path(path))
                .collect();
            self.upload_batch(key, items);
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
                            let _ = tx.send(UiEvent::Error(i18n::tr("Already in this folder")));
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
            FileAction::Home => {
                if key.kind == FilerKind::Local {
                    self.request_listing(key, edgeterm_core::fs_local::home());
                } else {
                    self.request_home(key);
                }
            }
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
                    let _ = tx.send(UiEvent::Job(Box::new(job)));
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
                    self.error = Some(i18n::tr("Enter a single valid name, not a path"));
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
                    i18n::tr("local")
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
                        "folder" => i18n::tr("Delete Folder"),
                        "link" => i18n::tr("Delete Link"),
                        _ => i18n::tr("Delete File"),
                    };
                    let hint = match kind {
                        "folder" => i18n::tr(
                            "The folder and everything inside it will be removed. This cannot be undone.",
                        ),
                        "link" => i18n::tr(
                            "Only the link itself is removed; what it points to is left alone. This cannot be undone.",
                        ),
                        _ => i18n::tr("The file will be removed. This cannot be undone."),
                    };
                    (
                        title,
                        i18n::tr_with(
                            "Delete {kind} {name}?\n{location} · {path}\n{hint}",
                            &[
                                ("kind", i18n::tr(kind)),
                                ("name", entry.name.clone()),
                                ("location", location.clone()),
                                ("path", entry.path.clone()),
                                ("hint", hint),
                            ],
                        ),
                    )
                } else {
                    let mut lines = vec![i18n::tr_with(
                        "Delete {count} items?",
                        &[("count", selected_entries.len().to_string())],
                    )];
                    for entry in selected_entries.iter().take(5) {
                        lines.push(entry.name.clone());
                    }
                    if selected_entries.len() > 5 {
                        lines.push(i18n::tr_with(
                            "… and {count} more",
                            &[("count", (selected_entries.len() - 5).to_string())],
                        ));
                    }
                    lines.push(
                        if has_folder {
                            i18n::tr("The selected items will be removed, including everything inside their folders. This cannot be undone.")
                        } else {
                            i18n::tr("The selected files will be removed. This cannot be undone.")
                        },
                    );
                    (
                        i18n::tr_with(
                            "Delete {count} Items",
                            &[("count", selected_entries.len().to_string())],
                        ),
                        lines.join("\n"),
                    )
                };
                self.confirm = Some((
                    ConfirmDialog {
                        title,
                        message,
                        confirm: i18n::tr("Delete"),
                        dangerous: true,
                    },
                    ConfirmAction::DeleteEntries { key, entries },
                ));
            }
            FileAction::UploadFiles => {
                if let Some(paths) = rfd::FileDialog::new().pick_files() {
                    let items: Vec<FileEntry> = paths
                        .into_iter()
                        .map(|path| local_entry_from_path(&path.display().to_string()))
                        .collect();
                    self.upload_batch(key, items);
                }
            }
            FileAction::UploadFolder => {
                if let Some(path) = rfd::FileDialog::new().pick_folder() {
                    let item = local_entry_from_path(&path.display().to_string());
                    self.upload_batch(key, vec![item]);
                }
            }
            FileAction::DownloadSelected => {
                if selected_entries.is_empty() {
                    return;
                }
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    let folder = folder.display().to_string();
                    self.download_batch(key, selected_entries, folder);
                }
            }
        }
    }

    fn confirm_overwrite(&mut self, proceed: PendingTransfer, target: &str) {
        self.confirm = Some((
            ConfirmDialog {
                title: i18n::tr("Replace existing item?"),
                message: i18n::tr_with(
                    "{target} already exists. Replace it or merge a directory? Existing contents may be overwritten.",
                    &[("target", target.to_string())],
                ),
                confirm: i18n::tr("Replace"),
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

    fn transfer_selection(
        &mut self,
        _ctx: &egui::Context,
        tab_index: usize,
        direction: crate::file_session::TransferDirection,
    ) {
        let Some(tab) = self.tabs.get(tab_index) else {
            return;
        };
        let key = FilerKey {
            session_id: tab.info.id.clone(),
            kind: FilerKind::Remote,
        };
        match direction {
            crate::file_session::TransferDirection::Upload => {
                let items = tab.local.selected_entries();
                if items.is_empty() {
                    return;
                }
                self.upload_batch(key, items);
            }
            crate::file_session::TransferDirection::Download => {
                let items = tab.remote.selected_entries();
                if items.is_empty() {
                    return;
                }
                let folder = tab.local.path.clone();
                self.download_batch(key, items, folder);
            }
        }
    }

    fn upload_batch(&mut self, key: FilerKey, items: Vec<FileEntry>) {
        if items.is_empty() {
            return;
        }
        let Some(tab) = self.tabs.iter().find(|t| t.info.id == key.session_id) else {
            return;
        };
        let collisions =
            filer::batch_collisions(&items, &tab.remote.entries, FilerKind::Remote, false);
        if let Some(blocked) = collisions.blocked {
            self.error = Some(blocked);
            return;
        }
        if !collisions.existing.is_empty() {
            let (message, ok_label) =
                filer::replace_prompt(&collisions.existing, FilerKind::Remote);
            self.confirm = Some((
                ConfirmDialog {
                    title: i18n::tr("Upload"),
                    message,
                    confirm: ok_label,
                    dangerous: true,
                },
                ConfirmAction::BatchTransfer {
                    direction: crate::file_session::TransferDirection::Upload,
                    session_id: key.session_id,
                    folder: String::new(),
                    items,
                },
            ));
            return;
        }
        self.perform_batch_transfer(
            crate::file_session::TransferDirection::Upload,
            &key.session_id,
            "",
            items,
        );
    }

    fn download_batch(&mut self, key: FilerKey, items: Vec<FileEntry>, folder: String) {
        if items.is_empty() {
            return;
        }
        let present = local_listing_entries(&folder);
        let fold_case = cfg!(target_os = "macos") || cfg!(target_os = "windows");
        let collisions = filer::batch_collisions(&items, &present, FilerKind::Local, fold_case);
        if let Some(blocked) = collisions.blocked {
            self.error = Some(blocked);
            return;
        }
        if !collisions.existing.is_empty() {
            let (message, ok_label) = filer::replace_prompt(&collisions.existing, FilerKind::Local);
            self.confirm = Some((
                ConfirmDialog {
                    title: i18n::tr("Download"),
                    message,
                    confirm: ok_label,
                    dangerous: true,
                },
                ConfirmAction::BatchTransfer {
                    direction: crate::file_session::TransferDirection::Download,
                    session_id: key.session_id,
                    folder,
                    items,
                },
            ));
            return;
        }
        self.perform_batch_transfer(
            crate::file_session::TransferDirection::Download,
            &key.session_id,
            &folder,
            items,
        );
    }

    fn perform_batch_transfer(
        &mut self,
        direction: crate::file_session::TransferDirection,
        session_id: &str,
        folder: &str,
        items: Vec<FileEntry>,
    ) {
        match direction {
            crate::file_session::TransferDirection::Upload => {
                let key = FilerKey {
                    session_id: session_id.to_string(),
                    kind: FilerKind::Remote,
                };
                for item in items {
                    self.upload_selected_inner(key.clone(), item.path, true);
                }
            }
            crate::file_session::TransferDirection::Download => {
                let folder = if folder.is_empty() {
                    self.tabs
                        .iter()
                        .find(|tab| tab.info.id == session_id)
                        .map(|tab| tab.local.path.clone())
                        .unwrap_or_default()
                } else {
                    folder.to_string()
                };
                if folder.is_empty() {
                    return;
                }
                let key = FilerKey {
                    session_id: session_id.to_string(),
                    kind: FilerKind::Remote,
                };
                for item in items {
                    self.download_selected_inner(key.clone(), item.path, folder.clone(), true);
                }
            }
        }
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
        let progress = Arc::new(UiProgress::new(self.tx.clone(), id.clone(), name.clone()));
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
        let progress = Arc::new(UiProgress::new(
            self.tx.clone(),
            id.clone(),
            entry.name.clone(),
        ));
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
                        let _ = tx.send(UiEvent::Error(i18n::tr_with(
                            "Cannot watch remote file: {error}",
                            &[("error", error.to_string())],
                        )));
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
            let _ = tx.send(UiEvent::Job(Box::new(JobResult {
                kind: JobKind::Transfer { id: task_id },
                result: result.map(|_| JobValue::Done).map_err(|e| e.to_string()),
            })));
        });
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
        let progress = Arc::new(UiProgress::new(self.tx.clone(), id.clone(), name.clone()));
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
            let _ = tx.send(UiEvent::Job(Box::new(JobResult {
                kind: JobKind::Transfer { id: task_id },
                result: result.map(|_| JobValue::Done).map_err(|e| e.to_string()),
            })));
        });
    }

    fn delete_entry(&mut self, key: FilerKey, path: String, is_dir: bool) {
        let service = self.service.clone();
        let tx = self.tx.clone();
        let session_id = key.session_id.clone();
        let transfer_id = uuid::Uuid::new_v4().to_string();
        let entry_name = path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(path.as_str())
            .to_string();
        let progress = Arc::new(UiProgress::new(tx.clone(), transfer_id.clone(), entry_name));
        if key.kind == FilerKind::Local {
            if let Err(error) = service.local_scope.require_entry(&path) {
                self.error = Some(error.to_string());
                return;
            }
            self.runtime.spawn(async move {
                let result = service
                    .remove_with_cancel(path, is_dir, true, progress, transfer_id.clone())
                    .await;
                let _ = tx.send(UiEvent::Job(Box::new(JobResult {
                    kind: JobKind::Transfer { id: transfer_id },
                    result: result
                        .as_ref()
                        .map(|_| JobValue::Done)
                        .map_err(|e| e.to_string()),
                })));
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
                let _ = tx.send(UiEvent::Job(Box::new(JobResult {
                    kind: JobKind::Transfer { id: transfer_id },
                    result: result
                        .as_ref()
                        .map(|_| JobValue::Done)
                        .map_err(|e| e.to_string()),
                })));
                send_operation(tx, session_id, key, result);
            });
        }
    }

    fn draw_transfers(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_top(|ui| {
            ui.label(i18n::tr_with(
                "Transfers: {count}",
                &[("count", self.transfers.progress.len().to_string())],
            ));
            if ui.button(i18n::tr("Refresh files")).clicked()
                && let Some(tab) = self.active_tab()
            {
                let id = tab.info.id.clone();
                self.refresh_session_files(&id);
            }
        });
        for (id, info) in self.transfers.progress.clone() {
            let done = info.transferred;
            let total = info.total;
            let fraction = if total == 0 {
                None
            } else {
                Some(done as f32 / total as f32)
            };
            ui.horizontal_top(|ui| {
                let label = if info.name.is_empty() {
                    id[..id.len().min(8)].to_string()
                } else {
                    info.name.clone()
                };
                ui.label(label);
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
        if let Some(report) = self.crash_report.clone() {
            let mut close = false;
            let title = i18n::tr("EdgeTerm crashed");
            let width = dialog_width(ctx, 640.0);
            let body_height = (ctx.content_rect().height() - 220.0).clamp(120.0, 320.0);
            let response = dialog_modal(ctx, "crash-report-dialog").show(ctx, |ui| {
                ui.set_width(width);
                dialog_header(ui, &title, &mut close);
                dialog_section(ui, egui::Margin::symmetric(16, 12), |ui| {
                    ui.add(
                        egui::Label::new(i18n::tr(
                            "A crash report from the previous run was saved.",
                        ))
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    let border = ui.visuals().widgets.noninteractive.bg_stroke.color;
                    egui::Frame::NONE
                        .fill(ui.visuals().extreme_bg_color)
                        .stroke(egui::Stroke::new(1.0, border))
                        .corner_radius(4)
                        .inner_margin(egui::Margin::symmetric(9, 7))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            egui::ScrollArea::both()
                                .id_salt("crash-report-body")
                                .max_height(body_height)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(report.as_str())
                                                .monospace()
                                                .size(12.0),
                                        )
                                        .selectable(true)
                                        .extend(),
                                    );
                                });
                        });
                });
                dialog_footer(ui, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if dialog_primary_button(ui, &i18n::tr("Close")).clicked() {
                            close = true;
                        }
                        if ui.button(i18n::tr("Copy Report")).clicked() {
                            ctx.copy_text(report.clone());
                        }
                    });
                });
            });
            if close || response.should_close() {
                self.crash_report = None;
            }
        }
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
                            if let Some(dialog) = self.profile_dialog.as_mut() {
                                dialog.error = Some(error.to_string());
                            }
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
        if let Some(dialog) = &mut self.auth_dialog
            && let Some(answer) = dialog.show(ctx)
        {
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
        if auth_done {
            self.auth_dialog = None;
        } else if let Some(error) = auth_error
            && let Some(dialog) = &mut self.auth_dialog
        {
            dialog.error = Some(error);
        }
        if let Some((change, session_id, profile)) = self.host_key.clone() {
            let mut accept = None;
            let mut close = false;
            let title = i18n::tr("Host Key Changed");
            let width = dialog_width(ctx, 520.0);
            let response = dialog_modal(ctx, "host-key-dialog").show(ctx, |ui| {
                ui.set_width(width);
                dialog_header(ui, &title, &mut close);
                dialog_section(ui, egui::Margin::symmetric(16, 12), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(format!("{}:{}", change.host, change.port))
                                .strong(),
                        );
                        ui.add(
                            egui::Label::new(i18n::tr(
                                "presented a key that does not match the one recorded for it.",
                            ))
                            .wrap(),
                        );
                    });
                    ui.add_space(8.0);
                    egui::Grid::new("host-key-facts")
                        .num_columns(2)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(i18n::tr("New key"))
                                    .small()
                                    .color(ui.visuals().weak_text_color()),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!(
                                        "{} {}",
                                        change.key_type, change.fingerprint
                                    ))
                                    .monospace()
                                    .size(12.0),
                                )
                                .selectable(true)
                                .wrap(),
                            );
                            ui.end_row();
                            ui.label(
                                egui::RichText::new(i18n::tr("Recorded in"))
                                    .small()
                                    .color(ui.visuals().weak_text_color()),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!(
                                        "{}, {} {}",
                                        change.known_hosts,
                                        i18n::tr("line"),
                                        change.line
                                    ))
                                    .monospace()
                                    .size(12.0),
                                )
                                .selectable(true)
                                .wrap(),
                            );
                            ui.end_row();
                        });
                    ui.add_space(8.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "{} ssh-keygen -lf {} {}",
                                i18n::tr(
                                    "Accept only if you expect this — the server was reinstalled, or the address now belongs to a different machine. A changed key can also mean the connection is being intercepted; when in doubt, cancel and compare the fingerprint with"
                                ),
                                server_key_file(&change.key_type),
                                i18n::tr(
                                    "on the server. Accepting replaces every key recorded for this host."
                                ),
                            ))
                            .small()
                            .color(ui.visuals().weak_text_color()),
                        )
                        .wrap(),
                    );
                });
                dialog_footer(ui, |ui| {
                    ui.label(
                        egui::RichText::new(format!("Esc {}", i18n::tr("cancel")))
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if dialog_danger_button(ui, &i18n::tr("Accept New Key")).clicked() {
                            accept = Some(true);
                        }
                        if ui.button(i18n::tr("Cancel")).clicked() {
                            accept = Some(false);
                        }
                    });
                });
            });
            if accept.is_none() && (close || response.should_close()) {
                accept = Some(false);
            }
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
                            i18n::tr_with(
                                "{chord} was taken from {command}.",
                                &[
                                    ("chord", shortcuts::chord_label(&Some(chord.clone()))),
                                    ("command", i18n::tr(taken_command.label())),
                                ],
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
            let title = i18n::tr("Keyboard Shortcuts");
            let width = dialog_width(ctx, 560.0);
            let body_height = (ctx.content_rect().height() - 230.0).clamp(160.0, 430.0);
            let _response = dialog_modal(ctx, "shortcuts-dialog").show(ctx, |ui| {
                ui.set_width(width);
                dialog_header(ui, &title, &mut close);
                dialog_section(ui, egui::Margin::symmetric(16, 12), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("shortcuts-body")
                        .max_height(body_height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for command in ShortcutCommand::ALL {
                                ui.horizontal_top(|ui| {
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(310.0, 36.0),
                                        egui::Layout::top_down(egui::Align::LEFT),
                                        |ui| {
                                            ui.label(
                                                egui::RichText::new(i18n::tr(command.label()))
                                                    .strong(),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(i18n::tr(command.hint()))
                                                        .small()
                                                        .color(ui.visuals().weak_text_color()),
                                                )
                                                .wrap(),
                                            );
                                        },
                                    );
                                    let armed = recording == Some(command);
                                    let binding = draft.get(&command).cloned().flatten();
                                    let has_binding = binding.is_some();
                                    let text = if armed {
                                        i18n::tr("Press keys…")
                                    } else {
                                        let label = shortcuts::chord_label(&binding);
                                        if label.is_empty() {
                                            i18n::tr("Unassigned")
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
                        (message.clone(), ui.visuals().error_fg_color)
                    } else if recording.is_some() {
                        (
                            i18n::tr("Press the combination, or Esc to keep the current one."),
                            ui.visuals().weak_text_color(),
                        )
                    } else {
                        (String::new(), ui.visuals().weak_text_color())
                    };
                    ui.add(
                        egui::Label::new(egui::RichText::new(status.0).small().color(status.1))
                            .wrap(),
                    );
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
                });
                dialog_footer(ui, |ui| {
                    if ui.button(i18n::tr("Reset Defaults")).clicked() {
                        reset = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if dialog_primary_button(ui, &i18n::tr("Apply")).clicked() {
                            apply = true;
                        }
                        if ui.button(i18n::tr("Cancel")).clicked() {
                            cancel = true;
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
            if close || cancel {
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
            let font_choices = self.font_families.clone();
            let width = dialog_width(ctx, 500.0);
            if let Some(draft) = self.settings_draft.as_mut() {
                let mut close = false;
                let title = i18n::tr("Display Settings");
                let body_height = (ctx.content_rect().height() - 200.0).clamp(160.0, 600.0);
                let response = dialog_modal(ctx, "settings-dialog").show(ctx, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().button_padding = egui::vec2(12.0, 4.0);
                    dialog_header(ui, &title, &mut close);
                    dialog_section(ui, egui::Margin::symmetric(16, 16), |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("settings-body")
                            .max_height(body_height)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                let has_image = !draft.terminal_background_image.is_empty();

                                settings_row(
                                    ui,
                                    &i18n::tr("Panels"),
                                    &i18n::tr("Filer, Session, and Sender panels"),
                                    |ui, control_width| {
                                        let slider_width = settings_slider_width(control_width);
                                        ui.spacing_mut().item_spacing.x = SETTINGS_GAP;
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(slider_width, 24.0),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().slider_width = slider_width;
                                                ui.add(
                                                    egui::Slider::new(
                                                        &mut draft.panel_font_size,
                                                        9.0..=18.0,
                                                    )
                                                    .show_value(false),
                                                );
                                            },
                                        );
                                        dialog_number_box(
                                            ui,
                                            SETTINGS_NUMBER_WIDTH,
                                            |ui| {
                                                let width = ui.available_width();
                                                ui.add_sized(
                                                    [width, 26.0],
                                                    egui::DragValue::new(
                                                        &mut draft.panel_font_size,
                                                    )
                                                    .speed(0.1)
                                                    .range(9.0..=18.0),
                                                );
                                            },
                                        );
                                        settings_unit(ui, "px");
                                    },
                                );
                                ui.add_space(SETTINGS_ROW_GAP);

                                settings_row(
                                    ui,
                                    &i18n::tr("Interface font"),
                                    &i18n::tr("Menus, tabs, panels and dialogs"),
                                    |ui, control_width| {
                                        if font_choices.is_empty() {
                                            let mut family = draft
                                                .panel_font_family
                                                .clone()
                                                .unwrap_or_default();
                                            let frame = settings_field_frame(ui);
                                            if ui
                                                .add(
                                                    egui::TextEdit::singleline(&mut family)
                                                        .frame(frame)
                                                        .desired_width(control_width)
                                                        .align(egui::Align2::LEFT_CENTER)
                                                        .hint_text(i18n::tr(
                                                            "Platform default",
                                                        )),
                                                )
                                                .changed()
                                            {
                                                let trimmed = family.trim().to_string();
                                                draft.panel_font_family =
                                                    (!trimmed.is_empty()).then_some(trimmed);
                                            }
                                        } else {
                                            let selected = draft
                                                .panel_font_family
                                                .clone()
                                                .unwrap_or_else(|| {
                                                    i18n::tr("Platform default")
                                                });
                                            dialog_combo(
                                                ui,
                                                "settings-ui-font",
                                                control_width,
                                                selected,
                                                |ui| {
                                                    if ui
                                                        .selectable_label(
                                                            draft
                                                                .panel_font_family
                                                                .is_none(),
                                                            i18n::tr("Platform default"),
                                                        )
                                                        .clicked()
                                                    {
                                                        draft.panel_font_family = None;
                                                    }
                                                    for family in &font_choices {
                                                        if ui
                                                            .selectable_label(
                                                                draft
                                                                    .panel_font_family
                                                                    .as_deref()
                                                                    == Some(family.as_str()),
                                                                family,
                                                            )
                                                            .clicked()
                                                        {
                                                            draft.panel_font_family =
                                                                Some(family.clone());
                                                        }
                                                    }
                                                },
                                            );
                                        }
                                    },
                                );
                                ui.add_space(SETTINGS_ROW_GAP);

                                settings_row(
                                    ui,
                                    &i18n::tr("Buffer"),
                                    &i18n::tr("Terminal output and its gutter"),
                                    |ui, control_width| {
                                        let slider_width = settings_slider_width(control_width);
                                        ui.spacing_mut().item_spacing.x = SETTINGS_GAP;
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(slider_width, 24.0),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().slider_width = slider_width;
                                                ui.add(
                                                    egui::Slider::new(
                                                        &mut draft.terminal_font_size,
                                                        8.0..=32.0,
                                                    )
                                                    .show_value(false),
                                                );
                                            },
                                        );
                                        dialog_number_box(
                                            ui,
                                            SETTINGS_NUMBER_WIDTH,
                                            |ui| {
                                                let width = ui.available_width();
                                                ui.add_sized(
                                                    [width, 26.0],
                                                    egui::DragValue::new(
                                                        &mut draft.terminal_font_size,
                                                    )
                                                    .speed(0.1)
                                                    .range(8.0..=32.0),
                                                );
                                            },
                                        );
                                        settings_unit(ui, "px");
                                    },
                                );
                                ui.add_space(SETTINGS_ROW_GAP);

                                settings_row(
                                    ui,
                                    &i18n::tr("Buffer font"),
                                    &i18n::tr(
                                        "Terminal typeface; pick a monospaced one",
                                    ),
                                    |ui, control_width| {
                                        if font_choices.is_empty() {
                                            let mut family =
                                                draft.font_family.clone().unwrap_or_default();
                                            let frame = settings_field_frame(ui);
                                            if ui
                                                .add(
                                                    egui::TextEdit::singleline(&mut family)
                                                        .frame(frame)
                                                        .desired_width(control_width)
                                                        .align(egui::Align2::LEFT_CENTER)
                                                        .hint_text(i18n::tr(
                                                            "Platform default",
                                                        )),
                                                )
                                                .changed()
                                            {
                                                let trimmed = family.trim().to_string();
                                                draft.font_family =
                                                    (!trimmed.is_empty()).then_some(trimmed);
                                            }
                                        } else {
                                            let selected = draft
                                                .font_family
                                                .clone()
                                                .unwrap_or_else(|| {
                                                    i18n::tr("Platform default")
                                                });
                                            dialog_combo(
                                                ui,
                                                "settings-buffer-font",
                                                control_width,
                                                selected,
                                                |ui| {
                                                    if ui
                                                        .selectable_label(
                                                            draft.font_family.is_none(),
                                                            i18n::tr("Platform default"),
                                                        )
                                                        .clicked()
                                                    {
                                                        draft.font_family = None;
                                                    }
                                                    for family in &font_choices {
                                                        if ui
                                                            .selectable_label(
                                                                draft
                                                                    .font_family
                                                                    .as_deref()
                                                                    == Some(family.as_str()),
                                                                family,
                                                            )
                                                            .clicked()
                                                        {
                                                            draft.font_family =
                                                                Some(family.clone());
                                                        }
                                                    }
                                                },
                                            );
                                        }
                                    },
                                );
                                ui.add_space(SETTINGS_ROW_GAP);

                                settings_row(
                                    ui,
                                    &i18n::tr("Cursor"),
                                    &i18n::tr("Shape of the terminal cursor"),
                                    |ui, control_width| {
                                        ui.spacing_mut().item_spacing.x = SETTINGS_GAP;
                                        let combo_width =
                                            (control_width - SETTINGS_GAP - 80.0).max(120.0);
                                        let selected = i18n::tr(draft.cursor_shape.label());
                                        dialog_combo(
                                            ui,
                                            "settings-cursor-style",
                                            combo_width,
                                            selected,
                                            |ui| {
                                                for shape in [
                                                    crate::settings::CursorStyleSetting::Block,
                                                    crate::settings::CursorStyleSetting::Underline,
                                                    crate::settings::CursorStyleSetting::Bar,
                                                ] {
                                                    ui.selectable_value(
                                                        &mut draft.cursor_shape,
                                                        shape,
                                                        i18n::tr(shape.label()),
                                                    );
                                                }
                                            },
                                        );
                                        ui.checkbox(&mut draft.cursor_blink, i18n::tr("Blink"));
                                    },
                                );
                                ui.add_space(SETTINGS_ROW_GAP);

                                settings_row(
                                    ui,
                                    &i18n::tr("Scrollback"),
                                    &i18n::tr("Terminal history retained per session"),
                                    |ui, control_width| {
                                        ui.spacing_mut().item_spacing.x = SETTINGS_GAP;
                                        let field_width = (control_width
                                            - SETTINGS_GAP
                                            - SETTINGS_UNIT_WIDTH)
                                            .max(100.0);
                                        dialog_number_box(ui, field_width, |ui| {
                                            let width = ui.available_width();
                                            ui.add_sized(
                                                [width, 26.0],
                                                egui::DragValue::new(&mut draft.scrollback)
                                                    .range(0..=200_000)
                                                    .speed(1000),
                                            );
                                        });
                                        settings_unit(ui, &i18n::tr("lines"));
                                    },
                                );
                                ui.add_space(SETTINGS_ROW_GAP);

                                settings_row(
                                    ui,
                                    &i18n::tr("Background image"),
                                    &i18n::tr("A picture behind the terminal"),
                                    |ui, _control_width| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if has_image
                                                    && dialog_button(
                                                        ui,
                                                        &i18n::tr("Remove"),
                                                    )
                                                    .clicked()
                                                {
                                                    remove_image = true;
                                                }
                                                if dialog_button(
                                                    ui,
                                                    &i18n::tr("Choose Image…"),
                                                )
                                                .clicked()
                                                {
                                                    choose_image = true;
                                                }
                                                let name = if has_image {
                                                    i18n::tr("Image selected")
                                                } else {
                                                    i18n::tr("None")
                                                };
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(name)
                                                            .size(11.0)
                                                            .color(
                                                                ui.visuals()
                                                                    .weak_text_color(),
                                                            ),
                                                    )
                                                    .truncate(),
                                                );
                                            },
                                        );
                                    },
                                );
                                ui.add_space(SETTINGS_ROW_GAP);

                                settings_row(
                                    ui,
                                    &i18n::tr("Background opacity"),
                                    &i18n::tr(
                                        "100% hides the image; lower values show it through the terminal color",
                                    ),
                                    |ui, control_width| {
                                        let slider_width = settings_slider_width(control_width);
                                        ui.spacing_mut().item_spacing.x = SETTINGS_GAP;
                                        ui.add_enabled_ui(has_image, |ui| {
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(slider_width, 24.0),
                                                egui::Layout::left_to_right(
                                                    egui::Align::Center,
                                                ),
                                                |ui| {
                                                    ui.spacing_mut().slider_width = slider_width;
                                                    ui.add(
                                                        egui::Slider::new(
                                                            &mut draft
                                                                .terminal_background_opacity,
                                                            0..=100,
                                                        )
                                                        .show_value(false),
                                                    );
                                                },
                                            );
                                            dialog_number_box(
                                                ui,
                                                SETTINGS_NUMBER_WIDTH,
                                                |ui| {
                                                    let width = ui.available_width();
                                                    ui.add_sized(
                                                        [width, 26.0],
                                                        egui::DragValue::new(
                                                            &mut draft
                                                                .terminal_background_opacity,
                                                        )
                                                        .speed(1)
                                                        .range(0..=100),
                                                    );
                                                },
                                            );
                                            settings_unit(ui, "%");
                                        });
                                    },
                                );
                                ui.add_space(SETTINGS_ROW_GAP);

                                settings_row(
                                    ui,
                                    &i18n::tr("Image fit"),
                                    &i18n::tr("How the picture fills the terminal area"),
                                    |ui, control_width| {
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.add_enabled_ui(has_image, |ui| {
                                                    let selected = i18n::tr(
                                                        draft.terminal_background_fit.label(),
                                                    );
                                                    dialog_combo(
                                                        ui,
                                                        "settings-background-fit",
                                                        150.0_f32.min(control_width),
                                                        selected,
                                                        |ui| {
                                                            for fit in BackgroundFit::ALL {
                                                                ui.selectable_value(
                                                                    &mut draft
                                                                        .terminal_background_fit,
                                                                    fit,
                                                                    i18n::tr(fit.label()),
                                                                );
                                                            }
                                                        },
                                                    );
                                                });
                                            },
                                        );
                                    },
                                );
                                ui.add_space(SETTINGS_ROW_GAP);

                                if let Some(error) = &image_error {
                                    ui.add_space(SETTINGS_ROW_GAP);
                                    dialog_error(ui, error);
                                }
                            });
                    });
                    dialog_footer(ui, |ui| {
                        if dialog_button(ui, &i18n::tr("Reset Defaults")).clicked() {
                            reset = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if dialog_primary_button(ui, &i18n::tr("Apply")).clicked() {
                                apply = true;
                            }
                            if dialog_button(ui, &i18n::tr("Cancel")).clicked() {
                                cancel = true;
                            }
                        });
                    });
                });
                if close || response.should_close() {
                    cancel = true;
                }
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
                    install_fonts(ctx, &self.settings);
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
        if let Some(answer) = confirmed
            && let Some((_, action)) = self.confirm.take()
        {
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
                        self.notice = Some(i18n::tr("Settings imported"));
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
                        self.notice = Some(i18n::tr("Settings restored to defaults"));
                    }
                    ConfirmAction::ClearCommandHistory => {
                        match self.service.store.clear_command_history() {
                            Ok(()) => {
                                self.history_entries.clear();
                                for tab in &mut self.tabs {
                                    tab.suggestion_candidates.clear();
                                    tab.suggestion_index = None;
                                }
                                self.notice = Some(i18n::tr("Command history cleared"));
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
                    ConfirmAction::BatchTransfer {
                        direction,
                        session_id,
                        folder,
                        items,
                    } => {
                        self.perform_batch_transfer(direction, &session_id, &folder, items);
                    }
                    ConfirmAction::CloseTmuxPane(session_id) => {
                        if let Some(tmux) = self.tmux.get_mut(&session_id) {
                            tmux.close_pane();
                        }
                    }
                }
            }
        }
    }
}

const WINDOW_CONTROL_WIDTH: f32 = 46.0;

enum WindowControl {
    Minimize,
    Maximize { maximized: bool },
    Close,
}

fn window_control_button(
    ui: &mut egui::Ui,
    control: WindowControl,
    palette: &theme::Palette,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(WINDOW_CONTROL_WIDTH, 28.0), egui::Sense::click());
    let hovered = response.hovered();
    let is_close = matches!(control, WindowControl::Close);
    if hovered {
        let fill = if is_close {
            theme::rgb(0xc42b1c)
        } else {
            palette.hover
        };
        ui.painter().rect_filled(rect, 0.0, fill);
    }
    let color = if hovered && is_close {
        Color32::WHITE
    } else {
        palette.fg
    };
    let stroke = egui::Stroke::new(1.0, color);
    let c = rect.center();
    let painter = ui.painter();
    match control {
        WindowControl::Minimize => {
            painter.line_segment(
                [
                    egui::pos2(c.x - 4.5, c.y + 0.5),
                    egui::pos2(c.x + 4.5, c.y + 0.5),
                ],
                stroke,
            );
        }
        WindowControl::Maximize { maximized } => {
            if maximized {
                let front = egui::Rect::from_min_max(
                    egui::pos2(c.x - 4.5, c.y - 2.5),
                    egui::pos2(c.x + 2.5, c.y + 4.5),
                );
                painter.rect_stroke(front, 0.0, stroke, egui::StrokeKind::Inside);
                let p1 = egui::pos2(c.x - 2.5, c.y + 2.5);
                let p2 = egui::pos2(c.x - 2.5, c.y - 4.5);
                let p3 = egui::pos2(c.x + 4.5, c.y - 4.5);
                let p4 = egui::pos2(c.x + 4.5, c.y + 2.5);
                let p5 = egui::pos2(c.x + 2.5, c.y + 2.5);
                painter.line_segment([p1, p2], stroke);
                painter.line_segment([p2, p3], stroke);
                painter.line_segment([p3, p4], stroke);
                painter.line_segment([p4, p5], stroke);
            } else {
                let square = egui::Rect::from_center_size(c, egui::vec2(9.0, 9.0));
                painter.rect_stroke(square, 0.0, stroke, egui::StrokeKind::Inside);
            }
        }
        WindowControl::Close => {
            let d = 4.5;
            painter.line_segment(
                [egui::pos2(c.x - d, c.y - d), egui::pos2(c.x + d, c.y + d)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x - d, c.y + d), egui::pos2(c.x + d, c.y - d)],
                stroke,
            );
        }
    }
    response.clicked()
}

fn server_key_file(key_type: &str) -> String {
    let family = ["ed25519", "ecdsa", "rsa"]
        .into_iter()
        .find(|name| key_type.contains(name))
        .unwrap_or("<type>");
    format!("/etc/ssh/ssh_host_{family}_key.pub")
}

fn local_entry_from_path(path: &str) -> FileEntry {
    let meta = std::fs::symlink_metadata(path).ok();
    let name = std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string());
    FileEntry {
        name,
        path: path.to_string(),
        is_dir: meta.as_ref().is_some_and(|m| m.is_dir()),
        is_symlink: meta.as_ref().is_some_and(|m| m.file_type().is_symlink()),
        size: meta
            .as_ref()
            .filter(|m| m.is_file())
            .map(|m| m.len())
            .unwrap_or(0),
        modified: meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs() as i64),
        permissions: None,
        owner: None,
        group: None,
    }
}

fn local_listing_entries(folder: &str) -> Vec<FileEntry> {
    let mut out = Vec::new();
    let Ok(reader) = std::fs::read_dir(folder) else {
        return out;
    };
    for entry in reader.flatten() {
        let path = entry.path().display().to_string();
        let mut item = local_entry_from_path(&path);
        item.name = entry.file_name().to_string_lossy().into_owned();
        out.push(item);
    }
    out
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
    let _ = tx.send(UiEvent::Job(Box::new(job)));
}

enum SessionRow {
    Group {
        group: SessionGroup,
        depth: usize,
        count: usize,
        collapsed: bool,
    },
    Profile {
        profile: Box<SessionProfile>,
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
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(4.0);
                if icon_button_sized(ui, icons::CLOSE, &i18n::tr("Delete"), false, 18.0).clicked() {
                    *delete = Some(profile.id.clone());
                }
                if icon_button_sized(ui, icons::EDIT, &i18n::tr("Edit"), false, 18.0).clicked() {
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
                let section = i18n::tr(sender_ui::kind_label(profile.kind));
                if ui
                    .radio(
                        current_group.is_none(),
                        i18n::tr_with("{section} (no group)", &[("section", section)]),
                    )
                    .clicked()
                {
                    *move_profile = Some((profile.id.clone(), None));
                    ui.close();
                }
                let groups_in_section = flatten_groups(groups, profile.kind);
                if groups_in_section.is_empty() {
                    ui.add_enabled(false, egui::Button::new(i18n::tr("No groups yet")));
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

const SETTINGS_ROW_GAP: f32 = 18.0;
const SETTINGS_GAP: f32 = 10.0;
const SETTINGS_NUMBER_WIDTH: f32 = 58.0;
const SETTINGS_UNIT_WIDTH: f32 = 18.0;

fn settings_row_custom(
    ui: &mut egui::Ui,
    label: &str,
    description: &str,
    control_width: f32,
    add_control: impl FnOnce(&mut egui::Ui, f32),
) {
    let full = ui.available_width();
    let label_width = (full - SETTINGS_GAP - control_width).max(120.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = SETTINGS_GAP;
        let label_response = ui.allocate_ui_with_layout(
            egui::vec2(label_width, 0.0),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                ui.set_width(label_width);
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(egui::RichText::new(label).size(12.0).strong());
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(description)
                            .size(10.0)
                            .color(ui.visuals().weak_text_color()),
                    )
                    .wrap(),
                );
            },
        );
        let row_height = label_response.response.rect.height().max(30.0);
        ui.allocate_ui_with_layout(
            egui::vec2(control_width, row_height),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_width(control_width);
                ui.spacing_mut().interact_size.y = 28.0;
                add_control(ui, control_width);
            },
        );
    });
}

fn settings_row(
    ui: &mut egui::Ui,
    label: &str,
    description: &str,
    add_control: impl FnOnce(&mut egui::Ui, f32),
) {
    let full = ui.available_width();
    let label_width = (full * 0.32).clamp(140.0, 170.0);
    let control_width = (full - label_width - SETTINGS_GAP).max(80.0);
    settings_row_custom(ui, label, description, control_width, add_control);
}

fn settings_unit(ui: &mut egui::Ui, unit: &str) {
    ui.allocate_ui_with_layout(
        egui::vec2(SETTINGS_UNIT_WIDTH, 20.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.label(
                egui::RichText::new(unit)
                    .size(11.0)
                    .color(ui.visuals().weak_text_color()),
            );
        },
    );
}

fn settings_slider_width(control_width: f32) -> f32 {
    (control_width - 2.0 * SETTINGS_GAP - SETTINGS_NUMBER_WIDTH - SETTINGS_UNIT_WIDTH).max(60.0)
}

fn settings_field_frame(ui: &egui::Ui) -> egui::Frame {
    let visuals = ui.visuals();
    egui::Frame::NONE
        .fill(visuals.widgets.inactive.weak_bg_fill)
        .stroke(egui::Stroke::new(
            1.0,
            visuals.widgets.hovered.bg_stroke.color,
        ))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(8, 5))
}

fn pill_icon(ui: &mut egui::Ui, icon: char, size: f32, color: Color32, y_offset: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, 16.0), egui::Sense::hover());
    ui.painter().text(
        egui::pos2(rect.center().x, rect.center().y + y_offset),
        egui::Align2::CENTER_CENTER,
        icon,
        egui::FontId::new(size, egui::FontFamily::Name(theme::ICON_FONT.into())),
        color,
    );
}

fn panel_header(
    ui: &mut egui::Ui,
    title: &str,
    icon: char,
    color: Color32,
    badge: Option<&str>,
    add_actions: impl FnOnce(&mut egui::Ui),
) {
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        egui::vec2(width, 28.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.add_space(10.0);
            egui::Frame::NONE
                .fill(theme::tint(color, 28))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(8, 0))
                .show(ui, |ui| {
                    ui.set_min_height(24.0);
                    ui.horizontal(|ui| {
                        pill_icon(ui, icon, 13.0, color, 1.5);
                        ui.label(egui::RichText::new(title).size(11.0).strong().color(color));
                        if let Some(badge) = badge.filter(|badge| !badge.is_empty()) {
                            ui.label(egui::RichText::new(badge).size(10.0).color(color));
                        }
                    });
                });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(6.0);
                add_actions(ui);
            });
        },
    );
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
                        .radio(command.color.as_deref() == Some(value), i18n::tr(label))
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
                if ui.radio(command.ending == value, i18n::tr(label)).clicked() {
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
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(8, 0))
        .show(ui, |ui| {
            ui.set_min_height(24.0);
            ui.horizontal(|ui| {
                pill_icon(ui, icons::PLAY, 12.0, p.sender, 1.0);
                ui.label(
                    egui::RichText::new(i18n::tr("SENDER"))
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
    let available = ui.available_width().max(0.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(available, 24.0), egui::Sense::click());
    if ui.rect_contains_pointer(rect) {
        ui.painter().rect_filled(rect, 6, theme::tint(p.hover, 150));
    }
    let mut row_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(6.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    row_ui.set_clip_rect(ui.clip_rect().intersect(rect));
    row_ui.horizontal_centered(|ui| {
        ui.add_space(6.0 + depth as f32 * 15.0 + extra_indent - 16.0);
        content(ui);
    });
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
        children.sort_by_key(|group| group.name.to_lowercase());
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
    children.sort_by_key(|group| group.name.to_lowercase());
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
                profile: Box::new(profile.clone()),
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
        lines.push(i18n::tr_with("Via {name}", &[("name", jump.name.clone())]));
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
        name: i18n::tr("Local Shell"),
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

fn opacity_alpha(opacity: u8) -> u8 {
    ((u16::from(opacity) * 255 + 50) / 100) as u8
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
        return Err(i18n::tr("invalid background image name"));
    }
    Ok(background_image_dir().join(name))
}

fn save_background_image_copy(
    source: &std::path::Path,
    keep: Option<&str>,
) -> Result<String, String> {
    let extension =
        background_extension(source).ok_or_else(|| i18n::tr("unsupported image format"))?;
    let metadata = std::fs::metadata(source).map_err(|error| {
        i18n::tr_with(
            "cannot read image: {error}",
            &[("error", error.to_string())],
        )
    })?;
    if !metadata.is_file() {
        return Err(i18n::tr("not a file"));
    }
    if metadata.len() > BACKGROUND_MAX_BYTES {
        return Err(i18n::tr("image is larger than 8 MB"));
    }
    let dir = background_image_dir();
    std::fs::create_dir_all(&dir).map_err(|error| {
        i18n::tr_with(
            "cannot create image directory: {error}",
            &[("error", error.to_string())],
        )
    })?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let name = format!("{BACKGROUND_PREFIX}{stamp}.{extension}");
    std::fs::copy(source, dir.join(&name)).map_err(|error| {
        i18n::tr_with(
            "cannot copy image: {error}",
            &[("error", error.to_string())],
        )
    })?;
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
        Err(error) => Err(i18n::tr_with(
            "cannot remove image: {error}",
            &[("error", error.to_string())],
        )),
    }
}

fn load_background_texture(ctx: &egui::Context, name: &str) -> Result<BackgroundTexture, String> {
    let path = checked_background_path(name)?;
    let format = match background_extension(&path) {
        Some("png") => image::ImageFormat::Png,
        Some("jpg") => image::ImageFormat::Jpeg,
        Some("bmp") => image::ImageFormat::Bmp,
        _ => return Err(i18n::tr("unsupported image format")),
    };
    let bytes = std::fs::read(&path).map_err(|error| {
        i18n::tr_with(
            "cannot read image: {error}",
            &[("error", error.to_string())],
        )
    })?;
    if bytes.len() as u64 > BACKGROUND_MAX_BYTES {
        return Err(i18n::tr("image is larger than 8 MB"));
    }
    let decoded = image::load_from_memory_with_format(&bytes, format)
        .map_err(|error| {
            i18n::tr_with(
                "cannot read image: {error}",
                &[("error", error.to_string())],
            )
        })?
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
    let mut picker = rfd::FileDialog::new().set_title(i18n::tr_with(
        "Open “{file_name}” with…",
        &[("file_name", file_name.to_string())],
    ));
    if cfg!(target_os = "macos") {
        picker = picker
            .set_directory("/Applications")
            .add_filter(i18n::tr("Applications"), &["app"]);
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
    let light = (u32::from(palette.terminal.r()) * 299
        + u32::from(palette.terminal.g()) * 587
        + u32::from(palette.terminal.b()) * 114)
        / 1000
        > 128;
    crate::semantic::apply_to_terminal(runtime.terminal_mut(), light);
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
    let first_line = snapshot.top_abs_line.0;
    let now = std::time::SystemTime::now();
    if alt_screen {
        gutter.was_alt_screen = true;
        gutter.last_cursor_line = None;
    } else {
        if gutter.was_alt_screen {
            gutter.was_alt_screen = false;
            gutter.last_cursor_line = None;
        }
        if total_rows > 0 && snapshot.display_offset == 0 {
            let cursor_line = first_line + u64::from(snapshot.cursor.row);
            match gutter.last_cursor_line {
                None => {
                    gutter.line_times.entry(cursor_line).or_insert(now);
                }
                Some(previous) if cursor_line > previous => {
                    for line in (previous + 1)..=cursor_line {
                        gutter.line_times.entry(line).or_insert(now);
                    }
                }
                _ => {}
            }
            gutter.last_cursor_line = Some(cursor_line);
            if gutter.line_times.len() > 50_000 {
                let cutoff = first_line.saturating_sub(1_000);
                gutter.line_times.retain(|line, _| *line >= cutoff);
            }
        }
    }

    let painter = ui.painter_at(gutter_rect);
    let [bg_r, bg_g, bg_b] = runtime.config().theme.scheme.background;
    painter.rect_filled(
        gutter_rect,
        0.0,
        with_alpha(Color32::from_rgb(bg_r, bg_g, bg_b), background_alpha),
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
            if has_time && let Some(time) = gutter.line_times.get(&line_number) {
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
            if has_line {
                painter.text(
                    egui::pos2(gutter_rect.right() - 8.0, center_y),
                    egui::Align2::RIGHT_CENTER,
                    (line_number + 1).to_string(),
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

/// The command part of a terminal line with a shell prompt in front of it.
/// Sends Sender output into a session: tmux control-mode sessions cannot take
/// plain writes on their PTY, so those go through the UI's `send-keys` queue.
/// Opens the search bar prefilled with a single-line selection.
fn open_search_with_selection(runtime: &mut terminal::Runtime) {
    let selected = runtime.terminal_mut().selection_text().unwrap_or_default();
    let query = if selected.contains('\n') {
        String::new()
    } else {
        selected
    };
    runtime.search_bar_mut().open_with_query(query);
}

fn write_session_unit(
    service: &Arc<edgeterm_core::AppService>,
    tmux_ids: &Arc<parking_lot::Mutex<HashSet<String>>>,
    tmux_writes: &Arc<parking_lot::Mutex<Vec<(String, String)>>>,
    ctx: &egui::Context,
    id: &str,
    unit: &str,
) {
    if tmux_ids.lock().contains(id) {
        tmux_writes.lock().push((id.to_string(), unit.to_string()));
        ctx.request_repaint();
    } else {
        let _ = service.write_text(id, unit);
    }
}

fn submitted_command_text(line: &str) -> &str {
    let trimmed = line.trim();
    for marker in ["$ ", "# ", "% ", "> ", "❯ ", "➜ "] {
        if let Some((_, rest)) = trimmed.rsplit_once(marker) {
            return rest.trim();
        }
    }
    trimmed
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
        background_opacity: if !settings.terminal_background_image.is_empty() {
            settings.terminal_background_opacity as f32 / 100.0
        } else {
            1.0
        },
        idle_poll_interval_ms: 0,
        osc52_write_enabled: settings.program_clipboard == ProgramClipboardMode::Allow,
        osc52_read_policy: Osc52ReadPolicy::Deny,
        hyperlink_require_ctrl: true,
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
        Some(("", _)) => "/".into(),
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
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/source-han-cjk/SourceHanSansSC-Regular.otf",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        "/System/Library/Fonts/PingFang.ttc",
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\simsun.ttc",
    ];
    let cjk_path = candidates
        .iter()
        .map(std::path::PathBuf::from)
        .find(|path| path.is_file())
        .or_else(|| find_font_file("sans-serif:lang=zh-cn").filter(|path| path.is_file()));
    if let Some(path) = cjk_path
        && let Ok(bytes) = std::fs::read(path)
    {
        fonts
            .font_data
            .insert("cjk".into(), Arc::new(egui::FontData::from_owned(bytes)));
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
    }
    // Match the web build's default stacks: system sans-serif for the
    // interface and system monospace for the buffer. egui's bundled
    // Ubuntu-Light/Hack faces are much thinner and narrower than the system
    // faces, and mixed with a different CJK fallback.
    if let Some(path) = system_font_path("sans-serif")
        && let Ok(bytes) = std::fs::read(path)
    {
        fonts.font_data.insert(
            "system-ui".into(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "system-ui".into());
    }
    if let Some(path) = system_font_path("monospace")
        && let Ok(bytes) = std::fs::read(path)
    {
        fonts.font_data.insert(
            "system-mono".into(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .insert(0, "system-mono".into());
    }
    if let Some(family) = &settings.font_family
        && let Some(path) = find_font_file(family)
        && let Ok(bytes) = std::fs::read(path)
    {
        fonts.font_data.insert(
            "selected".into(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .insert(0, "selected".into());
    }
    if let Some(family) = &settings.panel_font_family
        && let Some(path) = find_font_file(family)
        && let Ok(bytes) = std::fs::read(path)
    {
        fonts.font_data.insert(
            "selected-ui".into(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "selected-ui".into());
    }
    // Nerd Font / symbol families fill private-use prompt glyphs the chosen
    // face lacks, mirroring the web build's `symbolFallbacks`.
    let mut fallback_index = 0usize;
    for family in installed_font_families()
        .into_iter()
        .filter(|family| family.contains("Nerd Font") || family.contains("Symbols"))
    {
        if fallback_index >= 3 {
            break;
        }
        let Some(path) = find_font_file(&family) else {
            continue;
        };
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let key = format!("symbol-fallback-{fallback_index}");
        fonts
            .font_data
            .insert(key.clone(), Arc::new(egui::FontData::from_owned(bytes)));
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .push(key);
        fallback_index += 1;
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

/// Installed font families reported by fontconfig, sorted and deduplicated.
fn installed_font_families() -> Vec<String> {
    let Ok(output) = std::process::Command::new("fc-list")
        .args([":", "family"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let mut families: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .flat_map(|line| line.split(','))
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect();
    families.sort();
    families.dedup();
    families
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

fn system_font_path(generic: &str) -> Option<std::path::PathBuf> {
    if let Some(path) = find_font_file(generic).filter(|path| path.is_file()) {
        return Some(path);
    }
    let candidates: &[&str] = match generic {
        "sans-serif" => &[
            "/System/Library/Fonts/PingFang.ttc",
            "C:\\Windows\\Fonts\\segoeui.ttf",
            "C:\\Windows\\Fonts\\msyh.ttc",
        ],
        "monospace" => &[
            "/System/Library/Fonts/Menlo.ttc",
            "C:\\Windows\\Fonts\\consola.ttf",
        ],
        _ => &[],
    };
    candidates
        .iter()
        .map(std::path::PathBuf::from)
        .find(|path| path.is_file())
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
        let settings = Settings {
            show_filer: true,
            show_sender: true,
            ..Default::default()
        };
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

    #[test]
    fn split_panes_hold_their_own_tabs_and_clean_up_when_emptied() {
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
        let mut app =
            EdgeApp::with_store(runtime, Settings::default(), service, host, tx, rx, store);
        app.open_profile(local_profile());
        app.split_session(Side::Right);
        assert_eq!(app.layout.pane_count(), 2);
        assert_eq!(app.tabs.len(), 2);
        let panes = app.layout.pane_ids();
        let second_id = app.tabs[1].info.id.clone();
        assert_eq!(
            app.pane_of_tab(&second_id).as_deref(),
            Some(panes[1].as_str())
        );
        // Moving the only tab out of the second pane drops that pane.
        app.move_tab_to_pane(&second_id, &panes[0], Some(0));
        assert_eq!(app.layout.pane_count(), 1);
        assert_eq!(app.pane_tabs[&panes[0]].len(), 2);
        // Splitting a tab to the left creates a fresh pane for it.
        let target = app.active_pane.clone();
        app.split_tab_to_pane(&second_id, &target, Side::Left);
        assert_eq!(app.layout.pane_count(), 2);
        assert_eq!(
            app.pane_of_tab(&second_id).as_deref(),
            Some(app.active_pane.as_str())
        );
        let mut frame = eframe::Frame::_new_kittest();
        for index in 0..6 {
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
        app.close_tab(0, true);
        app.close_tab(0, true);
        assert!(app.tabs.is_empty());
        assert_eq!(app.layout.pane_count(), 1);
        assert_eq!(app.active_pane, "pane-1");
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

    #[test]
    fn title_bar_drag_starts_from_empty_area() {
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
        let mut app =
            EdgeApp::with_store(runtime, Settings::default(), service, host, tx, rx, store);
        let mut frame = eframe::Frame::_new_kittest();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let start = egui::pos2(500.0, 14.0);
        let end = egui::pos2(540.0, 14.0);
        let mut drag_started = false;
        for index in 0..5 {
            let events = match index {
                1 => vec![egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                }],
                2 => vec![egui::Event::PointerMoved(end)],
                3 => vec![egui::Event::PointerButton {
                    pos: end,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                _ => Vec::new(),
            };
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(index as f64 * 0.05),
                focused: true,
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(raw, |ui| {
                eframe::App::ui(&mut app, ui, &mut frame);
            });
            if output.viewport_output.values().any(|viewport| {
                viewport
                    .commands
                    .iter()
                    .any(|command| matches!(command, egui::ViewportCommand::StartDrag))
            }) {
                drag_started = true;
            }
            output.drop_without_applying_deltas();
        }
        assert!(
            drag_started,
            "dragging an empty part of the title bar must start a window drag"
        );
    }
}
