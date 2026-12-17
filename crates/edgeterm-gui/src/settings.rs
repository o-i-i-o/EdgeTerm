use edgeterm_core::model::Theme as CoreTheme;
use serde::{Deserialize, Serialize};

use crate::i18n::UiLanguage;
use crate::shortcuts::{self, ShortcutBindings, ShortcutOverrides};

fn default_ui_language() -> String {
    UiLanguage::detect().code().to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeMode {
    Dark,
    Light,
    SerialxDark,
    SerialxLight,
}

impl Default for ThemeMode {
    fn default() -> Self {
        Self::Dark
    }
}

impl ThemeMode {
    pub const ALL: [Self; 4] = [
        Self::Dark,
        Self::Light,
        Self::SerialxDark,
        Self::SerialxLight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::SerialxDark => "Dark (serialX)",
            Self::SerialxLight => "Light (serialX)",
        }
    }

    pub fn is_light(self) -> bool {
        matches!(self, Self::Light | Self::SerialxLight)
    }

    pub fn core(self) -> CoreTheme {
        match self {
            Self::Dark => CoreTheme::Dark,
            Self::Light => CoreTheme::Light,
            Self::SerialxDark => CoreTheme::SerialxDark,
            Self::SerialxLight => CoreTheme::SerialxLight,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GutterMode {
    #[default]
    Off,
    Line,
    Time,
    Both,
}

impl GutterMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Both => "Timestamp + Line Number",
            Self::Line => "Line Number Only",
            Self::Time => "Timestamp Only",
            Self::Off => "No Gutter",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CursorStyleSetting {
    #[default]
    Block,
    Underline,
    Bar,
}

impl CursorStyleSetting {
    pub fn label(self) -> &'static str {
        match self {
            Self::Block => "Block",
            Self::Underline => "Underline",
            Self::Bar => "Bar",
        }
    }

    pub fn shape(self) -> egui_xterm::CursorShape {
        match self {
            Self::Block => egui_xterm::CursorShape::Block,
            Self::Underline => egui_xterm::CursorShape::Underline,
            Self::Bar => egui_xterm::CursorShape::Bar,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PanelName {
    #[default]
    Sessions,
    Filer,
    Sender,
}

impl PanelName {
    pub const ALL: [Self; 3] = [Self::Sessions, Self::Filer, Self::Sender];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sessions => "Session",
            Self::Filer => "Filer",
            Self::Sender => "Sender",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "sessions" => Some(Self::Sessions),
            "filer" => Some(Self::Filer),
            "sender" => Some(Self::Sender),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PanelDock {
    Left,
    Right,
    Bottom,
}

impl PanelDock {
    pub const ALL: [Self; 3] = [Self::Left, Self::Right, Self::Bottom];

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Bottom => "Bottom",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PanelDocks {
    pub left: Vec<PanelName>,
    pub right: Vec<PanelName>,
    pub bottom: Vec<PanelName>,
}

impl Default for PanelDocks {
    fn default() -> Self {
        Self {
            left: vec![PanelName::Sessions],
            right: vec![PanelName::Filer],
            bottom: vec![PanelName::Sender],
        }
    }
}

impl PanelDocks {
    pub fn panels(&self, dock: PanelDock) -> &[PanelName] {
        match dock {
            PanelDock::Left => &self.left,
            PanelDock::Right => &self.right,
            PanelDock::Bottom => &self.bottom,
        }
    }

    fn panels_mut(&mut self, dock: PanelDock) -> &mut Vec<PanelName> {
        match dock {
            PanelDock::Left => &mut self.left,
            PanelDock::Right => &mut self.right,
            PanelDock::Bottom => &mut self.bottom,
        }
    }

    pub fn dock_of(&self, panel: PanelName) -> PanelDock {
        PanelDock::ALL
            .into_iter()
            .find(|dock| self.panels(*dock).contains(&panel))
            .unwrap_or(match panel {
                PanelName::Sessions => PanelDock::Left,
                PanelName::Filer => PanelDock::Right,
                PanelName::Sender => PanelDock::Bottom,
            })
    }

    pub fn move_panel(&mut self, panel: PanelName, dock: PanelDock, before: Option<PanelName>) {
        self.left.retain(|name| *name != panel);
        self.right.retain(|name| *name != panel);
        self.bottom.retain(|name| *name != panel);
        let target = self.panels_mut(dock);
        if let Some(before) = before
            && let Some(index) = target.iter().position(|name| *name == before)
        {
            target.insert(index, panel);
        } else {
            target.push(panel);
        }
    }

    pub fn parse_json(value: &serde_json::Value) -> Option<Self> {
        let object = value.as_object()?;
        let mut seen = Vec::new();
        let mut docks = Self {
            left: Vec::new(),
            right: Vec::new(),
            bottom: Vec::new(),
        };
        for dock in PanelDock::ALL {
            let key = match dock {
                PanelDock::Left => "left",
                PanelDock::Right => "right",
                PanelDock::Bottom => "bottom",
            };
            if let Some(list) = object.get(key).and_then(|raw| raw.as_array()) {
                for entry in list {
                    let Some(panel) = entry.as_str().and_then(PanelName::parse) else {
                        continue;
                    };
                    if seen.contains(&panel) {
                        continue;
                    }
                    seen.push(panel);
                    docks.panels_mut(dock).push(panel);
                }
            }
        }
        let defaults = Self::default();
        for panel in PanelName::ALL {
            if !seen.contains(&panel) {
                let dock = defaults.dock_of(panel);
                docks.panels_mut(dock).push(panel);
            }
        }
        Some(docks)
    }
}

impl<'de> Deserialize<'de> for PanelDocks {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(Self::parse_json(&value).unwrap_or_default())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackgroundFit {
    #[default]
    Cover,
    Contain,
    Repeat,
}

impl BackgroundFit {
    pub const ALL: [Self; 3] = [Self::Cover, Self::Contain, Self::Repeat];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cover => "Fill",
            Self::Contain => "Fit",
            Self::Repeat => "Tile",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RightClickAction {
    #[default]
    Menu,
    CopyPaste,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProgramClipboardMode {
    #[default]
    Ask,
    Allow,
    Deny,
}

impl ProgramClipboardMode {
    pub const ALL: [Self; 3] = [Self::Ask, Self::Allow, Self::Deny];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask",
            Self::Allow => "Allow",
            Self::Deny => "Deny",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeMode,
    pub font_family: Option<String>,
    pub panel_font_family: Option<String>,
    pub terminal_font_size: f32,
    pub panel_font_size: f32,
    pub cursor_shape: CursorStyleSetting,
    pub cursor_blink: bool,
    pub scrollback: usize,
    pub paste_warning: bool,
    pub copy_on_select: bool,
    pub right_click_action: RightClickAction,
    pub quit_confirm: bool,
    pub gutter_mode: GutterMode,
    pub show_sessions: bool,
    pub show_sender: bool,
    pub show_filer: bool,
    pub panel_docks: PanelDocks,
    pub suggestions_enabled: bool,
    pub program_clipboard: ProgramClipboardMode,
    pub close_confirm_default: bool,
    pub record_default: bool,
    pub terminal_background_image: String,
    pub terminal_background_opacity: u8,
    pub terminal_background_fit: BackgroundFit,
    pub compatibility_mode: bool,
    pub sender_repeat_every: u32,
    pub sender_repeat_times: u32,
    pub sender_save_level: String,
    pub open_with_apps: Vec<String>,
    pub shortcut_overrides: ShortcutOverrides,
    #[serde(default = "default_ui_language")]
    pub ui_language: String,
    pub window_width: Option<f32>,
    pub window_height: Option<f32>,
    pub window_x: Option<f32>,
    pub window_y: Option<f32>,
    pub window_maximized: bool,
}

impl Settings {
    pub fn language(&self) -> UiLanguage {
        UiLanguage::parse(&self.ui_language).unwrap_or_else(UiLanguage::detect)
    }

    pub fn shortcut_bindings(&self) -> ShortcutBindings {
        let mut bindings = shortcuts::defaults();
        for (command, binding) in &self.shortcut_overrides {
            bindings.insert(*command, binding.clone());
        }
        bindings
    }

    pub fn set_shortcut_bindings(&mut self, bindings: &ShortcutBindings) {
        self.shortcut_overrides = shortcuts::overrides(bindings);
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            font_family: None,
            panel_font_family: None,
            terminal_font_size: 14.0,
            panel_font_size: 12.0,
            cursor_shape: CursorStyleSetting::Block,
            cursor_blink: true,
            scrollback: 20_000,
            paste_warning: true,
            copy_on_select: !cfg!(target_os = "macos"),
            right_click_action: RightClickAction::Menu,
            quit_confirm: true,
            gutter_mode: GutterMode::Off,
            show_sessions: true,
            show_sender: true,
            show_filer: true,
            panel_docks: PanelDocks::default(),
            suggestions_enabled: false,
            program_clipboard: ProgramClipboardMode::Ask,
            close_confirm_default: true,
            record_default: false,
            terminal_background_image: String::new(),
            terminal_background_opacity: 100,
            terminal_background_fit: BackgroundFit::Cover,
            compatibility_mode: false,
            sender_repeat_every: 60,
            sender_repeat_times: 0,
            sender_save_level: "global".into(),
            open_with_apps: Vec::new(),
            shortcut_overrides: ShortcutOverrides::new(),
            ui_language: default_ui_language(),
            window_width: None,
            window_height: None,
            window_x: None,
            window_y: None,
            window_maximized: false,
        }
    }
}

impl Settings {
    pub fn path() -> std::path::PathBuf {
        edgeterm_core::store::config_dir().join("egui-settings.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let raw = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        edgeterm_core::store::write_owner_only(&path, &String::from_utf8_lossy(&raw))
            .map_err(|error| error.to_string())?;
        edgeterm_core::store::save_startup_theme(self.theme.core())
            .map_err(|error| error.to_string())?;
        edgeterm_core::store::save_startup_compatibility_mode(self.compatibility_mode)
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn export_json(&self) -> serde_json::Value {
        serde_json::json!({
            "panels": {
                "sessions": self.show_sessions,
                "sender": self.show_sender,
                "filer": self.show_filer,
            },
            "panelDocks": self.panel_docks,
            "gutterMode": self.gutter_mode,
            "theme": self.theme,
            "panelFontSize": self.panel_font_size,
            "bufferFontSize": self.terminal_font_size,
            "panelFontFamily": self.panel_font_family.as_deref().unwrap_or(""),
            "bufferFontFamily": self.font_family.as_deref().unwrap_or(""),
            "terminalScrollback": self.scrollback,
            "cursorStyle": self.cursor_shape,
            "cursorBlink": self.cursor_blink,
            "suggestionsEnabled": self.suggestions_enabled,
            "pasteWarning": self.paste_warning,
            "copyOnSelect": self.copy_on_select,
            "rightClickAction": self.right_click_action,
            "programClipboard": self.program_clipboard,
            "closeConfirmDefault": self.close_confirm_default,
            "recordDefault": self.record_default,
            "quitConfirm": self.quit_confirm,
            "terminalBackgroundImage": self.terminal_background_image,
            "terminalBackgroundOpacity": self.terminal_background_opacity,
            "terminalBackgroundFit": self.terminal_background_fit,
            "compatibilityMode": self.compatibility_mode,
            "senderRepeatEvery": self.sender_repeat_every,
            "senderRepeatTimes": self.sender_repeat_times,
            "senderSaveLevel": self.sender_save_level,
            "shortcuts": serde_json::to_value(shortcuts::overrides(&self.shortcut_bindings())).unwrap_or(serde_json::Value::Null),
            "uiLanguage": self.language().code(),
        })
    }

    /// Applies the fields present in an exported settings object, leaving
    /// unknown or malformed values alone.
    pub fn apply_json(&mut self, value: &serde_json::Value) {
        let Some(values) = value.as_object() else {
            return;
        };
        if let Some(theme) = values
            .get("theme")
            .and_then(|raw| serde_json::from_value::<ThemeMode>(raw.clone()).ok())
        {
            self.theme = theme;
        }
        if let Some(mode) = values
            .get("gutterMode")
            .and_then(|raw| serde_json::from_value::<GutterMode>(raw.clone()).ok())
        {
            self.gutter_mode = mode;
        }
        if let Some(panels) = values.get("panels").and_then(|raw| raw.as_object()) {
            if let Some(value) = panels.get("sessions").and_then(|raw| raw.as_bool()) {
                self.show_sessions = value;
            }
            if let Some(value) = panels.get("sender").and_then(|raw| raw.as_bool()) {
                self.show_sender = value;
            }
            if let Some(value) = panels.get("filer").and_then(|raw| raw.as_bool()) {
                self.show_filer = value;
            }
        }
        if let Some(docks) = values.get("panelDocks").and_then(PanelDocks::parse_json) {
            self.panel_docks = docks;
        }
        if let Some(size) = values.get("panelFontSize").and_then(|raw| raw.as_f64()) {
            self.panel_font_size = (size as f32).clamp(9.0, 18.0);
        }
        if let Some(size) = values.get("bufferFontSize").and_then(|raw| raw.as_f64()) {
            self.terminal_font_size = (size as f32).clamp(8.0, 32.0);
        }
        if let Some(family) = values.get("panelFontFamily").and_then(|raw| raw.as_str()) {
            let trimmed = family.trim();
            self.panel_font_family = (!trimmed.is_empty()).then(|| trimmed.to_string());
        }
        if let Some(family) = values.get("bufferFontFamily").and_then(|raw| raw.as_str()) {
            let trimmed = family.trim();
            self.font_family = (!trimmed.is_empty()).then(|| trimmed.to_string());
        }
        if let Some(scrollback) = values
            .get("terminalScrollback")
            .and_then(|raw| raw.as_u64())
        {
            self.scrollback = (scrollback as usize).min(1_000_000);
        }
        if let Some(shape) = values
            .get("cursorStyle")
            .and_then(|raw| serde_json::from_value::<CursorStyleSetting>(raw.clone()).ok())
        {
            self.cursor_shape = shape;
        }
        if let Some(blink) = values.get("cursorBlink").and_then(|raw| raw.as_bool()) {
            self.cursor_blink = blink;
        }
        if let Some(enabled) = values
            .get("suggestionsEnabled")
            .and_then(|raw| raw.as_bool())
        {
            self.suggestions_enabled = enabled;
        }
        if let Some(enabled) = values.get("pasteWarning").and_then(|raw| raw.as_bool()) {
            self.paste_warning = enabled;
        }
        if let Some(enabled) = values.get("copyOnSelect").and_then(|raw| raw.as_bool()) {
            self.copy_on_select = enabled;
        }
        if let Some(action) = values
            .get("rightClickAction")
            .and_then(|raw| serde_json::from_value::<RightClickAction>(raw.clone()).ok())
        {
            self.right_click_action = action;
        }
        if let Some(mode) = values
            .get("programClipboard")
            .and_then(|raw| serde_json::from_value::<ProgramClipboardMode>(raw.clone()).ok())
        {
            self.program_clipboard = mode;
        }
        if let Some(enabled) = values.get("quitConfirm").and_then(|raw| raw.as_bool()) {
            self.quit_confirm = enabled;
        }
        if let Some(enabled) = values
            .get("closeConfirmDefault")
            .and_then(|raw| raw.as_bool())
        {
            self.close_confirm_default = enabled;
        }
        if let Some(enabled) = values.get("recordDefault").and_then(|raw| raw.as_bool()) {
            self.record_default = enabled;
        }
        if let Some(image) = values
            .get("terminalBackgroundImage")
            .and_then(|raw| raw.as_str())
        {
            self.terminal_background_image = image.trim().to_string();
        }
        if let Some(opacity) = values
            .get("terminalBackgroundOpacity")
            .and_then(|raw| raw.as_f64())
        {
            self.terminal_background_opacity = opacity.round().clamp(0.0, 100.0) as u8;
        }
        if let Some(fit) = values
            .get("terminalBackgroundFit")
            .and_then(|raw| serde_json::from_value::<BackgroundFit>(raw.clone()).ok())
        {
            self.terminal_background_fit = fit;
        }
        if let Some(enabled) = values
            .get("compatibilityMode")
            .and_then(|raw| raw.as_bool())
        {
            self.compatibility_mode = enabled;
        }
        if let Some(every) = values.get("senderRepeatEvery").and_then(|raw| raw.as_u64()) {
            self.sender_repeat_every = (every as u32).max(1);
        }
        if let Some(times) = values.get("senderRepeatTimes").and_then(|raw| raw.as_u64()) {
            self.sender_repeat_times = times as u32;
        }
        if let Some(level) = values.get("senderSaveLevel").and_then(|raw| raw.as_str()) {
            self.sender_save_level = level.to_string();
        }
        if let Some(value) = values.get("shortcuts") {
            let base = self.shortcut_bindings();
            if let Some(bindings) = shortcuts::parse_shortcuts(value, &base) {
                self.set_shortcut_bindings(&bindings);
            }
        }
        if let Some(language) = values
            .get("uiLanguage")
            .and_then(|raw| raw.as_str())
            .and_then(UiLanguage::parse)
        {
            self.ui_language = language.code().to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::ShortcutCommand;

    #[test]
    fn settings_export_import_round_trip_and_defaults() {
        let mut settings = Settings::default();
        settings.theme = ThemeMode::SerialxLight;
        settings.gutter_mode = GutterMode::Both;
        settings.panel_font_size = 15.0;
        settings.terminal_font_size = 20.0;
        settings.font_family = Some("JetBrains Mono".into());
        settings.panel_font_family = Some("Inter".into());
        settings.scrollback = 5000;
        settings.cursor_shape = CursorStyleSetting::Bar;
        settings.cursor_blink = false;
        settings.suggestions_enabled = true;
        settings.program_clipboard = ProgramClipboardMode::Deny;
        settings.close_confirm_default = false;
        settings.record_default = true;
        settings.right_click_action = RightClickAction::CopyPaste;
        settings.show_sender = false;
        settings.panel_docks.move_panel(
            PanelName::Filer,
            PanelDock::Bottom,
            Some(PanelName::Sender),
        );
        settings.terminal_background_image = "background-1.png".into();
        settings.terminal_background_opacity = 60;
        settings.terminal_background_fit = BackgroundFit::Contain;
        settings.compatibility_mode = true;
        let mut bindings = settings.shortcut_bindings();
        bindings.insert(
            ShortcutCommand::Find,
            Some(crate::shortcuts::ShortcutChord {
                ctrl: true,
                alt: false,
                shift: false,
                meta: false,
                code: "KeyL".into(),
            }),
        );
        bindings.insert(ShortcutCommand::Copy, None);
        settings.set_shortcut_bindings(&bindings);
        let exported = settings.export_json();
        let mut imported = Settings::default();
        imported.apply_json(&exported);
        assert_eq!(imported.theme, ThemeMode::SerialxLight);
        assert_eq!(imported.gutter_mode, GutterMode::Both);
        assert_eq!(imported.panel_font_size, 15.0);
        assert_eq!(imported.terminal_font_size, 20.0);
        assert_eq!(imported.font_family.as_deref(), Some("JetBrains Mono"));
        assert_eq!(imported.panel_font_family.as_deref(), Some("Inter"));
        assert_eq!(imported.scrollback, 5000);
        assert_eq!(imported.cursor_shape, CursorStyleSetting::Bar);
        assert!(!imported.cursor_blink);
        assert!(imported.suggestions_enabled);
        assert_eq!(imported.program_clipboard, ProgramClipboardMode::Deny);
        assert!(!imported.close_confirm_default);
        assert!(imported.record_default);
        assert_eq!(imported.right_click_action, RightClickAction::CopyPaste);
        assert!(!imported.show_sender);
        assert_eq!(imported.panel_docks.right, Vec::<PanelName>::new());
        assert_eq!(
            imported.panel_docks.bottom,
            vec![PanelName::Filer, PanelName::Sender]
        );
        assert_eq!(imported.terminal_background_image, "background-1.png");
        assert_eq!(imported.terminal_background_opacity, 60);
        assert_eq!(imported.terminal_background_fit, BackgroundFit::Contain);
        assert!(imported.compatibility_mode);
        let imported_bindings = imported.shortcut_bindings();
        assert_eq!(
            imported_bindings
                .get(&ShortcutCommand::Find)
                .cloned()
                .flatten()
                .map(|chord| chord.code),
            Some("KeyL".into())
        );
        assert_eq!(imported_bindings.get(&ShortcutCommand::Copy), Some(&None));
        // Partial files only touch the fields they name.
        imported.apply_json(&serde_json::json!({
            "theme": "light",
            "panelFontSize": 200,
            "programClipboard": "bogus",
        }));
        assert_eq!(imported.theme, ThemeMode::Light);
        assert_eq!(imported.panel_font_size, 18.0);
        assert_eq!(imported.program_clipboard, ProgramClipboardMode::Deny);
    }

    #[test]
    fn panel_docks_parse_ignores_bad_entries_and_fills_missing_panels() {
        let docks = PanelDocks::parse_json(&serde_json::json!({
            "left": ["sender", "bogus", "sender"],
            "right": ["filer"],
        }))
        .expect("layout");
        assert_eq!(docks.left, vec![PanelName::Sender, PanelName::Sessions]);
        assert_eq!(docks.right, vec![PanelName::Filer]);
        assert!(docks.bottom.is_empty());
        assert_eq!(docks.dock_of(PanelName::Sessions), PanelDock::Left);
        let mut moved = docks.clone();
        moved.move_panel(PanelName::Sessions, PanelDock::Bottom, None);
        assert_eq!(moved.left, vec![PanelName::Sender]);
        assert_eq!(moved.bottom, vec![PanelName::Sessions]);
        assert!(PanelDocks::parse_json(&serde_json::json!([])).is_none());
    }
}
