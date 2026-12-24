//! Menu actions that are not tied to a single dialog: profile/group CRUD,
//! import/export, shortcut recording and settings toggles.

use std::path::Path;

use gpui::Context;

use edgeterm_core::model::{SessionKind, SessionProfile};
use edgeterm_core::transfer_access::TransferKind;

use crate::dialogs::{next_theme, scope_label};
use crate::shortcuts::{AppShortcut, COMMANDS, KeyChord, chord_problem};
use crate::state::{
    Dialog, DisplaySettingsDraft, EdgeTermApp, ExportKind, FocusKind, InputAction, InputField,
    SideRef, default_file_path,
};

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

impl EdgeTermApp {
    // --- import / export ----------------------------------------------------

    pub fn open_input_export(&mut self, kind: ExportKind, cx: &mut Context<Self>) {
        let (title, default_name) = match kind {
            ExportKind::Sessions => ("Export Sessions", "edgeterm-sessions.edgeterm"),
            ExportKind::ImportSessions => ("Import Sessions", "edgeterm-sessions.edgeterm"),
            ExportKind::Settings => ("Export Settings", "edgeterm-settings.edgeterm"),
            ExportKind::ImportSettings => ("Import Settings", "edgeterm-settings.edgeterm"),
        };
        let action = match kind {
            ExportKind::Sessions => InputAction::ExportSessionsPath,
            ExportKind::ImportSessions => InputAction::ImportSessionsPath,
            ExportKind::Settings => InputAction::ExportSettingsPath,
            ExportKind::ImportSettings => InputAction::ImportSettingsPath,
        };
        self.open_input_dialog(
            self.tr(title).to_string(),
            vec![InputField {
                key: "path".into(),
                label: self.tr("File").to_string(),
                secret: false,
            }],
            action,
            vec![("path".into(), default_file_path(default_name))],
            cx,
        );
    }

    pub fn open_input_dialog_ssh_config(&mut self, cx: &mut Context<Self>) {
        let default = self.service.default_ssh_config_path();
        self.open_input_dialog(
            self.tr("Import SSH Config").to_string(),
            vec![InputField {
                key: "path".into(),
                label: self.tr("SSH config file").to_string(),
                secret: false,
            }],
            InputAction::ImportSshConfigPath,
            vec![("path".into(), default)],
            cx,
        );
    }

