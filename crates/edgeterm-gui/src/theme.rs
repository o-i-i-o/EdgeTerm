use egui::{Color32, CornerRadius, Margin, Stroke, Vec2};

use crate::settings::ThemeMode;

#[derive(Clone, Copy)]
pub struct Palette {
    pub app: Color32,
    pub panel_alt: Color32,
    pub terminal: Color32,
    pub field: Color32,
    pub active: Color32,
    pub hover: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub fg: Color32,
    pub dim: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub session: Color32,
    pub sender: Color32,
    pub filer: Color32,
    pub yellow: Color32,
    pub red: Color32,
    pub dir: Color32,
    pub symlink: Color32,
}

pub const fn rgb(value: u32) -> Color32 {
    Color32::from_rgb(
        ((value >> 16) & 0xff) as u8,
        ((value >> 8) & 0xff) as u8,
        (value & 0xff) as u8,
    )
}

pub fn palette(theme: ThemeMode) -> Palette {
    match theme {
        ThemeMode::Dark => Palette {
            app: rgb(0x181818),
            panel_alt: rgb(0x1f1f1f),
            terminal: rgb(0x1f1f1f),
            field: rgb(0x313131),
            active: rgb(0x04395e),
            hover: rgb(0x2a2d2e),
            border: rgb(0x2b2b2b),
            border_strong: rgb(0x3c3c3c),
            fg: rgb(0xcccccc),
            dim: rgb(0x9d9d9d),
            faint: rgb(0x6e7681),
            accent: rgb(0x0078d4),
            session: rgb(0x6ea8fe),
            sender: rgb(0xff9f66),
            filer: rgb(0x59d6b2),
            yellow: rgb(0xcca700),
            red: rgb(0xf85149),
            dir: rgb(0x9cdcfe),
            symlink: rgb(0xc586c0),
        },
        ThemeMode::Light => Palette {
            app: rgb(0xf8f8f8),
            panel_alt: rgb(0xffffff),
            terminal: rgb(0xffffff),
            field: rgb(0xffffff),
            active: rgb(0xe8e8e8),
            hover: rgb(0xf2f2f2),
            border: rgb(0xe5e5e5),
            border_strong: rgb(0xcecece),
            fg: rgb(0x3b3b3b),
            dim: rgb(0x616161),
            faint: rgb(0x868686),
            accent: rgb(0x005fb8),
            session: rgb(0x2563eb),
            sender: rgb(0xc2410c),
            filer: rgb(0x087f6b),
            yellow: rgb(0xbf8803),
            red: rgb(0xcd3131),
            dir: rgb(0x26569e),
            symlink: rgb(0x652d90),
        },
        ThemeMode::SerialxDark => Palette {
            app: rgb(0x0f1116),
            panel_alt: rgb(0x13161c),
            terminal: rgb(0x0b0d11),
            field: rgb(0x13161c),
            active: rgb(0x34365e),
            hover: rgb(0x181b23),
            border: rgb(0x1f232c),
            border_strong: rgb(0x252a34),
            fg: rgb(0xb2b8c4),
            dim: rgb(0x767d8c),
            faint: rgb(0x555c6a),
            accent: rgb(0x8b87ff),
            session: rgb(0x62b0f5),
            sender: rgb(0xf2b45c),
            filer: rgb(0x4fc9dc),
            yellow: rgb(0xe0b070),
            red: rgb(0xef8a83),
            dir: rgb(0x62b0f5),
            symlink: rgb(0xb98af5),
        },
        ThemeMode::SerialxLight => Palette {
            app: rgb(0xf4f4f2),
            panel_alt: rgb(0xf7f7f5),
            terminal: rgb(0xffffff),
            field: rgb(0xffffff),
            active: rgb(0xe7e7e2),
            hover: rgb(0xf0f0ec),
            border: rgb(0xe4e4e0),
            border_strong: rgb(0xdededa),
            fg: rgb(0x3b3b42),
            dim: rgb(0x86868f),
            faint: rgb(0xacacb4),
            accent: rgb(0x5b57d8),
            session: rgb(0x2f7fd4),
            sender: rgb(0xb2740b),
            filer: rgb(0x0f8593),
            yellow: rgb(0xa8730f),
            red: rgb(0xcb4b40),
            dir: rgb(0x2f7fd4),
            symlink: rgb(0x8a3ee0),
        },
    }
}

