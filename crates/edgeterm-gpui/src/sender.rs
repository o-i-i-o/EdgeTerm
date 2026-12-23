//! Sender pane: sending text to one or all sessions, saved command tags,
//! scoping, pagination and timed repeats.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{Context, KeyDownEvent};

use edgeterm_core::model::{CommandScope, LineEnding, SavedCommand, SessionKind};

use crate::state::{
    Dialog, EdgeTermApp, FocusKind, InputAction, InputField, SENDER_COLOR_NAMES, ScheduleState,
    SenderUi, line_ending_label, line_ending_suffix,
};

pub const SENDER_PAGE_SIZE: usize = 12;

impl EdgeTermApp {
    // --- targets and sending ------------------------------------------------

    pub fn sender_targets(&self, all: bool) -> Vec<String> {
        if all {
            self.sessions
                .values()
                .filter(|session| {
                    session.state == crate::state::ConnState::Connected
                        && !session.is_file_session()
                })
                .map(|session| session.id.clone())
                .collect()
        } else {
            self.active_session_id()
                .filter(|id| {
                    self.sessions
                        .get(id)
                        .map(|s| s.state == crate::state::ConnState::Connected)
                        .unwrap_or(false)
                })
                .into_iter()
                .collect()
        }
    }

    fn sender_payload(&self, text: &str, ending: LineEnding) -> String {
        let mut payload = text.to_string();
        payload.push_str(line_ending_suffix(ending));
        payload
    }

    fn deliver(
        &mut self,
        text: &str,
        ending: LineEnding,
        all: bool,
        cx: &mut Context<Self>,
    ) -> usize {
        let payload = self.sender_payload(text, ending);
        let targets = self.sender_targets(all);
        let mut count = 0;
        for id in &targets {
            self.note_ai_activity(id, cx);
            if self.service.write_session(id, &payload).is_ok() {
                count += 1;
            }
        }
        if count > 0 {
            if let Some(session) = self.active_session() {
                let _ = self
                    .service
                    .record_command(text, &session.profile.address());
            }
        }
        count
    }

    pub fn send_sender_text(&mut self, cx: &mut Context<Self>) {
        let text = self.sender.input.value.clone();
        if text.is_empty() {
            return;
        }
        let all = self.sender.target_all;
        let ending = self.sender.ending;
        let count = self.deliver(&text, ending, all, cx);
        if count == 0 {
            self.sender.error = Some("No connected session to send to".into());
        } else {
            self.sender.error = None;
            self.sender.sending = false;
        }
        cx.notify();
    }

    pub fn send_saved_command(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(command) = self
            .sender_commands
            .iter()
            .find(|command| command.id == id)
            .cloned()
        else {
            return;
        };
        let all = self.sender.target_all;
        let count = self.deliver(&command.text, command.ending, all, cx);
        if count == 0 {
            self.sender.error = Some("No connected session to send to".into());
        }
        cx.notify();
    }

    pub fn stop_sender(&mut self, cx: &mut Context<Self>) {
        self.sender.send_stop.store(true, Ordering::SeqCst);
        self.sender.sending = false;
        self.sender.schedule = None;
        self.sender.error = Some("Stopped".into());
        cx.notify();
    }

    pub fn toggle_sender_target(&mut self, cx: &mut Context<Self>) {
        self.sender.target_all = !self.sender.target_all;
        cx.notify();
    }

    pub fn cycle_sender_ending(&mut self, cx: &mut Context<Self>) {
        self.sender.ending = match self.sender.ending {
            LineEnding::Lf => LineEnding::Crlf,
            LineEnding::Crlf => LineEnding::None,
            LineEnding::None => LineEnding::Lf,
        };
        cx.notify();
    }

    pub fn cycle_sender_color(&mut self, cx: &mut Context<Self>) {
        let current = self.sender.color.clone();
        let mut options: Vec<Option<String>> = vec![None];
        options.extend(
            SENDER_COLOR_NAMES
                .iter()
                .map(|name| Some((*name).to_string())),
        );
        let idx = options.iter().position(|o| *o == current).unwrap_or(0);
        self.sender.color = options[(idx + 1) % options.len()].clone();
        cx.notify();
    }