    pub fn submit_input_action(
        &mut self,
        action: &InputAction,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match action {
            InputAction::ExportSessionsPath => {
                let path = self.form.get("path").trim().to_string();
                if path.is_empty() {
                    return Err("Choose a file to write".into());
                }
                let stamp = chrono::Local::now().to_rfc3339();
                let summary = self
                    .service
                    .export_session_data(&path, &stamp)
                    .map_err(|e| e.to_string())?;
                self.toast(format!(
                    "Exported {} session(s), {} group(s), {} sender command(s)",
                    summary.profiles, summary.groups, summary.sender_commands
                ));
                Ok(())
            }
            InputAction::ImportSessionsPath => {
                let path = self.form.get("path").trim().to_string();
                if path.is_empty() {
                    return Err("Choose a file to read".into());
                }
                let data = self
                    .service
                    .read_app_data(&path)
                    .map_err(|e| e.to_string())?;
                self.dialog = Some(Dialog::ImportSessions {
                    data,
                    path: path.clone(),
                });
                self.focus_kind = FocusKind::Dialog;
                Ok(())
            }
            InputAction::ExportSettingsPath => {
                let path = self.form.get("path").trim().to_string();
                if path.is_empty() {
                    return Err("Choose a file to write".into());
                }
                let stamp = chrono::Local::now().to_rfc3339();
                self.service
                    .export_settings_data(&path, self.settings_json(), &stamp)
                    .map_err(|e| e.to_string())?;
                self.toast("Settings exported");
                Ok(())
            }
            InputAction::ImportSettingsPath => {
                let path = self.form.get("path").trim().to_string();
                if path.is_empty() {
                    return Err("Choose a file to read".into());
                }
                let data = self
                    .service
                    .read_app_data(&path)
                    .map_err(|e| e.to_string())?;
                let Some(value) = data.settings else {
                    return Err("That file carries no settings".into());
                };
                self.dialog = Some(Dialog::ConfirmImportSettings { value });
                self.focus_kind = FocusKind::Dialog;
                Ok(())
            }
            InputAction::ImportSshConfigPath => {
                let path = self.form.get("path").trim().to_string();
                if path.is_empty() {
                    return Err("Choose an SSH config file".into());
                }
                if !Path::new(&path).exists() {
                    return Err("That file does not exist".into());
                }
                let preview = self
                    .service
                    .read_ssh_config(&path)
                    .map_err(|e| e.to_string())?;
                if preview.entries.is_empty() {
                    return Err("No hosts were found in that file".into());
                }
                let selected = preview
                    .entries
                    .iter()
                    .map(|entry| entry.alias.clone())
                    .collect();
                self.dialog = Some(Dialog::SshConfig { preview, selected });
                self.focus_kind = FocusKind::Dialog;
                Ok(())
            }
            InputAction::FilerPath(_)
            | InputAction::FilerMkdir(_)
            | InputAction::FilerNewFile(_)
            | InputAction::FilerRename { .. }
            | InputAction::FilerUpload { .. } => self.submit_file_input(action, cx),
            InputAction::DisplayBackgroundPath => {
                let path = self.form.get("path").trim().to_string();
                if path.is_empty() {
                    return Err("Enter an image path".into());
                }
                let keep = self
                    .display_draft
                    .as_ref()
                    .map(|draft| draft.background_image.clone())
                    .filter(|name| !name.is_empty());
                let name = self
                    .service
                    .save_background_image(&path, keep.as_deref())
                    .map_err(|e| e.to_string())?;
                if let Some(draft) = self.display_draft.as_mut() {
                    let was_empty = draft.background_image.is_empty();
                    draft.background_image = name;
                    if was_empty {
                        draft.background_opacity = draft
                            .background_opacity
                            .min(crate::settings::BACKGROUND_OPACITY_FIRST);
                    }
                    draft.error = None;
                }
                self.dialog = Some(Dialog::Display);
                self.focus_kind = FocusKind::Dialog;
                Ok(())
            }
            InputAction::SenderRepeat => self.apply_sender_repeat(cx),
            InputAction::XmodemSend {
                session_id,
                block_size,
            } => {
                let path = self.form.get("path").trim().to_string();
                if path.is_empty() {
                    return Err("Choose a file to send".into());
                }
                if !Path::new(&path).is_absolute() {
                    return Err("Enter an absolute file path".into());
                }
                if !Path::new(&path).is_file() {
                    return Err("That file does not exist".into());
                }
                let Some(controller) = self
                    .sessions
                    .get(session_id)
                    .map(|session| session.xmodem.clone())
                else {
                    return Err("The session is gone".into());
                };
                self.service.grant_transfer_path(&path, TransferKind::Read);
                let block_size = *block_size;
                crate::state::runtime().spawn(async move {
                    controller.run_send(block_size, path).await;
                });
                Ok(())
            }
            InputAction::XmodemReceive { session_id } => {
                let path = self.form.get("path").trim().to_string();
                if path.is_empty() {
                    return Err("Choose where to save the file".into());
                }
                if !Path::new(&path).is_absolute() {
                    return Err("Enter an absolute file path".into());
                }
                let Some(controller) = self
                    .sessions
                    .get(session_id)
                    .map(|session| session.xmodem.clone())
                else {
                    return Err("The session is gone".into());
                };
                self.service.grant_transfer_path(&path, TransferKind::Write);
                crate::state::runtime().spawn(async move {
                    controller.run_receive(path).await;
                });
                Ok(())
            }
            InputAction::ZmodemSendFiles { respond, .. } => {
                let raw = self.form.get("path").trim().to_string();
                let paths: Vec<String> = raw
                    .split([';', '\n'])
                    .map(|part| part.trim().trim_matches('"').to_string())
                    .filter(|part| !part.is_empty())
                    .collect();
                if paths.is_empty() {
                    return Err("Choose files to send".into());
                }
                for path in &paths {
                    if !Path::new(path).is_absolute() {
                        return Err("Enter an absolute file path".into());
                    }
                    if !Path::new(path).is_file() {
                        return Err(format!("That file does not exist: {path}"));
                    }
                }
                for path in &paths {
                    self.service.grant_transfer_path(path, TransferKind::Read);
                }
                let _ = respond.try_send(paths);
                Ok(())
            }
            InputAction::ZmodemOffer { respond, .. } => {
                let path = self.form.get("path").trim().to_string();
                if path.is_empty() {
                    return Err("Choose where to save the file".into());
                }
                if !Path::new(&path).is_absolute() {
                    return Err("Enter an absolute file path".into());
                }
                self.service.grant_transfer_path(&path, TransferKind::Write);
                let _ = respond.try_send(Some(path));
                Ok(())
            }
        }
    }