pub fn apply(ctx: &egui::Context, mode: ThemeMode, panel_font_size: f32) {
    let p = palette(mode);
    let mut style = (*ctx.global_style()).clone();
    let light = mode.is_light();
    let mut visuals = if light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    visuals.dark_mode = !light;
    visuals.panel_fill = p.app;
    visuals.window_fill = p.panel_alt;
    visuals.extreme_bg_color = p.field;
    visuals.faint_bg_color = p.hover;
    visuals.code_bg_color = p.field;
    visuals.hyperlink_color = p.accent;
    visuals.warn_fg_color = p.yellow;
    visuals.error_fg_color = p.red;
    visuals.override_text_color = Some(p.fg);
    visuals.weak_text_color = Some(p.dim);
    visuals.window_stroke = Stroke::new(1.0, p.border);
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.selection.bg_fill = p.active;
    visuals.selection.stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.noninteractive.bg_fill = p.app;
    visuals.widgets.noninteractive.weak_bg_fill = p.app;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.dim);
    for (widget, fill, stroke, fg) in [
        (
            &mut visuals.widgets.inactive,
            Color32::TRANSPARENT,
            p.border_strong,
            p.fg,
        ),
        (&mut visuals.widgets.hovered, p.hover, p.border_strong, p.fg),
        (&mut visuals.widgets.active, p.active, p.accent, p.fg),
        (&mut visuals.widgets.open, p.hover, p.border_strong, p.fg),
    ] {
        widget.weak_bg_fill = fill;
        widget.bg_fill = if fill == Color32::TRANSPARENT {
            p.field
        } else {
            fill
        };
        widget.bg_stroke = Stroke::new(1.0, stroke);
        widget.fg_stroke = Stroke::new(1.0, fg);
        widget.corner_radius = CornerRadius::same(6);
        widget.expansion = 0.0;
    }
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.button_frame = false;
    visuals.collapsing_header_frame = false;
    visuals.indent_has_left_vline = false;
    visuals.striped = false;
    style.visuals = visuals;
    style.spacing.item_spacing = Vec2::new(6.0, 4.0);
    style.spacing.button_padding = Vec2::new(8.0, 3.0);
    style.spacing.menu_margin = Margin::same(6);
    style.spacing.window_margin = Margin::same(12);
    style.spacing.indent = 14.0;
    style.spacing.icon_width = 14.0;
    style.spacing.icon_width_inner = 8.0;
    style.spacing.icon_spacing = 5.0;
    style.spacing.interact_size = Vec2::new(24.0, 24.0);
    style.spacing.combo_width = 110.0;
    style.spacing.text_edit_width = 220.0;
    for (text_style, size) in [
        (egui::TextStyle::Body, panel_font_size),
        (egui::TextStyle::Button, panel_font_size),
        (egui::TextStyle::Small, panel_font_size - 1.0),
        (egui::TextStyle::Heading, panel_font_size + 1.0),
        (egui::TextStyle::Monospace, panel_font_size - 1.0),
    ] {
        if let Some(font) = style.text_styles.get_mut(&text_style) {
            font.size = size;
        }
    }
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style.clone());
    ctx.set_global_style(style);
    ctx.set_theme(if light {
        egui::ThemePreference::Light
    } else {
        egui::ThemePreference::Dark
    });
}

pub const ICON_FONT: &str = "codicon";

pub fn icon(ui: &mut egui::Ui, code: char) -> egui::Response {
    let color = ui.visuals().weak_text_color.unwrap_or(palette_color(ui));
    ui.label(
        egui::RichText::new(code)
            .family(egui::FontFamily::Name(ICON_FONT.into()))
            .size(14.0)
            .color(color),
    )
}

fn palette_color(ui: &egui::Ui) -> Color32 {
    ui.visuals().widgets.noninteractive.fg_stroke.color
}

