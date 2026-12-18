use std::collections::HashSet;

use edgeterm_core::model::{
    AuthKind, AuthPrompt, SerialPortDesc, SessionGroup, SessionKind, SessionProfile,
};
use edgeterm_core::ssh_config::{SshConfigEntry, SshConfigPreview};
use egui::{Context, Key};

pub(crate) fn dialog_width(ctx: &Context, preferred: f32) -> f32 {
    preferred.min((ctx.content_rect().width() - 32.0).max(280.0))
}

pub(crate) fn dialog_modal(ctx: &Context, id: &'static str) -> egui::Modal {
    let style = ctx.style_of(ctx.theme());
    let mut frame = egui::Frame::popup(&style);
    frame.fill = style.visuals.panel_fill;
    frame.inner_margin = egui::Margin::same(0);
    frame.corner_radius = egui::CornerRadius::same(10);
    egui::Modal::new(egui::Id::unique(id))
        .backdrop_color(egui::Color32::from_black_alpha(128))
        .frame(frame)
}

pub(crate) fn dialog_section(
    ui: &mut egui::Ui,
    margin: egui::Margin,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        add_contents(ui);
    });
}

pub(crate) fn dialog_header(ui: &mut egui::Ui, title: &str, close: &mut bool) {
    dialog_section(ui, egui::Margin::symmetric(16, 10), |ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(title).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let icon = egui::RichText::new(crate::theme::icons::CLOSE)
                    .family(egui::FontFamily::Name(crate::theme::ICON_FONT.into()))
                    .size(14.0);
                if ui
                    .add(egui::Button::new(icon).frame(false))
                    .on_hover_text(crate::i18n::tr("Close"))
                    .clicked()
                {
                    *close = true;
                }
            });
        });
    });
    ui.separator();
}

pub(crate) fn dialog_footer(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    ui.separator();
    dialog_section(ui, egui::Margin::symmetric(16, 12), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.horizontal(add_contents);
    });
}

pub(crate) fn dialog_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let visuals = ui.visuals();
    let fill = visuals.window_fill;
    let border = visuals.widgets.hovered.bg_stroke.color;
    ui.add(
        egui::Button::new(egui::RichText::new(text).size(12.0))
            .min_size(egui::vec2(0.0, 30.0))
            .fill(fill)
            .stroke(egui::Stroke::new(1.0, border))
            .corner_radius(6),
    )
}

pub(crate) fn dialog_combo(
    ui: &mut egui::Ui,
    id_salt: &str,
    width: f32,
    selected_text: impl Into<egui::WidgetText>,
    add_items: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let visuals = ui.visuals().clone();
    let fill = visuals.widgets.inactive.weak_bg_fill;
    let border = visuals.widgets.hovered.bg_stroke.color;
    let mut response = None;
    egui::Frame::NONE
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, border))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(8, 0))
        .show(ui, |ui| {
            let content_width = (width - 16.0).max(40.0);
            ui.set_width(content_width);
            ui.set_min_height(28.0);
            ui.spacing_mut().interact_size.y = 28.0;
            response = Some(
                egui::ComboBox::from_id_salt(id_salt)
                    .selected_text(selected_text)
                    .width(content_width)
                    .show_ui(ui, add_items)
                    .response,
            );
        });
    response.unwrap_or_else(|| {
        ui.interact(
            egui::Rect::NOTHING,
            ui.make_persistent_id(id_salt),
            egui::Sense::hover(),
        )
    })
}

pub(crate) fn dialog_number_box(
    ui: &mut egui::Ui,
    width: f32,
    add_value: impl FnOnce(&mut egui::Ui),
) {
    let visuals = ui.visuals().clone();
    let fill = visuals.widgets.inactive.weak_bg_fill;
    let border = visuals.widgets.hovered.bg_stroke.color;
    egui::Frame::NONE
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, border))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(6, 0))
        .show(ui, |ui| {
            let content_width = (width - 12.0).max(30.0);
            ui.set_width(content_width);
            ui.set_min_height(26.0);
            ui.spacing_mut().interact_size.y = 26.0;
            add_value(ui);
        });
}

pub(crate) fn dialog_primary_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let fill = ui.visuals().hyperlink_color;
    ui.add(
        egui::Button::new(egui::RichText::new(text).color(egui::Color32::WHITE))
            .min_size(egui::vec2(0.0, 30.0))
            .fill(fill)
            .stroke(egui::Stroke::NONE)
            .corner_radius(6),
    )
}

pub(crate) fn dialog_danger_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let fill = ui.visuals().error_fg_color;
    ui.add(
        egui::Button::new(egui::RichText::new(text).color(egui::Color32::WHITE))
            .min_size(egui::vec2(0.0, 30.0))
            .fill(fill)
            .stroke(egui::Stroke::NONE)
            .corner_radius(6),
    )
}

pub(crate) fn dialog_error(ui: &mut egui::Ui, message: &str) {
    let red = ui.visuals().error_fg_color;
    egui::Frame::NONE
        .fill(crate::theme::tint(red, 30))
        .stroke(egui::Stroke::new(1.0, crate::theme::tint(red, 90)))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add(
                egui::Label::new(egui::RichText::new(message).color(red))
                    .selectable(true)
                    .wrap(),
            );
        });
}

pub(crate) fn dialog_preview(ui: &mut egui::Ui, id: &str, text: &str, max_height: f32) {
    let border = ui.visuals().widgets.noninteractive.bg_stroke.color;
    egui::Frame::NONE
        .fill(ui.visuals().extreme_bg_color)
        .stroke(egui::Stroke::new(1.0, border))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(9, 7))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::ScrollArea::both()
                .id_salt(id)
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .monospace()
                                .size(12.0)
                                .color(ui.visuals().weak_text_color()),
                        )
                        .selectable(true)
                        .extend(),
                    );
                });
        });
}

pub(crate) fn dialog_escape(ctx: &Context, response: &egui::ModalResponse<impl Sized>) -> bool {
    response.is_top_modal
        && !response.any_popup_open
        && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::Escape))
}

pub(crate) fn dialog_header_with(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    icon: char,
    color: egui::Color32,
    close: &mut bool,
) {
    dialog_section(ui, egui::Margin::symmetric(16, 14), |ui| {
        let width = ui.available_width();
        let heading_width = (width - 32.0 - 24.0 - 36.0).max(80.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let (badge, _) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::hover());
            ui.painter().rect(
                badge,
                egui::CornerRadius::same(9),
                crate::theme::tint(color, 41),
                egui::Stroke::new(1.0, crate::theme::tint(color, 87)),
                egui::StrokeKind::Inside,
            );
            ui.painter().text(
                badge.center(),
                egui::Align2::CENTER_CENTER,
                icon,
                egui::FontId::new(16.0, egui::FontFamily::Name(crate::theme::ICON_FONT.into())),
                color,
            );
            ui.allocate_ui_with_layout(
                egui::vec2(heading_width, 34.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.set_width(heading_width);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(
                        egui::Label::new(egui::RichText::new(title).size(14.0).strong()).truncate(),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(subtitle)
                                .size(11.0)
                                .monospace()
                                .color(ui.visuals().weak_text_color()),
                        )
                        .truncate(),
                    );
                },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let icon = egui::RichText::new(crate::theme::icons::CLOSE)
                    .family(egui::FontFamily::Name(crate::theme::ICON_FONT.into()))
                    .size(14.0);
                if ui
                    .add(egui::Button::new(icon).frame(false))
                    .on_hover_text(crate::i18n::tr("Close"))
                    .clicked()
                {
                    *close = true;
                }
            });
        });
    });
    ui.separator();
}

fn dialog_card(
    ui: &mut egui::Ui,
    icon: char,
    title: &str,
    subtitle: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let visuals = ui.visuals().clone();
    let border = visuals.widgets.noninteractive.bg_stroke.color;
    let weak = visuals
        .weak_text_color
        .unwrap_or_else(|| visuals.text_color());
    egui::Frame::NONE
        .fill(visuals.window_fill)
        .stroke(egui::Stroke::new(1.0, border))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(14, 13))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(
                    egui::RichText::new(icon)
                        .family(egui::FontFamily::Name(crate::theme::ICON_FONT.into()))
                        .size(14.0)
                        .color(weak),
                );
                ui.label(egui::RichText::new(title).size(12.0).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(subtitle).size(10.0).color(weak))
                            .truncate(),
                    );
                });
            });
            ui.add_space(11.0);
            add_contents(ui);
        });
}

fn form_col_width(ui: &egui::Ui) -> f32 {
    ((ui.available_width() - 12.0) / 2.0).max(120.0)
}

fn form_field(ui: &mut egui::Ui, width: f32, label: &str, add_control: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, 0.0),
        egui::Layout::top_down(egui::Align::LEFT),
        |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 5.0;
            let weak = ui.visuals().weak_text_color();
            ui.label(egui::RichText::new(label).size(11.0).color(weak));
            ui.spacing_mut().interact_size.y = 30.0;
            add_control(ui);
        },
    );
}

fn form_row(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui, f32)) {
    let gap = 12.0;
    let col = form_col_width(ui);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        add_contents(ui, col);
    });
}

fn field_hint(ui: &mut egui::Ui, text: &str) {
    let color = ui.visuals().weak_text_color();
    ui.add(egui::Label::new(egui::RichText::new(text).size(10.0).color(color)).wrap());
}

fn dialog_note(ui: &mut egui::Ui, warning: bool, text: &str) {
    let visuals = ui.visuals().clone();
    let (accent, fill, stroke) = if warning {
        let yellow = visuals.warn_fg_color;
        (
            yellow,
            crate::theme::tint(yellow, 30),
            crate::theme::tint(yellow, 82),
        )
    } else {
        let accent = visuals.hyperlink_color;
        (
            accent,
            crate::theme::tint(accent, 20),
            crate::theme::tint(accent, 56),
        )
    };
    egui::Frame::NONE
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, stroke))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(14.0, 16.0), egui::Sense::hover());
                let center = rect.center();
                ui.painter()
                    .circle_stroke(center, 6.0, egui::Stroke::new(1.0, accent));
                ui.painter().text(
                    center,
                    egui::Align2::CENTER_CENTER,
                    if warning { "!" } else { "i" },
                    egui::FontId::proportional(10.0),
                    accent,
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(text).size(11.0).color(
                            visuals
                                .weak_text_color
                                .unwrap_or_else(|| visuals.text_color()),
                        ),
                    )
                    .wrap(),
                );
            });
        });
}

fn color_picker(ui: &mut egui::Ui, current: &mut Option<String>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let border = ui.visuals().widgets.noninteractive.bg_stroke.color;
        let card = ui.visuals().window_fill;
        let fg = ui.visuals().text_color();
        for color in [
            "#4ea1f3", "#3fb950", "#e3b341", "#f85149", "#bc8cff", "#39c5cf", "#f0883e", "#db61a2",
        ] {
            let selected = current.as_deref() == Some(color);
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
            if response.clicked() {
                *current = Some(color.into());
            }
            let center = rect.center();
            ui.painter().circle_filled(
                center,
                8.0,
                crate::theme::parse_css_color(color).unwrap_or(egui::Color32::GRAY),
            );
            if selected {
                ui.painter()
                    .circle_stroke(center, 9.0, egui::Stroke::new(2.0, card));
                ui.painter()
                    .circle_stroke(center, 10.0, egui::Stroke::new(1.0, fg));
            } else {
                ui.painter()
                    .circle_stroke(center, 8.5, egui::Stroke::new(1.0, border));
            }
        }
    });
}

fn protocol_option(
    ui: &mut egui::Ui,
    width: f32,
    icon: char,
    label: &str,
    hint: &str,
    selected: bool,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 72.0), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let visuals = ui.visuals().clone();
    let accent = visuals.hyperlink_color;
    let border = visuals.widgets.hovered.bg_stroke.color;
    let hovered = response.hovered();
    let (fill, stroke) = if selected {
        (
            crate::theme::tint(accent, 36),
            egui::Stroke::new(1.5, accent),
        )
    } else if hovered {
        (visuals.faint_bg_color, egui::Stroke::new(1.0, border))
    } else {
        (egui::Color32::TRANSPARENT, egui::Stroke::new(1.0, border))
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        egui::CornerRadius::same(9),
        fill,
        stroke,
        egui::StrokeKind::Inside,
    );
    let weak = visuals
        .weak_text_color
        .unwrap_or_else(|| visuals.text_color());
    let icon_color = if selected || hovered { accent } else { weak };
    let center_x = rect.center().x;
    painter.text(
        egui::pos2(center_x, rect.top() + 20.0),
        egui::Align2::CENTER_CENTER,
        icon,
        egui::FontId::new(16.0, egui::FontFamily::Name(crate::theme::ICON_FONT.into())),
        icon_color,
    );
    painter.text(
        egui::pos2(center_x, rect.top() + 42.0),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(12.0),
        visuals.text_color(),
    );
    painter.text(
        egui::pos2(center_x, rect.top() + 58.0),
        egui::Align2::CENTER_CENTER,
        hint,
        egui::FontId::proportional(10.0),
        weak,
    );
    response.clicked()
}

fn kind_picker(
    ui: &mut egui::Ui,
    choices: &[(SessionKind, String)],
    current: SessionKind,
) -> Option<SessionKind> {
    let width = ui.available_width();
    let mut chosen = None;
    let visuals = ui.visuals().clone();
    let border = visuals.widgets.noninteractive.bg_stroke.color;
    let accent = visuals.hyperlink_color;
    egui::Frame::NONE
        .fill(visuals.extreme_bg_color)
        .stroke(egui::Stroke::new(1.0, border))
        .corner_radius(8)
        .inner_margin(egui::Margin::same(3))
        .show(ui, |ui| {
            let content_width = (width - 6.0).max(60.0);
            ui.set_width(content_width);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                let count = choices.len().max(1) as f32;
                let seg_width = ((content_width - 3.0 * (count - 1.0)) / count).max(40.0);
                for (kind, label) in choices {
                    let active = *kind == current;
                    let (fill, stroke, color) = if active {
                        (
                            crate::theme::tint(accent, 40),
                            egui::Stroke::new(1.0, crate::theme::tint(accent, 140)),
                            visuals.text_color(),
                        )
                    } else {
                        (
                            egui::Color32::TRANSPARENT,
                            egui::Stroke::NONE,
                            visuals
                                .weak_text_color
                                .unwrap_or_else(|| visuals.text_color()),
                        )
                    };
                    let response = ui.add_sized(
                        [seg_width, 24.0],
                        egui::Button::new(egui::RichText::new(label).size(12.0).color(color))
                            .fill(fill)
                            .stroke(stroke)
                            .corner_radius(6),
                    );
                    if response.clicked() {
                        chosen = Some(*kind);
                    }
                }
            });
        });
    chosen
}

