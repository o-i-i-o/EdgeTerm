//! Session / authentication / confirmation dialogs and dialog key routing.

use gpui::{Context, KeyDownEvent, Window};

use edgeterm_core::model::{
    AuthKind, AuthPrompt, CommandScope, LineEnding, SessionGroup, SessionKind, SessionProfile,
};

use crate::state::{
    default_profile, Dialog, EditableText, EdgeTermApp, FocusKind, SessionDialogState,
};
use crate::theme::ThemeMode;

impl EdgeTermApp {
    // --- opening dialogs ----------------------------------------------------

    pub fn open_session_dialog(
        &mut self,
        editing: Option<&str>,
        kind: SessionKind,
        group_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let existing = editing.and_then(|id| self.profiles.iter().find(|p| p.id == id).cloned());
        let kind = existing.as_ref().map(|p| p.kind).unwrap_or(kind);
        let profile = existing.clone().unwrap_or_else(|| {
            let mut profile = default_profile(kind, group_id.clone());
            profile.confirm_close = Some(self.settings.confirm_close);
            if !matches!(kind, SessionKind::Ftp | SessionKind::Sftp) {
                profile.record = self.settings.default_record;
            }
            profile
        });
        self.populate_session_form(&profile, kind);
        self.form.active = Some("name".into());
        self.dialog = Some(Dialog::Session(SessionDialogState {
            editing_id: existing.map(|p| p.id),
            save_tab_id: None,
            kind,
            group_id: profile.group_id.clone(),
            color: profile.color.clone(),
            show_secrets: false,
            error: None,
        }));
        self.focus_kind = FocusKind::Dialog;
        cx.notify();
    }

    fn populate_session_form(&mut self, profile: &SessionProfile, kind: SessionKind) {
        self.form.clear();
        self.form.set("name", profile.name.clone());
        self.form.set("group", profile.group_id.clone().unwrap_or_default());
        self.form.set("color", profile.color.clone().unwrap_or_default());
        self.form
            .set("encoding", profile.encoding.clone().unwrap_or_default());
        self.form
            .set("locale", profile.locale.clone().unwrap_or_default());
        self.form.set(
            "backspace",
            profile
                .backspace
                .clone()
                .unwrap_or_else(|| self.settings.default_backspace.clone()),
        );
        self.form.set_bool("record", profile.record);
        self.form
            .set("record_dir", profile.record_dir.clone().unwrap_or_default());
        self.form
            .set_bool("confirm_close", profile.confirm_close.unwrap_or(self.settings.confirm_close));
        self.form.set("shell", profile.shell.clone().unwrap_or_default());
        self.form.set("cwd", profile.cwd.clone().unwrap_or_default());
        self.form.set("host", profile.host.clone().unwrap_or_default());
        self.form.set(
            "port",
            profile
                .port
                .map(|p| p.to_string())
                .unwrap_or_else(|| match kind {
                    SessionKind::Ssh | SessionKind::Sftp => "22".into(),
                    SessionKind::Ftp => "21".into(),
                    SessionKind::Telnet => "23".into(),
                    _ => String::new(),
                }),
        );
        self.form
            .set("username", profile.username.clone().unwrap_or_default());
        let auth = match profile.auth.unwrap_or(AuthKind::Password) {
            AuthKind::Password => "password",
            AuthKind::PublicKey => "key",
            AuthKind::Agent => "agent",
        };
        self.form.set("auth", auth);
        self.form
            .set("password", profile.password.clone().unwrap_or_default());
        self.form.set(
            "private_key_path",
            profile.private_key_path.clone().unwrap_or_default(),
        );
        self.form
            .set("passphrase", profile.passphrase.clone().unwrap_or_default());
        self.form.set(
            "jump_profile_id",
            profile.jump_profile_id.clone().unwrap_or_default(),
        );
        self.form
            .set_bool("auto_sftp", profile.auto_sftp_enabled());
        self.form.set_bool("legacy_compat", profile.legacy_compat);
        self.form
            .set("port_name", profile.port_name.clone().unwrap_or_default());
        self.form.set(
            "baud_rate",
            profile
                .baud_rate
                .map(|b| b.to_string())
                .unwrap_or_else(|| "115200".into()),
        );
        self.form.set(
            "data_bits",
            profile.data_bits.map(|b| b.to_string()).unwrap_or_else(|| "8".into()),
        );
        self.form.set(
            "stop_bits",
            profile.stop_bits.map(|b| b.to_string()).unwrap_or_else(|| "1".into()),
        );
        self.form.set(
            "parity",
            profile.parity.clone().unwrap_or_else(|| "none".into()),
        );
        self.form.set(
            "flow_control",
            profile
                .flow_control
                .clone()
                .unwrap_or_else(|| "none".into()),
        );
    }

