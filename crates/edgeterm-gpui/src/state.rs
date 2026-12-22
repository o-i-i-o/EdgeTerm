//! UI state for the GPUI front end: workspace, panels, dialogs and actions.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use async_channel::Receiver;
use gpui::{
    Bounds, ClipboardItem, Context, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    Pixels, Window,
};
use parking_lot::Mutex;

pub use edgeterm_core::app::runtime;
use edgeterm_core::app::AppService;
use edgeterm_core::host::CoreEvent;
use edgeterm_core::model::{
    AuthKind, AuthPrompt, CommandScope, DirListing, FileEntry, HostKeyChange, LineEnding,
    OpenSessionOutcome, SavedCommand, SessionGroup, SessionInfo, SessionKind, SessionProfile,
    Theme as CoreTheme,
};
use edgeterm_core::ssh_config::SshConfigPreview;
use edgeterm_core::transfer_access::TransferKind;

use crate::i18n::t;
use crate::panel_dock::{DockSlot, PanelDocks, PanelName};
use crate::settings::{Settings, BOTTOM_MIN, BOTTOM_MIN_SENDER, BOTTOM_MAX, SENDER_COMPACT_H, SIDEBAR_MAX, SIDEBAR_MIN};
use crate::shortcuts::{code_from_key, KeyChord, ShortcutTable};
use crate::terminal::TerminalView;
use crate::theme::{Theme, ThemeMode};

pub type PaneId = String;

pub const PANEL_W: f32 = 230.0;
pub const FILER_W: f32 = 280.0;
pub const SENDER_H: f32 = 180.0;
pub const MENU_H: f32 = 30.0;

pub use crate::layout::{LayoutNode, SplitDir, SplitSide};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnState {
    Connecting,
    Connected,
    Closed,
    Error,
}

impl ConnState {
    pub fn label(self) -> &'static str {
        match self {
            ConnState::Connecting => "connecting",
            ConnState::Connected => "connected",
            ConnState::Closed => "closed",
            ConnState::Error => "error",
        }
    }
}

pub struct SessionUi {
    pub id: String,
    pub profile: SessionProfile,
    pub info: Option<SessionInfo>,
    pub state: ConnState,
    pub message: Option<String>,
    pub term: Option<TerminalView>,
    pub cols: u16,
    pub rows: u16,
    pub selection: Option<((u16, u16), (u16, u16))>,
    pub drag_anchor: Option<(u16, u16)>,
    pub pane_id: PaneId,
    pub ordinal: usize,
    pub last_cwd: Option<String>,
}

impl SessionUi {
    pub fn title(&self) -> String {
        if self.ordinal == 0 {
            self.profile.name.clone()
        } else {
            format!("{} ({})", self.profile.name, self.ordinal)
        }
    }

    pub fn is_file_session(&self) -> bool {
        matches!(self.profile.kind, SessionKind::Ftp | SessionKind::Sftp)
    }

    pub fn supports_remote_files(&self) -> bool {
        self.info
            .as_ref()
            .map(|info| info.supports_remote_files)
            .unwrap_or(false)
            && self.state == ConnState::Connected
    }

    pub fn address(&self) -> String {
        self.info
            .as_ref()
            .map(|info| info.address.clone())
            .unwrap_or_else(|| self.profile.address())
    }

    pub fn protocol_label(&self) -> String {
        self.info
            .as_ref()
            .map(|info| info.protocol.clone())
            .filter(|protocol| !protocol.is_empty())
            .unwrap_or_else(|| kind_label(self.profile.kind).to_string())
    }
}

pub struct Pane {
    pub id: PaneId,
    pub tabs: Vec<String>,
    pub active_tab: Option<String>,
}

pub struct EditableText {
    pub value: String,
    /// Cursor position in Unicode scalar values.
    pub cursor: usize,
}

impl Default for EditableText {
    fn default() -> Self {
        Self {
            value: String::new(),
            cursor: 0,
        }
    }
}

impl EditableText {
    pub fn new(value: impl Into<String>) -> Self {
        let value = value.into();
        let cursor = value.chars().count();
        Self { value, cursor }
    }

    fn byte_at(&self, char_idx: usize) -> usize {
        self.value
            .char_indices()
            .nth(char_idx)
            .map(|(i, _)| i)
            .unwrap_or(self.value.len())
    }

    pub fn insert(&mut self, text: &str) {
        let text: String = text
            .chars()
            .filter(|c| *c != '\0' && (!c.is_control() || *c == '\n' || *c == '\t'))
            .collect();
        let at = self.byte_at(self.cursor);
        self.value.insert_str(at, &text);
        self.cursor += text.chars().count();
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let start = self.byte_at(self.cursor - 1);
        let end = self.byte_at(self.cursor);
        self.value.replace_range(start..end, "");
        self.cursor -= 1;
    }

    pub fn delete(&mut self) {
        if self.cursor >= self.value.chars().count() {
            return;
        }
        let start = self.byte_at(self.cursor);
        let end = self.byte_at(self.cursor + 1);
        self.value.replace_range(start..end, "");
    }

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        let len = self.value.chars().count();
        self.cursor = (self.cursor + 1).min(len);
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.value.chars().count();
    }

    pub fn clear(&mut self) {
        self.value.clear();
        self.cursor = 0;
    }
}

#[derive(Default)]
pub struct FormState {
    pub values: BTreeMap<String, EditableText>,
    pub order: Vec<String>,
    pub active: Option<String>,
}