    // --- scope and library --------------------------------------------------

    fn scope_chain(&self) -> (Option<SessionKind>, HashSet<String>, Option<String>) {
        let Some(session) = self.active_session() else {
            return (None, HashSet::new(), None);
        };
        let kind = Some(session.profile.kind);
        let mut groups = HashSet::new();
        let mut current = session.profile.group_id.clone();
        let mut guard = 0;
        while let Some(id) = current {
            if !groups.insert(id.clone()) {
                break;
            }
            guard += 1;
            if guard > 32 {
                break;
            }
            current = self
                .groups
                .iter()
                .find(|group| group.id == id)
                .and_then(|group| group.parent_id.clone());
        }
        let profile = if session.profile.id.is_empty() {
            None
        } else {
            Some(session.profile.id.clone())
        };
        (kind, groups, profile)
    }

    fn scope_matches(&self, scope: &CommandScope) -> bool {
        let (kind, groups, profile) = self.scope_chain();
        match scope {
            CommandScope::Global => true,
            CommandScope::Kind { kind: k } => kind == Some(*k),
            CommandScope::Group { id } => groups.contains(id),
            CommandScope::Profile { id } => profile.as_deref() == Some(id.as_str()),
        }
    }

    pub fn visible_sender_commands(&self) -> Vec<SavedCommand> {
        let search = self.sender.search.value.to_lowercase();
        let mut commands: Vec<SavedCommand> = self
            .sender_commands
            .iter()
            .filter(|command| self.scope_matches(&command.scope))
            .filter(|command| {
                if search.is_empty() {
                    true
                } else {
                    command.name.to_lowercase().contains(&search)
                        || command.text.to_lowercase().contains(&search)
                }
            })
            .cloned()
            .collect();
        commands.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        let start = self.sender.page * SENDER_PAGE_SIZE;
        commands
            .into_iter()
            .skip(start)
            .take(SENDER_PAGE_SIZE)
            .collect()
    }

    pub fn sender_page_count(&self) -> usize {
        let search = self.sender.search.value.to_lowercase();
        let total = self
            .sender_commands
            .iter()
            .filter(|command| self.scope_matches(&command.scope))
            .filter(|command| {
                if search.is_empty() {
                    true
                } else {
                    command.name.to_lowercase().contains(&search)
                        || command.text.to_lowercase().contains(&search)
                }
            })
            .count();
        total.div_ceil(SENDER_PAGE_SIZE).max(1)
    }

    pub fn sender_next_page(&mut self, cx: &mut Context<Self>) {
        let pages = self.sender_page_count();
        if pages > 0 {
            self.sender.page = (self.sender.page + 1) % pages;
        }
        cx.notify();
    }

    pub fn sender_prev_page(&mut self, cx: &mut Context<Self>) {
        let pages = self.sender_page_count();
        if pages > 0 {
            self.sender.page = (self.sender.page + pages - 1) % pages;
        }
        cx.notify();
    }

    pub fn sender_scope_cycle(&mut self, cx: &mut Context<Self>) {
        let (kind, groups, profile) = self.scope_chain();
        let options: Vec<CommandScope> = {
            let mut options = vec![CommandScope::Global];
            if let Some(kind) = kind {
                options.push(CommandScope::Kind { kind });
            }
            for id in groups {
                options.push(CommandScope::Group { id });
            }
            if let Some(id) = profile {
                options.push(CommandScope::Profile { id });
            }
            options
        };
        let idx = options
            .iter()
            .position(|scope| *scope == self.sender.scope)
            .unwrap_or(0);
        self.sender.scope = options[(idx + 1) % options.len()].clone();
        cx.notify();
    }