    // --- display settings ---------------------------------------------------

    pub fn open_display_settings(&mut self, cx: &mut Context<Self>) {
        let fonts = self.service.list_system_fonts();
        let mut system_fonts: Vec<String> = Vec::new();
        for font in fonts.iter().filter(|font| font.monospaced) {
            if !system_fonts.contains(&font.name) {
                system_fonts.push(font.name.clone());
            }
        }
        for font in &fonts {
            if !system_fonts.contains(&font.name) {
                system_fonts.push(font.name.clone());
            }
        }
        system_fonts.truncate(60);
        self.display_draft = Some(DisplaySettingsDraft::from_settings(
            &self.settings,
            system_fonts,
        ));
        self.dialog = Some(Dialog::Display);
        self.focus_kind = FocusKind::Dialog;
        self.display_font_menu = None;
        self.display_dialog_scroll
            .set_offset(gpui::point(gpui::px(0.0), gpui::px(0.0)));
        cx.notify();
    }

    pub fn pick_display_background(&mut self, cx: &mut Context<Self>) {
        self.open_input_dialog(
            "Choose Background Image".into(),
            vec![InputField {
                key: "path".into(),
                label: "Image path".into(),
                secret: false,
            }],
            InputAction::DisplayBackgroundPath,
            Vec::new(),
            cx,
        );
    }

    pub fn apply_display_settings(&mut self, cx: &mut Context<Self>) {
        self.display_font_menu = None;
        let Some(draft) = self.display_draft.take() else {
            return;
        };
        let old_image = self.settings.background_image.clone();
        self.settings.panel_font_size = draft.panel_font_size;
        self.settings.font_size = draft.buffer_font_size;
        self.settings.panel_font_family = non_empty(draft.panel_font_family);
        self.settings.font_family = non_empty(draft.buffer_font_family);
        self.settings.terminal_scrollback = draft.terminal_scrollback;
        self.settings.cursor_style = draft.cursor_style;
        self.settings.cursor_blink = draft.cursor_blink;
        self.settings.background_image = non_empty(draft.background_image);
        self.settings.background_opacity = draft.background_opacity;
        self.settings.background_fit = draft.background_fit;
        self.settings.compatibility_mode = draft.compatibility_mode;
        self.settings.normalize();
        let _ = self.settings.save();
        if old_image != self.settings.background_image
            && let Some(old) = old_image
        {
            let _ = self.service.delete_background_image(&old);
        }
        if let Err(error) = self
            .service
            .save_startup_compatibility_mode(self.settings.compatibility_mode)
        {
            self.toast(format!("Cannot save compatibility mode: {error}"));
        }
        self.background_image_path = if self.settings.compatibility_mode {
            None
        } else {
            self.settings
                .background_image
                .as_deref()
                .and_then(|name| self.service.background_image_path(name).ok())
        };
        // Scrollback only feeds the parser when a session is built, so tell
        // every open terminal about the new limit now.
        let scrollback = self.settings.terminal_scrollback as usize;
        for session in self.sessions.values_mut() {
            if let Some(term) = session.term.as_mut() {
                term.set_scrollback_limit(scrollback);
            }
        }
        self.dialog = None;
        self.focus_kind = FocusKind::Terminal;
        self.refresh_terminal_sizes(cx);
        cx.notify();
    }

    /// Re-applies settings that other parts of the UI cache: terminal sizes,
    /// the UI language and the scrollback limit of open sessions.
    pub fn apply_settings_side_effects(&mut self, cx: &mut Context<Self>) {
        let scrollback = self.settings.terminal_scrollback as usize;
        for session in self.sessions.values_mut() {
            if let Some(term) = session.term.as_mut() {
                term.set_scrollback_limit(scrollback);
            }
        }
        self.refresh_terminal_sizes(cx);
        cx.notify();
    }

    pub fn cancel_display_settings(&mut self, cx: &mut Context<Self>) {
        self.display_draft = None;
        self.display_font_menu = None;
        self.dialog = None;
        self.focus_kind = FocusKind::Terminal;
        cx.notify();
    }

    pub fn reset_display_settings(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.display_draft.as_mut() {
            draft.reset_defaults();
        }
        cx.notify();
    }