fn session_protocol_icon(kind: SessionKind) -> char {
    match kind {
        SessionKind::Ssh | SessionKind::Telnet => crate::theme::icons::SERVER,
        SessionKind::Sftp | SessionKind::Ftp => crate::theme::icons::FOLDER,
        SessionKind::Local => crate::theme::icons::TERMINAL,
        SessionKind::Serial => crate::theme::icons::PLUG,
    }
}

#[derive(Default)]
pub struct ProfileDialog {
    pub open: bool,
    pub editing: bool,
    pub id: String,
    pub name: String,
    pub kind: SessionKind,
    pub host: String,
    pub port: String,
    pub username: String,
    pub password: String,
    pub private_key: String,
    pub passphrase: String,
    pub shell: String,
    pub cwd: String,
    pub serial_port: String,
    pub baud: String,
    pub data_bits: u8,
    pub stop_bits: u8,
    pub parity: String,
    pub flow_control: String,
    pub encoding: String,
    pub backspace_control_h: bool,
    pub locale: String,
    pub group_id: String,
    pub jump_id: String,
    pub auth: AuthKind,
    pub legacy: bool,
    pub auto_sftp: bool,
    pub record: bool,
    pub record_dir: String,
    pub confirm_close: bool,
    pub color: Option<String>,
    pub serial_ports: Vec<SerialPortDesc>,
    pub close_default_update: Option<bool>,
    pub record_default_update: Option<bool>,
    serial_ports_scanned: bool,
    base: Option<SessionProfile>,
    pub error: Option<String>,
}

impl ProfileDialog {
    pub fn new_session(kind: SessionKind) -> Self {
        let mut dialog = Self {
            open: true,
            kind,
            port: default_port(kind).to_string(),
            baud: "115200".into(),
            data_bits: 8,
            stop_bits: 1,
            parity: "none".into(),
            flow_control: "none".into(),
            encoding: "utf-8".into(),
            auto_sftp: true,
            confirm_close: true,
            auth: AuthKind::Password,
            ..Default::default()
        };
        if kind == SessionKind::Serial {
            dialog.refresh_serial_ports();
        }
        dialog
    }

    pub fn refresh_serial_ports(&mut self) {
        self.serial_ports = edgeterm_core::session::serial::list_ports().unwrap_or_default();
        self.serial_ports_scanned = true;
    }

    pub fn new_session_in_group(kind: SessionKind, group_id: String) -> Self {
        let mut dialog = Self::new_session(kind);
        dialog.group_id = group_id;
        dialog
    }

    pub fn edit(profile: &SessionProfile) -> Self {
        let mut dialog = Self {
            open: true,
            editing: true,
            id: profile.id.clone(),
            name: profile.name.clone(),
            kind: profile.kind,
            host: profile.host.clone().unwrap_or_default(),
            port: profile.port.map(|p| p.to_string()).unwrap_or_default(),
            username: profile.username.clone().unwrap_or_default(),
            password: String::new(),
            private_key: profile.private_key_path.clone().unwrap_or_default(),
            passphrase: String::new(),
            shell: profile.shell.clone().unwrap_or_default(),
            cwd: profile.cwd.clone().unwrap_or_default(),
            serial_port: profile.port_name.clone().unwrap_or_default(),
            baud: profile.baud_rate.unwrap_or(115_200).to_string(),
            data_bits: profile.data_bits.unwrap_or(8),
            stop_bits: profile.stop_bits.unwrap_or(1),
            parity: profile.parity.clone().unwrap_or_else(|| "none".into()),
            flow_control: profile
                .flow_control
                .clone()
                .unwrap_or_else(|| "none".into()),
            encoding: profile.encoding.clone().unwrap_or_else(|| "utf-8".into()),
            backspace_control_h: profile.backspace.as_deref() == Some("controlH"),
            locale: profile.locale.clone().unwrap_or_default(),
            group_id: profile.group_id.clone().unwrap_or_default(),
            jump_id: profile.jump_profile_id.clone().unwrap_or_default(),
            auth: profile.auth.unwrap_or_default(),
            legacy: profile.legacy_compat,
            auto_sftp: profile.auto_sftp_enabled(),
            record: profile.record,
            record_dir: profile.record_dir.clone().unwrap_or_default(),
            confirm_close: profile.confirm_close != Some(false),
            color: profile.color.clone(),
            base: Some(profile.clone()),
            ..Default::default()
        };
        if profile.kind == SessionKind::Serial {
            dialog.refresh_serial_ports();
        }
        dialog
    }

    pub fn profile(&self) -> Result<SessionProfile, String> {
        let name = if self.name.trim().is_empty() {
            match self.kind {
                SessionKind::Local => crate::i18n::tr("Local shell"),
                SessionKind::Serial => self.serial_port.trim().to_string(),
                _ => format!("{}@{}", self.username.trim(), self.host.trim()),
            }
        } else {
            self.name.trim().to_string()
        };
        if name.is_empty() {
            return Err(crate::i18n::tr("Name or host is required"));
        }
        let needs_host = matches!(
            self.kind,
            SessionKind::Ssh | SessionKind::Sftp | SessionKind::Telnet | SessionKind::Ftp
        );
        if needs_host && self.host.trim().is_empty() {
            return Err(crate::i18n::tr("Host is required"));
        }
        if self.kind == SessionKind::Serial && self.serial_port.trim().is_empty() {
            return Err(crate::i18n::tr("Serial port is required"));
        }
        let port = if self.port.trim().is_empty() {
            None
        } else {
            Some(
                self.port
                    .parse::<u16>()
                    .map_err(|_| crate::i18n::tr("Invalid port"))?,
            )
        };
        let baud = self
            .baud
            .parse::<u32>()
            .map_err(|_| crate::i18n::tr("Invalid baud rate"))?;
        if self.kind == SessionKind::Serial && baud == 0 {
            return Err(crate::i18n::tr("Baud rate must be positive"));
        }
        let ssh_transport = matches!(self.kind, SessionKind::Ssh | SessionKind::Sftp);
        let network = matches!(
            self.kind,
            SessionKind::Ssh | SessionKind::Sftp | SessionKind::Telnet | SessionKind::Ftp
        );
        let terminal = !matches!(self.kind, SessionKind::Sftp | SessionKind::Ftp);
        let mut profile = self.base.clone().unwrap_or_default();
        profile.id = self.id.clone();
        profile.name = name;
        profile.kind = self.kind;
        profile.group_id = nonempty(&self.group_id);
        profile.encoding = terminal.then(|| nonempty(&self.encoding)).flatten();
        profile.backspace = (terminal && self.backspace_control_h).then(|| "controlH".into());
        profile.locale = (matches!(self.kind, SessionKind::Local | SessionKind::Ssh) && terminal)
            .then(|| nonempty(&self.locale))
            .flatten();
        profile.host = network.then(|| nonempty(&self.host)).flatten();
        profile.port = network.then_some(port).flatten();
        profile.username = network.then(|| nonempty(&self.username)).flatten();
        profile.auth = ssh_transport.then_some(self.auth);
        profile.password = network.then(|| nonempty(&self.password)).flatten();
        profile.private_key_path = ssh_transport.then(|| nonempty(&self.private_key)).flatten();
        profile.passphrase = ssh_transport.then(|| nonempty(&self.passphrase)).flatten();
        profile.shell = (self.kind == SessionKind::Local)
            .then(|| nonempty(&self.shell))
            .flatten();
        profile.cwd = (self.kind == SessionKind::Local)
            .then(|| nonempty(&self.cwd))
            .flatten();
        profile.port_name = (self.kind == SessionKind::Serial)
            .then(|| nonempty(&self.serial_port))
            .flatten();
        profile.baud_rate = (self.kind == SessionKind::Serial).then_some(baud);
        profile.data_bits = Some(self.data_bits);
        profile.stop_bits = Some(self.stop_bits);
        profile.parity = Some(self.parity.clone());
        profile.flow_control = Some(self.flow_control.clone());
        profile.legacy_compat = ssh_transport && self.legacy;
        profile.auto_sftp = (self.kind == SessionKind::Ssh).then_some(self.auto_sftp);
        profile.jump_profile_id = ssh_transport.then(|| nonempty(&self.jump_id)).flatten();
        profile.record = terminal && self.record;
        profile.record_dir = terminal.then(|| nonempty(&self.record_dir)).flatten();
        profile.confirm_close = (!self.confirm_close).then_some(false);
        profile.color = self.color.clone();
        Ok(profile)
    }

    fn switch_kind(&mut self, next: SessionKind) {
        if self.kind == next {
            return;
        }
        let was_default =
            self.port.trim().is_empty() || self.port.trim() == default_port(self.kind).to_string();
        self.kind = next;
        if was_default {
            self.port = default_port(next).to_string();
        }
        if next == SessionKind::Serial && !self.serial_ports_scanned {
            self.refresh_serial_ports();
        }
    }