    pub fn save_sender_command(&mut self, cx: &mut Context<Self>) {
        let name = self.sender.name.value.trim().to_string();
        let text = self.sender.input.value.clone();
        if name.is_empty() {
            self.sender.error = Some("Give the command a name".into());
            cx.notify();
            return;
        }
        if text.trim().is_empty() {
            self.sender.error = Some("Enter the command text first".into());
            cx.notify();
            return;
        }
        let command = SavedCommand {
            id: self.sender.editing_id.clone().unwrap_or_default(),
            name,
            text,
            ending: self.sender.ending,
            scope: self.sender.scope.clone(),
            color: self.sender.color.clone(),
        };
        match self.service.save_sender_command(command) {
            Ok(saved) => {
                self.refresh_sender_commands();
                self.sender.name.clear();
                self.sender.editing_id = None;
                self.sender.error = None;
                self.toast(format!("Saved command \"{}\"", saved.name));
            }
            Err(error) => self.sender.error = Some(error.to_string()),
        }
        cx.notify();
    }

    pub fn edit_saved_command(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(command) = self
            .sender_commands
            .iter()
            .find(|command| command.id == id)
            .cloned()
        else {
            return;
        };
        self.sender.editing_id = Some(command.id.clone());
        self.sender.name = crate::state::EditableText::new(command.name);
        self.sender.input = crate::state::EditableText::new(command.text);
        self.sender.ending = command.ending;
        self.sender.color = command.color.clone();
        self.sender.scope = command.scope.clone();
        self.sender.error = None;
        self.focus_kind = FocusKind::SenderName;
        cx.notify();
    }

    pub fn delete_saved_command(&mut self, id: &str, cx: &mut Context<Self>) {
        match self.service.delete_sender_command(id) {
            Ok(()) => {
                if self.sender.editing_id.as_deref() == Some(id) {
                    self.sender.editing_id = None;
                    self.sender.name.clear();
                }
                self.refresh_sender_commands();
                self.toast("Command deleted");
            }
            Err(error) => self.toast(format!("Could not delete command: {error}")),
        }
        cx.notify();
    }

    pub fn set_saved_command_color(
        &mut self,
        id: &str,
        color: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(mut command) = self
            .sender_commands
            .iter()
            .find(|command| command.id == id)
            .cloned()
        else {
            return;
        };
        command.color = color;
        if let Err(error) = self.service.save_sender_command(command) {
            self.toast(format!("Could not tint command: {error}"));
        } else {
            self.refresh_sender_commands();
        }
        cx.notify();
    }

    pub fn set_saved_command_ending(
        &mut self,
        id: &str,
        ending: LineEnding,
        cx: &mut Context<Self>,
    ) {
        let Some(mut command) = self
            .sender_commands
            .iter()
            .find(|command| command.id == id)
            .cloned()
        else {
            return;
        };
        command.ending = ending;
        if let Err(error) = self.service.save_sender_command(command) {
            self.toast(format!("Could not change line ending: {error}"));
        } else {
            self.refresh_sender_commands();
        }
        cx.notify();
    }

    // --- repeats ------------------------------------------------------------

    pub fn open_sender_repeat_dialog(&mut self, cx: &mut Context<Self>) {
        self.open_input_dialog(
            self.tr("Repeat").to_string(),
            vec![
                InputField {
                    key: "every".into(),
                    label: self.tr("Every (seconds)").to_string(),
                    secret: false,
                },
                InputField {
                    key: "times".into(),
                    label: self.tr("Times (0 = until stopped)").to_string(),
                    secret: false,
                },
            ],
            InputAction::SenderRepeat,
            vec![
                (
                    "every".into(),
                    self.settings.sender_repeat_every.max(1).to_string(),
                ),
                (
                    "times".into(),
                    self.settings.sender_repeat_times.to_string(),
                ),
            ],
            cx,
        );
    }

    pub fn apply_sender_repeat(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let every: u64 = self
            .form
            .get("every")
            .trim()
            .parse()
            .map_err(|_| "Repeat interval must be a number of seconds".to_string())?;
        let times: u32 = self
            .form
            .get("times")
            .trim()
            .parse()
            .map_err(|_| "Repeat count must be a number".to_string())?;
        if every == 0 {
            return Err("Repeat interval must be at least one second".into());
        }
        self.settings.sender_repeat_every = every.min(86_400);
        self.settings.sender_repeat_times = times;
        self.save_settings();
        self.start_sender_schedule(every.min(86_400), times, cx);
        Ok(())
    }