    pub fn adjust_display_panel_font(&mut self, delta: f32, cx: &mut Context<Self>) {
        if let Some(draft) = self.display_draft.as_mut() {
            draft.panel_font_size = (draft.panel_font_size + delta).clamp(
                crate::settings::PANEL_FONT_MIN,
                crate::settings::PANEL_FONT_MAX,
            );
        }
        cx.notify();
    }

    pub fn adjust_display_buffer_font(&mut self, delta: f32, cx: &mut Context<Self>) {
        if let Some(draft) = self.display_draft.as_mut() {
            draft.buffer_font_size = (draft.buffer_font_size + delta).clamp(
                crate::settings::BUFFER_FONT_MIN,
                crate::settings::BUFFER_FONT_MAX,
            );
        }
        cx.notify();
    }

    pub fn adjust_display_scrollback(&mut self, delta: i64, cx: &mut Context<Self>) {
        if let Some(draft) = self.display_draft.as_mut() {
            let next = draft.terminal_scrollback as i64 + delta;
            draft.terminal_scrollback =
                next.clamp(0, crate::settings::SCROLLBACK_MAX as i64) as u32;
        }
        cx.notify();
    }

    pub fn set_display_font_family(&mut self, panel: bool, family: String, cx: &mut Context<Self>) {
        if let Some(draft) = self.display_draft.as_mut() {
            let target = if panel {
                &mut draft.panel_font_family
            } else {
                &mut draft.buffer_font_family
            };
            if *target == family {
                target.clear();
            } else {
                *target = family;
            }
        }
        cx.notify();
    }

    pub fn toggle_display_font_menu(&mut self, panel: bool, cx: &mut Context<Self>) {
        self.display_font_menu = if self.display_font_menu == Some(panel) {
            None
        } else {
            Some(panel)
        };
        cx.notify();
    }

    pub fn select_display_font_family(
        &mut self,
        panel: bool,
        family: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.display_draft.as_mut() {
            if panel {
                draft.panel_font_family = family;
            } else {
                draft.buffer_font_family = family;
            }
        }
        self.display_font_menu = None;
        cx.notify();
    }

    pub fn set_display_cursor_style(&mut self, style: &str, cx: &mut Context<Self>) {
        if let Some(draft) = self.display_draft.as_mut() {
            draft.cursor_style = match style {
                "underline" | "bar" => style.to_string(),
                _ => "block".to_string(),
            };
        }
        cx.notify();
    }

    pub fn set_display_background_fit(&mut self, fit: &str, cx: &mut Context<Self>) {
        if let Some(draft) = self.display_draft.as_mut() {
            draft.background_fit = match fit {
                "contain" | "repeat" => fit.to_string(),
                _ => "cover".to_string(),
            };
        }
        cx.notify();
    }

    pub fn cycle_display_cursor_style(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.display_draft.as_mut() {
            draft.cursor_style = match draft.cursor_style.as_str() {
                "block" => "underline".into(),
                "underline" => "bar".into(),
                _ => "block".into(),
            };
        }
        cx.notify();
    }

    pub fn toggle_display_cursor_blink(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.display_draft.as_mut() {
            draft.cursor_blink = !draft.cursor_blink;
        }
        cx.notify();
    }

    pub fn adjust_display_opacity(&mut self, delta: i16, cx: &mut Context<Self>) {
        if let Some(draft) = self.display_draft.as_mut() {
            let next = draft.background_opacity as i16 + delta;
            draft.background_opacity = next.clamp(0, 100) as u8;
        }
        cx.notify();
    }

    pub fn cycle_display_background_fit(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.display_draft.as_mut() {
            draft.background_fit = match draft.background_fit.as_str() {
                "cover" => "contain".into(),
                "contain" => "repeat".into(),
                _ => "cover".into(),
            };
        }
        cx.notify();
    }

    pub fn remove_display_background(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.display_draft.as_mut() {
            draft.background_image.clear();
            draft.background_opacity = crate::settings::BACKGROUND_OPACITY_DEFAULT;
        }
        cx.notify();
    }

    pub fn toggle_display_compatibility(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.display_draft.as_mut() {
            draft.compatibility_mode = !draft.compatibility_mode;
        }
        cx.notify();
    }

    // --- updates ------------------------------------------------------------

