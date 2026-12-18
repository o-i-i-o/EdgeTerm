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
    let mut frame = egui::Frame::popup(&ctx.style_of(ctx.theme()));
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
        ui.horizontal(add_contents);
    });
}

pub(crate) fn dialog_primary_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let fill = ui.visuals().hyperlink_color;
    ui.add(
        egui::Button::new(egui::RichText::new(text).color(egui::Color32::WHITE))
            .fill(fill)
            .stroke(egui::Stroke::NONE),
    )
}

pub(crate) fn dialog_danger_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let fill = ui.visuals().error_fg_color;
    ui.add(
        egui::Button::new(egui::RichText::new(text).color(egui::Color32::WHITE))
            .fill(fill)
            .stroke(egui::Stroke::NONE),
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
        let field_width = (width - 150.0).max(180.0);
        let body_height = (ctx.content_rect().height() - 220.0).max(160.0);
        let _response = dialog_modal(ctx, "profile-dialog").show(ctx, |ui| {
            ui.set_width(width);
            dialog_header(ui, &title, &mut close);
            dialog_section(ui, egui::Margin::symmetric(16, 12), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("profile-dialog-body")
                    .max_height(body_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(crate::i18n::tr("SESSION"))
                            .small()
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for (kind, label, hint) in [
                            (SessionKind::Ssh, "SSH", crate::i18n::tr("Remote shell")),
                            (
                                SessionKind::Telnet,
                                "Telnet",
                                crate::i18n::tr("Network devices"),
                            ),
                            (
                                SessionKind::Serial,
                                "Serial",
                                crate::i18n::tr("COM / TTY console"),
                            ),
                            (
                                SessionKind::Sftp,
                                "SFTP / FTP",
                                crate::i18n::tr("File transfer"),
                            ),
                            (
                                SessionKind::Local,
                                "Shell",
                                crate::i18n::tr("Local terminal"),
                            ),
                        ] {
                            let selected = self.kind == kind
                                || (kind == SessionKind::Sftp
                                    && matches!(self.kind, SessionKind::Ftp));
                            if ui
                                .selectable_label(selected, format!("{label}\n{hint}"))
                                .clicked()
                            {
                                self.switch_kind(kind);
                            }
                        }
                    });
                    ui.add_space(8.0);
                    let group_list = group_choices(groups, self.kind);
                    let no_group_label = crate::i18n::tr_with(
                        "{section} (no group)",
                        &[(
                            "section",
                            crate::i18n::tr(crate::sender::kind_label(self.kind)),
                        )],
                    );
                    egui::Grid::new("profile-identity")
                        .num_columns(2)
                        .spacing([14.0, 8.0])
                        .show(ui, |ui| {
                            ui.label(crate::i18n::tr("Name"));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.name)
                                    .desired_width(field_width)
                                    .hint_text(crate::i18n::tr("Optional display name")),
                            );
                            ui.end_row();
                            ui.label(crate::i18n::tr("Color"));
                            ui.horizontal(|ui| {
                                for color in [
                                    "#4ea1f3", "#3fb950", "#e3b341", "#f85149", "#bc8cff",
                                    "#39c5cf", "#f0883e", "#db61a2",
                                ] {
                                    let selected = self.color.as_deref() == Some(color);
                                    let (rect, response) = ui.allocate_exact_size(
                                        egui::vec2(20.0, 20.0),
                                        egui::Sense::click(),
                                    );
                                    if response.clicked() {
                                        self.color = Some(color.into());
                                    }
                                    ui.painter().circle_filled(
                                        rect.center(),
                                        7.0,
                                        crate::theme::parse_css_color(color)
                                            .unwrap_or(egui::Color32::GRAY),
                                    );
                                    if selected {
                                        ui.painter().circle_stroke(
                                            rect.center(),
                                            9.0,
                                            egui::Stroke::new(
                                                1.5,
                                                ui.visuals().hyperlink_color,
                                            ),
                                        );
                                    }
                                }
                            });
                            ui.end_row();
                            ui.label(crate::i18n::tr("Group"));
                            egui::ComboBox::from_id_salt("profile-group")
                                .selected_text(if self.group_id.is_empty() {
                                    no_group_label.clone()
                                } else {
                                    group_list
                                        .iter()
                                        .find(|(id, _)| id == &self.group_id)
                                        .map(|(_, path)| path.clone())
                                        .unwrap_or_else(|| crate::i18n::tr("No group"))
                                })
                                .width(field_width)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut self.group_id,
                                        String::new(),
                                        no_group_label.clone(),
                                    );
                                    for (id, path) in &group_list {
                                        ui.selectable_value(&mut self.group_id, id.clone(), path);
                                    }
                                    if group_list.is_empty() {
                                        ui.add_enabled(
                                            false,
                                            egui::Button::new(crate::i18n::tr("No groups yet")),
                                        );
                                    }
                                });
                            ui.end_row();
                        });
                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(crate::i18n::tr("CONNECTION"))
                            .small()
                            .strong(),
                    );
                    ui.add_space(4.0);
                    egui::Grid::new("profile-form")
                        .num_columns(2)
                        .spacing([12.0, 8.0])
                        .show(ui, |ui| {
                            if matches!(
                                self.kind,
                                SessionKind::Ssh
                                    | SessionKind::Telnet
                                    | SessionKind::Ftp
                                    | SessionKind::Sftp
                            ) {
                                ui.label(crate::i18n::tr("Protocol"));
                                let mut next_kind = None;
                                egui::ComboBox::from_id_salt("profile-protocol-variant")
                                    .selected_text(match self.kind {
                                        SessionKind::Ssh => "SSH",
                                        SessionKind::Telnet => "Telnet",
                                        SessionKind::Ftp => "FTP",
                                        SessionKind::Sftp => "SFTP",
                                        _ => "",
                                    })
                                    .width(field_width)
                                    .show_ui(ui, |ui| {
                                        let choices: &[SessionKind] = match self.kind {
                                            SessionKind::Ssh | SessionKind::Telnet => {
                                                &[SessionKind::Ssh, SessionKind::Telnet]
                                            }
                                            _ => &[SessionKind::Ftp, SessionKind::Sftp],
                                        };
                                        for kind in choices {
                                            let label = match kind {
                                                SessionKind::Ssh => "SSH",
                                                SessionKind::Telnet => "Telnet",
                                                SessionKind::Ftp => "FTP",
                                                SessionKind::Sftp => "SFTP",
                                                _ => "",
                                            };
                                            if ui
                                                .selectable_label(self.kind == *kind, label)
                                                .clicked()
                                            {
                                                next_kind = Some(*kind);
                                                ui.close();
                                            }
                                        }
                                    });
                                if let Some(kind) = next_kind {
                                    self.switch_kind(kind);
                                }
                                ui.end_row();
                            }
                            match self.kind {
                                SessionKind::Local => {
                                    ui.label(crate::i18n::tr("Shell"));
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.shell)
                                            .desired_width(field_width),
                                    );
                                    ui.end_row();
                                    ui.label(crate::i18n::tr("Start folder"));
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.cwd)
                                            .desired_width(field_width),
                                    );
                                    ui.end_row();
                                }
                                SessionKind::Serial => {
                                    ui.label(crate::i18n::tr("Port"));
                                    let current = self.serial_port.clone();
                                    let selected = if current.is_empty() {
                                        crate::i18n::tr("Select a port…")
                                    } else if let Some(port) =
                                        self.serial_ports.iter().find(|p| p.port_name == current)
                                    {
                                        describe_serial_port(port)
                                    } else {
                                        current.clone()
                                    };
                                    let mut options: Vec<(String, String)> = self
                                        .serial_ports
                                        .iter()
                                        .map(|port| {
                                            (port.port_name.clone(), describe_serial_port(port))
                                        })
                                        .collect();
                                    if !current.is_empty()
                                        && !options.iter().any(|(name, _)| name == &current)
                                    {
                                        options.push((current.clone(), current.clone()));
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
                                    ui.horizontal(|ui| {
                                        egui::ComboBox::from_id_salt("profile-serial-port")
                                            .selected_text(selected)
                                            .width((field_width - 78.0).max(120.0))
                                            .show_ui(ui, |ui| {
                                                ui.selectable_value(
                                                    &mut self.serial_port,
                                                    String::new(),
                                                    crate::i18n::tr("Select a port…"),
                                                );
                                                for (name, label) in &options {
                                                    ui.selectable_value(
                                                        &mut self.serial_port,
                                                        name.clone(),
                                                        label,
                                                    );
                                                }
                                            });
                                        if ui
                                            .button(crate::i18n::tr("Refresh"))
                                            .on_hover_text(crate::i18n::tr("Refresh serial ports"))
                                            .clicked()
                                        {
                                            self.refresh_serial_ports();
                                        }
                                    });
                                    ui.end_row();
                                    ui.label("");
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(hint)
                                                .small()
                                                .color(ui.visuals().weak_text_color()),
                                        )
                                        .wrap(),
                                    );
                                    ui.end_row();
                                    ui.label(crate::i18n::tr("Baud rate"));
                                    ui.horizontal(|ui| {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.baud)
                                                .desired_width(120.0),
                                        );
                                        ui.label(crate::i18n::tr("baud"));
                                    });
                                    ui.end_row();
                                    ui.label(crate::i18n::tr("Data bits"));
                                    egui::ComboBox::from_id_salt("serial-data-bits")
                                        .selected_text(crate::i18n::tr_with(
                                            "{bits} bits",
                                            &[("bits", self.data_bits.to_string())],
                                        ))
                                        .width(field_width)
                                        .show_ui(ui, |ui| {
                                            for bits in [5_u8, 6, 7, 8] {
                                                ui.selectable_value(
                                                    &mut self.data_bits,
                                                    bits,
                                                    crate::i18n::tr_with(
                                                        "{bits} bits",
                                                        &[("bits", bits.to_string())],
                                                    ),
                                                );
                                            }
                                        });
                                    ui.end_row();
                                    ui.label(crate::i18n::tr("Stop bits"));
                                    egui::ComboBox::from_id_salt("serial-stop-bits")
                                        .selected_text(match self.stop_bits {
                                            2 => crate::i18n::tr("2 bits"),
                                            _ => crate::i18n::tr("1 bit"),
                                        })
                                        .width(field_width)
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
                                    ui.end_row();
                                    ui.label(crate::i18n::tr("Parity"));
                                    egui::ComboBox::from_id_salt("serial-parity")
                                        .selected_text(match self.parity.as_str() {
                                            "odd" => crate::i18n::tr("Odd (O)"),
                                            "even" => crate::i18n::tr("Even (E)"),
                                            _ => crate::i18n::tr("None (N)"),
                                        })
                                        .width(field_width)
                                        .show_ui(ui, |ui| {
                                            for (value, label) in [
                                                ("none", crate::i18n::tr("None (N)")),
                                                ("odd", crate::i18n::tr("Odd (O)")),
                                                ("even", crate::i18n::tr("Even (E)")),
                                            ] {
                                                ui.selectable_value(
                                                    &mut self.parity,
                                                    value.to_string(),
                                                    label,
                                                );
                                            }
                                        });
                                    ui.end_row();
                                    ui.label(crate::i18n::tr("Flow control"));
                                    egui::ComboBox::from_id_salt("serial-flow")
                                        .selected_text(match self.flow_control.as_str() {
                                            "software" => {
                                                crate::i18n::tr("XON/XOFF (software)")
                                            }
                                            "hardware" => {
                                                crate::i18n::tr("RTS/CTS (hardware)")
                                            }
                                            _ => crate::i18n::tr("None"),
                                        })
                                        .width(field_width)
                                        .show_ui(ui, |ui| {
                                            for (value, label) in [
                                                ("none", crate::i18n::tr("None")),
                                                (
                                                    "software",
                                                    crate::i18n::tr("XON/XOFF (software)"),
                                                ),
                                                (
                                                    "hardware",
                                                    crate::i18n::tr("RTS/CTS (hardware)"),
                                                ),
                                            ] {
                                                ui.selectable_value(
                                                    &mut self.flow_control,
                                                    value.to_string(),
                                                    label,
                                                );
                                            }
                                        });
                                    ui.end_row();
                                }
                                _ => {
                                    ui.label(crate::i18n::tr("Host"));
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.host)
                                            .desired_width(field_width),
                                    );
                                    ui.end_row();
                                    ui.label(crate::i18n::tr("Port"));
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.port)
                                            .desired_width(field_width),
                                    );
                                    ui.end_row();
                                    ui.label(crate::i18n::tr("Username"));
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.username)
                                            .desired_width(field_width),
                                    );
                                    ui.end_row();
                                    if matches!(self.kind, SessionKind::Ssh | SessionKind::Sftp) {
                                        ui.label(crate::i18n::tr("Authentication"));
                                        egui::ComboBox::from_id_salt("profile-auth")
                                            .selected_text(match self.auth {
                                                AuthKind::Password => crate::i18n::tr("Password"),
                                                AuthKind::PublicKey => {
                                                    crate::i18n::tr("Private key")
                                                }
                                                AuthKind::Agent => crate::i18n::tr("SSH agent"),
                                            })
                                            .width(field_width)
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
                                        ui.end_row();
                                        if self.auth == AuthKind::PublicKey {
                                            ui.label(crate::i18n::tr("Private key"));
                                            ui.horizontal(|ui| {
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut self.private_key)
                                                        .desired_width((field_width - 86.0).max(120.0)),
                                                );
                                                if ui.button(crate::i18n::tr("Browse…")).clicked()
                                                    && let Some(path) =
                                                        rfd::FileDialog::new().pick_file()
                                                {
                                                    self.private_key = path.display().to_string();
                                                }
                                            });
                                            ui.end_row();
                                        }
                                        if self.auth != AuthKind::Agent {
                                            ui.label(if self.auth == AuthKind::PublicKey {
                                                crate::i18n::tr("Key passphrase")
                                            } else {
                                                crate::i18n::tr("Password")
                                            });
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    if self.auth == AuthKind::PublicKey {
                                                        &mut self.passphrase
                                                    } else {
                                                        &mut self.password
                                                    },
                                                )
                                                .password(true)
                                                .desired_width(field_width),
                                            );
                                            ui.end_row();
                                        }
                                        ui.label(crate::i18n::tr("Jump host"));
                                        let jump_label = if self.jump_id.is_empty() {
                                            crate::i18n::tr("None — connect directly")
                                        } else if let Some(profile) =
                                            jump_choices.iter().find(|p| p.id == self.jump_id)
                                        {
                                            describe_jump(profile)
                                        } else if profiles.iter().any(|p| p.id == self.jump_id) {
                                            crate::i18n::tr("(unavailable)")
                                        } else {
                                            crate::i18n::tr("(deleted session)")
                                        };
                                        egui::ComboBox::from_id_salt("profile-jump")
                                            .selected_text(jump_label)
                                            .width(field_width)
                                            .show_ui(ui, |ui| {
                                                ui.selectable_value(
                                                    &mut self.jump_id,
                                                    String::new(),
                                                    crate::i18n::tr("None — connect directly"),
                                                );
                                                if !self.jump_id.is_empty()
                                                    && !jump_choices
                                                        .iter()
                                                        .any(|p| p.id == self.jump_id)
                                                {
                                                    let current = if profiles
                                                        .iter()
                                                        .any(|p| p.id == self.jump_id)
                                                    {
                                                        crate::i18n::tr("(unavailable)")
                                                    } else {
                                                        crate::i18n::tr("(deleted session)")
                                                    };
                                                    let current_id = self.jump_id.clone();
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
                                        ui.end_row();
                                        ui.label(crate::i18n::tr("Legacy devices"));
                                        let mut legacy_changed = false;
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(field_width, 0.0),
                                            egui::Layout::top_down(egui::Align::LEFT),
                                            |ui| {
                                                legacy_changed = ui
                                                    .checkbox(
                                                        &mut self.legacy,
                                                        crate::i18n::tr(
                                                            "Legacy device compatibility (SHA-1 kex, CBC, ssh-rsa, non-standard host keys)",
                                                        ),
                                                    )
                                                    .changed();
                                            },
                                        );
                                        if legacy_changed && self.legacy {
                                            self.auto_sftp = false;
                                        }
                                        ui.end_row();
                                        if self.kind == SessionKind::Ssh {
                                            ui.label(crate::i18n::tr("SFTP"));
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(field_width, 0.0),
                                                egui::Layout::top_down(egui::Align::LEFT),
                                                |ui| {
                                                    ui.checkbox(
                                                        &mut self.auto_sftp,
                                                        crate::i18n::tr(
                                                            "Connect SFTP automatically (browse this server's files in the Filer)",
                                                        ),
                                                    );
                                                },
                                            );
                                            ui.end_row();
                                        }
                                        if self.legacy {
                                            ui.label("");
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(crate::i18n::tr(
                                                        "This compatibility mode accepts cryptography old firmware can do — SHA-1 algorithms, or host keys encoded in violation of RFC 4251. Keep it off unless this device needs it.",
                                                    ))
                                                    .small()
                                                    .color(ui.visuals().warn_fg_color),
                                                )
                                                .wrap(),
                                            );
                                            ui.end_row();
                                        }
                                    } else {
                                        ui.label(crate::i18n::tr("Password"));
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.password)
                                                .password(true)
                                                .desired_width(field_width),
                                        );
                                        ui.end_row();
                                        if self.kind == SessionKind::Telnet {
                                            ui.label("");
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(crate::i18n::tr(
                                                        "Telnet sends everything you type, passwords included, without encryption. Use it only on a trusted network.",
                                                    ))
                                                    .small()
                                                    .color(ui.visuals().warn_fg_color),
                                                )
                                                .wrap(),
                                            );
                                            ui.end_row();
                                        } else if self.kind == SessionKind::Ftp {
                                            ui.label("");
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(crate::i18n::tr(
                                                        "Standard FTP sends credentials and file contents without encryption.",
                                                    ))
                                                    .small()
                                                    .color(ui.visuals().warn_fg_color),
                                                )
                                                .wrap(),
                                            );
                                            ui.end_row();
                                        }
                                    }
                                }
                            }
                            if !matches!(self.kind, SessionKind::Sftp | SessionKind::Ftp) {
                                ui.label(crate::i18n::tr("Encoding"));
                                egui::ComboBox::from_id_salt("profile-encoding")
                                    .selected_text(self.encoding.clone())
                                    .width(field_width)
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
                                ui.end_row();
                                ui.label(crate::i18n::tr("Backspace sends"));
                                egui::ComboBox::from_id_salt("profile-backspace")
                                    .selected_text(if self.backspace_control_h {
                                        "^H (BS, 0x08)"
                                    } else {
                                        "^? (DEL, 0x7f)"
                                    })
                                    .width(field_width)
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
                                ui.end_row();
                                if matches!(self.kind, SessionKind::Local | SessionKind::Ssh) {
                                    ui.label(crate::i18n::tr("Locale"));
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.locale)
                                            .desired_width(field_width)
                                            .hint_text(crate::i18n::tr("Automatic")),
                                    );
                                    ui.end_row();
                                }
                            }
                        });
                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(crate::i18n::tr("SESSION BEHAVIOR"))
                            .small()
                            .strong(),
                    );
                    ui.add_space(4.0);
                    if ui
                        .checkbox(
                            &mut self.confirm_close,
                            crate::i18n::tr("Confirm before closing a session"),
                        )
                        .changed()
                    {
                        self.close_default_update = Some(self.confirm_close);
                    }
                    if !matches!(self.kind, SessionKind::Sftp | SessionKind::Ftp) {
                        if ui
                            .checkbox(
                                &mut self.record,
                                crate::i18n::tr("Record this session's output to a file"),
                            )
                            .changed()
                        {
                            self.record_default_update = Some(self.record);
                        }
                        if self.record {
                            ui.horizontal_top(|ui| {
                                ui.label(crate::i18n::tr("Folder"));
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.record_dir)
                                        .desired_width((width - 190.0).max(140.0))
                                        .hint_text(
                                            edgeterm_core::session::recording::default_dir()
                                                .display()
                                                .to_string(),
                                        ),
                                );
                                if ui.button(crate::i18n::tr("Browse…")).clicked()
                                    && let Some(folder) = rfd::FileDialog::new().pick_folder()
                                {
                                    self.record_dir = folder.display().to_string();
                                }
                            });
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(crate::i18n::tr(
                                        "Each connection starts a new file containing the raw terminal output.",
                                    ))
                                    .small()
                                    .color(ui.visuals().weak_text_color()),
                                )
                                .wrap(),
                            );
                        }
                    }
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
                    if ui.button(crate::i18n::tr("Save")).clicked() {
                        match self.profile() {
                            Ok(profile) => action = Some(ProfileAction::Save(profile)),
                            Err(error) => self.error = Some(error),
                        }
                    }
                    if ui.button(crate::i18n::tr("Cancel")).clicked() {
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
        let list_height = (ctx.content_rect().height() * 0.44).min(360.0).max(120.0);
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
                    let editor = egui::TextEdit::singleline(&mut self.answers[index])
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
        children.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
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