    pub fn start_sender_schedule(&mut self, every: u64, times: u32, cx: &mut Context<Self>) {
        let text = self.sender.input.value.clone();
        if text.is_empty() {
            self.sender.error = Some("Enter the command text first".into());
            cx.notify();
            return;
        }
        let token = self.sender.next_schedule_token;
        self.sender.next_schedule_token += 1;
        let stop = Arc::new(AtomicBool::new(false));
        self.sender.send_stop = stop.clone();
        self.sender.schedule = Some(ScheduleState {
            token,
            every,
            times,
            sent: 0,
            target_all: self.sender.target_all,
            session_id: self.active_session_id(),
        });
        self.sender.sending = true;
        let ending = self.sender.ending;
        let all = self.sender.target_all;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(every.max(1)))
                    .await;
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let mut finished = false;
                let mut send = false;
                let _ = this.update(cx, |app, cx| {
                    let Some(schedule) = app.sender.schedule.as_ref() else {
                        finished = true;
                        return;
                    };
                    if schedule.token != token {
                        finished = true;
                        return;
                    }
                    send = true;
                    cx.notify();
                });
                if finished {
                    break;
                }
                if send {
                    let delivered = this
                        .update(cx, |app, cx| {
                            let count = app.deliver(&text, ending, all, cx);
                            if let Some(schedule) = app.sender.schedule.as_mut() {
                                schedule.sent += 1;
                                if schedule.times > 0 && schedule.sent >= schedule.times {
                                    app.sender.schedule = None;
                                    app.sender.sending = false;
                                }
                            }
                            if count == 0 {
                                app.sender.error = Some("No connected session to send to".into());
                            }
                            cx.notify();
                            count
                        })
                        .unwrap_or(0);
                    let _ = delivered;
                    let done = this
                        .update(cx, |app, _| app.sender.schedule.is_none())
                        .unwrap_or(true);
                    if done {
                        break;
                    }
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub fn schedule_status(&self) -> Option<String> {
        let schedule = self.sender.schedule.as_ref()?;
        let remaining = if schedule.times == 0 {
            "∞".to_string()
        } else {
            schedule.times.saturating_sub(schedule.sent).to_string()
        };
        Some(format!(
            "Repeating every {}s — {} left",
            schedule.every, remaining
        ))
    }

    // --- keyboard -----------------------------------------------------------

    pub fn handle_sender_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let focus = self.focus_kind.clone();
        if key == "tab" {
            self.focus_kind = match focus {
                FocusKind::SenderInput => FocusKind::SenderName,
                FocusKind::SenderName => FocusKind::SenderSearch,
                FocusKind::SenderSearch => FocusKind::SenderInput,
                other => other,
            };
            cx.notify();
            return true;
        }
        if key == "enter" && !mods.modified() {
            match focus {
                FocusKind::SenderInput => {
                    self.send_sender_text(cx);
                }
                FocusKind::SenderName => self.save_sender_command(cx),
                FocusKind::SenderSearch => self.sender.page = 0,
                _ => {}
            }
            return true;
        }
        if mods.control && key == "enter" && focus == FocusKind::SenderInput {
            self.sender.input.insert("\n");
            cx.notify();
            return true;
        }
        if !mods.control && !mods.platform {
            let field = match focus {
                FocusKind::SenderInput => Some(&mut self.sender.input),
                FocusKind::SenderName => Some(&mut self.sender.name),
                FocusKind::SenderSearch => Some(&mut self.sender.search),
                _ => None,
            };
            let Some(field) = field else {
                return false;
            };
            match key {
                "backspace" => field.backspace(),
                "delete" => field.delete(),
                "left" => field.left(),
                "right" => field.right(),
                "home" => field.home(),
                "end" => field.end(),
                _ => {
                    if let Some(ch) = event.keystroke.key_char.as_deref() {
                        if !ch.is_empty() && ch != "\r" && ch != "\n" {
                            field.insert(ch);
                            if self.focus_kind == FocusKind::SenderSearch {
                                self.sender.page = 0;
                            }
                        }
                    }
                }
            }
            cx.notify();
            return true;
        }
        true
    }