    pub fn start_update_check(&mut self, show_dialog: bool, cx: &mut Context<Self>) {
        if show_dialog {
            self.dialog = Some(Dialog::Update);
            self.focus_kind = FocusKind::Dialog;
        }
        if self.update_checking {
            cx.notify();
            return;
        }
        self.update_checking = true;
        self.update_state = crate::updater::UpdateState::Checking;
        if show_dialog {
            cx.notify();
        }
        let current = env!("CARGO_PKG_VERSION").to_string();
        let handle = crate::state::runtime()
            .spawn_blocking(move || crate::updater::check_for_update(&current));
        cx.spawn(async move |this, cx| {
            let state = handle
                .await
                .unwrap_or_else(|_| crate::updater::UpdateState::Error {
                    message: "Update check failed".into(),
                });
            let _ = this.update(cx, |app, cx| {
                app.update_checking = false;
                let available = matches!(state, crate::updater::UpdateState::Available { .. });
                app.update_state = state;
                if matches!(app.dialog, Some(Dialog::Update)) || (available && app.dialog.is_none())
                {
                    app.dialog = Some(Dialog::Update);
                    app.focus_kind = FocusKind::Dialog;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_release_page(&mut self, url: &str, cx: &mut Context<Self>) {
        if let Err(error) = self.service.open_url(url) {
            self.toast(format!("Cannot open browser: {error}"));
        }
        cx.notify();
    }

    // --- shortcuts ----------------------------------------------------------

    pub fn record_shortcut(&mut self, chord: KeyChord, cx: &mut Context<Self>) {
        let Some(Dialog::Shortcuts { recording, .. }) = self.dialog.as_mut() else {
            return;
        };
        let Some(id) = recording.clone() else {
            return;
        };
        if let Some(problem) = chord_problem(&chord) {
            if let Some(Dialog::Shortcuts { message, .. }) = self.dialog.as_mut() {
                *message = Some(problem);
            }
            cx.notify();
            return;
        }
        let draft = self
            .shortcuts_draft
            .get_or_insert_with(|| self.settings.shortcuts.clone());
        let taken = COMMANDS.iter().find_map(|cmd| {
            if cmd.id != id && draft.bindings.get(cmd.id).and_then(|v| v.as_ref()) == Some(&chord) {
                Some(cmd.label)
            } else {
                None
            }
        });
        for (other_id, value) in draft.bindings.iter_mut() {
            if other_id != &id && value.as_ref() == Some(&chord) {
                *value = None;
            }
        }
        draft.bindings.insert(id, Some(chord.clone()));
        if let Some(Dialog::Shortcuts {
            recording, message, ..
        }) = self.dialog.as_mut()
        {
            *recording = None;
            *message = Some(match taken {
                Some(label) => format!("{} was taken from {label}.", chord.label()),
                None => "Shortcut updated".into(),
            });
        }
        cx.notify();
    }

    pub fn start_shortcut_recording(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(Dialog::Shortcuts {
            recording, message, ..
        }) = self.dialog.as_mut()
        {
            *recording = Some(id.to_string());
            *message = Some("Press the new key combination, or Escape to cancel".into());
        }
        cx.notify();
    }

    pub fn clear_shortcut(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(draft) = self.shortcuts_draft.as_mut() {
            draft.bindings.insert(id.to_string(), None);
        }
        if let Some(Dialog::Shortcuts { message, .. }) = self.dialog.as_mut() {
            *message = Some("Shortcut cleared".into());
        }
        cx.notify();
    }

    pub fn reset_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.shortcuts_draft = Some(crate::shortcuts::ShortcutTable::defaults());
        if let Some(Dialog::Shortcuts { message, .. }) = self.dialog.as_mut() {
            *message = Some("Defaults restored".into());
        }
        cx.notify();
    }

    pub fn shortcut_commands(&self) -> &'static [crate::shortcuts::ShortcutCommand] {
        COMMANDS
    }

    // --- profiles and groups ------------------------------------------------

    pub fn edit_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        let kind = self
            .profiles
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.kind)
            .unwrap_or(SessionKind::Ssh);
        self.open_session_dialog(Some(id), kind, None, cx);
    }

    pub fn duplicate_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        match self.service.duplicate_profile(id) {
            Ok(profile) => {
                self.refresh_profiles();
                // A copy usually differs in host or name, so open the editor on
                // it straight away, matching the React panel.
                self.open_session_dialog(Some(&profile.id), profile.kind, None, cx);
            }
            Err(error) => {
                self.toast(format!("Failed to duplicate session: {error}"));
            }
        }
        cx.notify();
    }

    pub fn request_delete_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(profile) = self.profiles.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        self.sender_commands = self.service.list_sender_commands();
        let scoped_commands = crate::state::scoped_commands_for_profile(&self.sender_commands, id);
        let jump_name = profile.jump_profile_id.as_deref().and_then(|jump_id| {
            self.profiles
                .iter()
                .find(|p| !p.id.is_empty() && p.id == jump_id)
                .map(|p| p.name.clone())
        });
        let target = crate::state::profile_target(&profile, jump_name.as_deref());
        self.dialog = Some(Dialog::ConfirmDeleteProfile {
            id: id.to_string(),
            name: profile.name.clone(),
            kind: profile.kind,
            target,
            scoped_commands,
        });
        self.focus_kind = FocusKind::Dialog;
        cx.notify();
    }