    /// Opens the session editor for a tab's "Save Session…" command. Saving
    /// updates the tab's live profile without reconnecting it.
    pub fn open_save_tab_dialog(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        let Some(session) = self.sessions.get(tab_id) else {
            return;
        };
        let profile = session.profile.clone();
        let kind = profile.kind;
        self.populate_session_form(&profile, kind);
        self.form.active = Some("name".into());
        self.dialog = Some(Dialog::Session(SessionDialogState {
            editing_id: (!profile.id.is_empty()).then(|| profile.id.clone()),
            save_tab_id: Some(tab_id.to_string()),
            kind,
            group_id: profile.group_id.clone(),
            color: profile.color.clone(),
            show_secrets: false,
            error: None,
        }));
        self.focus_kind = FocusKind::Dialog;
        cx.notify();
    }

    pub fn open_auth_dialog(&mut self, prompt: AuthPrompt, cx: &mut Context<Self>) {
        self.form.clear();
        for (i, field) in prompt.prompts.iter().enumerate() {
            let key = format!("auth-{i}");
            self.form.set(&key, String::new());
            let _ = field;
        }
        self.form.active = Some("auth-0".into());
        self.dialog = Some(Dialog::Auth { prompt });
        self.focus_kind = FocusKind::Dialog;
        cx.notify();
    }