    pub fn show(
        &mut self,
        ctx: &Context,
        groups: &[SessionGroup],
        profiles: &[SessionProfile],
    ) -> Option<ProfileAction> {
        let mut action = None;
        if !self.open {
            return None;
        }
        let mut close = false;
        let jump_choices = jump_host_choices(profiles, &self.id);
        let title = if self.editing {
            crate::i18n::tr("Edit Session")
        } else {
            crate::i18n::tr("New Session")
        };
        let width = dialog_width(ctx, 560.0);
        let body_height = (ctx.content_rect().height() - 240.0).max(160.0);
        let protocol_name = match self.kind {
            SessionKind::Ssh => "SSH".to_string(),
            SessionKind::Telnet => "Telnet".to_string(),
            SessionKind::Sftp => "SFTP".to_string(),
            SessionKind::Ftp => "FTP".to_string(),
            SessionKind::Local => crate::i18n::tr("Shell"),
            SessionKind::Serial => "Serial".to_string(),
        };
        let summary = match self.kind {
            SessionKind::Local => {
                let shell = if self.shell.trim().is_empty() {
                    std::env::var("SHELL").unwrap_or_else(|_| "$SHELL".into())
                } else {
                    self.shell.trim().to_string()
                };
                format!("{protocol_name} · {shell}")
            }
            SessionKind::Serial => {
                let port = self.serial_port.trim();
                if port.is_empty() {
                    crate::i18n::tr_with(
                        "{protocol} · no port selected",
                        &[("protocol", protocol_name)],
                    )
                } else {
                    let baud = if self.baud.trim().is_empty() {
                        "115200"
                    } else {
                        self.baud.trim()
                    };
                    format!("{protocol_name} · {port} · {baud} baud")
                }
            }
            _ => {
                let host = self.host.trim();
                if host.is_empty() {
                    crate::i18n::tr_with("{protocol} · no host yet", &[("protocol", protocol_name)])
                } else {
                    let user = self.username.trim();
                    let user_prefix = if user.is_empty() {
                        String::new()
                    } else {
                        format!("{user}@")
                    };
                    let port = if self.port.trim().is_empty() {
                        default_port(self.kind).to_string()
                    } else {
                        self.port.trim().to_string()
                    };
                    format!("{protocol_name} · {user_prefix}{host}:{port}")
                }
            }
        };
        let icon = session_protocol_icon(self.kind);
        let _response = dialog_modal(ctx, "profile-dialog").show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().button_padding = egui::vec2(12.0, 4.0);
            let badge_color = self
                .color
                .as_deref()
                .and_then(crate::theme::parse_css_color)
                .unwrap_or_else(|| ui.visuals().hyperlink_color);
            dialog_header_with(ui, &title, &summary, icon, badge_color, &mut close);
            dialog_section(ui, egui::Margin::symmetric(16, 14), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("profile-dialog-body")
                    .max_height(body_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        dialog_card(
                            ui,
                            crate::theme::icons::EDIT,
                            &crate::i18n::tr("Session"),
                            &crate::i18n::tr("Identity and protocol"),
                            |ui| {
                                form_field(
                                    ui,
                                    ui.available_width(),
                                    &crate::i18n::tr("Protocol"),
                                    |ui| {
                                        let full = ui.available_width();
                                        let gap = 8.0;
                                        let card_width = ((full - gap * 3.0) / 4.0).max(80.0);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = gap;
                                            if protocol_option(
                                                ui,
                                                card_width,
                                                crate::theme::icons::SERVER,
                                                &crate::i18n::tr("SSH / Telnet"),
                                                &crate::i18n::tr("Remote shell"),
                                                matches!(
                                                    self.kind,
                                                    SessionKind::Ssh | SessionKind::Telnet
                                                ),
                                            ) {
                                                let target = if matches!(
                                                    self.kind,
                                                    SessionKind::Ssh | SessionKind::Telnet
                                                ) {
                                                    self.kind
                                                } else {
                                                    SessionKind::Ssh
                                                };
                                                self.switch_kind(target);
                                            }
                                            if protocol_option(
                                                ui,
                                                card_width,
                                                crate::theme::icons::FOLDER,
                                                &crate::i18n::tr("(S)FTP"),
                                                &crate::i18n::tr("File transfer"),
                                                matches!(
                                                    self.kind,
                                                    SessionKind::Sftp | SessionKind::Ftp
                                                ),
                                            ) {
                                                let target = if matches!(
                                                    self.kind,
                                                    SessionKind::Sftp | SessionKind::Ftp
                                                ) {
                                                    self.kind
                                                } else {
                                                    SessionKind::Sftp
                                                };
                                                self.switch_kind(target);
                                            }
                                            if protocol_option(
                                                ui,
                                                card_width,
                                                crate::theme::icons::TERMINAL,
                                                &crate::i18n::tr("Shell"),
                                                &crate::i18n::tr("Local shell"),
                                                self.kind == SessionKind::Local,
                                            ) {
                                                self.switch_kind(SessionKind::Local);
                                            }
                                            if protocol_option(
                                                ui,
                                                card_width,
                                                crate::theme::icons::PLUG,
                                                &crate::i18n::tr("Serial"),
                                                &crate::i18n::tr("Device port"),
                                                self.kind == SessionKind::Serial,
                                            ) {
                                                self.switch_kind(SessionKind::Serial);
                                            }
                                        });
                                    },
                                );
                                ui.add_space(11.0);
                                form_row(ui, |ui, col| {
                                    form_field(ui, col, &crate::i18n::tr("Name"), |ui| {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.name).align(egui::Align2::LEFT_CENTER)
                                                .desired_width(ui.available_width())
                                                .hint_text(crate::i18n::tr(
                                                    "Optional display name",
                                                )),
                                        );
                                    });
                                    form_field(ui, col, &crate::i18n::tr("Color"), |ui| {
                                        color_picker(ui, &mut self.color);
                                    });
                                });
                                ui.add_space(11.0);
                                let group_list = group_choices(groups, self.kind);
                                let no_group_label = crate::i18n::tr_with(
                                    "{section} (no group)",
                                    &[(
                                        "section",
                                        crate::i18n::tr(crate::sender::kind_label(self.kind)),
                                    )],
                                );
                                form_field(
                                    ui,
                                    ui.available_width(),
                                    &crate::i18n::tr("Group"),
                                    |ui| {
                                        egui::ComboBox::from_id_salt("profile-group")
                                            .selected_text(if self.group_id.is_empty() {
                                                no_group_label.clone()
                                            } else {
                                                group_list
                                                    .iter()
                                                    .find(|(id, _)| id == &self.group_id)
                                                    .map(|(_, path)| path.clone())
                                                    .unwrap_or_else(|| {
                                                        crate::i18n::tr("No group")
                                                    })
                                            })
                                            .width(ui.available_width())
                                            .show_ui(ui, |ui| {
                                                ui.selectable_value(
                                                    &mut self.group_id,
                                                    String::new(),
                                                    no_group_label.clone(),
                                                );
                                                for (id, path) in &group_list {
                                                    ui.selectable_value(
                                                        &mut self.group_id,
                                                        id.clone(),
                                                        path,
                                                    );
                                                }
                                                if group_list.is_empty() {
                                                    ui.add_enabled(
                                                        false,
                                                        egui::Button::new(crate::i18n::tr(
                                                            "No groups yet",
                                                        )),
                                                    );
                                                }
                                            });
                                    },
                                );
                                if group_list.is_empty() {
                                    ui.add_space(5.0);
                                    field_hint(
                                        ui,
                                        &crate::i18n::tr(
                                            "Right-click a heading in the Session panel to create groups.",
                                        ),
                                    );
                                }
                            },
                        );
                        ui.add_space(14.0);
                        let kind = self.kind;
                        match kind {
                            SessionKind::Local => {
                                dialog_card(
                                    ui,
                                    crate::theme::icons::TERMINAL,
                                    &crate::i18n::tr("Local shell"),
                                    &crate::i18n::tr("Process and working directory"),
                                    |ui| {
                                        form_field(
                                            ui,
                                            ui.available_width(),
                                            &crate::i18n::tr("Shell"),
                                            |ui| {
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut self.shell).align(egui::Align2::LEFT_CENTER)
                                                        .desired_width(ui.available_width())
                                                        .hint_text("$SHELL"),
                                                );
                                            },
                                        );
                                        ui.add_space(11.0);
                                        form_field(
                                            ui,
                                            ui.available_width(),
                                            &crate::i18n::tr("Directory"),
                                            |ui| {
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut self.cwd).align(egui::Align2::LEFT_CENTER)
                                                        .desired_width(ui.available_width())
                                                        .hint_text(crate::i18n::tr(
                                                            "Home directory",
                                                        )),
                                                );
                                            },
                                        );
                                        ui.add_space(11.0);
                                        form_row(ui, |ui, col| {
                                            form_field(
                                                ui,
                                                col,
                                                &crate::i18n::tr("Encoding"),
                                                |ui| {
                                                    egui::ComboBox::from_id_salt(
                                                        "profile-encoding",
                                                    )
                                                    .selected_text(self.encoding.clone())
                                                    .width(ui.available_width())
                                                    .show_ui(ui, |ui| {
                                                        for encoding in [
                                                            "utf-8",
                                                            "gb18030",
                                                            "gbk",
                                                            "big5",
                                                            "shift_jis",
                                                            "euc-jp",
                                                            "euc-kr",
                                                            "windows-1252",
                                                            "windows-1251",
                                                        ] {
                                                            ui.selectable_value(
                                                                &mut self.encoding,
                                                                encoding.into(),
                                                                encoding,
                                                            );
                                                        }
                                                    });
                                                },
                                            );
                                            form_field(
                                                ui,
                                                col,
                                                &crate::i18n::tr("Backspace sends"),
                                                |ui| {
                                                    egui::ComboBox::from_id_salt(
                                                        "profile-backspace",
                                                    )
                                                    .selected_text(
                                                        if self.backspace_control_h {
                                                            "^H (BS, 0x08)"
                                                        } else {
                                                            "^? (DEL, 0x7f)"
                                                        },
                                                    )
                                                    .width(ui.available_width())
                                                    .show_ui(ui, |ui| {
                                                        ui.selectable_value(
                                                            &mut self.backspace_control_h,
                                                            false,
                                                            "^? (DEL, 0x7f)",
                                                        );
                                                        ui.selectable_value(
                                                            &mut self.backspace_control_h,
                                                            true,
                                                            "^H (BS, 0x08)",
                                                        );
                                                    });
                                                },
                                            );
                                        });
                                        ui.add_space(11.0);
                                        let col = form_col_width(ui);
                                        form_field(
                                            ui,
                                            col,
                                            &crate::i18n::tr("Locale"),
                                            |ui| {
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut self.locale).align(egui::Align2::LEFT_CENTER)
                                                        .desired_width(ui.available_width())
                                                        .hint_text(crate::i18n::tr(
                                                            "Automatic",
                                                        )),
                                                );
                                            },
                                        );
                                        ui.add_space(11.0);
                                        dialog_note(
                                            ui,
                                            false,
                                            &crate::i18n::tr(
                                                "The locale becomes the shell's LANG. Empty inherits the environment, with a UTF-8 locale filled in when the environment names none.",
                                            ),
                                        );
                                    },
                                );
                            }
                            SessionKind::Ssh | SessionKind::Telnet => {
                                let ssh = kind == SessionKind::Ssh;
                                let (section_title, section_subtitle) = if ssh {
                                    (
                                        crate::i18n::tr("SSH connection"),
                                        crate::i18n::tr("Server and authentication"),
                                    )
                                } else {
                                    (
                                        crate::i18n::tr("Telnet connection"),
                                        crate::i18n::tr(
                                            "Telnet · login typed at the server's prompt · unencrypted",
                                        ),
                                    )
                                };
                                dialog_card(
                                    ui,
                                    crate::theme::icons::SERVER,
                                    &section_title,
                                    &section_subtitle,
                                    |ui| {
                                        form_field(
                                            ui,
                                            ui.available_width(),
                                            &crate::i18n::tr("Protocol"),
                                            |ui| {
                                                let choices = vec![
                                                    (SessionKind::Ssh, "SSH".to_string()),
                                                    (
                                                        SessionKind::Telnet,
                                                        "Telnet".to_string(),
                                                    ),
                                                ];
                                                if let Some(next) =
                                                    kind_picker(ui, &choices, kind)
                                                {
                                                    self.switch_kind(next);
                                                }
                                            },
                                        );
                                        ui.add_space(11.0);
                                        form_row(ui, |ui, col| {
                                            form_field(
                                                ui,
                                                col,
                                                &crate::i18n::tr("Host"),
                                                |ui| {
                                                    ui.add(
                                                        egui::TextEdit::singleline(&mut self.host).align(egui::Align2::LEFT_CENTER)
                                                            .desired_width(ui.available_width())
                                                            .hint_text(if ssh {
                                                                "example.com"
                                                            } else {
                                                                "192.168.1.1"
                                                            }),
                                                    );
                                                },
                                            );
                                            form_field(
                                                ui,
                                                col,
                                                &crate::i18n::tr("Port"),
                                                |ui| {
                                                    ui.add(
                                                        egui::TextEdit::singleline(&mut self.port).align(egui::Align2::LEFT_CENTER)
                                                            .desired_width(ui.available_width()),
                                                    );
                                                },
                                            );
                                        });
                                        ui.add_space(11.0);
                                        if ssh {
                                            form_row(ui, |ui, col| {
                                                form_field(
                                                    ui,
                                                    col,
                                                    &crate::i18n::tr("Username"),
                                                    |ui| {
                                                        ui.add(
                                                            egui::TextEdit::singleline(
                                                                &mut self.username,
                                                            ).align(egui::Align2::LEFT_CENTER)
                                                            .desired_width(
                                                                ui.available_width(),
                                                            )
                                                            .hint_text("user"),
                                                        );
                                                    },
                                                );
                                                form_field(
                                                    ui,
                                                    col,
                                                    &crate::i18n::tr("Authentication"),
                                                    |ui| {
                                                        egui::ComboBox::from_id_salt(
                                                            "profile-auth",
                                                        )
                                                        .selected_text(match self.auth {
                                                            AuthKind::Password => {
                                                                crate::i18n::tr("Password")
                                                            }
                                                            AuthKind::PublicKey => {
                                                                crate::i18n::tr("Private key")
                                                            }
                                                            AuthKind::Agent => {
                                                                crate::i18n::tr("SSH agent")
                                                            }
                                                        })
                                                        .width(ui.available_width())
                                                        .show_ui(ui, |ui| {
                                                            ui.selectable_value(
                                                                &mut self.auth,
                                                                AuthKind::Password,
                                                                crate::i18n::tr("Password"),
                                                            );
                                                            ui.selectable_value(
                                                                &mut self.auth,
                                                                AuthKind::PublicKey,
                                                                crate::i18n::tr("Private key"),
                                                            );
                                                            ui.selectable_value(
                                                                &mut self.auth,
                                                                AuthKind::Agent,
                                                                crate::i18n::tr("SSH agent"),
                                                            );
                                                        });
                                                    },
                                                );
                                            });
                                            ui.add_space(11.0);
                                            if self.auth == AuthKind::PublicKey {
                                                form_field(
                                                    ui,
                                                    ui.available_width(),
                                                    &crate::i18n::tr("Private key"),
                                                    |ui| {
                                                        ui.horizontal(|ui| {
                                                            ui.spacing_mut().item_spacing.x = 8.0;
                                                            let browse_width = 84.0;
                                                            ui.add(
                                                                egui::TextEdit::singleline(
                                                                    &mut self.private_key,
                                                                ).align(egui::Align2::LEFT_CENTER)
                                                                .desired_width(
                                                                    (ui.available_width()
                                                                        - browse_width
                                                                        - 8.0)
                                                                        .max(80.0),
                                                                ),
                                                            );
                                                            if dialog_button(
                                                                ui,
                                                                &crate::i18n::tr("Browse…"),
                                                            )
                                                            .clicked()
                                                                && let Some(path) =
                                                                    rfd::FileDialog::new()
                                                                        .pick_file()
                                                            {
                                                                self.private_key =
                                                                    path.display().to_string();
                                                            }
                                                        });
                                                    },
                                                );
                                                ui.add_space(11.0);
                                                form_field(
                                                    ui,
                                                    ui.available_width(),
                                                    &crate::i18n::tr("Key passphrase"),
                                                    |ui| {
                                                        ui.add(
                                                            egui::TextEdit::singleline(
                                                                &mut self.passphrase,
                                                            ).align(egui::Align2::LEFT_CENTER)
                                                            .password(true)
                                                            .desired_width(
                                                                ui.available_width(),
                                                            ),
                                                        );
                                                    },
                                                );
                                                ui.add_space(11.0);
                                            } else if self.auth == AuthKind::Password {
                                                form_field(
                                                    ui,
                                                    ui.available_width(),
                                                    &crate::i18n::tr("Password"),
                                                    |ui| {
                                                        ui.add(
                                                            egui::TextEdit::singleline(
                                                                &mut self.password,
                                                            ).align(egui::Align2::LEFT_CENTER)
                                                            .password(true)
                                                            .desired_width(
                                                                ui.available_width(),
                                                            )
                                                            .hint_text(crate::i18n::tr(
                                                                "Ask on connect",
                                                            )),
                                                        );
                                                    },
                                                );
                                                ui.add_space(11.0);
                                            }
                                            form_field(
                                                ui,
                                                ui.available_width(),
                                                &crate::i18n::tr("Jump host"),
                                                |ui| {
                                                    let jump_label = if self.jump_id.is_empty() {
                                                        crate::i18n::tr(
                                                            "None — connect directly",
                                                        )
                                                    } else if let Some(profile) = jump_choices
                                                        .iter()
                                                        .find(|p| p.id == self.jump_id)
                                                    {
                                                        describe_jump(profile)
                                                    } else if profiles
                                                        .iter()
                                                        .any(|p| p.id == self.jump_id)
                                                    {
                                                        crate::i18n::tr("(unavailable)")
                                                    } else {
                                                        crate::i18n::tr("(deleted session)")
                                                    };
                                                    egui::ComboBox::from_id_salt("profile-jump")
                                                        .selected_text(jump_label)
                                                        .width(ui.available_width())
                                                        .show_ui(ui, |ui| {
                                                            ui.selectable_value(
                                                                &mut self.jump_id,
                                                                String::new(),
                                                                crate::i18n::tr(
                                                                    "None — connect directly",
                                                                ),
                                                            );
                                                            if !self.jump_id.is_empty()
                                                                && !jump_choices
                                                                    .iter()
                                                                    .any(|p| {
                                                                        p.id == self.jump_id
                                                                    })
                                                            {
                                                                let current = if profiles
                                                                    .iter()
                                                                    .any(|p| {
                                                                        p.id == self.jump_id
                                                                    })
                                                                {
                                                                    crate::i18n::tr(
                                                                        "(unavailable)",
                                                                    )
                                                                } else {
                                                                    crate::i18n::tr(
                                                                        "(deleted session)",
                                                                    )
                                                                };
                                                                let current_id =
                                                                    self.jump_id.clone();
                                                                ui.selectable_value(
                                                                    &mut self.jump_id,
                                                                    current_id,
                                                                    current,
                                                                );
                                                            }
                                                            for profile in &jump_choices {
                                                                ui.selectable_value(
                                                                    &mut self.jump_id,
                                                                    profile.id.clone(),
                                                                    describe_jump(profile),
                                                                );
                                                            }
                                                        });
                                                },
                                            );
                                            ui.add_space(11.0);
                                            dialog_note(
                                                ui,
                                                false,
                                                &crate::i18n::tr(
                                                    "Connect through a saved SSH session (ProxyJump) to reach a host that is only visible from its network.",
                                                ),
                                            );
                                            ui.add_space(11.0);
                                        } else {
                                            form_row(ui, |ui, col| {
                                                form_field(
                                                    ui,
                                                    col,
                                                    &crate::i18n::tr("Username"),
                                                    |ui| {
                                                        ui.add(
                                                            egui::TextEdit::singleline(
                                                                &mut self.username,
                                                            ).align(egui::Align2::LEFT_CENTER)
                                                            .desired_width(
                                                                ui.available_width(),
                                                            )
                                                            .hint_text(crate::i18n::tr(
                                                                "Optional",
                                                            )),
                                                        );
                                                    },
                                                );
                                                form_field(
                                                    ui,
                                                    col,
                                                    &crate::i18n::tr("Password"),
                                                    |ui| {
                                                        ui.add(
                                                            egui::TextEdit::singleline(
                                                                &mut self.password,
                                                            ).align(egui::Align2::LEFT_CENTER)
                                                            .password(true)
                                                            .desired_width(
                                                                ui.available_width(),
                                                            )
                                                            .hint_text(crate::i18n::tr(
                                                                "Optional",
                                                            )),
                                                        );
                                                    },
                                                );
                                            });
                                            ui.add_space(11.0);
                                            dialog_note(
                                                ui,
                                                false,
                                                &crate::i18n::tr(
                                                    "When the device prints a login prompt (Username:, login:, Password:) within a minute of connecting, the saved answer is typed for you, once. Leave a field empty to type it yourself.",
                                                ),
                                            );
                                            ui.add_space(11.0);
                                        }
                                        if ssh {
                                            let mut legacy_changed = false;
                                            legacy_changed |= ui
                                                .checkbox(
                                                    &mut self.legacy,
                                                    crate::i18n::tr(
                                                        "Legacy device compatibility (SHA-1 kex, CBC, ssh-rsa, non-standard host keys)",
                                                    ),
                                                )
                                                .changed();
                                            if legacy_changed && self.legacy {
                                                self.auto_sftp = false;
                                            }
                                            ui.add_space(6.0);
                                            ui.checkbox(
                                                &mut self.auto_sftp,
                                                crate::i18n::tr(
                                                    "Connect SFTP automatically (browse this server's files in the Filer)",
                                                ),
                                            );
                                            if self.legacy {
                                                ui.add_space(11.0);
                                                dialog_note(
                                                    ui,
                                                    true,
                                                    &crate::i18n::tr(
                                                        "This compatibility mode accepts cryptography old firmware can do — SHA-1 algorithms, or host keys encoded in violation of RFC 4251. Keep it off unless this device needs it.",
                                                    ),
                                                );
                                            }
                                            if self.legacy && !self.auto_sftp {
                                                ui.add_space(11.0);
                                                dialog_note(
                                                    ui,
                                                    false,
                                                    &crate::i18n::tr(
                                                        "SFTP stays off for legacy devices because their SFTP subsystem may hang or be missing. Tick the box above to browse the server's files anyway.",
                                                    ),
                                                );
                                            }
                                            ui.add_space(11.0);
                                            let col = form_col_width(ui);
                                            form_row(ui, |ui, col| {
                                                form_field(
                                                    ui,
                                                    col,
                                                    &crate::i18n::tr("Encoding"),
                                                    |ui| {
                                                        egui::ComboBox::from_id_salt(
                                                            "profile-encoding",
                                                        )
                                                        .selected_text(self.encoding.clone())
                                                        .width(ui.available_width())
                                                        .show_ui(ui, |ui| {
                                                            for encoding in [
                                                                "utf-8",
                                                                "gb18030",
                                                                "gbk",
                                                                "big5",
                                                                "shift_jis",
                                                                "euc-jp",
                                                                "euc-kr",
                                                                "windows-1252",
                                                                "windows-1251",
                                                            ] {
                                                                ui.selectable_value(
                                                                    &mut self.encoding,
                                                                    encoding.into(),
                                                                    encoding,
                                                                );
                                                            }
                                                        });
                                                    },
                                                );
                                                form_field(
                                                    ui,
                                                    col,
                                                    &crate::i18n::tr("Backspace sends"),
                                                    |ui| {
                                                        egui::ComboBox::from_id_salt(
                                                            "profile-backspace",
                                                        )
                                                        .selected_text(
                                                            if self.backspace_control_h {
                                                                "^H (BS, 0x08)"
                                                            } else {
                                                                "^? (DEL, 0x7f)"
                                                            },
                                                        )
                                                        .width(ui.available_width())
                                                        .show_ui(ui, |ui| {
                                                            ui.selectable_value(
                                                                &mut self.backspace_control_h,
                                                                false,
                                                                "^? (DEL, 0x7f)",
                                                            );
                                                            ui.selectable_value(
                                                                &mut self.backspace_control_h,
                                                                true,
                                                                "^H (BS, 0x08)",
                                                            );
                                                        });
                                                    },
                                                );
                                            });
                                            ui.add_space(11.0);
                                            form_field(
                                                ui,
                                                col,
                                                &crate::i18n::tr("Locale"),
                                                |ui| {
                                                    ui.add(
                                                        egui::TextEdit::singleline(
                                                            &mut self.locale,
                                                        ).align(egui::Align2::LEFT_CENTER)
                                                        .desired_width(ui.available_width())
                                                        .hint_text(crate::i18n::tr(
                                                            "Automatic",
                                                        )),
                                                    );
                                                },
                                            );
                                            ui.add_space(11.0);
                                            dialog_note(
                                                ui,
                                                false,
                                                &crate::i18n::tr(
                                                    "The locale is sent as LANG when the shell starts, so a server with AcceptEnv LANG prints file names in UTF-8 instead of octal escapes. Empty keeps the server's default.",
                                                ),
                                            );
                                        } else {
                                            form_row(ui, |ui, col| {
                                                form_field(
                                                    ui,
                                                    col,
                                                    &crate::i18n::tr("Encoding"),
                                                    |ui| {
                                                        egui::ComboBox::from_id_salt(
                                                            "profile-encoding",
                                                        )
                                                        .selected_text(self.encoding.clone())
                                                        .width(ui.available_width())
                                                        .show_ui(ui, |ui| {
                                                            for encoding in [
                                                                "utf-8",
                                                                "gb18030",
                                                                "gbk",
                                                                "big5",
                                                                "shift_jis",
                                                                "euc-jp",
                                                                "euc-kr",
                                                                "windows-1252",
                                                                "windows-1251",
                                                            ] {
                                                                ui.selectable_value(
                                                                    &mut self.encoding,
                                                                    encoding.into(),
                                                                    encoding,
                                                                );
                                                            }
                                                        });
                                                    },
                                                );
                                                form_field(
                                                    ui,
                                                    col,
                                                    &crate::i18n::tr("Backspace sends"),
                                                    |ui| {
                                                        egui::ComboBox::from_id_salt(
                                                            "profile-backspace",
                                                        )
                                                        .selected_text(
                                                            if self.backspace_control_h {
                                                                "^H (BS, 0x08)"
                                                            } else {
                                                                "^? (DEL, 0x7f)"
                                                            },
                                                        )
                                                        .width(ui.available_width())
                                                        .show_ui(ui, |ui| {
                                                            ui.selectable_value(
                                                                &mut self.backspace_control_h,
                                                                false,
                                                                "^? (DEL, 0x7f)",
                                                            );
                                                            ui.selectable_value(
                                                                &mut self.backspace_control_h,
                                                                true,
                                                                "^H (BS, 0x08)",
                                                            );
                                                        });
                                                    },
                                                );
                                            });
                                            ui.add_space(11.0);
                                            dialog_note(
                                                ui,
                                                false,
                                                &crate::i18n::tr(
                                                    "Port 23 opens with the usual telnet negotiation. On any other port the connection stays plain until the server negotiates, so text services such as HTTP or SMTP can be tested too; lines are edited and echoed locally until the server echoes them itself.",
                                                ),
                                            );
                                            ui.add_space(11.0);
                                            dialog_note(
                                                ui,
                                                true,
                                                &crate::i18n::tr(
                                                    "Telnet sends everything you type, passwords included, without encryption. Use it only on a trusted network — choose SSH when the device supports it.",
                                                ),
                                            );
                                        }
                                    },
                                );
                            }
                            SessionKind::Sftp | SessionKind::Ftp => {
                                let sftp = kind == SessionKind::Sftp;
                                let subtitle = if sftp {
                                    crate::i18n::tr(
                                        "SFTP · encrypted file transfer over SSH",
                                    )
                                } else {
                                    crate::i18n::tr("FTP · passive mode · unencrypted")
                                };
                                dialog_card(
                                    ui,
                                    crate::theme::icons::FOLDER,
                                    &crate::i18n::tr("(S)FTP connection"),
                                    &subtitle,
                                    |ui| {
                                        form_field(
                                            ui,
                                            ui.available_width(),
                                            &crate::i18n::tr("Protocol"),
                                            |ui| {
                                                let choices = vec![
                                                    (
                                                        SessionKind::Sftp,
                                                        crate::i18n::tr("SFTP (over SSH)"),
                                                    ),
                                                    (
                                                        SessionKind::Ftp,
                                                        "FTP".to_string(),
                                                    ),
                                                ];
                                                if let Some(next) =
                                                    kind_picker(ui, &choices, kind)
                                                {
                                                    self.switch_kind(next);
                                                }
                                            },
                                        );
                                        ui.add_space(11.0);
                                        form_row(ui, |ui, col| {
                                            form_field(
                                                ui,
                                                col,
                                                &crate::i18n::tr("Host"),
                                                |ui| {
                                                    ui.add(
                                                        egui::TextEdit::singleline(&mut self.host).align(egui::Align2::LEFT_CENTER)
                                                            .desired_width(ui.available_width())
                                                            .hint_text(if sftp {
                                                                "sftp.example.com"
                                                            } else {
                                                                "ftp.example.com"
                                                            }),
                                                    );
                                                },
                                            );
                                            form_field(
                                                ui,
                                                col,
                                                &crate::i18n::tr("Port"),
                                                |ui| {
                                                    ui.add(
                                                        egui::TextEdit::singleline(&mut self.port).align(egui::Align2::LEFT_CENTER)
                                                            .desired_width(ui.available_width()),
                                                    );
                                                },
                                            );
                                        });
                                        ui.add_space(11.0);
                                        if sftp {
                                            form_row(ui, |ui, col| {
                                                form_field(
                                                    ui,
                                                    col,
                                                    &crate::i18n::tr("Username"),
                                                    |ui| {
                                                        ui.add(
                                                            egui::TextEdit::singleline(
                                                                &mut self.username,
                                                            ).align(egui::Align2::LEFT_CENTER)
                                                            .desired_width(
                                                                ui.available_width(),
                                                            )
                                                            .hint_text("user"),
                                                        );
                                                    },
                                                );
                                                form_field(
                                                    ui,
                                                    col,
                                                    &crate::i18n::tr("Authentication"),
                                                    |ui| {
                                                        egui::ComboBox::from_id_salt(
                                                            "profile-auth",
                                                        )
                                                        .selected_text(match self.auth {
                                                            AuthKind::Password => {
                                                                crate::i18n::tr("Password")
                                                            }
                                                            AuthKind::PublicKey => {
                                                                crate::i18n::tr("Private key")
                                                            }
                                                            AuthKind::Agent => {
                                                                crate::i18n::tr("SSH agent")
                                                            }
                                                        })
                                                        .width(ui.available_width())
                                                        .show_ui(ui, |ui| {
                                                            ui.selectable_value(
                                                                &mut self.auth,
                                                                AuthKind::Password,
                                                                crate::i18n::tr("Password"),
                                                            );
                                                            ui.selectable_value(
                                                                &mut self.auth,
                                                                AuthKind::PublicKey,
                                                                crate::i18n::tr("Private key"),
                                                            );
                                                            ui.selectable_value(
                                                                &mut self.auth,
                                                                AuthKind::Agent,
                                                                crate::i18n::tr("SSH agent"),
                                                            );
                                                        });
                                                    },
                                                );
                                            });
                                            ui.add_space(11.0);
                                            if self.auth == AuthKind::PublicKey {
                                                form_field(
                                                    ui,
                                                    ui.available_width(),
                                                    &crate::i18n::tr("Private key"),
                                                    |ui| {
                                                        ui.horizontal(|ui| {
                                                            ui.spacing_mut().item_spacing.x = 8.0;
                                                            let browse_width = 84.0;
                                                            ui.add(
                                                                egui::TextEdit::singleline(
                                                                    &mut self.private_key,
                                                                ).align(egui::Align2::LEFT_CENTER)
                                                                .desired_width(
                                                                    (ui.available_width()
                                                                        - browse_width
                                                                        - 8.0)
                                                                        .max(80.0),
                                                                ),
                                                            );
                                                            if dialog_button(
                                                                ui,
                                                                &crate::i18n::tr("Browse…"),
                                                            )
                                                            .clicked()
                                                                && let Some(path) =
                                                                    rfd::FileDialog::new()
                                                                        .pick_file()
                                                            {
                                                                self.private_key =
                                                                    path.display().to_string();
                                                            }
                                                        });
                                                    },
                                                );
                                                ui.add_space(11.0);
                                                form_field(
                                                    ui,
                                                    ui.available_width(),
                                                    &crate::i18n::tr("Key passphrase"),
                                                    |ui| {
                                                        ui.add(
                                                            egui::TextEdit::singleline(
                                                                &mut self.passphrase,
                                                            ).align(egui::Align2::LEFT_CENTER)
                                                            .password(true)
                                                            .desired_width(
                                                                ui.available_width(),
                                                            ),
                                                        );
                                                    },
                                                );
                                                ui.add_space(11.0);
                                            } else if self.auth == AuthKind::Password {
                                                form_field(
                                                    ui,
                                                    ui.available_width(),
                                                    &crate::i18n::tr("Password"),
                                                    |ui| {
                                                        ui.add(
                                                            egui::TextEdit::singleline(
                                                                &mut self.password,
                                                            ).align(egui::Align2::LEFT_CENTER)
                                                            .password(true)
                                                            .desired_width(
                                                                ui.available_width(),
                                                            )
                                                            .hint_text(crate::i18n::tr(
                                                                "Ask on connect",
                                                            )),
                                                        );
                                                    },
                                                );
                                                ui.add_space(11.0);
                                            }
                                            form_field(
                                                ui,
                                                ui.available_width(),
                                                &crate::i18n::tr("Jump host"),
                                                |ui| {
                                                    let jump_label = if self.jump_id.is_empty() {
                                                        crate::i18n::tr(
                                                            "None — connect directly",
                                                        )
                                                    } else if let Some(profile) = jump_choices
                                                        .iter()
                                                        .find(|p| p.id == self.jump_id)
                                                    {
                                                        describe_jump(profile)
                                                    } else if profiles
                                                        .iter()
                                                        .any(|p| p.id == self.jump_id)
                                                    {
                                                        crate::i18n::tr("(unavailable)")
                                                    } else {
                                                        crate::i18n::tr("(deleted session)")
                                                    };
                                                    egui::ComboBox::from_id_salt("profile-jump")
                                                        .selected_text(jump_label)
                                                        .width(ui.available_width())
                                                        .show_ui(ui, |ui| {
                                                            ui.selectable_value(
                                                                &mut self.jump_id,
                                                                String::new(),
                                                                crate::i18n::tr(
                                                                    "None — connect directly",
                                                                ),
                                                            );
                                                            if !self.jump_id.is_empty()
                                                                && !jump_choices
                                                                    .iter()
                                                                    .any(|p| {
                                                                        p.id == self.jump_id
                                                                    })
                                                            {
                                                                let current = if profiles
                                                                    .iter()
                                                                    .any(|p| {
                                                                        p.id == self.jump_id
                                                                    })
                                                                {
                                                                    crate::i18n::tr(
                                                                        "(unavailable)",
                                                                    )
                                                                } else {
                                                                    crate::i18n::tr(
                                                                        "(deleted session)",
                                                                    )
                                                                };
                                                                let current_id =
                                                                    self.jump_id.clone();
                                                                ui.selectable_value(
                                                                    &mut self.jump_id,
                                                                    current_id,
                                                                    current,
                                                                );
                                                            }
                                                            for profile in &jump_choices {
                                                                ui.selectable_value(
                                                                    &mut self.jump_id,
                                                                    profile.id.clone(),
                                                                    describe_jump(profile),
                                                                );
                                                            }
                                                        });
                                                },
                                            );
                                            ui.add_space(11.0);
                                            dialog_note(
                                                ui,
                                                false,
                                                &crate::i18n::tr(
                                                    "Connect through a saved SSH session (ProxyJump) to reach a host that is only visible from its network.",
                                                ),
                                            );
                                            ui.add_space(11.0);
                                            let mut legacy_changed = false;
                                            legacy_changed |= ui
                                                .checkbox(
                                                    &mut self.legacy,
                                                    crate::i18n::tr(
                                                        "Legacy device compatibility (SHA-1 kex, CBC, ssh-rsa, non-standard host keys)",
                                                    ),
                                                )
                                                .changed();
                                            if legacy_changed && self.legacy {
                                                self.auto_sftp = false;
                                            }
                                            if self.legacy {
                                                ui.add_space(11.0);
                                                dialog_note(
                                                    ui,
                                                    true,
                                                    &crate::i18n::tr(
                                                        "This compatibility mode accepts cryptography old firmware can do — SHA-1 algorithms, or host keys encoded in violation of RFC 4251. Keep it off unless this device needs it.",
                                                    ),
                                                );
                                            }
                                        } else {
                                            form_row(ui, |ui, col| {
                                                form_field(
                                                    ui,
                                                    col,
                                                    &crate::i18n::tr("Username"),
                                                    |ui| {
                                                        ui.add(
                                                            egui::TextEdit::singleline(
                                                                &mut self.username,
                                                            ).align(egui::Align2::LEFT_CENTER)
                                                            .desired_width(
                                                                ui.available_width(),
                                                            )
                                                            .hint_text("anonymous"),
                                                        );
                                                    },
                                                );
                                                form_field(
                                                    ui,
                                                    col,
                                                    &crate::i18n::tr("Password"),
                                                    |ui| {
                                                        ui.add(
                                                            egui::TextEdit::singleline(
                                                                &mut self.password,
                                                            ).align(egui::Align2::LEFT_CENTER)
                                                            .password(true)
                                                            .desired_width(
                                                                ui.available_width(),
                                                            )
                                                            .hint_text(crate::i18n::tr(
                                                                "Optional for anonymous FTP",
                                                            )),
                                                        );
                                                    },
                                                );
                                            });
                                            ui.add_space(11.0);
                                            dialog_note(
                                                ui,
                                                true,
                                                &crate::i18n::tr(
                                                    "Standard FTP sends credentials and file contents without encryption. Use it only on a trusted network — choose SFTP when transport security is required.",
                                                ),
                                            );
                                        }
                                    },
                                );
                            }
                            SessionKind::Serial => {
                                let parity_code = match self.parity.as_str() {
                                    "odd" => "O",
                                    "even" => "E",
                                    _ => "N",
                                };
                                let flow = if self.flow_control.is_empty()
                                    || self.flow_control == "none"
                                {
                                    crate::i18n::tr(" · no flow control")
                                } else if self.flow_control == "software" {
                                    format!(
                                        " · {}",
                                        crate::i18n::tr_with(
                                            "{mode} flow",
                                            &[(
                                                "mode",
                                                crate::i18n::tr("XON/XOFF (software)"),
                                            )],
                                        )
                                    )
                                } else {
                                    format!(
                                        " · {}",
                                        crate::i18n::tr_with(
                                            "{mode} flow",
                                            &[(
                                                "mode",
                                                crate::i18n::tr("RTS/CTS (hardware)"),
                                            )],
                                        )
                                    )
                                };
                                let subtitle = format!(
                                    "{}-{}-{}{}",
                                    self.data_bits, parity_code, self.stop_bits, flow
                                );
                                dialog_card(
                                    ui,
                                    crate::theme::icons::PLUG,
                                    &crate::i18n::tr("Serial connection"),
                                    &subtitle,
                                    |ui| {
                                        form_field(
                                            ui,
                                            ui.available_width(),
                                            &crate::i18n::tr("Port"),
                                            |ui| {
                                                let current = self.serial_port.clone();
                                                let selected = if current.is_empty() {
                                                    crate::i18n::tr("Select a port…")
                                                } else if let Some(port) = self
                                                    .serial_ports
                                                    .iter()
                                                    .find(|p| p.port_name == current)
                                                {
                                                    describe_serial_port(port)
                                                } else {
                                                    current.clone()
                                                };
                                                let mut options: Vec<(String, String)> = self
                                                    .serial_ports
                                                    .iter()
                                                    .map(|port| {
                                                        (
                                                            port.port_name.clone(),
                                                            describe_serial_port(port),
                                                        )
                                                    })
                                                    .collect();
                                                if !current.is_empty()
                                                    && !options
                                                        .iter()
                                                        .any(|(name, _)| name == &current)
                                                {
                                                    options.push((
                                                        current.clone(),
                                                        current.clone(),
                                                    ));
                                                }
                                                let hint = self
                                                    .serial_ports
                                                    .iter()
                                                    .find(|p| p.port_name == current)
                                                    .and_then(|p| p.description.clone())
                                                    .unwrap_or_else(|| {
                                                        if self.serial_ports.is_empty() {
                                                            crate::i18n::tr(
                                                                "No serial ports detected. Refresh to scan again.",
                                                            )
                                                        } else {
                                                            crate::i18n::tr(
                                                                "Choose a detected COM or TTY device.",
                                                            )
                                                        }
                                                    });
                                                let (fill, border) = {
                                                    let visuals = ui.visuals();
                                                    (
                                                        visuals.window_fill,
                                                        visuals
                                                            .widgets
                                                            .hovered
                                                            .bg_stroke
                                                            .color,
                                                    )
                                                };
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 8.0;
                                                    let refresh_width = 32.0;
                                                    egui::ComboBox::from_id_salt(
                                                        "profile-serial-port",
                                                    )
                                                    .selected_text(selected)
                                                    .width(
                                                        (ui.available_width()
                                                            - refresh_width
                                                            - 8.0)
                                                            .max(120.0),
                                                    )
                                                    .show_ui(ui, |ui| {
                                                        ui.selectable_value(
                                                            &mut self.serial_port,
                                                            String::new(),
                                                            crate::i18n::tr(
                                                                "Select a port…",
                                                            ),
                                                        );
                                                        for (name, label) in &options {
                                                            ui.selectable_value(
                                                                &mut self.serial_port,
                                                                name.clone(),
                                                                label,
                                                            );
                                                        }
                                                    });
                                                    let refresh = ui
                                                        .add_sized(
                                                            [refresh_width, 30.0],
                                                            egui::Button::new(
                                                                egui::RichText::new(
                                                                    crate::theme::icons::REFRESH,
                                                                )
                                                                .family(
                                                                    egui::FontFamily::Name(
                                                                        crate::theme::ICON_FONT
                                                                            .into(),
                                                                    ),
                                                                )
                                                                .size(14.0),
                                                            )
                                                            .fill(fill)
                                                            .stroke(egui::Stroke::new(
                                                                1.0, border,
                                                            ))
                                                            .corner_radius(6),
                                                        )
                                                        .on_hover_text(crate::i18n::tr(
                                                            "Refresh serial ports",
                                                        ));
                                                    if refresh.clicked() {
                                                        self.refresh_serial_ports();
                                                    }
                                                });
                                                ui.add_space(5.0);
                                                field_hint(ui, &hint);
                                            },
                                        );
                                        ui.add_space(11.0);
                                        form_field(
                                            ui,
                                            ui.available_width(),
                                            &crate::i18n::tr("Baud rate"),
                                            |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    ui.add(
                                                        egui::TextEdit::singleline(&mut self.baud).align(egui::Align2::LEFT_CENTER)
                                                            .desired_width(120.0),
                                                    );
                                                    let weak = ui.visuals().weak_text_color();
                                                    ui.label(
                                                        egui::RichText::new("baud")
                                                            .size(11.0)
                                                            .color(weak),
                                                    );
                                                });
                                                ui.add_space(5.0);
                                                field_hint(
                                                    ui,
                                                    &crate::i18n::tr(
                                                        "Select a common value or enter any custom positive integer.",
                                                    ),
                                                );
                                            },
                                        );
                                        ui.add_space(11.0);
                                        form_row(ui, |ui, col| {
                                            form_field(
                                                ui,
                                                col,
                                                &crate::i18n::tr("Data bits"),
                                                |ui| {
                                                    egui::ComboBox::from_id_salt(
                                                        "serial-data-bits",
                                                    )
                                                    .selected_text(crate::i18n::tr_with(
                                                        "{bits} bits",
                                                        &[(
                                                            "bits",
                                                            self.data_bits.to_string(),
                                                        )],
                                                    ))
                                                    .width(ui.available_width())
                                                    .show_ui(ui, |ui| {
                                                        for bits in [5_u8, 6, 7, 8] {
                                                            ui.selectable_value(
                                                                &mut self.data_bits,
                                                                bits,
                                                                crate::i18n::tr_with(
                                                                    "{bits} bits",
                                                                    &[(
                                                                        "bits",
                                                                        bits.to_string(),
                                                                    )],
                                                                ),
                                                            );
                                                        }
                                                    });
                                                },
                                            );
                                            form_field(
                                                ui,
                                                col,
                                                &crate::i18n::tr("Stop bits"),
                                                |ui| {
                                                    egui::ComboBox::from_id_salt(
                                                        "serial-stop-bits",
                                                    )
                                                    .selected_text(match self.stop_bits {
                                                        2 => crate::i18n::tr("2 bits"),
                                                        _ => crate::i18n::tr("1 bit"),
                                                    })
                                                    .width(ui.available_width())
                                                    .show_ui(ui, |ui| {
                                                        ui.selectable_value(
                                                            &mut self.stop_bits,
                                                            1,
                                                            crate::i18n::tr("1 bit"),
                                                        );
                                                        ui.selectable_value(
                                                            &mut self.stop_bits,
                                                            2,
                                                            crate::i18n::tr("2 bits"),
                                                        );
                                                    });
                                                },
                                            );
                                        });
                                        ui.add_space(11.0);
                                        form_row(ui, |ui, col| {
                                            form_field(
                                                ui,
                                                col,
                                                &crate::i18n::tr("Parity"),
                                                |ui| {
                                                    egui::ComboBox::from_id_salt(
                                                        "serial-parity",
                                                    )
                                                    .selected_text(match self.parity.as_str() {
                                                        "odd" => crate::i18n::tr("Odd (O)"),
                                                        "even" => crate::i18n::tr("Even (E)"),
                                                        _ => crate::i18n::tr("None (N)"),
                                                    })
                                                    .width(ui.available_width())
                                                    .show_ui(ui, |ui| {
                                                        for (value, label) in [
                                                            (
                                                                "none",
                                                                crate::i18n::tr("None (N)"),
                                                            ),
                                                            (
                                                                "odd",
                                                                crate::i18n::tr("Odd (O)"),
                                                            ),
                                                            (
                                                                "even",
                                                                crate::i18n::tr("Even (E)"),
                                                            ),
                                                        ] {
                                                            ui.selectable_value(
                                                                &mut self.parity,
                                                                value.to_string(),
                                                                label,
                                                            );
                                                        }
                                                    });
                                                },
                                            );
                                            form_field(
                                                ui,
                                                col,
                                                &crate::i18n::tr("Flow control"),
                                                |ui| {
                                                    egui::ComboBox::from_id_salt("serial-flow")
                                                        .selected_text(
                                                            match self.flow_control.as_str() {
                                                                "software" => {
                                                                    crate::i18n::tr(
                                                                        "XON/XOFF (software)",
                                                                    )
                                                                }
                                                                "hardware" => {
                                                                    crate::i18n::tr(
                                                                        "RTS/CTS (hardware)",
                                                                    )
                                                                }
                                                                _ => crate::i18n::tr("None"),
                                                            },
                                                        )
                                                        .width(ui.available_width())
                                                        .show_ui(ui, |ui| {
                                                            for (value, label) in [
                                                                (
                                                                    "none",
                                                                    crate::i18n::tr("None"),
                                                                ),
                                                                (
                                                                    "software",
                                                                    crate::i18n::tr(
                                                                        "XON/XOFF (software)",
                                                                    ),
                                                                ),
                                                                (
                                                                    "hardware",
                                                                    crate::i18n::tr(
                                                                        "RTS/CTS (hardware)",
                                                                    ),
                                                                ),
                                                            ] {
                                                                ui.selectable_value(
                                                                    &mut self.flow_control,
                                                                    value.to_string(),
                                                                    label,
                                                                );
                                                            }
                                                        });
                                                },
                                            );
                                        });
                                        ui.add_space(11.0);
                                        form_row(ui, |ui, col| {
                                            form_field(
                                                ui,
                                                col,
                                                &crate::i18n::tr("Encoding"),
                                                |ui| {
                                                    egui::ComboBox::from_id_salt(
                                                        "profile-encoding",
                                                    )
                                                    .selected_text(self.encoding.clone())
                                                    .width(ui.available_width())
                                                    .show_ui(ui, |ui| {
                                                        for encoding in [
                                                            "utf-8",
                                                            "gb18030",
                                                            "gbk",
                                                            "big5",
                                                            "shift_jis",
                                                            "euc-jp",
                                                            "euc-kr",
                                                            "windows-1252",
                                                            "windows-1251",
                                                        ] {
                                                            ui.selectable_value(
                                                                &mut self.encoding,
                                                                encoding.into(),
                                                                encoding,
                                                            );
                                                        }
                                                    });
                                                },
                                            );
                                            form_field(
                                                ui,
                                                col,
                                                &crate::i18n::tr("Backspace sends"),
                                                |ui| {
                                                    egui::ComboBox::from_id_salt(
                                                        "profile-backspace",
                                                    )
                                                    .selected_text(
                                                        if self.backspace_control_h {
                                                            "^H (BS, 0x08)"
                                                        } else {
                                                            "^? (DEL, 0x7f)"
                                                        },
                                                    )
                                                    .width(ui.available_width())
                                                    .show_ui(ui, |ui| {
                                                        ui.selectable_value(
                                                            &mut self.backspace_control_h,
                                                            false,
                                                            "^? (DEL, 0x7f)",
                                                        );
                                                        ui.selectable_value(
                                                            &mut self.backspace_control_h,
                                                            true,
                                                            "^H (BS, 0x08)",
                                                        );
                                                    });
                                                },
                                            );
                                        });
                                    },
                                );
                            }
                        }
                        ui.add_space(14.0);
                        dialog_card(
                            ui,
                            crate::theme::icons::WATCH,
                            &crate::i18n::tr("Session behavior"),
                            &crate::i18n::tr("Closing and recording"),
                            |ui| {
                                if ui
                                    .checkbox(
                                        &mut self.confirm_close,
                                        crate::i18n::tr("Confirm before closing a session"),
                                    )
                                    .changed()
                                {
                                    self.close_default_update = Some(self.confirm_close);
                                }
                                if !matches!(
                                    self.kind,
                                    SessionKind::Sftp | SessionKind::Ftp
                                ) {
                                    ui.add_space(8.0);
                                    if ui
                                        .checkbox(
                                            &mut self.record,
                                            crate::i18n::tr(
                                                "Record this session's output to a file",
                                            ),
                                        )
                                        .changed()
                                    {
                                        self.record_default_update = Some(self.record);
                                    }
                                    if self.record {
                                        ui.add_space(11.0);
                                        form_field(
                                            ui,
                                            ui.available_width(),
                                            &crate::i18n::tr("Folder"),
                                            |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 8.0;
                                                    let browse_width = 84.0;
                                                    let default_dir =
                                                        edgeterm_core::session::recording::default_dir();
                                                    ui.add(
                                                        egui::TextEdit::singleline(
                                                            &mut self.record_dir,
                                                        ).align(egui::Align2::LEFT_CENTER)
                                                        .desired_width(
                                                            (ui.available_width()
                                                                - browse_width
                                                                - 8.0)
                                                                .max(80.0),
                                                        )
                                                        .hint_text(
                                                            default_dir.display().to_string(),
                                                        ),
                                                    );
                                                    if dialog_button(
                                                        ui,
                                                        &crate::i18n::tr("Browse…"),
                                                    )
                                                    .clicked()
                                                        && let Some(folder) =
                                                            rfd::FileDialog::new().pick_folder()
                                                    {
                                                        self.record_dir =
                                                            folder.display().to_string();
                                                    }
                                                });
                                                ui.add_space(5.0);
                                                let base = if !self.name.trim().is_empty() {
                                                    self.name.trim().to_string()
                                                } else {
                                                    match self.kind {
                                                        SessionKind::Local => "shell".into(),
                                                        SessionKind::Serial => {
                                                            if self.serial_port.trim().is_empty() {
                                                                "serial".into()
                                                            } else {
                                                                self.serial_port
                                                                    .trim()
                                                                    .to_string()
                                                            }
                                                        }
                                                        _ => {
                                                            if self.host.trim().is_empty() {
                                                                "session".into()
                                                            } else {
                                                                self.host.trim().to_string()
                                                            }
                                                        }
                                                    }
                                                };
                                                let file = format!(
                                                    "{base}_<date>_<time>.log"
                                                );
                                                field_hint(
                                                    ui,
                                                    &crate::i18n::tr_with(
                                                        "Each connection starts a new file, named {file}.",
                                                        &[("file", file)],
                                                    ),
                                                );
                                            },
                                        );
                                        ui.add_space(11.0);
                                        dialog_note(
                                            ui,
                                            false,
                                            &crate::i18n::tr(
                                                "The file is the raw output the terminal received, escape sequences included, so it replays in a terminal with cat. What you type appears only as the far end echoes it, so a password entered without echo is not recorded.",
                                            ),
                                        );
                                    }
                                }
                            },
                        );
                    });
            });
            if let Some(error) = &self.error {
                dialog_section(ui, egui::Margin::symmetric(16, 0), |ui| {
                    dialog_error(ui, error);
                    ui.add_space(8.0);
                });
            }
            dialog_footer(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if dialog_primary_button(ui, &crate::i18n::tr("Connect")).clicked() {
                        match self.profile() {
                            Ok(profile) => action = Some(ProfileAction::Connect(profile)),
                            Err(error) => self.error = Some(error),
                        }
                    }
                    if dialog_button(ui, &crate::i18n::tr("Save")).clicked() {
                        match self.profile() {
                            Ok(profile) => action = Some(ProfileAction::Save(profile)),
                            Err(error) => self.error = Some(error),
                        }
                    }
                    if dialog_button(ui, &crate::i18n::tr("Cancel")).clicked() {
                        action = Some(ProfileAction::Cancel);
                    }
                });
            });
        });
        if close && action.is_none() {
            action = Some(ProfileAction::Cancel);
        }
        action
    }
}