pub mod icons {
    pub const ADD: char = '\u{ea60}';
    pub const SEARCH: char = '\u{ea6d}';
    pub const CHEVRON_DOWN: char = '\u{eab4}';
    pub const CHEVRON_RIGHT: char = '\u{eab6}';
    pub const CLOSE: char = '\u{ea76}';
    pub const NEW_FILE: char = '\u{ea7f}';
    pub const NEW_FOLDER: char = '\u{ea80}';
    pub const TRASH: char = '\u{ea81}';
    pub const FOLDER: char = '\u{ea83}';
    pub const TERMINAL: char = '\u{ea85}';
    pub const ARROW_UP: char = '\u{eaa1}';
    pub const ARROW_DOWN: char = '\u{ea9a}';
    pub const CLOUD_DOWNLOAD: char = '\u{eac2}';
    pub const CLOUD_UPLOAD: char = '\u{eac3}';
    pub const PLAY: char = '\u{eb2c}';
    pub const PLUG: char = '\u{eb2d}';
    pub const REFRESH: char = '\u{eb37}';
    pub const SERVER: char = '\u{eb50}';
    pub const SORT: char = '\u{eb55}';
    pub const TARGET: char = '\u{ebf8}';
    pub const EDIT: char = '\u{ea73}';
    pub const WATCH: char = '\u{eb7c}';
    pub const STOP: char = '\u{ead7}';
    pub const FOLDER_OPENED: char = '\u{eaf7}';
    pub const CHEVRON_LEFT: char = '\u{eab5}';
    pub const RUN_COMPACT: char = '\u{ecc4}';
}

/// A saved Sender command's tint, by palette name and active theme.
pub fn tag_color(mode: ThemeMode, name: &str) -> Option<Color32> {
    let value = match (mode, name) {
        (ThemeMode::Dark, "red") => 0xf14c4c,
        (ThemeMode::Dark, "orange") => 0xf0883e,
        (ThemeMode::Dark, "yellow") => 0xe3b341,
        (ThemeMode::Dark, "green") => 0x3fb950,
        (ThemeMode::Dark, "teal") => 0x39c5cf,
        (ThemeMode::Dark, "blue") => 0x4ea1f3,
        (ThemeMode::Dark, "purple") => 0xbc8cff,
        (ThemeMode::Dark, "pink") => 0xdb61a2,
        (ThemeMode::Light, "red") => 0xcd3131,
        (ThemeMode::Light, "orange") => 0xc2410c,
        (ThemeMode::Light, "yellow") => 0xa16207,
        (ThemeMode::Light, "green") => 0x15803d,
        (ThemeMode::Light, "teal") => 0x0e7490,
        (ThemeMode::Light, "blue") => 0x005fb8,
        (ThemeMode::Light, "purple") => 0x7c3aed,
        (ThemeMode::Light, "pink") => 0xbe185d,
        (ThemeMode::SerialxDark, "red") => 0xef8a83,
        (ThemeMode::SerialxDark, "orange") => 0xf29a5c,
        (ThemeMode::SerialxDark, "yellow") => 0xe3c26b,
        (ThemeMode::SerialxDark, "green") => 0x4fc38a,
        (ThemeMode::SerialxDark, "teal") => 0x4fc9dc,
        (ThemeMode::SerialxDark, "blue") => 0x62b0f5,
        (ThemeMode::SerialxDark, "purple") => 0xb98af5,
        (ThemeMode::SerialxDark, "pink") => 0xec8fc6,
        (ThemeMode::SerialxLight, "red") => 0xcb4b40,
        (ThemeMode::SerialxLight, "orange") => 0xc25e12,
        (ThemeMode::SerialxLight, "yellow") => 0x9a7b0a,
        (ThemeMode::SerialxLight, "green") => 0x2f8a5b,
        (ThemeMode::SerialxLight, "teal") => 0x0f8593,
        (ThemeMode::SerialxLight, "blue") => 0x2f7fd4,
        (ThemeMode::SerialxLight, "purple") => 0x8a3ee0,
        (ThemeMode::SerialxLight, "pink") => 0xc2408c,
        _ => return None,
    };
    Some(rgb(value))
}

pub fn tint(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

pub fn parse_css_color(value: &str) -> Option<Color32> {
    let hex = value.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    Some(rgb(value))
}
