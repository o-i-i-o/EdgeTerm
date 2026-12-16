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
            "Edit session"
        } else {
            "New session"
        })
        .collapsible(false)
        .resizable(true)
        .default_width(480.0)
        .show(ctx, |ui| {
            egui::Grid::new("profile-form")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(&mut self.name);
                    ui.end_row();
                    if !self.editing {
                        ui.label("Protocol");
                        egui::ComboBox::from_id_salt("profile-kind")
                            .selected_text(kind_label(self.kind))
                            .show_ui(ui, |ui| {
                                for kind in [
                                    SessionKind::Local,
                                    SessionKind::Ssh,
                                    SessionKind::Telnet,
                                    SessionKind::Serial,
                                    SessionKind::Ftp,
                                    SessionKind::Sftp,
                                ] {
                                    ui.selectable_value(&mut self.kind, kind, kind_label(kind));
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
                                            && let Some(path) = rfd::FileDialog::new().pick_file()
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
                                ui.selectable_value(&mut self.encoding, encoding.into(), encoding);
                            }
                        });
                    ui.end_row();
                    if !groups.is_empty() {
                        ui.label("Group");
                        egui::ComboBox::from_id_salt("profile-group")
                            .selected_text(
                                groups
                                    .iter()
                                    .find(|(id, _)| id == &self.group_id)
                                    .map(|(_, name)| name.as_str())
                                    .unwrap_or("None"),
                            )
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.group_id, String::new(), "None");
                                for (id, name) in groups {
                                    ui.selectable_value(&mut self.group_id, id.clone(), name);
                                }
                            });
                        ui.end_row();
                    }
                    if matches!(self.kind, SessionKind::Ssh | SessionKind::Sftp) {
                        ui.label("Legacy devices");
                        ui.checkbox(&mut self.legacy, "Enable old SSH algorithms");
                    }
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

pub fn kind_label(kind: SessionKind) -> &'static str {
    match kind {
        SessionKind::Local => "Local shell",
        SessionKind::Ssh => "SSH",
        SessionKind::Telnet => "Telnet",
        SessionKind::Serial => "Serial",
        SessionKind::Ftp => "FTP",
        SessionKind::Sftp => "SFTP",
    }
}