pub enum ProfileAction {
    Save(SessionProfile),
    Connect(SessionProfile),
    Cancel,
}

pub enum GroupDialogMode {
    Create {
        kind: SessionKind,
        parent_id: Option<String>,
    },
    Rename(edgeterm_core::model::SessionGroup),
}

pub struct SshImportDialog {
    pub preview: SshConfigPreview,
    selected: HashSet<String>,
    group_id: String,
    pub error: Option<String>,
}

pub enum SshImportAction {
    Cancel,
    Import {
        path: String,
        aliases: Vec<String>,
        group_id: Option<String>,
    },
}

impl SshImportDialog {
    pub fn new(preview: SshConfigPreview) -> Self {
        let selected = preview
            .entries
            .iter()
            .filter(|entry| entry.existing_id.is_none())
            .map(|entry| entry.alias.clone())
            .collect();
        Self {
            preview,
            selected,
            group_id: String::new(),
            error: None,
        }
    }

    pub fn show(&mut self, ctx: &Context, groups: &[SessionGroup]) -> Option<SshImportAction> {
        let mut action = None;
        let mut close = false;
        let choices = group_choices(groups, SessionKind::Ssh);
        let title = crate::i18n::tr("Import OpenSSH Config");
        let width = dialog_width(ctx, 640.0);
        let content_width = (width - 32.0).max(240.0);
        let remaining = (content_width - 22.0 - 18.0).max(180.0);
        let alias_width = (remaining * 0.27).max(90.0);
        let target_width = (remaining * 0.46).max(120.0);
        let list_height = (ctx.content_rect().height() * 0.44).clamp(120.0, 360.0);
        let entries = self.preview.entries.clone();
        let mut selected = std::mem::take(&mut self.selected);
        let response = dialog_modal(ctx, "ssh-import-dialog").show(ctx, |ui| {
            ui.set_width(width);
            dialog_header(ui, &title, &mut close);
            dialog_section(ui, egui::Margin::symmetric(16, 12), |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&self.preview.path)
                            .small()
                            .monospace(),
                    )
                    .truncate(),
                )
                .on_hover_text(&self.preview.path);
                ui.add_space(6.0);
                let border = ui.visuals().widgets.noninteractive.bg_stroke.color;
                egui::Frame::NONE
                    .fill(ui.visuals().extreme_bg_color)
                    .stroke(egui::Stroke::new(1.0, border))
                    .corner_radius(6)
                    .inner_margin(0)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("ssh-import-list")
                            .max_height(list_height)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.add_space(1.0);
                                ui.horizontal(|ui| {
                                    let all_selected = !entries.is_empty()
                                        && entries
                                            .iter()
                                            .all(|entry| selected.contains(&entry.alias));
                                    let mut all = all_selected;
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(22.0, 20.0),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .checkbox(&mut all, "")
                                                .on_hover_text(crate::i18n::tr("Select all hosts"))
                                                .changed()
                                            {
                                                if all {
                                                    selected = entries
                                                        .iter()
                                                        .map(|entry| entry.alias.clone())
                                                        .collect();
                                                } else {
                                                    selected.clear();
                                                }
                                            }
                                        },
                                    );
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(alias_width, 20.0),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                egui::RichText::new(crate::i18n::tr("Host"))
                                                    .small()
                                                    .color(ui.visuals().weak_text_color()),
                                            );
                                        },
                                    );
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(target_width, 20.0),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                egui::RichText::new(crate::i18n::tr("Connects to"))
                                                    .small()
                                                    .color(ui.visuals().weak_text_color()),
                                            );
                                        },
                                    );
                                    ui.label(
                                        egui::RichText::new(crate::i18n::tr("Auth"))
                                            .small()
                                            .color(ui.visuals().weak_text_color()),
                                    );
                                });
                                ui.separator();
                                for entry in &entries {
                                    ui.horizontal(|ui| {
                                        let mut checked = selected.contains(&entry.alias);
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(22.0, 20.0),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                if ui.checkbox(&mut checked, "").changed() {
                                                    if checked {
                                                        selected.insert(entry.alias.clone());
                                                    } else {
                                                        selected.remove(&entry.alias);
                                                    }
                                                }
                                            },
                                        );
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(alias_width, 20.0),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                let color = if entry.existing_id.is_some() {
                                                    ui.visuals().weak_text_color()
                                                } else {
                                                    ui.visuals().text_color()
                                                };
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(&entry.alias)
                                                            .strong()
                                                            .color(color),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(&entry.alias);
                                            },
                                        );
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(target_width, 20.0),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                let mut target = ssh_import_target(entry);
                                                if entry.jumps.len() == 1 {
                                                    target.push(' ');
                                                    target.push_str(&crate::i18n::tr_with(
                                                        "via {jump}",
                                                        &[("jump", entry.jumps[0].clone())],
                                                    ));
                                                } else if entry.jumps.len() > 1 {
                                                    target.push(' ');
                                                    target.push_str(&crate::i18n::tr_with(
                                                        "via {jumps} (multi-hop, not imported)",
                                                        &[(
                                                            "jumps",
                                                            entry.jumps.join(", "),
                                                        )],
                                                    ));
                                                }
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(&target)
                                                            .monospace()
                                                            .size(11.0),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(&target);
                                            },
                                        );
                                        ui.vertical(|ui| {
                                            ui.label(
                                                egui::RichText::new(ssh_auth_label(entry))
                                                    .small()
                                                    .color(ui.visuals().weak_text_color()),
                                            );
                                            if entry.existing_id.is_some() {
                                                let name = entry
                                                    .existing_name
                                                    .as_deref()
                                                    .unwrap_or(&entry.alias);
                                                ui.label(
                                                    egui::RichText::new(crate::i18n::tr_with(
                                                        "updates “{name}”",
                                                        &[("name", name.to_string())],
                                                    ))
                                                    .small()
                                                    .color(ui.visuals().warn_fg_color),
                                                );
                                            }
                                        });
                                    });
                                }
                                ui.add_space(1.0);
                            });
                    });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(crate::i18n::tr("Add new sessions to"))
                            .color(ui.visuals().weak_text_color()),
                    );
                    let no_group_label = crate::i18n::tr_with(
                        "{section} (no group)",
                        &[("section", crate::i18n::tr("SSH Sessions"))],
                    );
                    let current_label = choices
                        .iter()
                        .find(|(id, _)| *id == self.group_id)
                        .map(|(_, label)| label.clone())
                        .unwrap_or_else(|| no_group_label.clone());
                    egui::ComboBox::from_id_salt("ssh-import-group")
                        .selected_text(current_label)
                        .width((content_width - 190.0).max(160.0))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.group_id,
                                String::new(),
                                no_group_label,
                            );
                            for (id, label) in &choices {
                                ui.selectable_value(&mut self.group_id, id.clone(), label);
                            }
                        });
                });
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(crate::i18n::tr(
                            "Hosts already saved start unchecked; checking one updates that session’s host, port and user from the file. A single jump host comes along; a multi-hop ProxyJump is not imported. Passwords are never in the file, so imported sessions ask for theirs.",
                        ))
                        .small()
                        .color(ui.visuals().weak_text_color()),
                    )
                    .wrap(),
                );
                if let Some(error) = &self.error {
                    ui.add_space(6.0);
                    dialog_error(ui, error);
                }
            });
            dialog_footer(ui, |ui| {
                ui.label(
                    egui::RichText::new(crate::i18n::tr_with(
                        "{selected} of {total} selected",
                        &[
                            ("selected", selected.len().to_string()),
                            ("total", entries.len().to_string()),
                        ],
                    ))
                    .small()
                    .color(ui.visuals().weak_text_color()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let enabled = !selected.is_empty();
                    let import = if enabled {
                        dialog_primary_button(ui, &crate::i18n::tr("Import"))
                    } else {
                        ui.add_enabled(false, egui::Button::new(crate::i18n::tr("Import")))
                    };
                    if import.clicked() {
                        let aliases = entries
                            .iter()
                            .filter(|entry| selected.contains(&entry.alias))
                            .map(|entry| entry.alias.clone())
                            .collect();
                        action = Some(SshImportAction::Import {
                            path: self.preview.path.clone(),
                            aliases,
                            group_id: (!self.group_id.is_empty()).then(|| self.group_id.clone()),
                        });
                    }
                    if ui.button(crate::i18n::tr("Cancel")).clicked() {
                        action = Some(SshImportAction::Cancel);
                    }
                });
            });
            self.selected = selected;
        });
        if action.is_none() && (close || dialog_escape(ctx, &response)) {
            action = Some(SshImportAction::Cancel);
        }
        action
    }
}

