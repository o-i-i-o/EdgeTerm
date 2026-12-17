use edgeterm_core::model::{AuthKind, AuthPrompt, SessionKind, SessionProfile};
use egui::{Context, Window};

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
    pub encoding: String,
    pub group_id: String,
    pub jump_id: String,
    pub auth: AuthKind,
    pub legacy: bool,
    pub color: Option<String>,
    base: Option<SessionProfile>,
    pub error: Option<String>,
}

impl ProfileDialog {
    pub fn new_session(kind: SessionKind) -> Self {
        Self {
            open: true,
            kind,
            port: default_port(kind).to_string(),
            baud: "115200".into(),
            encoding: "utf-8".into(),
            auth: AuthKind::Password,
            ..Default::default()
        }
    }

    pub fn new_session_in_group(kind: SessionKind, group_id: String) -> Self {
        let mut dialog = Self::new_session(kind);
        dialog.group_id = group_id;
        dialog
    }

    pub fn edit(profile: &SessionProfile) -> Self {
        Self {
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
            encoding: profile.encoding.clone().unwrap_or_else(|| "utf-8".into()),
            group_id: profile.group_id.clone().unwrap_or_default(),
            jump_id: profile.jump_profile_id.clone().unwrap_or_default(),
            auth: profile.auth.unwrap_or_default(),
            legacy: profile.legacy_compat,
            color: profile.color.clone(),
            base: Some(profile.clone()),
            ..Default::default()
        }
    }

    pub fn profile(&self) -> Result<SessionProfile, String> {
        let name = if self.name.trim().is_empty() {
            match self.kind {
                SessionKind::Local => "Local shell".to_string(),
                SessionKind::Serial => self.serial_port.trim().to_string(),
                _ => format!("{}@{}", self.username.trim(), self.host.trim()),
            }
        } else {
            self.name.trim().to_string()
        };
        if name.is_empty() {
            return Err("Name or host is required".into());
        }
        let needs_host = matches!(
            self.kind,
            SessionKind::Ssh | SessionKind::Sftp | SessionKind::Telnet | SessionKind::Ftp
        );
        if needs_host && self.host.trim().is_empty() {
            return Err("Host is required".into());
        }
        if self.kind == SessionKind::Serial && self.serial_port.trim().is_empty() {
            return Err("Serial port is required".into());
        }
        let port = if self.port.trim().is_empty() {
            None
        } else {
            Some(self.port.parse::<u16>().map_err(|_| "Invalid port")?)
        };
        let baud = self.baud.parse::<u32>().map_err(|_| "Invalid baud rate")?;
        let mut profile = self.base.clone().unwrap_or_default();
        profile.id = self.id.clone();
        profile.name = name;
        profile.kind = self.kind;
        profile.group_id = nonempty(&self.group_id);
        profile.encoding = nonempty(&self.encoding);
        profile.host = nonempty(&self.host);
        profile.port = port;
        profile.username = nonempty(&self.username);
        profile.auth = Some(self.auth);
        profile.password = nonempty(&self.password);
        profile.private_key_path = nonempty(&self.private_key);
        profile.passphrase = nonempty(&self.passphrase);
        profile.shell = nonempty(&self.shell);
        profile.cwd = nonempty(&self.cwd);
        profile.port_name = nonempty(&self.serial_port);
        profile.baud_rate = Some(baud);
        profile.legacy_compat = self.legacy;
        profile.color = self.color.clone();
        profile.jump_profile_id = nonempty(&self.jump_id);
        if self.base.is_none() {
            profile.data_bits = Some(8);
            profile.stop_bits = Some(1);
            profile.parity = Some("none".into());
            profile.flow_control = Some("none".into());
        }
        Ok(profile)
    }