    pub fn request_delete_group(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(group) = self.groups.iter().find(|g| g.id == id).cloned() else {
            return;
        };
        self.sender_commands = self.service.list_sender_commands();
        let (sessions, scoped_commands) = crate::state::delete_group_counts(
            &self.groups,
            &self.profiles,
            &self.sender_commands,
            id,
        );
        self.dialog = Some(Dialog::ConfirmDeleteGroup {
            id: id.to_string(),
            name: group.name,
            sessions,
            scoped_commands,
        });
        self.focus_kind = FocusKind::Dialog;
        cx.notify();
    }

    /// Expansion state of a Session tree node. Section headings start open;
    /// groups start closed so long server lists fold down to their folders.
    pub fn tree_node_open(&self, key: &str) -> bool {
        self.tree_open
            .get(key)
            .copied()
            .unwrap_or_else(|| key.starts_with("kind:"))
    }

    pub fn toggle_tree_node(&mut self, key: &str, cx: &mut Context<Self>) {
        let next = !self.tree_node_open(key);
        self.tree_open.insert(key.to_string(), next);
        cx.notify();
    }

    pub fn set_tree_node_open(&mut self, key: impl Into<String>, open: bool) {
        self.tree_open.insert(key.into(), open);
    }

    /// Makes a newly created group's section heading and every ancestor group
    /// visible (including its parent).
    pub fn expand_ancestors_for_group(&mut self, kind: SessionKind, parent_id: Option<&str>) {
        self.set_tree_node_open(
            format!(
                "kind:{}",
                crate::state::kind_key(crate::state::group_category(kind))
            ),
            true,
        );
        let mut cursor = parent_id.map(str::to_string);
        let mut seen = std::collections::HashSet::new();
        while let Some(id) = cursor {
            if !seen.insert(id.clone()) {
                break;
            }
            self.set_tree_node_open(format!("group:{id}"), true);
            cursor = self
                .groups
                .iter()
                .find(|g| g.id == id)
                .and_then(|g| crate::state::effective_parent_id(&self.groups, g));
        }
    }

    pub fn move_profile_to_group(
        &mut self,
        id: &str,
        group_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(mut profile) = self.profiles.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        if profile.group_id == group_id {
            return;
        }
        profile.group_id = group_id;
        match self.service.save_profile(profile) {
            Ok(_) => self.refresh_profiles(),
            Err(error) => self.toast(format!("Failed to move session: {error}")),
        }
        cx.notify();
    }