fn ssh_import_target(entry: &SshConfigEntry) -> String {
    if entry.port == 22 {
        format!("{}@{}", entry.username, entry.host)
    } else {
        format!("{}@{}:{}", entry.username, entry.host, entry.port)
    }
}

fn ssh_auth_label(entry: &SshConfigEntry) -> String {
    match entry.auth {
        AuthKind::PublicKey => entry
            .private_key_path
            .as_deref()
            .filter(|path| !path.is_empty())
            .map(|path| {
                let name = std::path::Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(path);
                crate::i18n::tr_with("key {name}", &[("name", name.to_string())])
            })
            .unwrap_or_else(|| crate::i18n::tr("password")),
        AuthKind::Agent => crate::i18n::tr("agent"),
        AuthKind::Password => crate::i18n::tr("password"),
    }
}

pub struct GroupDialog {
    pub mode: GroupDialogMode,
    pub name: String,
    pub location: String,
    pub error: Option<String>,
    focus_requested: bool,
}

impl GroupDialog {
    pub fn create(kind: SessionKind, parent_id: Option<String>, location: String) -> Self {
        Self {
            mode: GroupDialogMode::Create { kind, parent_id },
            name: String::new(),
            location,
            error: None,
            focus_requested: false,
        }
    }

    pub fn rename(group: edgeterm_core::model::SessionGroup, location: String) -> Self {
        let name = group.name.clone();
        Self {
            mode: GroupDialogMode::Rename(group),
            name,
            location,
            error: None,
            focus_requested: false,
        }
    }

