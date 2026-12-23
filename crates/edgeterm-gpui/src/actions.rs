//! Menu actions that are not tied to a single dialog: profile/group CRUD,
//! import/export, shortcut recording and settings toggles.

use std::path::Path;

use gpui::Context;

use edgeterm_core::model::{SessionKind, SessionProfile};

use crate::dialogs::{next_theme, scope_label};
use crate::settings::Settings;
use crate::shortcuts::{chord_problem, AppShortcut, KeyChord, COMMANDS};
use crate::state::{
    default_file_path, Dialog, EdgeTermApp, ExportKind, FocusKind, InputAction, InputField,
    SideRef,
};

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
                let mut loaded: Settings =
                    serde_json::from_value(value).map_err(|e| e.to_string())?;
                loaded.normalize();
                self.settings = loaded;
                self.settings.save().map_err(|e| e.to_string())?;
                let _ = self
                    .service
                    .save_startup_theme(crate::state::core_theme(self.settings.theme));
                self.toast("Settings imported");
                self.refresh_terminal_sizes(cx);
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
            InputAction::SenderRepeat => self.apply_sender_repeat(cx),
        }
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
            if cmd.id != id && draft.bindings.get(cmd.id).and_then(|v| v.as_ref()) == Some(&chord)
            {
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
        if let Some(Dialog::Shortcuts { recording, message, .. }) = self.dialog.as_mut() {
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
        let jump_name = profile
            .jump_profile_id
            .as_deref()
            .and_then(|jump_id| {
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
        self.set_tree_node_open(format!("kind:{}", crate::state::kind_key(crate::state::group_category(kind))), true);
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

    pub fn profiles_in_group(&self, kind: SessionKind, group: Option<&str>) -> Vec<&SessionProfile> {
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
                self.settings.suggestions_enabled = !self.settings.suggestions_enabled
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
        self.settings.ui_language = if lang == "zh-CN" {
            "zh-CN".into()
        } else {
            "en".into()
        };
        self.save_settings();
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
            AppShortcut::FindNext => self.apply_find(cx),
            AppShortcut::Clear => self.clear_active_terminal(cx),
            AppShortcut::RevealCwd => self.reveal_cwd(cx),
            AppShortcut::PrevTab => self.cycle_tab(false, cx),
            AppShortcut::NextTab => self.cycle_tab(true, cx),
            AppShortcut::SplitRight => self.split_active(crate::state::SplitDir::Row, cx),
            AppShortcut::SplitDown => self.split_active(crate::state::SplitDir::Column, cx),
            AppShortcut::PrevPane => self.cycle_pane(false),
            AppShortcut::NextPane => self.cycle_pane(true),
            AppShortcut::Copy => self.copy_selection(cx),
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