    pub fn open_profile_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(profile) = self.profiles.iter().find(|p| p.id == id).cloned() {
            self.open_profile_in_active_pane(profile, cx);
        }
    }

    pub fn duplicate_open_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(profile) = self.profiles.iter().find(|p| p.id == id).cloned() {
            let pane = self.active_pane.clone();
            self.open_profile_in_pane(profile, &pane, cx);
        }
    }

    pub fn groups_for_kind(&self, kind: SessionKind) -> Vec<&edgeterm_core::model::SessionGroup> {
        let category = crate::state::group_category(kind);
        self.groups
            .iter()
            .filter(|g| crate::state::group_category(g.kind) == category)
            .collect()
    }

    pub fn profiles_in_group(
        &self,
        kind: SessionKind,
        group: Option<&str>,
    ) -> Vec<&SessionProfile> {
        let category = crate::state::group_category(kind);
        let mut out: Vec<&SessionProfile> = self
            .profiles
            .iter()
            .filter(|p| {
                crate::state::group_category(p.kind) == category
                    && crate::state::effective_group_id(&self.groups, p).as_deref() == group
            })
            .collect();
        out.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
        });
        out
    }

    pub fn group_name(&self, id: &str) -> Option<&str> {
        self.groups
            .iter()
            .find(|g| g.id == id)
            .map(|g| g.name.as_str())
    }

    pub fn scope_text(&self, scope: &edgeterm_core::model::CommandScope) -> String {
        scope_label(scope)
    }

    // --- settings -----------------------------------------------------------

    pub fn save_settings(&mut self) {
        if let Err(error) = self.settings.save() {
            self.toast(format!("Could not save settings: {error}"));
        }
    }

    pub fn toggle_setting(&mut self, key: &str, cx: &mut Context<Self>) {
        match key {
            "cursor_blink" => self.settings.cursor_blink = !self.settings.cursor_blink,
            "copy_on_select" => self.settings.copy_on_select = !self.settings.copy_on_select,
            "paste_warning" => self.settings.paste_warning = !self.settings.paste_warning,
            "confirm_close" => self.settings.confirm_close = !self.settings.confirm_close,
            "quit_confirm" => self.settings.quit_confirm = !self.settings.quit_confirm,
            "suggestions_enabled" => {
                self.settings.suggestions_enabled = !self.settings.suggestions_enabled;
                if self.settings.suggestions_enabled {
                    self.command_history
                        .load(self.service.list_command_history());
                } else {
                    for session in self.sessions.values_mut() {
                        session.suggestions.clear();
                        session.suggestion_index = -1;
                    }
                }
            }
            "show_timestamps" => self.settings.show_timestamps = !self.settings.show_timestamps,
            "show_line_numbers" => {
                self.settings.show_line_numbers = !self.settings.show_line_numbers
            }
            "semantic_highlight" => {
                self.settings.semantic_highlight = !self.settings.semantic_highlight
            }
            "default_record" => self.settings.default_record = !self.settings.default_record,
            "show_session_panel" => {
                self.settings.show_session_panel = !self.settings.show_session_panel
            }
            "show_filer_panel" => self.settings.show_filer_panel = !self.settings.show_filer_panel,
            "show_sender_panel" => {
                self.settings.show_sender_panel = !self.settings.show_sender_panel
            }
            _ => {}
        }
        self.save_settings();
        if key.starts_with("show_") {
            self.refresh_terminal_sizes(cx);
        }
        cx.notify();
    }

    pub fn cycle_theme(&mut self, cx: &mut Context<Self>) {
        let next = next_theme(self.settings.theme);
        self.set_theme(next);
        cx.notify();
    }

    pub fn set_language(&mut self, lang: &str, cx: &mut Context<Self>) {
        self.settings.ui_language = crate::i18n::normalize_language(lang).to_string();
        self.save_settings();
        cx.notify();
    }

    pub fn reload_i18n(&mut self, cx: &mut Context<Self>) {
        let dir = self.settings.i18n_dir.clone();
        crate::i18n::reload(dir.as_deref().map(std::path::Path::new));
        self.settings.ui_language =
            crate::i18n::normalize_language(&self.settings.ui_language).to_string();
        self.save_settings();
        self.toast(self.tr("Language list reloaded").to_string());
        cx.notify();
    }

    pub fn adjust_font_size(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.settings.font_size = (self.settings.font_size + delta).clamp(8.0, 32.0);
        self.save_settings();
        self.refresh_terminal_sizes(cx);
    }

    pub fn adjust_line_height(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.settings.line_height = (self.settings.line_height + delta).clamp(1.0, 2.0);
        self.save_settings();
        self.refresh_terminal_sizes(cx);
    }

    pub fn cycle_right_click(&mut self, cx: &mut Context<Self>) {
        self.settings.right_click = if self.settings.right_click == "menu" {
            "copyPaste".into()
        } else {
            "menu".into()
        };
        self.save_settings();
        cx.notify();
    }

    pub fn cycle_default_backspace(&mut self, cx: &mut Context<Self>) {
        self.settings.default_backspace = if self.settings.default_backspace == "controlH" {
            "delete".into()
        } else {
            "controlH".into()
        };
        self.save_settings();
        cx.notify();
    }

    pub fn cycle_default_encoding(&mut self, cx: &mut Context<Self>) {
        let mut options: Vec<Option<String>> = vec![None];
        options.extend(crate::state::ENCODINGS.iter().map(|s| Some(s.to_string())));
        let current = self.settings.default_encoding.clone();
        let idx = options.iter().position(|o| *o == current).unwrap_or(0);
        self.settings.default_encoding = options[(idx + 1) % options.len()].clone();
        self.save_settings();
        cx.notify();
    }

    pub fn cycle_default_locale(&mut self, cx: &mut Context<Self>) {
        let mut options: Vec<Option<String>> = vec![None];
        options.extend(
            crate::state::LOCALE_SUGGESTIONS
                .iter()
                .map(|s| Some(s.to_string())),
        );
        let current = self.settings.default_locale.clone();
        let idx = options.iter().position(|o| *o == current).unwrap_or(0);
        self.settings.default_locale = options[(idx + 1) % options.len()].clone();
        self.save_settings();
        cx.notify();
    }

    pub fn adjust_scrollback(&mut self, delta: i64, cx: &mut Context<Self>) {
        let value = self.settings.terminal_scrollback as i64 + delta;
        self.settings.terminal_scrollback = value.clamp(1_000, 1_000_000) as u32;
        self.save_settings();
        cx.notify();
    }

    pub fn request_reset_settings(&mut self, cx: &mut Context<Self>) {
        self.dialog = Some(Dialog::ConfirmResetSettings);
        self.focus_kind = FocusKind::Dialog;
        cx.notify();
    }

    pub fn request_clear_history(&mut self, cx: &mut Context<Self>) {
        self.dialog = Some(Dialog::ConfirmClearHistory);
        self.focus_kind = FocusKind::Dialog;
        cx.notify();
    }

    // --- Filer panel helpers ------------------------------------------------

    pub fn toggle_filer_side(&mut self, cx: &mut Context<Self>) {
        self.filer.show_local = !self.filer.show_local;
        let side = if self.filer.show_local {
            SideRef::FilerLocal
        } else {
            SideRef::FilerRemote
        };
        if self.filer.show_local {
            let home = self.service.local_home();
            self.load_local_browser(side, home, cx);
        } else if self.filer.remote_session.is_some() {
            self.load_remote_browser(side, None, cx);
        }
        cx.notify();
    }

    pub fn open_selected_local_file(&mut self, cx: &mut Context<Self>) {
        let items = self.filer.local.selected_items();
        if let Some(item) = items.first() {
            if item.is_dir {
                self.load_local_browser(SideRef::FilerLocal, item.path.clone(), cx);
            } else if let Err(error) = self.service.open_local_path(&item.path) {
                self.toast(format!("Cannot open file: {error}"));
            }
        }
        cx.notify();
    }

    pub fn perform_shortcut_for_command(&mut self, action: AppShortcut, cx: &mut Context<Self>) {
        // Window-less variant used by menu items that map to shortcuts.
        match action {
            AppShortcut::NewSession => self.request_new_session(cx),
            AppShortcut::CloseSession => {
                if let Some(id) = self.active_session_id() {
                    self.request_close_session(&id, cx);
                }
            }
            AppShortcut::Find => self.open_find(cx),
            AppShortcut::FindNext => self.trigger_find_next(cx),
            AppShortcut::Clear => self.clear_active_terminal(cx),
            AppShortcut::RevealCwd => self.reveal_cwd(cx),
            AppShortcut::PrevTab => self.cycle_tab(false, cx),
            AppShortcut::NextTab => self.cycle_tab(true, cx),
            AppShortcut::SplitRight => self.split_active(crate::state::SplitDir::Row, cx),
            AppShortcut::SplitDown => self.split_active(crate::state::SplitDir::Column, cx),
            AppShortcut::PrevPane => self.cycle_pane(false),
            AppShortcut::NextPane => self.cycle_pane(true),
            AppShortcut::Copy => {
                self.copy_selection(cx);
            }
            AppShortcut::Paste => self.paste_clipboard(cx),
            AppShortcut::SelectAll => self.select_all(cx),
            AppShortcut::PanelSessions => self.toggle_panel(crate::state::SidePanel::Sessions, cx),
            AppShortcut::PanelFiler => self.toggle_panel(crate::state::SidePanel::Filer, cx),
            AppShortcut::PanelSender => self.toggle_panel(crate::state::SidePanel::Sender, cx),
            AppShortcut::Tab(n) => self.select_tab_number(n, cx),
        }
        cx.notify();
    }
}