    pub fn title(&self) -> &'static str {
        match self.mode {
            GroupDialogMode::Create {
                parent_id: Some(_), ..
            } => "New Subgroup",
            GroupDialogMode::Create { .. } => "New Group",
            GroupDialogMode::Rename(_) => "Rename Group",
        }
    }

    pub fn submit_label(&self) -> &'static str {
        match self.mode {
            GroupDialogMode::Create { .. } => "Create",
            GroupDialogMode::Rename(_) => "Rename",
        }
    }

    pub fn show(&mut self, ctx: &Context) -> Option<GroupDialogAction> {
        let mut action = None;
        let mut close = false;
        let title = crate::i18n::tr(self.title());
        let width = dialog_width(ctx, 420.0);
        let response = dialog_modal(ctx, "group-dialog").show(ctx, |ui| {
            ui.set_width(width);
            dialog_header(ui, &title, &mut close);
            dialog_section(ui, egui::Margin::symmetric(16, 12), |ui| {
                ui.label(crate::i18n::tr("Name"));
                let input = ui.add(
                    egui::TextEdit::singleline(&mut self.name)
                        .align(egui::Align2::LEFT_CENTER)
                        .desired_width(f32::INFINITY)
                        .hint_text(crate::i18n::tr("Group name")),
                );
                if !self.focus_requested {
                    input.request_focus();
                    self.focus_requested = true;
                }
                if !self.location.is_empty() {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&self.location)
                                .small()
                                .color(ui.visuals().weak_text_color()),
                        )
                        .wrap(),
                    );
                }
                if input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if self.name.trim().is_empty() {
                        self.error = Some(crate::i18n::tr("Name is required"));
                    } else {
                        action = Some(self.action());
                    }
                }
                if let Some(error) = &self.error {
                    ui.add_space(6.0);
                    dialog_error(ui, error);
                }
            });
            dialog_footer(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if dialog_primary_button(ui, &crate::i18n::tr(self.submit_label())).clicked() {
                        if self.name.trim().is_empty() {
                            self.error = Some(crate::i18n::tr("Name is required"));
                        } else {
                            action = Some(self.action());
                        }
                    }
                    if ui.button(crate::i18n::tr("Cancel")).clicked() {
                        action = Some(GroupDialogAction::Cancel);
                    }
                });
            });
        });
        if action.is_none() && (close || response.should_close()) {
            action = Some(GroupDialogAction::Cancel);
        }
        action
    }

    fn action(&self) -> GroupDialogAction {
        let name = self.name.trim().to_string();
        match &self.mode {
            GroupDialogMode::Create { kind, parent_id } => GroupDialogAction::Save {
                id: String::new(),
                name,
                kind: *kind,
                parent_id: parent_id.clone(),
            },
            GroupDialogMode::Rename(group) => GroupDialogAction::Save {
                id: group.id.clone(),
                name,
                kind: group.kind,
                parent_id: group.parent_id.clone(),
            },
        }
    }
}

