//! GPUI-specific settings persisted beside the core data files.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use edgeterm_core::store;

use crate::panel_dock::{DockSlot, PanelDocks, PanelName};
use crate::shortcuts::ShortcutTable;
use crate::theme::ThemeMode;

fn default_true() -> bool {
    true
}
fn default_font_size() -> f32 {
    14.0
}
fn default_line_height() -> f32 {
    1.25
}
fn default_language() -> String {
    "en".into()
}
fn default_backspace() -> String {
    "delete".into()
}
fn default_cursor_style() -> String {
    "block".into()
}
fn default_program_clipboard() -> String {
    "ask".into()
}
fn default_right_click() -> String {
    #[cfg(target_os = "macos")]
    {
        "menu".into()
    }
    #[cfg(not(target_os = "macos"))]
    {
        "copyPaste".into()
    }
}

fn default_copy_on_select() -> bool {
    #[cfg(target_os = "macos")]
    {
        false
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

fn default_show_filer() -> bool {
    false
}
fn default_show_sender() -> bool {
    false
}
fn default_scrollback() -> u32 {
    20000
}
fn default_repeat_every() -> u64 {
    60
}
fn default_sidebar_width() -> f32 {
    220.0
}
fn default_bottom_height() -> f32 {
    160.0
}
fn default_background_opacity() -> u8 {
    100
}

pub const SIDEBAR_MIN: f32 = 150.0;
pub const SIDEBAR_MAX: f32 = 720.0;
pub const BOTTOM_MIN: f32 = 80.0;
pub const BOTTOM_MIN_SENDER: f32 = 120.0;
pub const BOTTOM_MAX: f32 = 600.0;
pub const SENDER_COMPACT_H: f32 = 42.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default)]
    pub font_family: Option<String>,
    #[serde(default = "default_font_size")]
    pub font_size: f32,
    #[serde(default = "default_line_height")]
    pub line_height: f32,
    #[serde(default = "default_language")]
    pub ui_language: String,
    #[serde(default = "default_true")]
    pub cursor_blink: bool,
    #[serde(default = "default_cursor_style")]
    pub cursor_style: String,
    #[serde(default = "default_copy_on_select")]
    pub copy_on_select: bool,
    #[serde(default = "default_true")]
    pub paste_warning: bool,
    #[serde(default = "default_program_clipboard")]
    pub program_clipboard: String,
    #[serde(default = "default_true")]
    pub confirm_close: bool,
    #[serde(default = "default_true")]
    pub quit_confirm: bool,
    #[serde(default = "default_scrollback")]
    pub terminal_scrollback: u32,
    #[serde(default)]
    pub suggestions_enabled: bool,
    #[serde(default = "default_true")]
    pub show_timestamps: bool,
    #[serde(default = "default_true")]
    pub show_line_numbers: bool,
    #[serde(default = "default_true")]
    pub semantic_highlight: bool,
    #[serde(default = "default_right_click")]
    pub right_click: String,
    #[serde(default)]
    pub default_encoding: Option<String>,
    #[serde(default)]
    pub default_locale: Option<String>,
    #[serde(default = "default_backspace")]
    pub default_backspace: String,
    #[serde(default)]
    pub default_record: bool,
    #[serde(default)]
    pub record_dir: Option<String>,
    #[serde(default = "default_true")]
    pub show_session_panel: bool,
    #[serde(default = "default_show_filer")]
    pub show_filer_panel: bool,
    #[serde(default = "default_show_sender")]
    pub show_sender_panel: bool,
    #[serde(default)]
    pub panel_docks: PanelDocks,
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: f32,
    #[serde(default = "default_bottom_height")]
    pub bottom_height: f32,
    #[serde(default)]
    pub sender_collapsed: bool,
    #[serde(default = "default_background_opacity")]
    pub background_opacity: u8,
    #[serde(default)]
    pub sender_repeat_every: u64,
    #[serde(default)]
    pub sender_repeat_times: u32,
    #[serde(default)]
    pub shortcuts: ShortcutTable,
    #[serde(default)]
    pub window_width: Option<f32>,
    #[serde(default)]
    pub window_height: Option<f32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            font_family: None,
            font_size: default_font_size(),
            line_height: default_line_height(),
            ui_language: default_language(),
            cursor_blink: true,
            cursor_style: default_cursor_style(),
            copy_on_select: default_copy_on_select(),
            paste_warning: true,
            program_clipboard: default_program_clipboard(),
            confirm_close: true,
            quit_confirm: true,
            terminal_scrollback: default_scrollback(),
            suggestions_enabled: false,
            show_timestamps: true,
            show_line_numbers: true,
            semantic_highlight: true,
            right_click: default_right_click(),
            default_encoding: None,
            default_locale: None,
            default_backspace: default_backspace(),
            default_record: false,
            record_dir: None,
            show_session_panel: true,
            show_filer_panel: false,
            show_sender_panel: false,
            panel_docks: PanelDocks::default(),
            sidebar_width: default_sidebar_width(),
            bottom_height: default_bottom_height(),
            sender_collapsed: false,
            background_opacity: default_background_opacity(),
            sender_repeat_every: default_repeat_every(),
            sender_repeat_times: 0,
            shortcuts: ShortcutTable::defaults(),
            window_width: None,
            window_height: None,
        }
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        store::config_dir().join("gpui-settings.json")
    }

    pub fn load() -> Self {
        let path = Self::path();
        match std::fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<Settings>(&raw) {
                Ok(mut loaded) => {
                    // Fill in any shortcuts a new release added.
                    let defaults = ShortcutTable::defaults();
                    for (id, chord) in defaults.bindings {
                        loaded.shortcuts.bindings.entry(id).or_insert(chord);
                    }
                    loaded.normalize();
                    loaded
                }
                Err(err) => {
                    edgeterm_core::logging::record(
                        "WARN",
                        format_args!(
                            "ignoring unreadable GPUI settings at {}: {err}",
                            path.display()
                        ),
                    );
                    Settings::default()
                }
            },
            Err(_) => Settings::default(),
        }
    }

    pub(crate) fn normalize(&mut self) {
        self.font_size = self.font_size.clamp(8.0, 32.0);
        self.line_height = self.line_height.clamp(1.0, 2.0);
        self.terminal_scrollback = self.terminal_scrollback.min(1_000_000);
        self.sidebar_width = self.sidebar_width.clamp(SIDEBAR_MIN, SIDEBAR_MAX);
        self.bottom_height = self.bottom_height.clamp(BOTTOM_MIN, BOTTOM_MAX);
        self.background_opacity = self.background_opacity.min(100);
        self.sender_repeat_every = self.sender_repeat_every.clamp(1, 86_400);
        self.sender_repeat_times = self.sender_repeat_times.min(100_000);
        self.panel_docks.normalize();
        if self.ui_language != "zh-CN" {
            self.ui_language = "en".into();
        }
        if !matches!(self.program_clipboard.as_str(), "ask" | "allow" | "deny") {
            self.program_clipboard = default_program_clipboard();
        }
    }

    pub fn save(&self) -> edgeterm_core::error::Result<()> {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let text = serde_json::to_string_pretty(self)?;
        store::write_owner_only(&path, &text)
    }

    pub fn ui_language(&self) -> &str {
        &self.ui_language
    }

    pub fn is_zh(&self) -> bool {
        self.ui_language == "zh-CN"
    }

    pub fn panel_visible(&self, panel: PanelName) -> bool {
        match panel {
            PanelName::Sessions => self.show_session_panel,
            PanelName::Filer => self.show_filer_panel,
            PanelName::Sender => self.show_sender_panel,
        }
    }

    pub fn set_panel_visible(&mut self, panel: PanelName, visible: bool) {
        match panel {
            PanelName::Sessions => self.show_session_panel = visible,
            PanelName::Filer => self.show_filer_panel = visible,
            PanelName::Sender => self.show_sender_panel = visible,
        }
    }

    pub fn dock_of(&self, panel: PanelName) -> DockSlot {
        self.panel_docks.dock_of(panel)
    }
}