impl FormState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.values.clear();
        self.order.clear();
        self.active = None;
    }

    pub fn ensure_order(&mut self, key: &str) {
        if !self.order.iter().any(|k| k == key) {
            self.order.push(key.to_string());
        }
    }

    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        self.ensure_order(key);
        self.values.insert(key.to_string(), EditableText::new(value));
    }

    pub fn get(&self, key: &str) -> &str {
        self.values
            .get(key)
            .map(|v| v.value.as_str())
            .unwrap_or("")
    }

    pub fn bool(&self, key: &str) -> bool {
        self.get(key) == "1"
    }

    pub fn set_bool(&mut self, key: &str, value: bool) {
        self.set(key, if value { "1" } else { "0" });
    }

    pub fn toggle(&mut self, key: &str) {
        let current = self.bool(key);
        self.set_bool(key, !current);
    }

    pub fn focus(&mut self, key: &str) {
        self.ensure_order(key);
        self.active = Some(key.to_string());
    }

    pub fn focus_first(&mut self) {
        if self.active.is_none() {
            self.active = self.order.first().cloned();
        }
    }

    pub fn cycle(&mut self, backwards: bool) {
        if self.order.is_empty() {
            return;
        }
        let current = self
            .active
            .as_ref()
            .and_then(|active| self.order.iter().position(|k| k == active));
        let next = match (current, backwards) {
            (Some(i), false) => (i + 1) % self.order.len(),
            (Some(i), true) => (i + self.order.len() - 1) % self.order.len(),
            (None, false) => 0,
            (None, true) => self.order.len() - 1,
        };
        self.active = Some(self.order[next].clone());
    }

    pub fn active_text_mut(&mut self) -> Option<&mut EditableText> {
        let key = self.active.clone()?;
        self.values.get_mut(&key)
    }

    pub fn active_text(&self) -> Option<&EditableText> {
        let key = self.active.as_ref()?;
        self.values.get(key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SideRef {
    FilerLocal,
    FilerRemote,
    SessionLocal(String),
    SessionRemote(String),
}

#[derive(Clone)]
pub struct FileItem {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
}

#[derive(Clone)]
pub struct InputField {
    pub key: String,
    pub label: String,
    pub secret: bool,
}

#[derive(Clone)]
pub enum InputAction {
    ExportSessionsPath,
    ImportSessionsPath,
    ExportSettingsPath,
    ImportSettingsPath,
    ImportSshConfigPath,
    FilerPath(SideRef),
    FilerMkdir(SideRef),
    FilerNewFile(SideRef),
    FilerRename {
        side: SideRef,
        from: String,
        is_dir: bool,
    },
    FilerUpload {
        remote: SideRef,
        remote_dir: String,
    },
    SenderRepeat,
}

#[derive(Clone)]
pub struct InputDialog {
    pub title: String,
    pub fields: Vec<InputField>,
    pub action: InputAction,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct SessionDialogState {
    pub editing_id: Option<String>,
    /// When set, the dialog was opened by a tab's "Save Session…" action
    /// and saving updates that tab's profile in place.
    pub save_tab_id: Option<String>,
    pub kind: SessionKind,
    pub group_id: Option<String>,
    pub color: Option<String>,
    pub show_secrets: bool,
    pub error: Option<String>,
}

#[derive(Clone)]
pub enum Dialog {
    Session(SessionDialogState),
    HostKey {
        change: HostKeyChange,
        session_id: String,
        profile: SessionProfile,
        pane_id: PaneId,
    },
    Auth {
        prompt: AuthPrompt,
    },
    ConfirmClose {
        session_ids: Vec<String>,
    },
    ConfirmQuit,
    ConfirmDeleteProfile {
        id: String,
        name: String,
    },
    ConfirmDeleteGroup {
        id: String,
        name: String,
    },
    GroupName {
        kind: SessionKind,
        parent_id: Option<String>,
        editing_id: Option<String>,
    },
    ConfirmDeleteFiles {
        side: SideRef,
        entries: Vec<FileItem>,
    },
    Settings,
    Shortcuts {
        recording: Option<String>,
        message: Option<String>,
    },
    About,
    PasteWarning {
        session_id: String,
        text: String,
    },
    Input(InputDialog),
    Message {
        title: String,
        body: String,
    },
    ImportSessions {
        data: edgeterm_core::model::AppData,
        path: String,
    },
    SshConfig {
        preview: SshConfigPreview,
        selected: BTreeSet<String>,
    },
    ConfirmClearHistory,
    ConfirmResetSettings,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum MenuId {
    Session,
    Edit,
    Search,
    View,
    Help,
}

#[derive(Clone, Copy, Debug)]
pub enum MenuAction {
    NewSession,
    QuickLocal,
    ImportSshConfig,
    ExportSessions,
    ImportSessions,
    ExportSettings,
    ImportSettings,
    Settings,
    Shortcuts,
    Quit,
    Copy,
    Paste,
    SelectAll,
    ToggleCopyOnSelect,
    TogglePasteWarning,
    ProgramClipboard(&'static str),
    ToggleSuggestions,
    ClearBuffer,
    ClearHistory,
    Find,
    FindNext,
    ToggleSessionsPanel,
    ToggleFilerPanel,
    ToggleSenderPanel,
    SplitRight,
    SplitDown,
    RevealCwd,
    Theme(ThemeMode),
    Language(&'static str),
    ToggleQuitConfirm,
    RightClick(&'static str),
    Gutter(GutterMode),
    About,
    Reconnect,
    Disconnect,
    CloseSession,
    PrevTab,
    NextTab,
    PrevPane,
    NextPane,
    ResetPanelLayout,
    MovePanel(PanelName, DockSlot),
    XmodemSend(usize),
    XmodemReceive,
    CancelTransfer,
    Tutorial,
    CheckUpdates,
    RestoreDefaultSettings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GutterMode {
    Both,
    Line,
    Time,
    Off,
}

#[derive(Clone)]
pub enum ContextAction {
    Copy,
    Paste,
    SelectAll,
    ClearBuffer,
    RevealCwd,
    CloseSession,
    CloseTabs(Vec<String>),
    SaveSessionTab(String),
    SplitRight,
    SplitDown,
    DuplicateTab,
    SenderSend(String),
    SenderEdit(String),
    SenderDelete(String),
    SenderColor(String, Option<String>),
    SenderEnding(String, LineEnding),
    ProfileConnect(String),
    ProfileEdit(String),
    ProfileDuplicate(String),
    ProfileDelete(String),
    GroupEdit(String),
    GroupDelete(String),
    GroupNewProfile(String),
    GroupNewSubgroup(String),
    FileOpen(SideRef, FileItem),
    FileRename(SideRef),
    FileDelete(SideRef),
    FileMkdir(SideRef),
    FileNewFile(SideRef),
    FileRefresh(SideRef),
    FileUp(SideRef),
    FileHome(SideRef),
    FilePathPrompt(SideRef),
    FileUpload(SideRef),
    FileDownload(SideRef),
    FileToggleSort(SideRef),
    PanelDock(PanelName, DockSlot),
    PanelHide(PanelName),
    SenderToggleCompact,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ContextMark {
    Check,
    Radio,
}

#[derive(Clone)]
pub struct ContextItem {
    pub label: String,
    pub shortcut: Option<String>,
    pub disabled: bool,
    pub action: ContextAction,
    pub separator: bool,
    pub checked: Option<bool>,
    pub mark: Option<ContextMark>,
}

impl ContextItem {
    pub fn separator() -> Self {
        Self {
            label: String::new(),
            shortcut: None,
            disabled: false,
            action: ContextAction::Copy,
            separator: true,
            checked: None,
            mark: None,
        }
    }
}

#[derive(Clone)]
pub struct ContextMenu {
    pub x: f32,
    pub y: f32,
    pub items: Vec<ContextItem>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FocusKind {
    Terminal,
    Dialog,
    SenderInput,
    SenderName,
    SenderSearch,
    Find,
    ShortcutRecord,
}

#[derive(Clone, Default)]
pub struct BrowserState {
    pub path: String,
    pub listing: Option<DirListing>,
    pub selected: BTreeSet<String>,
    pub anchor: Option<String>,
    pub error: Option<String>,
    pub loading: bool,
    pub sort_key: SortKey,
    pub ascending: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum SortKey {
    #[default]
    Name,
    Size,
    Modified,
}

impl BrowserState {
    pub fn set_listing(&mut self, listing: DirListing) {
        self.path = listing.path.clone();
        let names: BTreeSet<String> = listing.entries.iter().map(|e| e.path.clone()).collect();
        self.selected.retain(|p| names.contains(p));
        if self.anchor.as_ref().is_some_and(|a| !names.contains(a)) {
            self.anchor = None;
        }
        self.listing = Some(listing);
        self.error = None;
        self.loading = false;
    }

    pub fn sorted_entries(&self) -> Vec<&FileEntry> {
        let Some(listing) = &self.listing else {
            return Vec::new();
        };
        let mut entries: Vec<&FileEntry> = listing.entries.iter().collect();
        entries.sort_by(|a, b| {
            b.is_dir.cmp(&a.is_dir).then_with(|| match self.sort_key {
                SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                SortKey::Size => a.size.cmp(&b.size),
                SortKey::Modified => a.modified.cmp(&b.modified),
            })
        });
        if !self.ascending {
            entries.reverse();
            entries.sort_by_key(|entry| !entry.is_dir);
        }
        entries
    }

    pub fn selected_items(&self) -> Vec<FileItem> {
        let Some(listing) = &self.listing else {
            return Vec::new();
        };
        listing
            .entries
            .iter()
            .filter(|e| self.selected.contains(&e.path))
            .map(|e| FileItem {
                path: e.path.clone(),
                name: e.name.clone(),
                is_dir: e.is_dir,
            })
            .collect()
    }

    pub fn display_path(&self) -> &str {
        if self.path.is_empty() {
            "~"
        } else {
            &self.path
        }
    }
}

#[derive(Default)]
pub struct FilerUi {
    pub local: BrowserState,
    pub remote: BrowserState,
    pub remote_session: Option<String>,
    pub show_local: bool,
}

pub struct FileWorkspace {
    pub local: BrowserState,
    pub remote: BrowserState,
}

#[derive(Clone)]
pub struct TransferUi {
    pub label: String,
    pub transferred: u64,
    pub total: u64,
    pub done: bool,
    pub error: Option<String>,
}

pub struct FindUi {
    pub open: bool,
    pub query: EditableText,
    pub applied: String,
    pub matches: usize,
}

impl Default for FindUi {
    fn default() -> Self {
        Self {
            open: false,
            query: EditableText::default(),
            applied: String::new(),
            matches: 0,
        }
    }
}

#[derive(Clone)]
pub struct ScheduleState {
    pub token: u64,
    pub every: u64,
    pub times: u32,
    pub sent: u32,
    pub target_all: bool,
    pub session_id: Option<String>,
}

pub struct SenderUi {
    pub input: EditableText,
    pub name: EditableText,
    pub search: EditableText,
    pub ending: LineEnding,
    pub color: Option<String>,
    pub scope: CommandScope,
    pub target_all: bool,
    pub editing_id: Option<String>,
    pub page: usize,
    pub sending: bool,
    pub send_stop: Arc<AtomicBool>,
    pub schedule: Option<ScheduleState>,
    pub next_schedule_token: u64,
    pub error: Option<String>,
}

impl Default for SenderUi {
    fn default() -> Self {
        Self {
            input: EditableText::default(),
            name: EditableText::default(),
            search: EditableText::default(),
            ending: LineEnding::Lf,
            color: None,
            scope: CommandScope::Global,
            target_all: false,
            editing_id: None,
            page: 0,
            sending: false,
            send_stop: Arc::new(AtomicBool::new(false)),
            schedule: None,
            next_schedule_token: 1,
            error: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PanelDropTarget {
    pub dock: DockSlot,
    pub before: Option<PanelName>,
    /// Preview rectangle in root coordinates: x, y, width, height.
    pub area: (f32, f32, f32, f32),
}

#[derive(Clone, Debug)]
pub enum DockDrag {
    PaneSplit {
        path: Vec<usize>,
        index: usize,
        direction: SplitDir,
        start: f32,
        start_sizes: Vec<f32>,
        extent: f32,
    },
    PanelSize {
        dock: DockSlot,
        start: f32,
        start_size: f32,
    },
    PanelSlotSize {
        start: f32,
        start_a: f32,
        start_b: f32,
        total_weight: f32,
        extent: f32,
        a: PanelName,
        b: PanelName,
    },
    PanelMove {
        panel: PanelName,
        start_x: f32,
        start_y: f32,
        active: bool,
        target: Option<PanelDropTarget>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum TabDropZone {
    Strip { index: usize },
    Center,
    Left,
    Right,
    Up,
    Down,
}

impl TabDropZone {
    pub fn split_side(&self) -> Option<SplitSide> {
        match self {
            TabDropZone::Left => Some(SplitSide::Left),
            TabDropZone::Right => Some(SplitSide::Right),
            TabDropZone::Up => Some(SplitSide::Up),
            TabDropZone::Down => Some(SplitSide::Down),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabDropTarget {
    pub pane_id: PaneId,
    pub zone: TabDropZone,
}

#[derive(Clone, Debug)]
pub struct TabDrag {
    pub tab_id: String,
    pub from_pane: PaneId,
    pub start_x: f32,
    pub start_y: f32,
    pub grab_x: f32,
    pub x: f32,
    pub y: f32,
    pub active: bool,
    pub target: Option<TabDropTarget>,
}

pub struct EdgeTermApp {
    pub service: Arc<AppService>,
    pub settings: Settings,
    pub focus: FocusHandle,
    pub focus_kind: FocusKind,

    pub profiles: Vec<SessionProfile>,
    pub groups: Vec<SessionGroup>,
    pub sender_commands: Vec<SavedCommand>,
    pub serial_ports: Vec<edgeterm_core::model::SerialPortDesc>,

    pub sessions: BTreeMap<String, SessionUi>,
    pub panes: BTreeMap<PaneId, Pane>,
    pub layout: LayoutNode,
    pub active_pane: PaneId,
    pub collapsed_groups: HashSet<String>,
    pub next_pane_id: u64,

    pub dialog: Option<Dialog>,
    pub form: FormState,
    pub shortcuts_draft: Option<ShortcutTable>,
    pub open_menu: Option<MenuId>,
    pub open_submenu: Option<usize>,
    pub context_menu: Option<ContextMenu>,

    pub terminal_bounds: Arc<Mutex<HashMap<String, Bounds<Pixels>>>>,
    pub menu_anchors: Arc<Mutex<HashMap<MenuId, Bounds<Pixels>>>>,
    pub tab_strip_bounds: Arc<Mutex<HashMap<PaneId, Bounds<Pixels>>>>,
    pub tab_bounds: Arc<Mutex<HashMap<String, Bounds<Pixels>>>>,
    pub pane_bounds: Arc<Mutex<HashMap<PaneId, Bounds<Pixels>>>>,
    pub window_size: (f32, f32),
    pub cursor_visible: bool,

    pub filer: FilerUi,
    pub file_browsers: BTreeMap<String, FileWorkspace>,
    pub transfers: BTreeMap<String, TransferUi>,
    pub transfer_counter: u64,

    pub sender: SenderUi,
    pub find: FindUi,
    pub toast: Option<String>,
    pub selecting: Option<String>,
    pub drag: Option<DockDrag>,
    pub tab_drag: Option<TabDrag>,
    pub panel_weights: HashMap<PanelName, f32>,
}

impl EdgeTermApp {
    pub fn new(
        service: Arc<AppService>,
        event_rx: Receiver<CoreEvent>,
        settings: Settings,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let viewport = window.viewport_size();
        let window_size = (f32::from(viewport.width), f32::from(viewport.height));
        let root_pane = "pane-1".to_string();
        let mut panes = BTreeMap::new();
        panes.insert(
            root_pane.clone(),
            Pane {
                id: root_pane.clone(),
                tabs: Vec::new(),
                active_tab: None,
            },
        );
        let focus = cx.focus_handle();
        let profiles = service.list_profiles();
        let groups = service.list_session_groups();
        let sender_commands = service.list_sender_commands();
        let serial_ports = service.list_serial_ports().unwrap_or_default();
        let recovery = service.recovery_warnings();
        let mut app = Self {
            service,
            settings,
            focus: focus.clone(),
            focus_kind: FocusKind::Terminal,
            profiles,
            groups,
            sender_commands,
            serial_ports,
            sessions: BTreeMap::new(),
            panes,
            layout: LayoutNode::leaf(&root_pane),
            active_pane: root_pane,
            collapsed_groups: HashSet::new(),
            next_pane_id: 2,
            dialog: None,
            form: FormState::new(),
            shortcuts_draft: None,
            open_menu: None,
            open_submenu: None,
            context_menu: None,
            terminal_bounds: Arc::new(Mutex::new(HashMap::new())),
            menu_anchors: Arc::new(Mutex::new(HashMap::new())),
            tab_strip_bounds: Arc::new(Mutex::new(HashMap::new())),
            tab_bounds: Arc::new(Mutex::new(HashMap::new())),
            pane_bounds: Arc::new(Mutex::new(HashMap::new())),
            window_size,
            cursor_visible: true,
            filer: FilerUi::default(),
            file_browsers: BTreeMap::new(),
            transfers: BTreeMap::new(),
            transfer_counter: 1,
            sender: SenderUi::default(),
            find: FindUi::default(),
            toast: recovery.first().cloned(),
            selecting: None,
            drag: None,
            tab_drag: None,
            panel_weights: HashMap::new(),
        };
        if app.settings.theme.is_light() {
            // theme handled by render; nothing else for now
        }
        // Load the local home directory for the Filer.
        let home = app.service.local_home();
        app.load_local_browser(SideRef::FilerLocal, home, cx);
        // Initial sender repeat values.
        app.sender.ending = LineEnding::Lf;
        // Startup preferences mirrored to core (best effort).
        let core_theme = core_theme(app.settings.theme);
        let _ = app.service.save_startup_theme(core_theme);
        app.start_event_pump(event_rx, cx);
        app.start_cursor_blink(cx);
        app
    }

    pub fn theme(&self) -> Theme {
        Theme::mode(self.settings.theme)
    }

    pub fn lang(&self) -> &str {
        &self.settings.ui_language
    }

    pub fn tr<'a>(&self, key: &'a str) -> &'a str {
        t(self.lang(), key)
    }

    pub fn theme_mode(&self) -> ThemeMode {
        self.settings.theme
    }

    fn start_event_pump(&self, rx: Receiver<CoreEvent>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                let ok = this.update(cx, |app, cx| {
                    app.handle_core_event(event, cx);
                    cx.notify();
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn start_cursor_blink(&self, cx: &mut Context<Self>) {
        if !self.settings.cursor_blink {
            return;
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(530))
                .await;
            let ok = this.update(cx, |app, cx| {
                if app.settings.cursor_blink {
                    app.cursor_visible = !app.cursor_visible;
                    cx.notify();
                }
            });
            if ok.is_err() {
                break;
            }
        })
        .detach();
    }

    // --- data refresh -------------------------------------------------------

    pub fn refresh_profiles(&mut self) {
        self.profiles = self.service.list_profiles();
        self.groups = self.service.list_session_groups();
    }

    pub fn refresh_sender_commands(&mut self) {
        self.sender_commands = self.service.list_sender_commands();
    }

    pub fn toast(&mut self, message: impl Into<String>) {
        self.toast = Some(message.into());
    }

    // --- workspace helpers --------------------------------------------------

    pub fn active_session_id(&self) -> Option<String> {
        self.panes
            .get(&self.active_pane)
            .and_then(|pane| pane.active_tab.clone())
    }

    pub fn active_session(&self) -> Option<&SessionUi> {
        self.active_session_id()
            .and_then(|id| self.sessions.get(&id))
    }

    pub fn active_session_mut(&mut self) -> Option<&mut SessionUi> {
        let id = self.active_session_id()?;
        self.sessions.get_mut(&id)
    }

    pub fn active_is_file_session(&self) -> bool {
        self.active_session()
            .map(|session| session.is_file_session())
            .unwrap_or(false)
    }

    pub fn new_pane(&mut self) -> PaneId {
        let id = format!("pane-{}", self.next_pane_id);
        self.next_pane_id += 1;
        self.panes.insert(
            id.clone(),
            Pane {
                id: id.clone(),
                tabs: Vec::new(),
                active_tab: None,
            },
        );
        id
    }

    pub fn activate_tab(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let Some(pane_id) = self
            .sessions
            .get(session_id)
            .map(|session| session.pane_id.clone())
        else {
            return;
        };
        self.active_pane = pane_id.clone();
        if let Some(pane) = self.panes.get_mut(&pane_id) {
            if pane.tabs.iter().any(|id| id == session_id) {
                pane.active_tab = Some(session_id.to_string());
            }
        }
        self.focus_kind = FocusKind::Terminal;
        self.on_active_session_changed(cx);
    }

    pub fn on_active_session_changed(&mut self, cx: &mut Context<Self>) {
        let remote = self
            .active_session()
            .filter(|s| {
                s.profile.kind == SessionKind::Ssh
                    && s.state == ConnState::Connected
                    && s.profile.auto_sftp_enabled()
                    && s.supports_remote_files()
            })
            .map(|s| s.id.clone());
        if remote != self.filer.remote_session {
            self.filer.remote_session = remote.clone();
            if remote.is_some() {
                self.filer.remote = BrowserState::default();
                if !self.filer.show_local {
                    self.load_remote_browser(SideRef::FilerRemote, None, cx);
                }
            }
        }
        cx.notify();
    }

    pub fn request_new_session(&mut self, cx: &mut Context<Self>) {
        self.open_session_dialog(None, SessionKind::Ssh, None, cx);
    }

    pub fn open_quick_local_shell(&mut self, cx: &mut Context<Self>) {
        let profile = default_profile(SessionKind::Local, None);
        self.open_profile_in_active_pane(profile, cx);
    }

    pub fn open_profile_in_active_pane(&mut self, profile: SessionProfile, cx: &mut Context<Self>) {
        let pane_id = self.active_pane.clone();
        self.open_profile_in_pane(profile, &pane_id, cx);
    }

    pub fn open_profile_in_pane(
        &mut self,
        profile: SessionProfile,
        pane_id: &PaneId,
        cx: &mut Context<Self>,
    ) {
        let session_id = uuid::Uuid::new_v4().to_string();
        let (cols, rows) = self.terminal_grid(pane_id);
        let ordinal = self
            .sessions
            .values()
            .filter(|s| {
                (!profile.id.is_empty() && s.profile.id == profile.id)
                    || (profile.id.is_empty() && s.profile.name == profile.name)
            })
            .count();
        let term = if matches!(profile.kind, SessionKind::Ftp | SessionKind::Sftp) {
            None
        } else {
            Some(TerminalView::new(
                cols,
                rows,
                profile
                    .encoding
                    .as_deref()
                    .or(self.settings.default_encoding.as_deref()),
                self.settings.terminal_scrollback as usize,
            ))
        };
        let is_file = matches!(profile.kind, SessionKind::Ftp | SessionKind::Sftp);
        self.sessions.insert(
            session_id.clone(),
            SessionUi {
                id: session_id.clone(),
                profile: profile.clone(),
                info: None,
                state: ConnState::Connecting,
                message: None,
                term,
                cols,
                rows,
                selection: None,
                drag_anchor: None,
                pane_id: pane_id.clone(),
                ordinal,
                last_cwd: None,
            },
        );
        if let Some(pane) = self.panes.get_mut(pane_id) {
            pane.tabs.push(session_id.clone());
            pane.active_tab = Some(session_id.clone());
        }
        self.active_pane = pane_id.clone();
        self.focus_kind = FocusKind::Terminal;
        if is_file {
            self.ensure_file_workspace(&session_id, cx);
        }
        self.on_active_session_changed(cx);
        self.spawn_open_session(session_id, profile, None, cx);
        self.refresh_terminal_sizes(cx);
    }

    fn spawn_open_session(
        &mut self,
        session_id: String,
        profile: SessionProfile,
        reuse: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let service = self.service.clone();
        let (cols, rows) = self
            .sessions
            .get(&session_id)
            .map(|s| (s.cols, s.rows))
            .unwrap_or((80, 24));
        let sid = session_id.clone();
        let handle = runtime().spawn(async move {
            service
                .open_session(profile.clone(), sid, reuse, cols, rows)
                .await
        });
        cx.spawn(async move |this, cx| {
            let result = handle.await;
            let _ = this.update(cx, |app, cx| {
                match result {
                    Ok(Ok(OpenSessionOutcome::Connected { info })) => {
                        if let Some(session) = app.sessions.get_mut(&session_id) {
                            let is_ssh = session.profile.kind == SessionKind::Ssh;
                            session.info = Some(info);
                            session.state = ConnState::Connected;
                            session.message = None;
                            if is_ssh
                                && session.profile.auto_sftp_enabled()
                                && session.supports_remote_files()
                            {
                                app.on_active_session_changed(cx);
                            }
                        }
                        if app
                            .sessions
                            .get(&session_id)
                            .map(|s| s.is_file_session())
                            .unwrap_or(false)
                        {
                            app.ensure_file_workspace(&session_id, cx);
                            app.load_file_workspace_remote(&session_id, None, cx);
                        }
                        app.refresh_terminal_sizes(cx);
                    }
                    Ok(Ok(OpenSessionOutcome::HostKeyChanged { change })) => {
                        let pending = app
                            .sessions
                            .get(&session_id)
                            .map(|session| (session.profile.clone(), session.pane_id.clone()));
                        if let Some((profile, pane_id)) = pending {
                            app.dialog = Some(Dialog::HostKey {
                                change,
                                session_id: session_id.clone(),
                                profile,
                                pane_id,
                            });
                            app.focus_kind = FocusKind::Dialog;
                        }
                    }
                    Ok(Err(error)) => {
                        app.session_failed(&session_id, error.to_string());
                    }
                    Err(join_err) => {
                        app.session_failed(&session_id, format!("connection task failed: {join_err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn session_failed(&mut self, session_id: &str, message: String) {
        if let Some(session) = self.sessions.get_mut(session_id) {
            if message.to_ascii_lowercase().contains("cancel") {
                // Cancelled auth / connect: show as closed unless it was
                // explicitly removed by the user.
                if session.state == ConnState::Connecting {
                    session.state = ConnState::Closed;
                    session.message = Some("Connection cancelled".into());
                    if let Some(term) = session.term.as_mut() {
                        term.process(b"\r\n[connection cancelled]\r\n");
                    }
                }
            } else {
                session.state = ConnState::Error;
                session.message = Some(message.clone());
                if let Some(term) = session.term.as_mut() {
                    term.process(format!("\r\n[connection failed: {message}]\r\n").as_bytes());
                }
            }
        }
        self.toast(message);
    }

    pub fn close_session_now(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let _ = self.service.close_session(session_id, false);
        let Some(session) = self.sessions.remove(session_id) else {
            return;
        };
        self.file_browsers.remove(session_id);
        self.terminal_bounds.lock().remove(session_id);
        let pane_id = session.pane_id.clone();
        if let Some(pane) = self.panes.get_mut(&pane_id) {
            pane.tabs.retain(|id| id != session_id);
            if pane.active_tab.as_deref() == Some(session_id) {
                pane.active_tab = pane.tabs.last().cloned();
            }
        }
        let empty = self
            .panes
            .get(&pane_id)
            .map(|p| p.tabs.is_empty())
            .unwrap_or(true);
        let pane_count = self.layout.pane_ids().len();
        if empty && pane_count > 1 {
            if let Some(tree) = self.layout.clone().remove_pane(&pane_id) {
                self.layout = tree;
            }
            self.panes.remove(&pane_id);
            if self.active_pane == pane_id {
                if let Some(next) = self.layout.pane_ids().first().cloned() {
                    self.active_pane = next;
                }
            }
        }
        // Make sure the root always has a pane.
        if self.layout.pane_ids().is_empty() {
            let id = self.new_pane();
            self.layout = LayoutNode::leaf(&id);
            self.active_pane = id;
        }
        if !self.panes.contains_key(&self.active_pane) {
            if let Some(next) = self.layout.pane_ids().first().cloned() {
                self.active_pane = next;
            }
        }
        self.on_active_session_changed(cx);
        self.refresh_terminal_sizes(cx);
        cx.notify();
    }

    pub fn request_close_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        self.request_close_tabs(&[session_id.to_string()], cx);
    }

    /// Requests closing one or more tabs. Ended tabs and profiles that opted
    /// out of confirmation close immediately; all other live tabs wait for
    /// one combined confirmation dialog.
    pub fn request_close_tabs(&mut self, ids: &[String], cx: &mut Context<Self>) {
        let mut ask = Vec::new();
        for id in ids {
            let Some(session) = self.sessions.get(id) else {
                continue;
            };
            let ended = matches!(session.state, ConnState::Closed | ConnState::Error);
            let skip_confirm = session.profile.confirm_close == Some(false);
            if ended || skip_confirm {
                self.close_session_now(id, cx);
            } else {
                ask.push(id.clone());
            }
        }
        if !ask.is_empty() {
            self.dialog = Some(Dialog::ConfirmClose { session_ids: ask });
            self.focus_kind = FocusKind::Dialog;
            cx.notify();
        }
    }

    pub fn reconnect_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let Some(session) = self.sessions.get(session_id) else {
            return;
        };
        let profile = session.profile.clone();
        let cols = session.cols;
        let rows = session.rows;
        let _ = self.service.close_session(session_id, true);
        if let Some(session) = self.sessions.get_mut(session_id) {
            session.state = ConnState::Connecting;
            session.message = None;
            session.selection = None;
            session.info = None;
            if !session.is_file_session() {
                session.term = Some(TerminalView::new(
                    cols,
                    rows,
                    profile
                        .encoding
                        .as_deref()
                        .or(self.settings.default_encoding.as_deref()),
                    self.settings.terminal_scrollback as usize,
                ));
            }
        }
        if self
            .sessions
            .get(session_id)
            .map(|s| s.is_file_session())
            .unwrap_or(false)
        {
            self.file_browsers.remove(session_id);
            self.ensure_file_workspace(session_id, cx);
        }
        self.spawn_open_session(session_id.to_string(), profile, None, cx);
        self.focus_kind = FocusKind::Terminal;
        cx.notify();
    }

    pub fn disconnect_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let _ = self.service.close_session(session_id, false);
        if let Some(session) = self.sessions.get_mut(session_id) {
            if session.state == ConnState::Connected {
                session.state = ConnState::Closed;
                session.message = Some("Disconnected".into());
                if let Some(term) = session.term.as_mut() {
                    term.process(b"\r\n[session closed] Press Enter to reconnect.\r\n");
                }
            }
        }
        let file = self
            .sessions
            .get(session_id)
            .map(|s| s.is_file_session())
            .unwrap_or(false);
        if file {
            let _ = file;
        }
        self.toast("Session disconnected");
        cx.notify();
    }

    pub fn toggle_session_connection(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let state = self.sessions.get(session_id).map(|s| s.state);
        match state {
            Some(ConnState::Connected) => self.disconnect_session(session_id, cx),
            Some(ConnState::Closed) | Some(ConnState::Error) => {
                self.reconnect_session(session_id, cx)
            }
            _ => {}
        }
    }

    pub fn split_active(&mut self, direction: SplitDir, cx: &mut Context<Self>) {
        let side = match direction {
            SplitDir::Row => SplitSide::Right,
            SplitDir::Column => SplitSide::Down,
        };
        self.split_active_side(side, cx);
    }

    pub fn split_active_side(&mut self, side: SplitSide, cx: &mut Context<Self>) {
        let Some(profile) = self
            .active_session()
            .map(|session| session.profile.clone())
        else {
            return;
        };
        let new_pane = self.new_pane();
        let current_pane = self.active_pane.clone();
        self.layout = self
            .layout
            .clone()
            .split_pane(&current_pane, side, &new_pane);
        self.active_pane = new_pane.clone();
        self.refresh_terminal_sizes(cx);
        self.open_profile_in_pane(profile, &new_pane, cx);
    }

    pub fn duplicate_active_tab(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.active_session() else {
            return;
        };
        let profile = session.profile.clone();
        let pane_id = session.pane_id.clone();
        self.open_profile_in_pane(profile, &pane_id, cx);
    }

    /// Moves a tab within its current pane to `index` among the other tabs.
    pub fn move_tab(&mut self, tab_id: &str, index: usize, cx: &mut Context<Self>) {
        let Some(pane_id) = self.sessions.get(tab_id).map(|session| session.pane_id.clone()) else {
            return;
        };
        let Some(pane) = self.panes.get_mut(&pane_id) else {
            return;
        };
        let Some(from) = pane.tabs.iter().position(|id| id == tab_id) else {
            return;
        };
        let mut tabs = pane.tabs.clone();
        tabs.remove(from);
        let to = index.min(tabs.len());
        if to == from {
            return;
        }
        tabs.insert(to, tab_id.to_string());
        pane.tabs = tabs;
        cx.notify();
    }

    /// Moves a tab to another pane, keeping its live connection/terminal.
    pub fn move_tab_to_pane(
        &mut self,
        tab_id: &str,
        pane_id: &str,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        if !self.panes.contains_key(pane_id) {
            return;
        }
        let Some(old_pane) = self.sessions.get(tab_id).map(|session| session.pane_id.clone()) else {
            return;
        };
        if old_pane == pane_id {
            self.move_tab(tab_id, index, cx);
            return;
        }
        if let Some(pane) = self.panes.get_mut(&old_pane) {
            pane.tabs.retain(|id| id != tab_id);
            if pane.active_tab.as_deref() == Some(tab_id) {
                pane.active_tab = pane.tabs.last().cloned();
            }
        }
        if let Some(pane) = self.panes.get_mut(pane_id) {
            let to = index.min(pane.tabs.len());
            pane.tabs.insert(to, tab_id.to_string());
            pane.active_tab = Some(tab_id.to_string());
        }
        if let Some(session) = self.sessions.get_mut(tab_id) {
            session.pane_id = pane_id.to_string();
        }
        self.active_pane = pane_id.to_string();
        self.focus_kind = FocusKind::Terminal;
        self.settle_pane(&old_pane, cx);
        self.on_active_session_changed(cx);
        self.refresh_terminal_sizes(cx);
        cx.notify();
    }

    /// Moves a tab into a new pane split off `target_pane` on `side`.
    pub fn split_pane_with_tab(
        &mut self,
        target_pane: &str,
        side: SplitSide,
        tab_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.sessions.get(tab_id) else {
            return;
        };
        if !self.panes.contains_key(target_pane) {
            return;
        }
        let old_pane = session.pane_id.clone();
        if old_pane == target_pane {
            if let Some(pane) = self.panes.get(target_pane) {
                if pane.tabs.len() == 1 && pane.tabs.first().map(String::as_str) == Some(tab_id) {
                    return;
                }
            }
        }
        let new_pane = self.new_pane();
        self.layout = self
            .layout
            .clone()
            .split_pane(target_pane, side, &new_pane);
        if let Some(pane) = self.panes.get_mut(&old_pane) {
            pane.tabs.retain(|id| id != tab_id);
            if pane.active_tab.as_deref() == Some(tab_id) {
                pane.active_tab = pane.tabs.last().cloned();
            }
        }
        if let Some(pane) = self.panes.get_mut(&new_pane) {
            pane.tabs.push(tab_id.to_string());
            pane.active_tab = Some(tab_id.to_string());
        }
        if let Some(session) = self.sessions.get_mut(tab_id) {
            session.pane_id = new_pane.clone();
        }
        self.active_pane = new_pane;
        self.focus_kind = FocusKind::Terminal;
        self.settle_pane(&old_pane, cx);
        self.on_active_session_changed(cx);
        self.refresh_terminal_sizes(cx);
        cx.notify();
    }

    /// Settles a pane after a tab left it: shows its last remaining tab,
    /// or folds the empty pane away and hands focus to the pane before it.
    fn settle_pane(&mut self, pane_id: &str, cx: &mut Context<Self>) {
        let Some(pane) = self.panes.get(pane_id) else {
            return;
        };
        let remaining = pane.tabs.clone();
        if !remaining.is_empty() {
            let active_ok = pane
                .active_tab
                .as_ref()
                .is_some_and(|id| remaining.iter().any(|tab| tab == id));
            if !active_ok {
                let next = remaining.last().cloned();
                if let Some(pane) = self.panes.get_mut(pane_id) {
                    pane.active_tab = next;
                }
            }
            return;
        }
        let before_ids = self.layout.pane_ids();
        if before_ids.len() <= 1 {
            if let Some(pane) = self.panes.get_mut(pane_id) {
                pane.active_tab = None;
            }
            return;
        }
        let index = before_ids.iter().position(|id| id == pane_id).unwrap_or(0);
        let len = before_ids.len();
        let previous = before_ids
            .get((index + len - 1) % len)
            .cloned();
        if let Some(tree) = self.layout.clone().remove_pane(pane_id) {
            self.layout = tree;
        }
        self.panes.remove(pane_id);
        if self.active_pane == pane_id {
            if let Some(next) = previous
                .filter(|id| self.panes.contains_key(id))
                .or_else(|| self.layout.pane_ids().first().cloned())
            {
                self.active_pane = next;
            }
        }
        if !self.panes.contains_key(&self.active_pane) {
            if let Some(next) = self.layout.pane_ids().first().cloned() {
                self.active_pane = next;
            }
        }
        self.on_active_session_changed(cx);
        self.refresh_terminal_sizes(cx);
    }

    pub fn cycle_pane(&mut self, forward: bool) {
        let ids = self.layout.pane_ids();
        if ids.is_empty() {
            return;
        }
        let current = ids
            .iter()
            .position(|id| id == &self.active_pane)
            .unwrap_or(0);
        let next = if forward {
            (current + 1) % ids.len()
        } else {
            (current + ids.len() - 1) % ids.len()
        };
        self.active_pane = ids[next].clone();
    }

    pub fn cycle_tab(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(pane) = self.panes.get(&self.active_pane) else {
            return;
        };
        if pane.tabs.is_empty() {
            return;
        }
        let current = pane
            .active_tab
            .as_ref()
            .and_then(|id| pane.tabs.iter().position(|t| t == id))
            .unwrap_or(0);
        let next = if forward {
            (current + 1) % pane.tabs.len()
        } else {
            (current + pane.tabs.len() - 1) % pane.tabs.len()
        };
        let id = pane.tabs[next].clone();
        self.activate_tab(&id, cx);
    }

    pub fn select_tab_number(&mut self, number: usize, cx: &mut Context<Self>) {
        let idx = number.saturating_sub(1);
        let ids: Vec<String> = self
            .sessions
            .keys()
            .cloned()
            .collect();
        if let Some(id) = ids.get(idx) {
            let id = id.clone();
            self.activate_tab(&id, cx);
        }
    }

    // --- window size / terminal grid ----------------------------------------

    pub fn update_window_size(&mut self, window: &Window, cx: &mut Context<Self>) {
        let size = window.viewport_size();
        let next = (f32::from(size.width), f32::from(size.height));
        if (next.0 - self.window_size.0).abs() > 1.0 || (next.1 - self.window_size.1).abs() > 1.0
        {
            self.window_size = next;
            self.refresh_terminal_sizes(cx);
        }
    }

    pub fn terminal_grid_for_pane(&self, pane_id: &str) -> (u16, u16) {
        self.terminal_grid(pane_id)
    }

    /// Panels shown in a dock, honoring visibility and the rule that FTP/SFTP
    /// sessions hide the Filer because they bring their own file workspace.
    pub fn dock_panels(&self, dock: DockSlot) -> Vec<PanelName> {
        let file_mode = self.active_is_file_session();
        self.settings
            .panel_docks
            .list(dock)
            .iter()
            .copied()
            .filter(|panel| {
                self.settings.panel_visible(*panel)
                    && !(*panel == PanelName::Filer && file_mode)
            })
            .collect()
    }

    pub fn sender_compact(&self) -> bool {
        let bottom = self.dock_panels(DockSlot::Bottom);
        bottom.len() == 1
            && bottom[0] == PanelName::Sender
            && self.settings.sender_collapsed
    }

    pub fn bottom_dock_height(&self) -> f32 {
        if self.sender_compact() {
            SENDER_COMPACT_H
        } else if self.settings.show_sender_panel {
            self.settings
                .bottom_height
                .clamp(BOTTOM_MIN_SENDER, BOTTOM_MAX)
        } else {
            self.settings.bottom_height.clamp(BOTTOM_MIN, BOTTOM_MAX)
        }
    }

    /// Pixel size of the app body below the menu bar.
    pub fn app_body_pixels(&self) -> (f32, f32) {
        let (w, h) = self.window_size;
        (w.max(1.0), (h - MENU_H).max(1.0))
    }

    /// Pixel size available to the workspace after side/bottom docks and
    /// their splitters are removed.
    pub fn workspace_pixels(&self) -> (f32, f32) {
        let (w, h) = self.app_body_pixels();
        let left = if !self.dock_panels(DockSlot::Left).is_empty() {
            self.settings
                .sidebar_width
                .clamp(SIDEBAR_MIN, SIDEBAR_MAX)
                + 5.0
        } else {
            0.0
        };
        let right = if !self.dock_panels(DockSlot::Right).is_empty() {
            self.settings
                .sidebar_width
                .clamp(SIDEBAR_MIN, SIDEBAR_MAX)
                + 5.0
        } else {
            0.0
        };
        let bottom = if !self.dock_panels(DockSlot::Bottom).is_empty() {
            self.bottom_dock_height() + 5.0
        } else {
            0.0
        };
        (
            (w - left - right).max(240.0),
            (h - bottom).max(160.0),
        )
    }

    fn terminal_grid(&self, pane_id: &str) -> (u16, u16) {
        let (avail_w, avail_h) = self.workspace_pixels();
        let rect = self.layout.rects().pane(pane_id);
        let (fx, fy) = rect.map(|r| (r.w, r.h)).unwrap_or((1.0, 1.0));
        let pane_w = (avail_w * fx - 6.0).max(120.0);
        let pane_h = (avail_h * fy - 30.0).max(60.0);
        let cell_w = (self.settings.font_size * 0.60).max(4.0);
        let line_h = (self.settings.font_size * self.settings.line_height).max(8.0);
        let cols = ((pane_w / cell_w).floor() as i32).clamp(10, 500) as u16;
        let rows = ((pane_h / line_h).floor() as i32).clamp(2, 300) as u16;
        (cols, rows)
    }

    pub fn refresh_terminal_sizes(&mut self, cx: &mut Context<Self>) {
        let pane_ids = self.layout.pane_ids();
        let mut updates: Vec<(String, u16, u16)> = Vec::new();
        for pane_id in &pane_ids {
            let (cols, rows) = self.terminal_grid(pane_id);
            for session in self.sessions.values() {
                if &session.pane_id == pane_id && (session.cols != cols || session.rows != rows) {
                    updates.push((session.id.clone(), cols, rows));
                }
            }
        }
        for (id, cols, rows) in updates {
            if let Some(session) = self.sessions.get_mut(&id) {
                session.cols = cols;
                session.rows = rows;
                if let Some(term) = session.term.as_mut() {
                    term.resize(cols, rows);
                }
            }
            let _ = self.service.resize_session(&id, cols, rows);
        }
        cx.notify();
    }

    // --- core events --------------------------------------------------------

    pub fn handle_core_event(&mut self, event: CoreEvent, cx: &mut Context<Self>) {
        match event {
            CoreEvent::Output { id, data } => {
                if let Some(session) = self.sessions.get_mut(&id) {
                    if let Some(term) = session.term.as_mut() {
                        term.process(&data);
                    }
                }
            }
            CoreEvent::State { id, state, message } => {
                if let Some(session) = self.sessions.get_mut(&id) {
                    match state.as_str() {
                        "connected" => {
                            session.state = ConnState::Connected;
                            if message.is_some() {
                                session.message = message;
                            }
                        }
                        "closed" => {
                            session.state = ConnState::Closed;
                            session.message = message.clone();
                            if let Some(term) = session.term.as_mut() {
                                term.process(b"\r\n[session closed] Press Enter to reconnect.\r\n");
                            }
                        }
                        "error" => {
                            session.state = ConnState::Error;
                            session.message = message;
                            if let Some(term) = session.term.as_mut() {
                                if let Some(msg) = &session.message {
                                    term.process(format!("\r\n[error: {msg}]\r\n").as_bytes());
                                }
                            }
                        }
                        _ => {}
                    }
                }
                self.on_active_session_changed(cx);
            }
            CoreEvent::AuthPrompt(prompt) => {
                self.open_auth_dialog(prompt, cx);
            }
            CoreEvent::Progress { transfer, progress } => {
                update_transfer_progress(self, transfer.as_deref(), progress.transferred, progress.total);
            }
        }
        cx.notify();
    }

    // --- keyboard routing ---------------------------------------------------

    pub fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;

        // Escape abandons a panel/divider or tab drag before anything else sees it.
        if key == "escape" && !mods.modified() {
            if self.drag.is_some() {
                self.cancel_drag(cx);
                return;
            }
            if self.tab_drag.is_some() {
                self.cancel_tab_drag(cx);
                return;
            }
        }

        // Shortcut recording in the shortcuts dialog.
        if let Some(Dialog::Shortcuts { recording, .. }) = &self.dialog {
            if recording.is_some() {
                if key == "escape" && !mods.modified() {
                    if let Some(Dialog::Shortcuts { recording, .. }) = self.dialog.as_mut() {
                        *recording = None;
                    }
                } else if let Some(chord) = chord_from_key(key, mods) {
                    self.record_shortcut(chord, cx);
                } else if key == "escape" {
                    if let Some(Dialog::Shortcuts { recording, .. }) = self.dialog.as_mut() {
                        *recording = None;
                    }
                }
                cx.notify();
                return;
            }
        }

        // Dialogs take all keys.
        if self.dialog.is_some() {
            self.handle_dialog_key(event, window, cx);
            cx.notify();
            return;
        }

        // Find overlay.
        if self.find.open && self.focus_kind == FocusKind::Find {
            self.handle_find_key(event, cx);
            cx.notify();
            return;
        }

        // Context menu.
        if self.context_menu.is_some() && key == "escape" {
            self.context_menu = None;
            cx.notify();
            return;
        }

        // Sender text fields.
        if matches!(
            self.focus_kind,
            FocusKind::SenderInput | FocusKind::SenderName | FocusKind::SenderSearch
        ) {
            if key == "escape" && !mods.modified() {
                self.focus_kind = FocusKind::Terminal;
                cx.notify();
                return;
            }
            if self.handle_sender_key(event, cx) {
                cx.notify();
                return;
            }
        }

        // Application shortcuts.
        if let Some(action) = self.settings.shortcuts.match_shortcut(key, &mods) {
            self.perform_app_shortcut(action, window, cx);
            return;
        }

        // Escape closes find or menu or context menu.
        if key == "escape" && !mods.modified() {
            if self.find.open {
                self.close_find(cx);
                return;
            }
            if self.open_menu.is_some() {
                self.open_menu = None;
                self.open_submenu = None;
                cx.notify();
                return;
            }
            if self.context_menu.is_some() {
                self.context_menu = None;
                cx.notify();
                return;
            }
        }

        // Terminal input.
        self.handle_terminal_key(event, cx);
        cx.notify();
    }

    fn handle_find_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        if key == "escape" && !mods.modified() {
            self.close_find(cx);
            return;
        }
        if key == "enter" && !mods.modified() {
            self.apply_find(cx);
            return;
        }
        if key == "backspace" && !mods.modified() {
            self.find.query.backspace();
            self.apply_find(cx);
            return;
        }
        if let Some(ch) = event.keystroke.key_char.as_deref() {
            if !mods.control && !mods.platform && !mods.alt {
                self.find.query.insert(ch);
                self.apply_find(cx);
            }
        }
        cx.notify();
    }

    pub fn apply_find(&mut self, cx: &mut Context<Self>) {
        self.find.applied = self.find.query.value.clone();
        if let Some(session) = self.active_session() {
            self.find.matches = session
                .term
                .as_ref()
                .map(|term| term.match_count(&self.find.applied))
                .unwrap_or(0);
        } else {
            self.find.matches = 0;
        }
        cx.notify();
    }

    pub fn open_find(&mut self, cx: &mut Context<Self>) {
        if self.active_session().is_none() || self.active_is_file_session() {
            return;
        }
        self.find.open = true;
        self.focus_kind = FocusKind::Find;
        cx.notify();
    }

    pub fn close_find(&mut self, cx: &mut Context<Self>) {
        self.find.open = false;
        self.find.applied.clear();
        self.focus_kind = FocusKind::Terminal;
        cx.notify();
    }

    fn handle_terminal_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let state = self.sessions.get(&session_id).map(|s| s.state);
        if state == Some(ConnState::Closed) || state == Some(ConnState::Error) {
            if key == "enter" && !mods.modified() && !event.is_held {
                self.reconnect_session(&session_id, cx);
            }
            return;
        }
        if state != Some(ConnState::Connected) {
            return;
        }
        let Some(session) = self.sessions.get_mut(&session_id) else {
            return;
        };
        if session.is_file_session() {
            return;
        }
        let Some(term) = session.term.as_ref() else {
            return;
        };
        let app_cursor = term.screen().application_cursor();
        let backspace_control_h = session
            .profile
            .backspace
            .as_deref()
            .unwrap_or(self.settings.default_backspace.as_str())
            == "controlH";
        let text = terminal_key_bytes(key, mods, app_cursor, backspace_control_h, event.keystroke.key_char.as_deref());
        if let Some(text) = text {
            if let Some(term) = session.term.as_mut() {
                term.scroll_to_bottom();
            }
            let _ = self.service.write_session(&session_id, &text);
        }
    }

    // --- shortcuts / menu actions -------------------------------------------

    pub fn perform_app_shortcut(
        &mut self,
        action: crate::shortcuts::AppShortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::shortcuts::AppShortcut as S;
        match action {
            S::NewSession => self.request_new_session(cx),
            S::CloseSession => {
                if let Some(id) = self.active_session_id() {
                    self.request_close_session(&id, cx);
                }
            }
            S::Find => self.open_find(cx),
            S::FindNext => self.apply_find(cx),
            S::Clear => self.clear_active_terminal(cx),
            S::RevealCwd => self.reveal_cwd(cx),
            S::PrevTab => self.cycle_tab(false, cx),
            S::NextTab => self.cycle_tab(true, cx),
            S::SplitRight => self.split_active(SplitDir::Row, cx),
            S::SplitDown => self.split_active(SplitDir::Column, cx),
            S::PrevPane => self.cycle_pane(false),
            S::NextPane => self.cycle_pane(true),
            S::Copy => self.copy_selection(cx),
            S::Paste => self.paste_clipboard(cx),
            S::SelectAll => self.select_all(cx),
            S::PanelSessions => self.toggle_panel(SidePanel::Sessions, cx),
            S::PanelFiler => self.toggle_panel(SidePanel::Filer, cx),
            S::PanelSender => self.toggle_panel(SidePanel::Sender, cx),
            S::Tab(n) => self.select_tab_number(n, cx),
        }
        let _ = window;
        cx.notify();
    }

    pub fn perform_menu_action(
        &mut self,
        action: MenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_menu = None;
        self.open_submenu = None;
        match action {
            MenuAction::NewSession => self.request_new_session(cx),
            MenuAction::QuickLocal => self.open_quick_local_shell(cx),
            MenuAction::ImportSshConfig => self.open_input_dialog_ssh_config(cx),
            MenuAction::ExportSessions => self.open_input_export(ExportKind::Sessions, cx),
            MenuAction::ImportSessions => self.open_input_export(ExportKind::ImportSessions, cx),
            MenuAction::ExportSettings => self.open_input_export(ExportKind::Settings, cx),
            MenuAction::ImportSettings => self.open_input_export(ExportKind::ImportSettings, cx),
            MenuAction::Settings => self.open_settings_dialog(cx),
            MenuAction::Shortcuts => self.open_shortcuts_dialog(cx),
            MenuAction::Quit => self.request_quit(cx),
            MenuAction::Copy => self.copy_selection(cx),
            MenuAction::Paste => self.paste_clipboard(cx),
            MenuAction::SelectAll => self.select_all(cx),
            MenuAction::ToggleCopyOnSelect => {
                self.settings.copy_on_select = !self.settings.copy_on_select;
                let _ = self.settings.save();
            }
            MenuAction::TogglePasteWarning => {
                self.settings.paste_warning = !self.settings.paste_warning;
                let _ = self.settings.save();
            }
            MenuAction::ProgramClipboard(mode) => {
                self.settings.program_clipboard = mode.to_string();
                let _ = self.settings.save();
            }
            MenuAction::ToggleSuggestions => {
                self.settings.suggestions_enabled = !self.settings.suggestions_enabled;
                let _ = self.settings.save();
            }
            MenuAction::ClearBuffer => self.clear_active_terminal(cx),
            MenuAction::ClearHistory => {
                self.dialog = Some(Dialog::ConfirmClearHistory);
                self.focus_kind = FocusKind::Dialog;
            }
            MenuAction::Find => self.open_find(cx),
            MenuAction::FindNext => self.apply_find(cx),
            MenuAction::ToggleSessionsPanel => self.toggle_panel(SidePanel::Sessions, cx),
            MenuAction::ToggleFilerPanel => self.toggle_panel(SidePanel::Filer, cx),
            MenuAction::ToggleSenderPanel => self.toggle_panel(SidePanel::Sender, cx),
            MenuAction::SplitRight => self.split_active(SplitDir::Row, cx),
            MenuAction::SplitDown => self.split_active(SplitDir::Column, cx),
            MenuAction::RevealCwd => self.reveal_cwd(cx),
            MenuAction::Theme(mode) => self.set_theme(mode),
            MenuAction::Language(lang) => {
                self.settings.ui_language = lang.to_string();
                let _ = self.settings.save();
            }
            MenuAction::ToggleQuitConfirm => {
                self.settings.quit_confirm = !self.settings.quit_confirm;
                let _ = self.settings.save();
            }
            MenuAction::RightClick(mode) => {
                self.settings.right_click = mode.to_string();
                let _ = self.settings.save();
            }
            MenuAction::Gutter(mode) => {
                match mode {
                    GutterMode::Both => {
                        self.settings.show_timestamps = true;
                        self.settings.show_line_numbers = true;
                    }
                    GutterMode::Line => {
                        self.settings.show_timestamps = false;
                        self.settings.show_line_numbers = true;
                    }
                    GutterMode::Time => {
                        self.settings.show_timestamps = true;
                        self.settings.show_line_numbers = false;
                    }
                    GutterMode::Off => {
                        self.settings.show_timestamps = false;
                        self.settings.show_line_numbers = false;
                    }
                }
                let _ = self.settings.save();
            }
            MenuAction::About => {
                self.dialog = Some(Dialog::About);
                self.focus_kind = FocusKind::Dialog;
            }
            MenuAction::Reconnect => {
                if let Some(id) = self.active_session_id() {
                    self.reconnect_session(&id, cx);
                }
            }
            MenuAction::Disconnect => {
                if let Some(id) = self.active_session_id() {
                    self.disconnect_session(&id, cx);
                }
            }
            MenuAction::CloseSession => {
                if let Some(id) = self.active_session_id() {
                    self.request_close_session(&id, cx);
                }
            }
            MenuAction::PrevTab => self.cycle_tab(false, cx),
            MenuAction::NextTab => self.cycle_tab(true, cx),
            MenuAction::PrevPane => self.cycle_pane(false),
            MenuAction::NextPane => self.cycle_pane(true),
            MenuAction::ResetPanelLayout => {
                self.reset_panel_layout(cx);
            }
            MenuAction::MovePanel(panel, dock) => {
                self.move_panel_to_dock(panel, dock, None, cx);
            }
            MenuAction::XmodemSend(_) | MenuAction::XmodemReceive | MenuAction::CancelTransfer => {
                self.toast(
                    "XMODEM/ZMODEM file transfers are not implemented in this GPUI build yet",
                );
            }
            MenuAction::Tutorial => {
                const TUTORIAL_URL: &str =
                    "https://miskin-lee.github.io/EdgeTerm/tutorial.html";
                if let Err(error) = self.service.open_local_path(TUTORIAL_URL) {
                    self.toast(format!("Cannot open tutorial: {error}"));
                }
            }
            MenuAction::CheckUpdates => {
                self.dialog = Some(Dialog::Message {
                    title: "Check for Updates".into(),
                    body: "Automatic updates are not available in this GPUI build.".into(),
                });
                self.focus_kind = FocusKind::Dialog;
            }
            MenuAction::RestoreDefaultSettings => self.request_reset_settings(cx),
        }
        let _ = window;
        cx.notify();
    }

    pub fn set_theme(&mut self, mode: ThemeMode) {
        self.settings.theme = mode;
        let _ = self.settings.save();
        let _ = self.service.save_startup_theme(core_theme(mode));
        self.refresh_terminal_sizes_dummy();
    }

    fn refresh_terminal_sizes_dummy(&mut self) {}

    pub fn reset_panel_layout(&mut self, cx: &mut Context<Self>) {
        // React's resetPanelLayout restores the dock placement only; panel
        // visibility and the persisted widths stay as the user left them.
        self.settings.panel_docks = PanelDocks::default();
        let _ = self.settings.save();
        self.refresh_terminal_sizes(cx);
    }

    pub fn move_panel_to_dock(
        &mut self,
        panel: PanelName,
        dock: DockSlot,
        before: Option<PanelName>,
        cx: &mut Context<Self>,
    ) {
        self.settings.panel_docks.move_panel(panel, dock, before);
        // Moving a hidden panel makes it visible, matching React's movePanel.
        if !self.settings.panel_visible(panel) {
            self.settings.set_panel_visible(panel, true);
        }
        let _ = self.settings.save();
        self.refresh_terminal_sizes(cx);
        cx.notify();
    }

    pub fn toggle_panel(&mut self, panel: SidePanel, cx: &mut Context<Self>) {
        let panel_name = panel.panel_name();
        let next = !self.settings.panel_visible(panel_name);
        self.settings.set_panel_visible(panel_name, next);
        let _ = self.settings.save();
        self.refresh_terminal_sizes(cx);
        cx.notify();
    }

    pub fn request_quit(&mut self, cx: &mut Context<Self>) {
        let active = self
            .sessions
            .values()
            .any(|s| matches!(s.state, ConnState::Connecting | ConnState::Connected));
        if self.settings.quit_confirm && active {
            self.dialog = Some(Dialog::ConfirmQuit);
            self.focus_kind = FocusKind::Dialog;
            cx.notify();
        } else {
            self.quit_now(cx);
        }
    }

    pub fn quit_now(&mut self, cx: &mut Context<Self>) {
        for id in self.sessions.keys() {
            let _ = self.service.close_session(id, false);
        }
        cx.quit();
    }

    // --- terminal actions ---------------------------------------------------

    pub fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.active_session() else {
            return;
        };
        let text = session
            .term
            .as_ref()
            .map(|term| term.selection_text(session.selection))
            .unwrap_or_default();
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.active_session_mut() {
            if let Some(term) = session.term.as_ref() {
                let (rows, cols) = (term.rows, term.cols);
                session.selection = Some(((0, 0), (rows.saturating_sub(1), cols.saturating_sub(1))));
            }
        }
        cx.notify();
    }

    pub fn clear_active_terminal(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.active_session_mut() {
            if let Some(term) = session.term.as_mut() {
                term.clear();
                session.selection = None;
            }
        }
        let _ = self.find.matches;
        if self.find.open {
            self.apply_find(cx);
        }
        cx.notify();
    }

    pub fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        if self.active_is_file_session() {
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        self.paste_text(session_id, text, false, cx);
    }

    pub fn paste_text(
        &mut self,
        session_id: String,
        text: String,
        bypass_warning: bool,
        cx: &mut Context<Self>,
    ) {
        let dangerous = has_unsafe_controls(&text);
        let warn_normal = self.settings.paste_warning && (multiline(&text) || text.chars().count() > 2048);
        if !bypass_warning && (dangerous || warn_normal) {
            self.dialog = Some(Dialog::PasteWarning {
                session_id,
                text,
            });
            self.focus_kind = FocusKind::Dialog;
            cx.notify();
            return;
        }
        let Some(session) = self.sessions.get_mut(&session_id) else {
            return;
        };
        if session.state != ConnState::Connected {
            return;
        }
        let bracketed = session
            .term
            .as_ref()
            .map(|t| t.screen().bracketed_paste())
            .unwrap_or(false);
        let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
        let payload = if bracketed {
            format!("\x1b[200~{normalized}\x1b[201~")
        } else {
            normalized
        };
        if let Some(term) = session.term.as_mut() {
            term.scroll_to_bottom();
        }
        let _ = self.service.write_session(&session_id, &payload);
        self.focus_kind = FocusKind::Terminal;
        cx.notify();
    }

    pub fn reveal_cwd(&mut self, cx: &mut Context<Self>) {
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        let Some(session) = self.sessions.get(&session_id) else {
            return;
        };
        if session.state != ConnState::Connected {
            return;
        }
        let remote_capable = session.profile.kind == SessionKind::Ssh && session.supports_remote_files();
        let service = self.service.clone();
        let sid = session_id.clone();
        let handle = runtime().spawn(async move { service.session_cwd(&sid).await });
        cx.spawn(async move |this, cx| {
            let result = handle.await;
            let _ = this.update(cx, |app, cx| {
                match result {
                    Ok(Ok(path)) => {
                        if let Some(session) = app.sessions.get_mut(&session_id) {
                            session.last_cwd = Some(path.clone());
                        }
                        app.settings.show_filer_panel = true;
                        let _ = app.settings.save();
                        if remote_capable {
                            app.filer.show_local = false;
                            app.filer.remote_session = Some(session_id.clone());
                            app.load_remote_browser(
                                SideRef::FilerRemote,
                                Some(path),
                                cx,
                            );
                        } else {
                            app.filer.show_local = true;
                            app.load_local_browser(SideRef::FilerLocal, path, cx);
                        }
                        app.refresh_terminal_sizes(cx);
                    }
                    Ok(Err(err)) => app.toast(format!("Cannot find working directory: {err}")),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_terminal_context_menu(
        &mut self,
        session_id: String,
        x: f32,
        y: f32,
        cx: &mut Context<Self>,
    ) {
        let has_selection = self
            .sessions
            .get(&session_id)
            .and_then(|s| s.selection)
            .is_some();
        let labels = (
            self.tr("Copy").to_string(),
            self.tr("Paste").to_string(),
            self.tr("Select All").to_string(),
            self.tr("Clear Buffer").to_string(),
            self.tr("Reveal Working Directory").to_string(),
            self.tr("Close Session").to_string(),
            self.tr("Split Right").to_string(),
            self.tr("Split Down").to_string(),
        );
        let copy_key = self.settings.shortcuts.label("copy");
        let paste_key = self.settings.shortcuts.label("paste");
        self.activate_tab(&session_id, cx);
        self.context_menu = Some(ContextMenu {
            x,
            y,
            items: vec![
                ContextItem {
                    label: labels.0,
                    shortcut: Some(copy_key),
                    disabled: !has_selection,
                    action: ContextAction::Copy,
                
                    separator: false,
                    checked: None,
                    mark: None,
                },
                ContextItem {
                    label: labels.1,
                    shortcut: Some(paste_key),
                    disabled: false,
                    action: ContextAction::Paste,
                
                    separator: false,
                    checked: None,
                    mark: None,
                },
                ContextItem {
                    label: labels.2,
                    shortcut: Some(self.settings.shortcuts.label("selectAll")),
                    disabled: false,
                    action: ContextAction::SelectAll,
                
                    separator: false,
                    checked: None,
                    mark: None,
                },
                ContextItem {
                    label: labels.3,
                    shortcut: Some(self.settings.shortcuts.label("clear")),
                    disabled: false,
                    action: ContextAction::ClearBuffer,
                
                    separator: false,
                    checked: None,
                    mark: None,
                },
                ContextItem {
                    label: labels.4,
                    shortcut: Some(self.settings.shortcuts.label("revealCwd")),
                    disabled: false,
                    action: ContextAction::RevealCwd,
                
                    separator: false,
                    checked: None,
                    mark: None,
                },
                ContextItem {
                    label: labels.5,
                    shortcut: Some(self.settings.shortcuts.label("closeSession")),
                    disabled: false,
                    action: ContextAction::CloseSession,
                
                    separator: false,
                    checked: None,
                    mark: None,
                },
                ContextItem {
                    label: labels.6,
                    shortcut: Some(self.settings.shortcuts.label("splitRight")),
                    disabled: false,
                    action: ContextAction::SplitRight,
                
                    separator: false,
                    checked: None,
                    mark: None,
                },
                ContextItem {
                    label: labels.7,
                    shortcut: Some(self.settings.shortcuts.label("splitDown")),
                    disabled: false,
                    action: ContextAction::SplitDown,
                
                    separator: false,
                    checked: None,
                    mark: None,
                },
            ],
        });
        cx.notify();
    }

    pub fn perform_context_action(&mut self, action: ContextAction, cx: &mut Context<Self>) {
        self.context_menu = None;
        match action {
            ContextAction::Copy => self.copy_selection(cx),
            ContextAction::Paste => self.paste_clipboard(cx),
            ContextAction::SelectAll => self.select_all(cx),
            ContextAction::ClearBuffer => self.clear_active_terminal(cx),
            ContextAction::RevealCwd => self.reveal_cwd(cx),
            ContextAction::CloseSession => {
                if let Some(id) = self.active_session_id() {
                    self.request_close_session(&id, cx);
                }
            }
            ContextAction::CloseTabs(ids) => self.request_close_tabs(&ids, cx),
            ContextAction::SaveSessionTab(id) => self.open_save_tab_dialog(&id, cx),
            ContextAction::SplitRight => self.split_active(SplitDir::Row, cx),
            ContextAction::SplitDown => self.split_active(SplitDir::Column, cx),
            ContextAction::DuplicateTab => self.duplicate_active_tab(cx),
            ContextAction::SenderSend(id) => {
                self.send_saved_command(&id, cx);
            }
            ContextAction::SenderEdit(id) => {
                self.edit_saved_command(&id, cx);
            }
            ContextAction::SenderDelete(id) => {
                self.delete_saved_command(&id, cx);
            }
            ContextAction::SenderColor(id, color) => {
                self.set_saved_command_color(&id, color, cx);
            }
            ContextAction::SenderEnding(id, ending) => {
                self.set_saved_command_ending(&id, ending, cx);
            }
            ContextAction::ProfileConnect(id) => self.open_profile_by_id(&id, cx),
            ContextAction::ProfileEdit(id) => self.edit_profile(&id, cx),
            ContextAction::ProfileDuplicate(id) => self.duplicate_profile(&id, cx),
            ContextAction::ProfileDelete(id) => self.request_delete_profile(&id, cx),
            ContextAction::GroupEdit(id) => {
                if let Some(group) = self.groups.iter().find(|g| g.id == id).cloned() {
                    self.open_group_name_dialog(
                        group.kind,
                        group.parent_id.clone(),
                        Some(group.id.clone()),
                        Some(group.name.clone()),
                        cx,
                    );
                }
            }
            ContextAction::GroupDelete(id) => self.request_delete_group(&id, cx),
            ContextAction::GroupNewProfile(id) => {
                if let Some(group) = self.groups.iter().find(|g| g.id == id).cloned() {
                    self.open_session_dialog(None, group.kind, Some(group.id), cx);
                }
            }
            ContextAction::GroupNewSubgroup(id) => {
                if let Some(group) = self.groups.iter().find(|g| g.id == id).cloned() {
                    self.open_group_name_dialog(group.kind, Some(group.id), None, None, cx);
                }
            }
            ContextAction::FileOpen(side, item) => self.activate_file_entry(side, item, cx),
            ContextAction::FileRename(side) => self.rename_entry_prompt(side, cx),
            ContextAction::FileDelete(side) => self.delete_entry_prompt(side, cx),
            ContextAction::FileMkdir(side) => self.create_folder_prompt(side, cx),
            ContextAction::FileNewFile(side) => self.create_file_prompt(side, cx),
            ContextAction::FileRefresh(side) => self.refresh_side(side, cx),
            ContextAction::FileUp(side) => self.navigate_side_up(side, cx),
            ContextAction::FileHome(side) => self.navigate_side_home(side, cx),
            ContextAction::FilePathPrompt(side) => self.open_side_path_prompt(side, cx),
            ContextAction::FileUpload(side) => self.open_upload_prompt(side, cx),
            ContextAction::FileDownload(side) => self.download_selected(side, cx),
            ContextAction::FileToggleSort(side) => self.cycle_sort(side, cx),
            ContextAction::PanelDock(panel, dock) => {
                self.move_panel_to_dock(panel, dock, None, cx);
            }
            ContextAction::PanelHide(panel) => {
                self.settings.set_panel_visible(panel, false);
                let _ = self.settings.save();
                self.refresh_terminal_sizes(cx);
            }
            ContextAction::SenderToggleCompact => self.toggle_sender_compact(cx),
        }
        cx.notify();
    }

    // --- mouse helpers for terminal -----------------------------------------

    pub fn session_cell_at(&self, session_id: &str, x: f32, y: f32) -> Option<(u16, u16)> {
        let bounds = *self.terminal_bounds.lock().get(session_id)?;
        let session = self.sessions.get(session_id)?;
        let cell_w = (self.settings.font_size * 0.60).max(4.0);
        let line_h = (self.settings.font_size * self.settings.line_height).max(8.0);
        let left = f32::from(bounds.left());
        let top = f32::from(bounds.top());
        let col = ((x - left) / cell_w).floor();
        let row = ((y - top) / line_h).floor();
        if col < 0.0 || row < 0.0 {
            return None;
        }
        let col = (col as u16).min(session.cols.saturating_sub(1));
        let row = (row as u16).min(session.rows.saturating_sub(1));
        Some((row, col))
    }

    pub fn terminal_mouse_down(
        &mut self,
        session_id: &str,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        self.activate_tab(session_id, cx);
        if event.button == MouseButton::Left {
            if let Some(cell) = self.session_cell_at(session_id, f32::from(event.position.x), f32::from(event.position.y)) {
                if let Some(session) = self.sessions.get_mut(session_id) {
                    session.selection = Some((cell, cell));
                    session.drag_anchor = Some(cell);
                }
                self.selecting = Some(session_id.to_string());
            }
        } else if event.button == MouseButton::Right {
            if self.settings.right_click == "copyPaste" {
                let copy_on_select = self.settings.copy_on_select;
                let has_selection = self
                    .sessions
                    .get(session_id)
                    .and_then(|s| s.selection)
                    .is_some();
                if !copy_on_select && has_selection {
                    self.copy_selection(cx);
                } else if has_selection && copy_on_select {
                    self.paste_clipboard(cx);
                } else {
                    self.paste_clipboard(cx);
                }
            } else {
                self.open_terminal_context_menu(
                    session_id.to_string(),
                    f32::from(event.position.x),
                    f32::from(event.position.y),
                    cx,
                );
            }
        }
        cx.notify();
    }

    pub fn terminal_mouse_move(&mut self, session_id: &str, x: f32, y: f32, cx: &mut Context<Self>) {
        if self.selecting.as_deref() != Some(session_id) {
            return;
        }
        let Some(cell) = self.session_cell_at(session_id, x, y) else {
            return;
        };
        if let Some(session) = self.sessions.get_mut(session_id) {
            let Some(anchor) = session.drag_anchor else {
                return;
            };
            session.selection = Some((anchor, cell));
        }
        cx.notify();
    }

    pub fn terminal_mouse_up(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.selecting.as_deref() != Some(session_id) {
            return;
        }
        self.selecting = None;
        if let Some(session) = self.sessions.get_mut(session_id) {
            session.drag_anchor = None;
        }
        if self.settings.copy_on_select {
            self.activate_tab(session_id, cx);
            self.copy_selection(cx);
        }
        cx.notify();
    }

    pub fn terminal_scrolled(&mut self, session_id: &str, delta_lines: i32, cx: &mut Context<Self>) {
        if let Some(session) = self.sessions.get_mut(session_id) {
            if let Some(term) = session.term.as_mut() {
                term.scroll(delta_lines);
            }
        }
        cx.notify();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidePanel {
    Sessions,
    Filer,
    Sender,
}

impl SidePanel {
    pub fn panel_name(self) -> PanelName {
        match self {
            SidePanel::Sessions => PanelName::Sessions,
            SidePanel::Filer => PanelName::Filer,
            SidePanel::Sender => PanelName::Sender,
        }
    }
}

#[derive(Clone, Copy)]
pub enum ExportKind {
    Sessions,
    ImportSessions,
    Settings,
    ImportSettings,
}

pub fn core_theme(mode: ThemeMode) -> CoreTheme {
    match mode {
        ThemeMode::Dark => CoreTheme::Dark,
        ThemeMode::Light => CoreTheme::Light,
        ThemeMode::SerialxDark => CoreTheme::SerialxDark,
        ThemeMode::SerialxLight => CoreTheme::SerialxLight,
    }
}

pub fn default_profile(kind: SessionKind, group_id: Option<String>) -> SessionProfile {
    let mut profile = SessionProfile {
        id: String::new(),
        name: String::new(),
        kind,
        color: None,
        group_id,
        encoding: None,
        locale: None,
        backspace: None,
        record: false,
        record_dir: None,
        confirm_close: None,
        shell: None,
        cwd: None,
        host: None,
        port: None,
        username: None,
        auth: None,
        password: None,
        private_key_path: None,
        passphrase: None,
        jump_profile_id: None,
        legacy_compat: false,
        auto_sftp: None,
        legacy_algorithms: false,
        lenient_key_encoding: false,
        port_name: None,
        baud_rate: None,
        data_bits: None,
        stop_bits: None,
        parity: None,
        flow_control: None,
    };
    match kind {
        SessionKind::Local => {
            profile.name = "Local Shell".into();
        }
        SessionKind::Ssh => {
            profile.name = "SSH".into();
            profile.port = Some(22);
            profile.auth = Some(AuthKind::Password);
        }
        SessionKind::Sftp => {
            profile.name = "SFTP".into();
            profile.port = Some(22);
            profile.auth = Some(AuthKind::Password);
        }
        SessionKind::Ftp => {
            profile.name = "FTP".into();
            profile.port = Some(21);
        }
        SessionKind::Telnet => {
            profile.name = "Telnet".into();
            profile.port = Some(23);
        }
        SessionKind::Serial => {
            profile.name = "Serial".into();
            profile.baud_rate = Some(115200);
            profile.data_bits = Some(8);
            profile.stop_bits = Some(1);
            profile.parity = Some("none".into());
            profile.flow_control = Some("none".into());
        }
    }
    profile
}

pub fn kind_label(kind: SessionKind) -> &'static str {
    match kind {
        SessionKind::Local => "Local Shell",
        SessionKind::Ssh => "SSH",
        SessionKind::Sftp => "SFTP",
        SessionKind::Ftp => "FTP",
        SessionKind::Telnet => "Telnet",
        SessionKind::Serial => "Serial",
    }
}

pub fn kind_key(kind: SessionKind) -> &'static str {
    match kind {
        SessionKind::Local => "local",
        SessionKind::Ssh => "ssh",
        SessionKind::Sftp => "sftp",
        SessionKind::Ftp => "ftp",
        SessionKind::Telnet => "telnet",
        SessionKind::Serial => "serial",
    }
}

pub fn join_path(base: &str, name: &str) -> String {
    Path::new(base).join(name).to_string_lossy().into_owned()
}

pub fn join_remote(base: &str, name: &str) -> String {
    if base.ends_with('/') {
        format!("{base}{name}")
    } else {
        format!("{base}/{name}")
    }
}

pub fn remote_parent(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".into();
    }
    match trimmed.rsplit_once('/') {
        Some(("", _)) => "/".into(),
        Some((parent, _)) if parent.is_empty() => "/".into(),
        Some((parent, _)) => parent.to_string(),
        None => "/".into(),
    }
}

pub fn local_parent(path: &str) -> String {
    Path::new(path)
        .parent()
        .map(|p| {
            let s = p.to_string_lossy().into_owned();
            if s.is_empty() {
                "/".into()
            } else {
                s
            }
        })
        .unwrap_or_else(|| "/".into())
}

pub(crate) fn chord_from_key(key: &str, mods: gpui::Modifiers) -> Option<KeyChord> {
    // Validation (real modifier, reserved chords, tab digits) lives in
    // `shortcuts::chord_problem`, so the recorder can show a reasoned error
    // instead of silently ignoring the key.
    let code = code_from_key(key)?;
    Some(KeyChord {
        ctrl: mods.control,
        alt: mods.alt,
        shift: mods.shift,
        meta: mods.platform,
        code,
    })
}

fn has_unsafe_controls(text: &str) -> bool {
    text.chars().any(|c| {
        let code = c as u32;
        (code < 0x20 && !matches!(c, '\n' | '\r' | '\t')) || (0x7f..0xa0).contains(&code)
    })
}

fn multiline(text: &str) -> bool {
    let trimmed = text.strip_suffix('\n').unwrap_or(text);
    trimmed.contains('\n')
}

fn update_transfer_progress(
    app: &mut EdgeTermApp,
    transfer: Option<&str>,
    transferred: u64,
    total: u64,
) {
    let key = transfer.unwrap_or("_");
    if let Some(entry) = app.transfers.get_mut(key) {
        entry.transferred = transferred;
        entry.total = total;
    }
}

pub fn terminal_key_bytes(
    key: &str,
    mods: gpui::Modifiers,
    app_cursor: bool,
    backspace_control_h: bool,
    key_char: Option<&str>,
) -> Option<String> {
    let ctrl = mods.control;
    let alt = mods.alt;
    let shift = mods.shift;
    let platform = mods.platform;

    // Alt+arrow readline / modifier sequences.
    if alt && !ctrl && !platform && !shift {
        let seq = match key {
            "left" => Some(if cfg!(target_os = "macos") {
                "\x1bb"
            } else {
                "\x1b[1;5D"
            }),
            "right" => Some(if cfg!(target_os = "macos") {
                "\x1bf"
            } else {
                "\x1b[1;5C"
            }),
            "up" => Some("\x1b[1;5A"),
            "down" => Some("\x1b[1;5B"),
            _ => None,
        };
        if let Some(seq) = seq {
            return Some(seq.to_string());
        }
    }

    let base = match key {
        "enter" | "return" => "\r".to_string(),
        "tab" if shift => "\x1b[Z".to_string(),
        "tab" => "\t".to_string(),
        "backspace" => {
            let single_ctrl = ctrl && !alt && !platform && !shift;
            let code = if single_ctrl {
                if backspace_control_h { "\x7f" } else { "\x08" }
            } else if backspace_control_h {
                "\x08"
            } else {
                "\x7f"
            };
            code.to_string()
        }
        "escape" => "\x1b".to_string(),
        "up" => if app_cursor { "\x1bOA".to_string() } else { "\x1b[A".to_string() },
        "down" => if app_cursor { "\x1bOB".to_string() } else { "\x1b[B".to_string() },
        "right" => if app_cursor { "\x1bOC".to_string() } else { "\x1b[C".to_string() },
        "left" => if app_cursor { "\x1bOD".to_string() } else { "\x1b[D".to_string() },
        "home" => "\x1b[H".to_string(),
        "end" => "\x1b[F".to_string(),
        "insert" => "\x1b[2~".to_string(),
        "delete" => "\x1b[3~".to_string(),
        "pageup" => "\x1b[5~".to_string(),
        "pagedown" => "\x1b[6~".to_string(),
        "f1" => "\x1bOP".to_string(),
        "f2" => "\x1bOQ".to_string(),
        "f3" => "\x1bOR".to_string(),
        "f4" => "\x1bOS".to_string(),
        "f5" => "\x1b[15~".to_string(),
        "f6" => "\x1b[17~".to_string(),
        "f7" => "\x1b[18~".to_string(),
        "f8" => "\x1b[19~".to_string(),
        "f9" => "\x1b[20~".to_string(),
        "f10" => "\x1b[21~".to_string(),
        "f11" => "\x1b[23~".to_string(),
        "f12" => "\x1b[24~".to_string(),
        _ => {
            if platform && !ctrl && !alt {
                // On macOS Cmd+key combos are not terminal input.
                return None;
            }
            if ctrl && !alt && !platform {
                if key.len() == 1 {
                    let b = key.as_bytes()[0];
                    if b.is_ascii_alphabetic() {
                        return Some((((b.to_ascii_uppercase() - b'A' + 1) & 0x1f) as char).to_string());
                    }
                    if key == "space" {
                        return Some("\0".to_string());
                    }
                    if key == "[" || key == "\\" || key == "]" {
                        return Some(((b & 0x1f) as char).to_string());
                    }
                }
                return None;
            }
            if let Some(ch) = key_char {
                ch.to_string()
            } else if key.chars().count() == 1 {
                key.to_string()
            } else if key == "space" {
                " ".to_string()
            } else {
                return None;
            }
        }
    };
    if alt && !platform {
        Some(format!("\x1b{base}"))
    } else {
        Some(base)
    }
}

/// Normalizes a value being entered into a numeric field.
pub fn parse_u32(text: &str) -> Option<u32> {
    text.trim().parse::<u32>().ok()
}

/// Formats bytes for compact display in transfer rows.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut idx = 0;
    while value >= 1024.0 && idx + 1 < UNITS.len() {
        value /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[idx])
    }
}

pub fn home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

pub fn default_file_path(filename: &str) -> String {
    home_dir().join(filename).to_string_lossy().into_owned()
}

/// Defaults for terminal encodings offered in the session dialog.
pub const ENCODINGS: &[&str] = &[
    "utf-8",
    "gb18030",
    "gbk",
    "big5",
    "shift_jis",
    "euc-jp",
    "euc-kr",
    "windows-1252",
    "windows-1251",
    "koi8-r",
];

pub const LOCALE_SUGGESTIONS: &[&str] = &["en_US.UTF-8", "C.UTF-8", "zh_CN.UTF-8"];

/// Default session colour swatches (the session dialog palette).
pub const SESSION_COLORS: &[&str] = &[
    "#6ea8fe", "#59d6b2", "#ff9f66", "#f14c4c", "#e3b341", "#bc8cff", "#39c5cf", "#db61a2",
];

pub const SENDER_COLOR_NAMES: &[&str] = &[
    "red", "orange", "yellow", "green", "cyan", "blue", "purple", "pink",
];

pub fn sender_color_hex(theme: &Theme, name: &str) -> u32 {
    match name {
        "red" => theme.tag_colors[0],
        "orange" => theme.tag_colors[1],
        "yellow" => theme.tag_colors[2],
        "green" => theme.tag_colors[3],
        "cyan" => theme.tag_colors[4],
        "blue" => theme.tag_colors[5],
        "purple" => theme.tag_colors[6],
        "pink" => theme.tag_colors[7],
        _ => theme.accent,
    }
}

pub fn color_hex_to_u32(value: &str) -> Option<u32> {
    let hex = value.trim().trim_start_matches('#');
    u32::from_str_radix(hex, 16).ok()
}

pub fn line_ending_label(ending: LineEnding) -> &'static str {
    match ending {
        LineEnding::None => "None",
        LineEnding::Lf => "LF (\\n)",
        LineEnding::Crlf => "CRLF (\\r\\n)",
    }
}

pub fn line_ending_suffix(ending: LineEnding) -> &'static str {
    match ending {
        LineEnding::None => "",
        LineEnding::Lf => "\n",
        LineEnding::Crlf => "\r\n",
    }
}

pub fn transfer_kind_for_upload() -> TransferKind {
    TransferKind::Read
}