pub enum GroupDialogAction {
    Save {
        id: String,
        name: String,
        kind: SessionKind,
        parent_id: Option<String>,
    },
    Cancel,
}

pub struct AuthDialog {
    pub prompt: AuthPrompt,
    pub answers: Vec<String>,
    pub error: Option<String>,
    focus_requested: bool,
}

impl AuthDialog {
    pub fn new(prompt: AuthPrompt) -> Self {
        Self {
            answers: prompt.prompts.iter().map(|_| String::new()).collect(),
            prompt,
            error: None,
            focus_requested: false,
        }
    }

    pub fn show(&mut self, ctx: &Context) -> Option<Option<Vec<String>>> {
        let mut result = None;
        let mut close = false;
        let title = if self.prompt.name.trim().is_empty() {
            crate::i18n::tr("Verification Required")
        } else {
            self.prompt.name.clone()
        };
        let width = dialog_width(ctx, 460.0);
        let body_width = (width - 32.0).max(200.0);
        let response = dialog_modal(ctx, "auth-dialog").show(ctx, |ui| {
            ui.set_width(width);
            dialog_header(ui, &title, &mut close);
            dialog_section(ui, egui::Margin::symmetric(16, 12), |ui| {
                ui.add(
                    egui::Label::new(format!(
                        "{} {}{} {}",
                        crate::i18n::tr("Signing in to"),
                        self.prompt.address,
                        crate::i18n::tr(" as"),
                        self.prompt.username,
                    ))
                    .wrap(),
                );
                if !self.prompt.instructions.is_empty() {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&self.prompt.instructions)
                                .color(ui.visuals().weak_text_color()),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(8.0);
                for (index, field) in self.prompt.prompts.iter().enumerate() {
                    let label = if field.prompt.trim().is_empty() {
                        crate::i18n::tr("Response")
                    } else {
                        field.prompt.clone()
                    };
                    ui.label(label);
                    let editor = egui::TextEdit::singleline(&mut self.answers[index]).align(egui::Align2::LEFT_CENTER)
                        .font(egui::TextStyle::Monospace)
                        .password(!field.echo)
                        .desired_width(body_width);
                    let input = ui.add(editor);
                    if index == 0 && !self.focus_requested {
                        input.request_focus();
                        self.focus_requested = true;
                    }
                }
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(crate::i18n::tr(
                            "Answers are sent to the server for this login only; EdgeTerm never stores them.",
                        ))
                        .small()
                        .color(ui.visuals().weak_text_color()),
                    )
                    .wrap(),
                );
                if let Some(error) = &self.error {
                    ui.add_space(6.0);
                    dialog_error(ui, error);
                }
            });
            dialog_footer(ui, |ui| {
                ui.label(
                    egui::RichText::new(format!("Esc {}", crate::i18n::tr("cancel")))
                        .small()
                        .color(ui.visuals().weak_text_color()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if dialog_primary_button(ui, &crate::i18n::tr("Continue")).clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Enter))
                    {
                        result = Some(Some(self.answers.clone()));
                    }
                    if ui.button(crate::i18n::tr("Cancel")).clicked() {
                        result = Some(None);
                    }
                });
            });
        });
        if result.is_none() && (close || dialog_escape(ctx, &response)) {
            result = Some(None);
        }
        result
    }
}

pub struct ClipboardWriteDialog {
    pub session_id: String,
    pub session: String,
    pub text: String,
    pub always: bool,
}

pub enum ClipboardWriteAction {
    Allow { always: bool },
    Deny,
}

impl ClipboardWriteDialog {
    pub fn show(&mut self, ctx: &Context) -> Option<ClipboardWriteAction> {
        let mut result = None;
        let mut close = false;
        let title = crate::i18n::tr("Allow Clipboard Access");
        let width = dialog_width(ctx, 560.0);
        let lines: Vec<&str> = self.text.split('\n').collect();
        let shown: Vec<String> = lines
            .iter()
            .take(6)
            .map(|line| {
                if line.chars().count() > 120 {
                    format!("{}…", line.chars().take(120).collect::<String>())
                } else {
                    (*line).to_string()
                }
            })
            .collect();
        let mut preview = shown.join("\n");
        if lines.len() > 6 {
            if !preview.is_empty() {
                preview.push('\n');
            }
            preview.push_str(&crate::i18n::tr_with(
                "… and {count} more lines",
                &[("count", (lines.len() - 6).to_string())],
            ));
        }
        let response = dialog_modal(ctx, "clipboard-write-dialog").show(ctx, |ui| {
            ui.set_width(width);
            dialog_header(ui, &title, &mut close);
            dialog_section(ui, egui::Margin::symmetric(16, 12), |ui| {
                ui.add(
                    egui::Label::new(crate::i18n::tr_with(
                        "A program in {session} wants to copy {count} characters to the clipboard. Allowing it lets this session set the clipboard until it closes.",
                        &[
                            ("session", self.session.clone()),
                            ("count", self.text.chars().count().to_string()),
                        ],
                    ))
                    .wrap(),
                );
                ui.add_space(8.0);
                dialog_preview(ui, "clipboard-preview", &preview, 148.0);
                ui.add_space(8.0);
                ui.checkbox(
                    &mut self.always,
                    crate::i18n::tr("Always allow programs to set the clipboard"),
                );
            });
            dialog_footer(ui, |ui| {
                ui.label(
                    egui::RichText::new(crate::i18n::tr("Enter allow · Esc deny"))
                        .small()
                        .color(ui.visuals().weak_text_color()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if dialog_primary_button(ui, &crate::i18n::tr("Allow")).clicked() {
                        result = Some(ClipboardWriteAction::Allow {
                            always: self.always,
                        });
                    }
                    if ui.button(crate::i18n::tr("Deny")).clicked() {
                        result = Some(ClipboardWriteAction::Deny);
                    }
                });
            });
        });
        if result.is_none() {
            if close || response.should_close() {
                result = Some(ClipboardWriteAction::Deny);
            } else if response.is_top_modal
                && !response.any_popup_open
                && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter))
            {
                result = Some(ClipboardWriteAction::Allow {
                    always: self.always,
                });
            }
        }
        result
    }
}