    pub fn show(&mut self, ctx: &Context, groups: &[(String, String)]) -> Option<ProfileAction> {
        let mut action = None;
        if !self.open {
            return None;
        }
        Window::new(if self.editing {
            "Edit Session"
        } else {
            "New Session"
        })
        .collapsible(false)
        .resizable(true)
        .default_width(590.0)
        .default_height(610.0)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .max_height(520.0)
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("SESSION").small().strong());
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for (kind, label, hint) in [
                            (SessionKind::Ssh, "SSH", "Remote shell"),
                            (SessionKind::Telnet, "Telnet", "Network devices"),
                            (SessionKind::Serial, "Serial", "COM / TTY console"),
                            (SessionKind::Sftp, "SFTP / FTP", "File transfer"),
                            (SessionKind::Local, "Shell", "Local terminal"),
                        ] {
                            let selected = self.kind == kind
                                || (kind == SessionKind::Sftp
                                    && matches!(self.kind, SessionKind::Ftp));
                            if ui
                                .selectable_label(selected, format!("{label}\n{hint}"))
                                .clicked()
                                && self.kind != kind
                            {
                                self.kind = kind;
                                self.port = default_port(kind).to_string();
                            }
                        }
                    });
                    ui.add_space(8.0);
                    egui::Grid::new("profile-identity")
                        .num_columns(2)
                        .spacing([14.0, 8.0])
                        .show(ui, |ui| {
                            ui.label("Name");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.name)
                                    .desired_width(390.0)
                                    .hint_text("Optional display name"),
                            );
                            ui.end_row();
                            ui.label("Color");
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
                                            egui::Stroke::new(1.5, egui::Color32::WHITE),
                                        );
                                    }
                                }
                            });
                            ui.end_row();
                            ui.label("Group");
                            egui::ComboBox::from_id_salt("profile-group")
                                .selected_text(
                                    groups
                                        .iter()
                                        .find(|(id, _)| id == &self.group_id)
                                        .map(|(_, name)| name.as_str())
                                        .unwrap_or("No group"),
                                )
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut self.group_id,
                                        String::new(),
                                        "No group",
                                    );
                                    for (id, name) in groups {
                                        ui.selectable_value(&mut self.group_id, id.clone(), name);
                                    }
                                });
                        });
                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new("CONNECTION").small().strong());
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
                                ui.label("Protocol");
                                egui::ComboBox::from_id_salt("profile-protocol-variant")
                                    .selected_text(match self.kind {
                                        SessionKind::Ssh => "SSH",
                                        SessionKind::Telnet => "Telnet",
                                        SessionKind::Ftp => "FTP",
                                        SessionKind::Sftp => "SFTP",
                                        _ => "",
                                    })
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
                                            ui.selectable_value(&mut self.kind, *kind, label);
                                        }
                                    });
                                ui.end_row();
                            }
                            match self.kind {
                                SessionKind::Local => {
                                    ui.label("Shell");
                                    ui.text_edit_singleline(&mut self.shell);
                                    ui.end_row();
                                    ui.label("Start folder");
                                    ui.text_edit_singleline(&mut self.cwd);
                                }
                                SessionKind::Serial => {
                                    ui.label("Device");
                                    ui.text_edit_singleline(&mut self.serial_port);
                                    ui.end_row();
                                    ui.label("Baud rate");
                                    ui.text_edit_singleline(&mut self.baud);
                                }
                                _ => {
                                    ui.label("Host");
                                    ui.text_edit_singleline(&mut self.host);
                                    ui.end_row();
                                    ui.label("Port");
                                    ui.text_edit_singleline(&mut self.port);
                                    ui.end_row();
                                    if self.kind != SessionKind::Telnet {
                                        ui.label("Username");
                                        ui.text_edit_singleline(&mut self.username);
                                        ui.end_row();
                                    }
                                    if matches!(self.kind, SessionKind::Ssh | SessionKind::Sftp) {
                                        ui.label("Authentication");
                                        egui::ComboBox::from_id_salt("profile-auth")
                                            .selected_text(match self.auth {
                                                AuthKind::Password => "Password",
                                                AuthKind::PublicKey => "Private key",
                                                AuthKind::Agent => "SSH agent",
                                            })
                                            .show_ui(ui, |ui| {
                                                ui.selectable_value(
                                                    &mut self.auth,
                                                    AuthKind::Password,
                                                    "Password",
                                                );
                                                ui.selectable_value(
                                                    &mut self.auth,
                                                    AuthKind::PublicKey,
                                                    "Private key",
                                                );
                                                ui.selectable_value(
                                                    &mut self.auth,
                                                    AuthKind::Agent,
                                                    "SSH agent",
                                                );
                                            });
                                        ui.end_row();
                                        if self.auth == AuthKind::PublicKey {
                                            ui.label("Private key");
                                            ui.horizontal(|ui| {
                                                ui.text_edit_singleline(&mut self.private_key);
                                                if ui.button("Browse…").clicked()
                                                    && let Some(path) =
                                                        rfd::FileDialog::new().pick_file()
                                                {
                                                    self.private_key = path.display().to_string();
                                                }
                                            });
                                            ui.end_row();
                                        }
                                    }
                                    if self.auth != AuthKind::Agent {
                                        ui.label(if self.auth == AuthKind::PublicKey {
                                            "Key passphrase"
                                        } else {
                                            "Password"
                                        });
                                        ui.add(
                                            egui::TextEdit::singleline(
                                                if self.auth == AuthKind::PublicKey {
                                                    &mut self.passphrase
                                                } else {
                                                    &mut self.password
                                                },
                                            )
                                            .password(true),
                                        );
                                    }
                                }
                            }
                            ui.end_row();
                            ui.label("Encoding");
                            egui::ComboBox::from_id_salt("profile-encoding")
                                .selected_text(self.encoding.clone())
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
                            if matches!(self.kind, SessionKind::Ssh | SessionKind::Sftp) {
                                ui.label("Legacy devices");
                                ui.checkbox(&mut self.legacy, "Enable old SSH algorithms");
                            }
                        });
                });
            if let Some(error) = &self.error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    match self.profile() {
                        Ok(profile) => action = Some(ProfileAction::Save(profile)),
                        Err(error) => self.error = Some(error),
                    }
                }
                if ui.button("Connect").clicked() {
                    match self.profile() {
                        Ok(profile) => action = Some(ProfileAction::Connect(profile)),
                        Err(error) => self.error = Some(error),
                    }
                }
                if ui.button("Cancel").clicked() {
                    action = Some(ProfileAction::Cancel);
                }
            });
        });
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

