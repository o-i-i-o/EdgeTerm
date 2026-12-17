use edgeterm_core::model::Theme as CoreTheme;
use serde::{Deserialize, Serialize};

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
    pub quit_confirm: bool,
    pub gutter_mode: GutterMode,
    pub show_sessions: bool,
    pub show_sender: bool,
    pub show_filer: bool,
    pub sender_repeat_every: u32,
    pub sender_repeat_times: u32,
    pub sender_save_level: String,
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
            quit_confirm: true,
            gutter_mode: GutterMode::Off,
            show_sessions: true,
            show_sender: true,
            show_filer: true,
            sender_repeat_every: 60,
            sender_repeat_times: 0,
            sender_save_level: "global".into(),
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
        Ok(())
    }
}