pub struct ConfirmDialog {
    pub title: String,
    pub message: String,
    pub confirm: String,
    pub dangerous: bool,
}

impl ConfirmDialog {
    pub fn show(&self, ctx: &Context) -> Option<bool> {
        let mut result = None;
        let mut close = false;
        let width = dialog_width(ctx, 420.0);
        let body_height = (ctx.content_rect().height() - 180.0).max(100.0);
        let response = dialog_modal(ctx, "confirm-dialog").show(ctx, |ui| {
            ui.set_width(width);
            dialog_header(ui, &self.title, &mut close);
            dialog_section(ui, egui::Margin::symmetric(16, 12), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("confirm-dialog-body")
                    .max_height(body_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(egui::RichText::new(&self.message))
                                .selectable(true)
                                .wrap(),
                        );
                    });
            });
            dialog_footer(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let confirm = if self.dangerous {
                        dialog_danger_button(ui, &self.confirm)
                    } else {
                        dialog_primary_button(ui, &self.confirm)
                    };
                    if confirm.clicked() {
                        result = Some(true);
                    }
                    if ui.button(crate::i18n::tr("Cancel")).clicked() {
                        result = Some(false);
                    }
                });
            });
        });
        if result.is_none() {
            if close || response.should_close() {
                result = Some(false);
            } else if response.is_top_modal
                && !response.any_popup_open
                && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter))
            {
                result = Some(true);
            }
        }
        result
    }
}

const PASTE_PREVIEW_LINES: usize = 6;
const PASTE_PREVIEW_COLUMNS: usize = 120;

pub struct PastePrompt {
    pub session_id: String,
    pub text: String,
    pub remember: bool,
    focus_requested: bool,
}

pub enum PastePromptAction {
    Confirm { remember: bool },
    Cancel,
}

impl PastePrompt {
    pub fn new(session_id: String, text: String) -> Self {
        Self {
            session_id,
            text,
            remember: false,
            focus_requested: false,
        }
    }

    pub fn show(&mut self, ctx: &Context) -> Option<PastePromptAction> {
        let lines = crate::paste::paste_line_count(&self.text);
        let preview = crate::paste::paste_lines(&self.text);
        let characters = self.text.chars().count();
        let title = if lines > 1 {
            crate::i18n::tr_with("Paste {lines} Lines", &[("lines", lines.to_string())])
        } else {
            crate::i18n::tr("Paste Long Text")
        };
        let mut preview_text = preview
            .iter()
            .take(PASTE_PREVIEW_LINES)
            .map(|line| preview_line(line))
            .collect::<Vec<_>>()
            .join("\n");
        if preview.len() > PASTE_PREVIEW_LINES {
            if !preview_text.is_empty() {
                preview_text.push('\n');
            }
            preview_text.push_str(&crate::i18n::tr_with(
                "… and {count} more lines",
                &[("count", (preview.len() - PASTE_PREVIEW_LINES).to_string())],
            ));
        }
        let mut action = None;
        let mut close = false;
        let width = dialog_width(ctx, 560.0);
        let response = dialog_modal(ctx, "paste-dialog").show(ctx, |ui| {
            ui.set_width(width);
            dialog_header(ui, &title, &mut close);
            dialog_section(ui, egui::Margin::symmetric(16, 12), |ui| {
                if lines > 1 {
                    ui.add(
                        egui::Label::new(crate::i18n::tr_with(
                            "The clipboard holds {lines} lines ({characters} characters). Every line after the first runs as its own command.",
                            &[
                                ("lines", lines.to_string()),
                                ("characters", characters.to_string()),
                            ],
                        ))
                        .wrap(),
                    );
                } else {
                    ui.add(
                        egui::Label::new(crate::i18n::tr_with(
                            "The clipboard holds {characters} characters on one line.",
                            &[("characters", characters.to_string())],
                        ))
                        .wrap(),
                    );
                }
                ui.add_space(8.0);
                dialog_preview(ui, "paste-preview", &preview_text, 148.0);
                ui.add_space(8.0);
                ui.checkbox(&mut self.remember, crate::i18n::tr("Don’t warn me again"));
            });
            dialog_footer(ui, |ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "Enter {} · Esc {}",
                        crate::i18n::tr("paste"),
                        crate::i18n::tr("cancel")
                    ))
                    .small()
                    .color(ui.visuals().weak_text_color()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let paste = dialog_primary_button(ui, &crate::i18n::tr("Paste"));
                    if !self.focus_requested {
                        paste.request_focus();
                        self.focus_requested = true;
                    }
                    if paste.clicked() {
                        action = Some(PastePromptAction::Confirm {
                            remember: self.remember,
                        });
                    }
                    if ui.button(crate::i18n::tr("Cancel")).clicked() {
                        action = Some(PastePromptAction::Cancel);
                    }
                });
            });
        });
        if action.is_none() {
            if close || response.should_close() {
                action = Some(PastePromptAction::Cancel);
            } else if response.is_top_modal
                && !response.any_popup_open
                && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter))
            {
                action = Some(PastePromptAction::Confirm {
                    remember: self.remember,
                });
            }
        }
        action
    }
}

fn preview_line(line: &str) -> String {
    let mut shown: String = line.chars().take(PASTE_PREVIEW_COLUMNS).collect();
    if line.chars().count() > PASTE_PREVIEW_COLUMNS {
        shown.push('…');
    }
    shown
}

fn group_category(kind: SessionKind) -> SessionKind {
    match kind {
        SessionKind::Sftp => SessionKind::Ftp,
        SessionKind::Telnet => SessionKind::Ssh,
        other => other,
    }
}

fn group_choices(groups: &[SessionGroup], kind: SessionKind) -> Vec<(String, String)> {
    fn effective_parent(groups: &[SessionGroup], group: &SessionGroup) -> Option<String> {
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
    fn walk(
        groups: &[SessionGroup],
        category: SessionKind,
        parent: Option<&str>,
        prefix: &str,
        out: &mut Vec<(String, String)>,
    ) {
        let mut children: Vec<&SessionGroup> = groups
            .iter()
            .filter(|group| {
                group_category(group.kind) == category
                    && effective_parent(groups, group).as_deref() == parent
            })
            .collect();
        children.sort_by_key(|group| group.name.to_lowercase());
        for group in children {
            let path = if prefix.is_empty() {
                group.name.clone()
            } else {
                format!("{prefix} / {}", group.name)
            };
            out.push((group.id.clone(), path.clone()));
            walk(groups, category, Some(&group.id), &path, out);
        }
    }
    let mut out = Vec::new();
    walk(groups, group_category(kind), None, "", &mut out);
    out
}

fn jump_host_choices(profiles: &[SessionProfile], self_id: &str) -> Vec<SessionProfile> {
    let leads_back = |candidate: &SessionProfile| -> bool {
        let mut seen = HashSet::new();
        let mut current = Some(candidate.clone());
        while let Some(profile) = current {
            if !self_id.is_empty() && profile.id == self_id {
                return true;
            }
            if !seen.insert(profile.id.clone()) {
                return false;
            }
            current = profile
                .jump_profile_id
                .as_deref()
                .and_then(|id| profiles.iter().find(|other| other.id == id).cloned());
        }
        false
    };
    profiles
        .iter()
        .filter(|profile| {
            !profile.id.is_empty()
                && profile.id != self_id
                && profile.is_ssh_transport()
                && !leads_back(profile)
        })
        .cloned()
        .collect()
}

fn describe_jump(profile: &SessionProfile) -> String {
    format!(
        "{} — {}@{}:{}",
        profile.name,
        profile.username.as_deref().unwrap_or(""),
        profile.host.as_deref().unwrap_or(""),
        profile.port.unwrap_or(22)
    )
}

fn nonempty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn describe_serial_port(port: &SerialPortDesc) -> String {
    match port.description.as_deref().map(str::trim) {
        Some(description) if !description.is_empty() => {
            format!("{} — {description}", port.port_name)
        }
        _ => port.port_name.clone(),
    }
}

fn default_port(kind: SessionKind) -> u16 {
    match kind {
        SessionKind::Ssh | SessionKind::Sftp => 22,
        SessionKind::Ftp => 21,
        SessionKind::Telnet => 23,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_profile_keeps_line_settings_and_rejects_zero_baud() {
        let mut dialog = ProfileDialog::new_session(SessionKind::Serial);
        dialog.serial_port = "/dev/ttyUSB0".into();
        dialog.baud = "9600".into();
        dialog.data_bits = 7;
        dialog.stop_bits = 2;
        dialog.parity = "even".into();
        dialog.flow_control = "hardware".into();
        let profile = dialog.profile().expect("valid serial profile");
        assert_eq!(profile.port_name.as_deref(), Some("/dev/ttyUSB0"));
        assert_eq!(profile.baud_rate, Some(9600));
        assert_eq!(profile.data_bits, Some(7));
        assert_eq!(profile.stop_bits, Some(2));
        assert_eq!(profile.parity.as_deref(), Some("even"));
        assert_eq!(profile.flow_control.as_deref(), Some("hardware"));
        dialog.baud = "0".into();
        assert!(dialog.profile().is_err());
    }

    #[test]
    fn recording_folder_survives_unchecking_and_clears_for_file_sessions() {
        let mut dialog = ProfileDialog::new_session(SessionKind::Ssh);
        dialog.host = "example.test".into();
        dialog.record = false;
        dialog.record_dir = "/tmp/edge-recordings".into();
        let profile = dialog.profile().expect("valid ssh profile");
        assert!(!profile.record);
        assert_eq!(profile.record_dir.as_deref(), Some("/tmp/edge-recordings"));
        dialog.kind = SessionKind::Ftp;
        dialog.port = "21".into();
        let ftp = dialog.profile().expect("valid ftp profile");
        assert!(ftp.record_dir.is_none());
    }

    #[test]
    fn telnet_drops_ssh_only_options_and_keeps_password() {
        let mut dialog = ProfileDialog::new_session(SessionKind::Telnet);
        dialog.host = "switch.local".into();
        dialog.username = "admin".into();
        dialog.password = "secret".into();
        dialog.private_key = "/tmp/key".into();
        dialog.legacy = true;
        dialog.jump_id = "jump".into();
        let profile = dialog.profile().expect("valid telnet profile");
        assert_eq!(profile.username.as_deref(), Some("admin"));
        assert_eq!(profile.password.as_deref(), Some("secret"));
        assert!(profile.auth.is_none());
        assert!(profile.private_key_path.is_none());
        assert!(!profile.legacy_compat);
        assert!(profile.jump_profile_id.is_none());
    }

    #[test]
    fn jump_choices_avoid_self_and_cycles() {
        let a = SessionProfile {
            id: "a".into(),
            name: "a".into(),
            kind: SessionKind::Ssh,
            jump_profile_id: Some("b".into()),
            ..Default::default()
        };
        let b = SessionProfile {
            id: "b".into(),
            name: "b".into(),
            kind: SessionKind::Sftp,
            jump_profile_id: None,
            ..Default::default()
        };
        let c = SessionProfile {
            id: "c".into(),
            name: "c".into(),
            kind: SessionKind::Ssh,
            jump_profile_id: None,
            ..Default::default()
        };
        let looped = SessionProfile {
            id: "d".into(),
            name: "d".into(),
            kind: SessionKind::Ssh,
            jump_profile_id: Some("a".into()),
            ..Default::default()
        };
        let choices = jump_host_choices(&[a, b, c, looped], "a");
        let ids: Vec<&str> = choices.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec!["b", "c"]);
    }

    #[test]
    fn ssh_import_dialog_preselects_only_new_hosts_and_labels_entries() {
        let entry = |alias: &str, port: u16, existing: bool| SshConfigEntry {
            alias: alias.into(),
            host: format!("{alias}.internal"),
            port,
            username: "deploy".into(),
            auth: AuthKind::PublicKey,
            private_key_path: Some("/home/me/.ssh/id_ed25519".into()),
            jumps: vec!["bastion".into()],
            existing_id: existing.then(|| "saved-1".into()),
            existing_name: existing.then(|| "Prod".into()),
        };
        let dialog = SshImportDialog::new(SshConfigPreview {
            path: "/tmp/config".into(),
            entries: vec![entry("web", 22, false), entry("db", 2222, true)],
        });
        assert!(dialog.selected.contains("web"));
        assert!(!dialog.selected.contains("db"));
        assert_eq!(
            ssh_import_target(&dialog.preview.entries[0]),
            "deploy@web.internal"
        );
        assert_eq!(
            ssh_import_target(&dialog.preview.entries[1]),
            "deploy@db.internal:2222"
        );
        assert_eq!(
            ssh_auth_label(&dialog.preview.entries[0]),
            crate::i18n::tr_with("key {name}", &[("name", "id_ed25519".to_string())])
        );
        let mut agent = dialog.preview.entries[0].clone();
        agent.auth = AuthKind::Agent;
        assert_eq!(ssh_auth_label(&agent), crate::i18n::tr("agent"));
        let mut password = dialog.preview.entries[0].clone();
        password.auth = AuthKind::Password;
        assert_eq!(ssh_auth_label(&password), crate::i18n::tr("password"));
    }

    #[test]
    fn group_choices_filter_category_and_join_paths() {
        let groups = vec![
            SessionGroup {
                id: "g1".into(),
                name: "prod".into(),
                kind: SessionKind::Ssh,
                parent_id: None,
            },
            SessionGroup {
                id: "g2".into(),
                name: "eu".into(),
                kind: SessionKind::Ssh,
                parent_id: Some("g1".into()),
            },
            SessionGroup {
                id: "g3".into(),
                name: "serial".into(),
                kind: SessionKind::Serial,
                parent_id: None,
            },
        ];
        let choices = group_choices(&groups, SessionKind::Telnet);
        assert_eq!(
            choices,
            vec![
                ("g1".to_string(), "prod".to_string()),
                ("g2".to_string(), "prod / eu".to_string())
            ]
        );
    }
}