    pub fn open_settings_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog = Some(Dialog::Settings);
        self.focus_kind = FocusKind::Dialog;
        cx.notify();
    }

    pub fn open_shortcuts_dialog(&mut self, cx: &mut Context<Self>) {
        self.shortcuts_draft = Some(self.settings.shortcuts.clone());
        self.dialog = Some(Dialog::Shortcuts {
            recording: None,
            message: None,
        });
        self.focus_kind = FocusKind::Dialog;
        cx.notify();
    }

    pub fn open_message(&mut self, title: impl Into<String>, body: impl Into<String>, cx: &mut Context<Self>) {
        self.dialog = Some(Dialog::Message {
            title: title.into(),
            body: body.into(),
        });
        self.focus_kind = FocusKind::Dialog;
        cx.notify();
    }

    // --- session dialog editing ---------------------------------------------

    pub fn session_dialog_kind(&self) -> Option<SessionKind> {
        match &self.dialog {
            Some(Dialog::Session(state)) => Some(state.kind),
            _ => None,
        }
    }

    pub fn session_dialog_set_kind(&mut self, kind: SessionKind, cx: &mut Context<Self>) {
        let Some(Dialog::Session(state)) = self.dialog.as_mut() else {
            return;
        };
        if state.kind == kind {
            return;
        }
        state.kind = kind;
        let port = match kind {
            SessionKind::Ssh | SessionKind::Sftp => "22",
            SessionKind::Ftp => "21",
            SessionKind::Telnet => "23",
            _ => "",
        };
        self.form.set("port", port);
        if self.form.get("name").trim().is_empty()
            || matches!(
                self.form.get("name"),
                "SSH" | "SFTP" | "FTP" | "Telnet" | "Serial" | "Local Shell"
            )
        {
            self.form.set("name", crate::state::kind_label(kind));
        }
        if kind == SessionKind::Serial {
            if self.form.get("port_name").trim().is_empty() {
                if let Some(first) = self.serial_ports.first() {
                    self.form.set("port_name", first.port_name.clone());
                }
            }
        }
        cx.notify();
    }

    pub fn session_dialog_cycle_auth(&mut self, cx: &mut Context<Self>) {
        let next = match self.form.get("auth") {
            "password" => "key",
            "key" => "agent",
            _ => "password",
        };
        self.form.set("auth", next);
        cx.notify();
    }

    pub fn session_dialog_cycle_group(&mut self, cx: &mut Context<Self>) {
        let Some(kind) = self.session_dialog_kind() else {
            return;
        };
        let mut ids: Vec<Option<String>> = vec![None];
        for group in self.groups.iter().filter(|g| g.kind == kind) {
            ids.push(Some(group.id.clone()));
        }
        let current = self.form.get("group").to_string();
        let idx = ids
            .iter()
            .position(|id| id.as_deref().unwrap_or("") == current)
            .unwrap_or(0);
        let next = ids[(idx + 1) % ids.len()].clone();
        if let Some(Dialog::Session(state)) = self.dialog.as_mut() {
            state.group_id = next.clone();
        }
        self.form.set("group", next.unwrap_or_default());
        cx.notify();
    }

    pub fn session_dialog_cycle_jump(&mut self, cx: &mut Context<Self>) {
        let editing_id = match &self.dialog {
            Some(Dialog::Session(state)) => state.editing_id.clone(),
            _ => None,
        };
        let leads_back = |candidate: &SessionProfile| -> bool {
            let Some(editing_id) = editing_id.as_deref() else {
                return false;
            };
            let mut seen = std::collections::HashSet::new();
            let mut current = Some(candidate);
            while let Some(profile) = current {
                if profile.id == editing_id {
                    return true;
                }
                if !seen.insert(profile.id.clone()) {
                    return false;
                }
                current = profile
                    .jump_profile_id
                    .as_deref()
                    .and_then(|id| self.profiles.iter().find(|p| p.id == id));
            }
            false
        };
        let mut ids: Vec<Option<String>> = vec![None];
        for profile in self.profiles.iter().filter(|p| {
            !p.id.is_empty()
                && p.is_ssh_transport()
                && editing_id.as_deref() != Some(p.id.as_str())
                && !leads_back(p)
        }) {
            ids.push(Some(profile.id.clone()));
        }
        let current = self.form.get("jump_profile_id").to_string();
        let idx = ids
            .iter()
            .position(|id| id.as_deref().unwrap_or("") == current)
            .unwrap_or(0);
        let next = ids[(idx + 1) % ids.len()].clone();
        self.form.set("jump_profile_id", next.unwrap_or_default());
        cx.notify();
    }

    pub fn session_dialog_cycle_encoding(&mut self, forward: bool, cx: &mut Context<Self>) {
        let mut labels: Vec<String> = vec![String::new()];
        labels.extend(crate::state::ENCODINGS.iter().map(|s| s.to_string()));
        let current = self.form.get("encoding").to_string();
        let idx = labels.iter().position(|l| l == &current).unwrap_or(0);
        let next = if forward {
            (idx + 1) % labels.len()
        } else {
            (idx + labels.len() - 1) % labels.len()
        };
        self.form.set("encoding", labels[next].clone());
        cx.notify();
    }

    pub fn session_dialog_set_color(&mut self, color: Option<String>, cx: &mut Context<Self>) {
        if let Some(Dialog::Session(state)) = self.dialog.as_mut() {
            state.color = color.clone();
        }
        self.form.set("color", color.unwrap_or_default());
        cx.notify();
    }

    pub fn session_dialog_toggle_secrets(&mut self, cx: &mut Context<Self>) {
        if let Some(Dialog::Session(state)) = self.dialog.as_mut() {
            state.show_secrets = !state.show_secrets;
        }
        cx.notify();
    }

    pub fn session_dialog_toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        self.form.toggle(key);
        match key {
            "confirm_close" => {
                self.settings.confirm_close = self.form.bool("confirm_close");
                let _ = self.settings.save();
            }
            "record" => {
                self.settings.default_record = self.form.bool("record");
                let _ = self.settings.save();
            }
            "legacy_compat" if self.form.bool("legacy_compat") => {
                if self.session_dialog_kind() == Some(SessionKind::Ssh) {
                    self.form.set_bool("auto_sftp", false);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn session_profile_from_form(&self, state: &SessionDialogState) -> Result<SessionProfile, String> {
        let kind = state.kind;
        let is_file = matches!(kind, SessionKind::Ftp | SessionKind::Sftp);
        let mut profile = default_profile(kind, state.group_id.clone());
        if let Some(id) = &state.editing_id {
            profile.id = id.clone();
        }

        // Name falls back to the same target-derived default the dialog shows.
        let mut name = self.form.get("name").trim().to_string();
        if name.is_empty() {
            name = match kind {
                SessionKind::Local => "shell".into(),
                SessionKind::Ssh => self.form.get("host").trim().to_string(),
                SessionKind::Sftp => self.form.get("host").trim().to_string(),
                SessionKind::Ftp => self.form.get("host").trim().to_string(),
                SessionKind::Telnet => self.form.get("host").trim().to_string(),
                SessionKind::Serial => self.form.get("port_name").trim().to_string(),
            };
            if name.is_empty() {
                name = match kind {
                    SessionKind::Local => "shell".into(),
                    SessionKind::Serial => "serial".into(),
                    _ => profile.protocol().into(),
                };
            }
        }
        profile.name = name;
        profile.group_id = state.group_id.clone();
        let color = self.form.get("color").trim();
        profile.color = if color.is_empty() {
            None
        } else {
            Some(color.to_string())
        };

        // Encoding belongs to terminal sessions and UTF-8 is stored as absent.
        let encoding = self.form.get("encoding").trim().to_ascii_lowercase();
        profile.encoding = if !is_file && !encoding.is_empty() && encoding != "utf-8" {
            Some(encoding)
        } else {
            None
        };

        // Locale is only meaningful to local shells and SSH servers.
        let locale = self.form.get("locale").trim();
        let locale = if matches!(kind, SessionKind::Local | SessionKind::Ssh) && !locale.is_empty() {
            Some(locale.to_string())
        } else {
            None
        };
        if let Some(locale) = &locale {
            let valid = !locale.is_empty()
                && locale.len() <= 64
                && locale
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '@' | '-'));
            if !valid {
                return Err(
                    "Locale must be a locale name such as en_US.UTF-8 or C.UTF-8.".into(),
                );
            }
        }
        profile.locale = locale;

        // ^? is xterm's own and stored as absent.
        let backspace = self.form.get("backspace").trim();
        profile.backspace = if !is_file && backspace == "controlH" {
            Some("controlH".into())
        } else {
            None
        };

        // Recording is terminal-only; the folder stays even while the box is off.
        profile.record = !is_file && self.form.bool("record");
        let record_dir = self.form.get("record_dir").trim();
        profile.record_dir = if is_file || record_dir.is_empty() {
            None
        } else {
            Some(record_dir.to_string())
        };
        profile.confirm_close = Some(self.form.bool("confirm_close"));

        match kind {
            SessionKind::Local => {
                let shell = self.form.get("shell").trim();
                profile.shell = if shell.is_empty() {
                    None
                } else {
                    Some(shell.to_string())
                };
                let cwd = self.form.get("cwd").trim();
                profile.cwd = if cwd.is_empty() {
                    None
                } else {
                    Some(cwd.to_string())
                };
                profile.legacy_compat = false;
                profile.auto_sftp = None;
            }
            SessionKind::Serial => {
                let port_name = self.form.get("port_name").trim();
                if port_name.is_empty() {
                    return Err("Choose a serial port".into());
                }
                profile.port_name = Some(port_name.to_string());
                let baud: u32 = self
                    .form
                    .get("baud_rate")
                    .trim()
                    .parse()
                    .map_err(|_| {
                        "Baud rate must be a positive whole number up to 4294967295."
                            .to_string()
                    })?;
                if baud == 0 {
                    return Err(
                        "Baud rate must be a positive whole number up to 4294967295.".into(),
                    );
                }
                profile.baud_rate = Some(baud);
                let data_bits: u8 = self
                    .form
                    .get("data_bits")
                    .trim()
                    .parse()
                    .map_err(|_| "Data bits must be 5, 6, 7 or 8.".to_string())?;
                if !(5..=8).contains(&data_bits) {
                    return Err("Data bits must be 5, 6, 7 or 8.".into());
                }
                profile.data_bits = Some(data_bits);
                let stop_bits: u8 = self
                    .form
                    .get("stop_bits")
                    .trim()
                    .parse()
                    .map_err(|_| "Stop bits must be 1 or 2.".to_string())?;
                if !matches!(stop_bits, 1 | 2) {
                    return Err("Stop bits must be 1 or 2.".into());
                }
                profile.stop_bits = Some(stop_bits);
                let parity = self.form.get("parity").trim();
                profile.parity = Some(
                    if matches!(parity, "odd" | "even") {
                        parity
                    } else {
                        "none"
                    }
                    .to_string(),
                );
                let flow = self.form.get("flow_control").trim();
                profile.flow_control = Some(
                    if matches!(flow, "software" | "hardware") {
                        flow
                    } else {
                        "none"
                    }
                    .to_string(),
                );
                profile.legacy_compat = false;
                profile.auto_sftp = None;
            }
            SessionKind::Ssh | SessionKind::Sftp | SessionKind::Ftp | SessionKind::Telnet => {
                let host = self.form.get("host").trim();
                if host.is_empty() {
                    return Err("Enter the host to connect to".into());
                }
                profile.host = Some(host.to_string());
                let port_text = self.form.get("port").trim();
                let port: u16 = if port_text.is_empty() {
                    match kind {
                        SessionKind::Ftp => 21,
                        SessionKind::Telnet => 23,
                        _ => 22,
                    }
                } else {
                    port_text.parse().map_err(|_| {
                        "Port must be a number between 1 and 65535".to_string()
                    })?
                };
                if port == 0 {
                    return Err("Port must be a number between 1 and 65535".into());
                }
                profile.port = Some(port);
                let username = self.form.get("username").trim();
                profile.username = if username.is_empty() {
                    None
                } else {
                    Some(username.to_string())
                };

                if matches!(kind, SessionKind::Ssh | SessionKind::Sftp) {
                    let auth = match self.form.get("auth") {
                        "key" => AuthKind::PublicKey,
                        "agent" => AuthKind::Agent,
                        _ => AuthKind::Password,
                    };
                    profile.auth = Some(auth);
                    let password = self.form.get("password").to_string();
                    profile.password = if password.is_empty() {
                        None
                    } else {
                        Some(password)
                    };
                    let key = self.form.get("private_key_path").trim();
                    if auth == AuthKind::PublicKey && key.is_empty() {
                        return Err("Choose a private key file for public key auth".into());
                    }
                    profile.private_key_path = if key.is_empty() {
                        None
                    } else {
                        Some(key.to_string())
                    };
                    let passphrase = self.form.get("passphrase").to_string();
                    profile.passphrase = if passphrase.is_empty() {
                        None
                    } else {
                        Some(passphrase)
                    };
                    let jump = self.form.get("jump_profile_id").trim();
                    profile.jump_profile_id = if jump.is_empty() {
                        None
                    } else {
                        Some(jump.to_string())
                    };
                    profile.legacy_compat = self.form.bool("legacy_compat");
                    profile.auto_sftp = if kind == SessionKind::Ssh {
                        Some(self.form.bool("auto_sftp"))
                    } else {
                        None
                    };
                } else {
                    // FTP and Telnet save the optional password typed here;
                    // SSH-only authentication and transport options stay off.
                    profile.auth = None;
                    let password = self.form.get("password").to_string();
                    profile.password = if password.is_empty() {
                        None
                    } else {
                        Some(password)
                    };
                    profile.private_key_path = None;
                    profile.passphrase = None;
                    profile.jump_profile_id = None;
                    profile.legacy_compat = false;
                    profile.auto_sftp = None;
                }
            }
        }
        Ok(profile)
    }

    pub fn session_dialog_save(&mut self, connect: bool, cx: &mut Context<Self>) {
        let Some(Dialog::Session(state)) = self.dialog.clone() else {
            return;
        };
        match self.session_profile_from_form(&state) {
            Ok(profile) => {
                match self.service.save_profile(profile.clone()) {
                    Ok(saved) => {
                        self.refresh_profiles();
                        if let Some(tab_id) = state.save_tab_id.clone() {
                            if let Some(session) = self.sessions.get_mut(&tab_id) {
                                session.profile = saved.clone();
                                if let Some(info) = session.info.as_mut() {
                                    info.profile_id = Some(saved.id.clone());
                                    info.name = saved.name.clone();
                                    info.color = saved.color.clone();
                                }
                            }
                        }
                        self.dialog = None;
                        self.focus_kind = FocusKind::Terminal;
                        self.toast(format!("Saved session \"{}\"", saved.name));
                        if connect {
                            self.open_profile_in_active_pane(saved, cx);
                        } else {
                            cx.notify();
                        }
                    }
                    Err(error) => {
                        if let Some(Dialog::Session(state)) = self.dialog.as_mut() {
                            state.error = Some(error.to_string());
                        }
                        cx.notify();
                    }
                }
            }
            Err(error) => {
                if let Some(Dialog::Session(state)) = self.dialog.as_mut() {
                    state.error = Some(error);
                }
                cx.notify();
            }
        }
    }

    // --- dialog key handling ------------------------------------------------

    pub fn handle_dialog_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;

        if key == "escape" && !mods.modified() {
            self.cancel_dialog(cx);
            return;
        }

        if key == "tab" {
            self.form.cycle(mods.shift);
            cx.notify();
            return;
        }

        if key == "enter" && !mods.modified() {
            self.confirm_dialog(window, cx);
            return;
        }

        // Some dialogs answer to specific keys before text editing.
        match self.dialog.as_mut() {
            Some(Dialog::SshConfig { preview, selected }) => {
                if key == "space" {
                    if selected.len() == preview.entries.len() {
                        selected.clear();
                    } else {
                        for entry in &preview.entries {
                            selected.insert(entry.alias.clone());
                        }
                    }
                    cx.notify();
                    return;
                }
            }
            Some(Dialog::Shortcuts { .. }) => {
                if key == "backspace" && !mods.modified() {
                    // Clear the selected command's binding via the UI; keys
                    // are otherwise reserved for recording.
                    cx.notify();
                    return;
                }
            }
            _ => {}
        }

        if !mods.control && !mods.platform {
            if let Some(text) = self.form.active_text_mut() {
                match key {
                    "backspace" => text.backspace(),
                    "delete" => text.delete(),
                    "left" => text.left(),
                    "right" => text.right(),
                    "home" => text.home(),
                    "end" => text.end(),
                    "up" | "down" => {
                        self.form.cycle(key == "up");
                    }
                    _ => {
                        if let Some(ch) = event.keystroke.key_char.as_deref() {
                            if !ch.is_empty() && ch != "\r" && ch != "\n" {
                                text.insert(ch);
                            }
                        }
                    }
                }
                cx.notify();
            }
        }
    }

    pub fn cancel_dialog(&mut self, cx: &mut Context<Self>) {
        let dialog = self.dialog.take();
        match dialog {
            Some(Dialog::HostKey {
                change,
                session_id,
                ..
            }) => {
                let _ = change;
                self.close_session_now(&session_id, cx);
            }
            Some(Dialog::Auth { prompt }) => {
                let _ = self.service.answer_auth_prompt(&prompt.id, None);
                self.focus_kind = FocusKind::Terminal;
            }
            Some(Dialog::Shortcuts { .. }) => {
                self.shortcuts_draft = None;
            }
            _ => {}
        }
        self.dialog = None;
        self.form.clear();
        if self.focus_kind == FocusKind::Dialog {
            self.focus_kind = FocusKind::Terminal;
        }
        cx.notify();
    }

    pub fn confirm_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog.clone() else {
            return;
        };
        let _ = window;
        match dialog {
            Dialog::Session(_) => self.session_dialog_save(true, cx),
            Dialog::HostKey {
                change,
                session_id,
                profile,
                pane_id,
            } => {
                if let Err(error) = self.service.accept_host_key(&change.id) {
                    self.toast(format!("Could not accept host key: {error}"));
                    cx.notify();
                    return;
                }
                self.dialog = None;
                let _ = pane_id;
                self.reconnect_session(&session_id, cx);
                let _ = profile;
                self.focus_kind = FocusKind::Terminal;
                cx.notify();
            }
            Dialog::Auth { prompt } => {
                let mut responses = Vec::new();
                for i in 0..prompt.prompts.len() {
                    let key = format!("auth-{i}");
                    responses.push(self.form.get(&key).to_string());
                }
                if let Err(error) = self.service.answer_auth_prompt(&prompt.id, Some(responses)) {
                    self.toast(format!("Could not answer authentication prompt: {error}"));
                    cx.notify();
                    return;
                }
                self.dialog = None;
                self.form.clear();
                self.focus_kind = FocusKind::Terminal;
                cx.notify();
            }
            Dialog::ConfirmClose { session_ids } => {
                self.dialog = None;
                for id in session_ids {
                    self.close_session_now(&id, cx);
                }
            }
            Dialog::ConfirmQuit => {
                self.dialog = None;
                self.quit_now(cx);
            }
            Dialog::ConfirmDeleteProfile { id, .. } => {
                self.dialog = None;
                match self.service.delete_profile(&id) {
                    Ok(()) => {
                        self.refresh_profiles();
                        self.toast("Session deleted");
                    }
                    Err(error) => self.toast(format!("Could not delete session: {error}")),
                }
                cx.notify();
            }
            Dialog::ConfirmDeleteGroup { id, .. } => {
                self.dialog = None;
                match self.service.delete_session_group(&id) {
                    Ok(()) => {
                        self.refresh_profiles();
                        self.toast("Group deleted");
                    }
                    Err(error) => self.toast(format!("Could not delete group: {error}")),
                }
                cx.notify();
            }
            Dialog::GroupName {
                kind,
                parent_id,
                editing_id,
            } => {
                let name = self.form.get("name").trim().to_string();
                if name.is_empty() {
                    return;
                }
                let group = SessionGroup {
                    id: editing_id.clone().unwrap_or_default(),
                    name,
                    kind,
                    parent_id,
                };
                self.dialog = None;
                match self.service.save_session_group(group) {
                    Ok(_) => {
                        self.refresh_profiles();
                        self.toast("Group saved");
                    }
                    Err(error) => self.toast(format!("Could not save group: {error}")),
                }
                cx.notify();
            }
            Dialog::ConfirmDeleteFiles { side, entries } => {
                self.dialog = None;
                self.delete_entries_now(side, entries, cx);
            }
            Dialog::Settings => {
                let _ = self.settings.save();
                self.dialog = None;
                self.focus_kind = FocusKind::Terminal;
                self.refresh_terminal_sizes(cx);
            }
            Dialog::Shortcuts { .. } => {
                if let Some(draft) = self.shortcuts_draft.take() {
                    self.settings.shortcuts = draft;
                    let _ = self.settings.save();
                }
                self.dialog = None;
                self.focus_kind = FocusKind::Terminal;
                cx.notify();
            }
            Dialog::About | Dialog::Message { .. } => {
                self.dialog = None;
                self.focus_kind = FocusKind::Terminal;
                cx.notify();
            }
            Dialog::PasteWarning { session_id, text } => {
                self.dialog = None;
                self.paste_text(session_id, text, true, cx);
            }
            Dialog::Input(_) => {
                self.submit_dialog_input(cx);
            }
            Dialog::ImportSessions { data, path } => {
                let _ = path;
                self.dialog = None;
                match self.service.import_app_data(data) {
                    Ok(summary) => {
                        self.refresh_profiles();
                        self.refresh_sender_commands();
                        self.open_message(
                            "Sessions imported",
                            format!(
                                "{} session(s), {} group(s) and {} sender command(s) imported. {} sender command(s) skipped.",
                                summary.profiles,
                                summary.groups,
                                summary.sender_commands,
                                summary.skipped_sender_commands
                            ),
                            cx,
                        );
                    }
                    Err(error) => self.toast(format!("Import failed: {error}")),
                }
            }
            Dialog::SshConfig { preview, selected } => {
                self.dialog = None;
                let aliases: Vec<String> = selected.into_iter().collect();
                match self.service.import_ssh_config(&preview.path, aliases, None) {
                    Ok(summary) => {
                        self.refresh_profiles();
                        self.open_message(
                            "SSH config imported",
                            format!(
                                "{} added, {} updated, {} jump host(s) created.{}",
                                summary.added,
                                summary.updated,
                                summary.jump_hosts,
                                if summary.warnings.is_empty() {
                                    String::new()
                                } else {
                                    format!("\n\n{}", summary.warnings.join("\n"))
                                }
                            ),
                            cx,
                        );
                    }
                    Err(error) => self.toast(format!("Import failed: {error}")),
                }
            }
            Dialog::ConfirmClearHistory => {
                self.dialog = None;
                match self.service.clear_command_history() {
                    Ok(()) => self.toast("Command history cleared"),
                    Err(error) => self.toast(format!("Could not clear history: {error}")),
                }
                cx.notify();
            }
            Dialog::ConfirmResetSettings => {
                self.dialog = None;
                self.settings = crate::settings::Settings::default();
                let _ = self.settings.save();
                self.refresh_terminal_sizes(cx);
                self.toast("Settings restored to defaults");
            }
        }
    }

    pub fn submit_dialog_input(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Input(dialog)) = self.dialog.clone() else {
            return;
        };
        match self.submit_input_action(&dialog.action, cx) {
            Ok(()) => {
                self.dialog = None;
                self.form.clear();
                self.focus_kind = FocusKind::Terminal;
                cx.notify();
            }
            Err(error) => {
                if let Some(Dialog::Input(dialog)) = self.dialog.as_mut() {
                    dialog.error = Some(error);
                }
                cx.notify();
            }
        }
    }

    // --- dialog helpers used by the UI --------------------------------------

    pub fn open_group_name_dialog(
        &mut self,
        kind: SessionKind,
        parent_id: Option<String>,
        editing_id: Option<String>,
        current: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.form.clear();
        self.form
            .set("name", current.unwrap_or_default());
        self.form.active = Some("name".into());
        self.dialog = Some(Dialog::GroupName {
            kind,
            parent_id,
            editing_id,
        });
        self.focus_kind = FocusKind::Dialog;
        cx.notify();
    }

    pub fn session_dialog_error(&self) -> Option<String> {
        match &self.dialog {
            Some(Dialog::Session(state)) => state.error.clone(),
            Some(Dialog::Input(dialog)) => dialog.error.clone(),
            _ => None,
        }
    }

    pub fn dialog_is(&self, f: impl Fn(&Dialog) -> bool) -> bool {
        self.dialog.as_ref().map(f).unwrap_or(false)
    }
}