pub struct GroupDialog {
    pub mode: GroupDialogMode,
    pub name: String,
    pub location: String,
    pub error: Option<String>,
}

impl GroupDialog {
    pub fn create(kind: SessionKind, parent_id: Option<String>, location: String) -> Self {
        Self {
            mode: GroupDialogMode::Create { kind, parent_id },
            name: String::new(),
            location,
            error: None,
        }
    }

    pub fn rename(group: edgeterm_core::model::SessionGroup, location: String) -> Self {
        let name = group.name.clone();
        Self {
            mode: GroupDialogMode::Rename(group),
            name,
            location,
            error: None,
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
        let mut open = true;
        Window::new(self.title())
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(340.0)
            .show(ctx, |ui| {
                if !self.location.is_empty() {
                    ui.label(
                        egui::RichText::new(&self.location)
                            .small()
                            .color(egui::Color32::GRAY),
                    );
                }
                ui.add_space(4.0);
                ui.label("Name");
                let response = ui.add(
                    egui::TextEdit::singleline(&mut self.name)
                        .desired_width(f32::INFINITY)
                        .hint_text("Group name"),
                );
                if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if self.name.trim().is_empty() {
                        self.error = Some("Name is required".into());
                    } else {
                        action = Some(self.action());
                    }
                }
                if let Some(error) = &self.error {
                    ui.colored_label(egui::Color32::LIGHT_RED, error);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(self.submit_label()).clicked() {
                        if self.name.trim().is_empty() {
                            self.error = Some("Name is required".into());
                        } else {
                            action = Some(self.action());
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        action = Some(GroupDialogAction::Cancel);
                    }
                });
            });
        if !open && action.is_none() {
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
}

impl AuthDialog {
    pub fn new(prompt: AuthPrompt) -> Self {
        Self {
            answers: prompt.prompts.iter().map(|_| String::new()).collect(),
            prompt,
            error: None,
        }
    }

    pub fn show(&mut self, ctx: &Context) -> Option<Option<Vec<String>>> {
        let mut result = None;
        let mut open = true;
        Window::new("Authentication")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(format!(
                    "{} · {}",
                    self.prompt.username, self.prompt.address
                ));
                if !self.prompt.name.is_empty() {
                    ui.strong(&self.prompt.name);
                }
                if !self.prompt.instructions.is_empty() {
                    ui.label(&self.prompt.instructions);
                }
                for (index, field) in self.prompt.prompts.iter().enumerate() {
                    ui.label(&field.prompt);
                    let editor = egui::TextEdit::singleline(&mut self.answers[index])
                        .password(!field.echo)
                        .desired_width(360.0);
                    let response = ui.add(editor);
                    if index == 0 {
                        response.request_focus();
                    }
                }
                if let Some(error) = &self.error {
                    ui.colored_label(egui::Color32::LIGHT_RED, error);
                }
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        result = Some(Some(self.answers.clone()));
                    }
                    if ui.button("Cancel").clicked() {
                        result = Some(None);
                    }
                });
            });
        if !open && result.is_none() {
            result = Some(None);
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
        let mut open = true;
        Window::new(&self.title)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(&self.message);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let button = egui::Button::new(&self.confirm);
                    if ui
                        .add(if self.dangerous {
                            button.fill(egui::Color32::from_rgb(130, 45, 45))
                        } else {
                            button
                        })
                        .clicked()
                    {
                        result = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        result = Some(false);
                    }
                });
            });
        if !open && result.is_none() {
            result = Some(false);
        }
        result
    }
}

fn nonempty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn default_port(kind: SessionKind) -> u16 {
    match kind {
        SessionKind::Ssh | SessionKind::Sftp => 22,
        SessionKind::Ftp => 21,
        SessionKind::Telnet => 23,
        _ => 0,
    }
}