    pub fn sender_ending_label(&self) -> &'static str {
        line_ending_label(self.sender.ending)
    }

    pub fn sender_target_label(&self) -> String {
        if self.sender.target_all {
            format!(
                "{} ({})",
                self.tr("All sessions"),
                self.sessions
                    .values()
                    .filter(|s| s.state == crate::state::ConnState::Connected)
                    .count()
            )
        } else {
            self.active_session()
                .map(|s| s.title())
                .unwrap_or_else(|| self.tr("Current session").to_string())
        }
    }

    pub fn sender_dialog_error(&self) -> Option<String> {
        self.sender.error.clone()
    }

    pub fn open_sender_command_editor(&mut self, cx: &mut Context<Self>) {
        self.sender.editing_id = None;
        self.sender.name.clear();
        self.focus_kind = FocusKind::SenderName;
        cx.notify();
    }

    pub fn sender_clear(&mut self, cx: &mut Context<Self>) {
        self.sender.input.clear();
        self.sender.error = None;
        cx.notify();
    }

    pub fn sender_edit_selected_color_menu(
        &mut self,
        id: &str,
        x: f32,
        y: f32,
        cx: &mut Context<Self>,
    ) {
        use crate::state::{ContextAction, ContextItem, ContextMenu};
        let mut items = vec![ContextItem {
            label: "No tint".into(),
            shortcut: None,
            disabled: false,
            action: ContextAction::SenderColor(id.to_string(), None),

            separator: false,
            checked: None,
            mark: None,
            children: Vec::new(),
            indent: 0,
        }];
        for name in SENDER_COLOR_NAMES {
            items.push(ContextItem {
                label: (*name).to_string(),
                shortcut: None,
                disabled: false,
                action: ContextAction::SenderColor(id.to_string(), Some((*name).to_string())),

                separator: false,
                checked: None,
                mark: None,
                children: Vec::new(),
                indent: 0,
            });
        }
        self.context_menu = Some(ContextMenu { x, y, items });
        cx.notify();
    }

    pub fn sender_context_menu(&mut self, id: &str, x: f32, y: f32, cx: &mut Context<Self>) {
        use crate::state::{ContextAction, ContextItem, ContextMenu};
        let ending_items = [
            ("Send with LF", LineEnding::Lf),
            ("Send with CRLF", LineEnding::Crlf),
            ("Send without line ending", LineEnding::None),
        ];
        let mut items = vec![
            ContextItem {
                label: self.tr("Send").to_string(),
                shortcut: None,
                disabled: false,
                action: ContextAction::SenderSend(id.to_string()),

                separator: false,
                checked: None,
                mark: None,
                children: Vec::new(),
                indent: 0,
            },
            ContextItem {
                label: self.tr("Edit").to_string(),
                shortcut: None,
                disabled: false,
                action: ContextAction::SenderEdit(id.to_string()),

                separator: false,
                checked: None,
                mark: None,
                children: Vec::new(),
                indent: 0,
            },
            ContextItem {
                label: self.tr("Delete").to_string(),
                shortcut: None,
                disabled: false,
                action: ContextAction::SenderDelete(id.to_string()),

                separator: false,
                checked: None,
                mark: None,
                children: Vec::new(),
                indent: 0,
            },
        ];
        for (label, ending) in ending_items {
            items.push(ContextItem {
                label: label.to_string(),
                shortcut: None,
                disabled: false,
                action: ContextAction::SenderEnding(id.to_string(), ending),

                separator: false,
                checked: None,
                mark: None,
                children: Vec::new(),
                indent: 0,
            });
        }
        self.context_menu = Some(ContextMenu { x, y, items });
        cx.notify();
    }

    pub fn sender_error_text(&self) -> Option<String> {
        self.sender.error.clone()
    }

    pub fn sender_open_repeat(&mut self, cx: &mut Context<Self>) {
        self.open_sender_repeat_dialog(cx);
    }

    pub fn sender_is_repeating(&self) -> bool {
        self.sender.schedule.is_some()
    }

    pub fn sender_scope_label(&self) -> String {
        self.scope_text(&self.sender.scope)
    }

    pub fn sender_ui_mut(&mut self) -> &mut SenderUi {
        &mut self.sender
    }

    pub fn sender_dialog_is_open(&self) -> bool {
        matches!(self.dialog, Some(Dialog::Input(_)))
    }
}