/// Shared by dialogs and the sender: parses the line ending suffix selector.
pub fn ending_from_str(value: &str) -> LineEnding {
    match value {
        "crlf" => LineEnding::Crlf,
        "none" => LineEnding::None,
        _ => LineEnding::Lf,
    }
}

pub fn ending_to_str(ending: LineEnding) -> &'static str {
    match ending {
        LineEnding::None => "none",
        LineEnding::Lf => "lf",
        LineEnding::Crlf => "crlf",
    }
}

pub fn scope_label(scope: &CommandScope) -> String {
    match scope {
        CommandScope::Global => "Global".into(),
        CommandScope::Kind { kind } => format!("All {}", crate::state::kind_label(*kind)),
        CommandScope::Group { id } => format!("Group {id}"),
        CommandScope::Profile { id } => format!("Profile {id}"),
    }
}

/// Convenience used by the settings dialog to cycle a theme.
pub fn next_theme(theme: ThemeMode) -> ThemeMode {
    match theme {
        ThemeMode::Dark => ThemeMode::Light,
        ThemeMode::Light => ThemeMode::SerialxDark,
        ThemeMode::SerialxDark => ThemeMode::SerialxLight,
        ThemeMode::SerialxLight => ThemeMode::Dark,
    }
}

/// Creates a fresh editable field pre-filled with `value`.
pub fn editable(value: impl Into<String>) -> EditableText {
    EditableText::new(value)
}
