//! Modal dialogs: session editor, host key, authentication, confirmations,
//! paste warning and generic input dialogs.

use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, MouseButton, MouseDownEvent, div, px, rgb, rgba};

use edgeterm_core::model::SessionKind;

use crate::state::{
    Dialog, EdgeTermApp, FocusKind, SESSION_COLORS, SessionDialogState, group_category,
};
use crate::theme::Theme;
use crate::ui::{ClickExt, accent_button, muted, small_button, ui_button};

/// Splits text into the lines a prompt previews: one trailing newline is
/// dropped and CRLF / CR / LF all separate lines.
fn preview_lines(text: &str) -> Vec<String> {
    let body = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .or_else(|| text.strip_suffix('\r'))
        .unwrap_or(text);
    if body.is_empty() {
        return Vec::new();
    }
    let bytes = body.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' || bytes[i] == b'\n' {
            lines.push(body[start..i].to_string());
            if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                i += 2;
            } else {
                i += 1;
            }
            start = i;
        } else {
            i += 1;
        }
    }
    lines.push(body[start..].to_string());
    lines
}

fn danger_button(label: impl Into<gpui::SharedString>, theme: Theme) -> Div {
    div()
        .px_3()
        .py_1()
        .rounded_sm()
        .bg(rgb(theme.red))
        .text_color(rgb(0xffffff))
        .text_size(px(12.0))
        .cursor_pointer()
        .child(label.into())
}

impl EdgeTermApp {
    pub fn render_dialog(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let dismiss_on_backdrop = matches!(
            self.dialog,
            Some(
                Dialog::HostKey { .. }
                    | Dialog::PasteWarning { .. }
                    | Dialog::ConfirmClose { .. }
                    | Dialog::ConfirmQuit
                    | Dialog::ConfirmDeleteProfile { .. }
                    | Dialog::ConfirmDeleteGroup { .. }
                    | Dialog::ConfirmDeleteFiles { .. }
                    | Dialog::ConfirmReplaceBatch { .. }
                    | Dialog::ConfirmClearHistory
                    | Dialog::ConfirmResetSettings
                    | Dialog::Message { .. }
                    | Dialog::About
                    | Dialog::Update
            )
        );
        let Some(dialog) = self.dialog.as_ref() else {
            return div().into_any_element();
        };
        let panel = match dialog {
            Dialog::Session(state) => self.render_session_dialog(state, theme, cx),
            Dialog::HostKey {
                change, session_id, ..
            } => self.render_host_key_dialog(change, session_id, theme, cx),
            Dialog::Auth { prompt } => self.render_auth_dialog(prompt, theme, cx),
            Dialog::ConfirmClose { session_ids } => {
                self.render_close_confirm(session_ids, theme, cx)
            }
            Dialog::ConfirmQuit => self.render_confirm(
                "Quit EdgeTerm",
                "Sessions are still connected. Quit anyway?",
                "Quit",
                theme,
                cx,
                |this, _, cx| this.quit_now(cx),
            ),
            Dialog::ConfirmDeleteProfile {
                id,
                name,
                kind,
                target,
                scoped_commands,
            } => {
                let id = id.clone();
                let name = name.clone();
                let kind = *kind;
                let target = target.clone();
                let scoped_commands = *scoped_commands;
                self.render_delete_profile_dialog(
                    &id,
                    &name,
                    kind,
                    &target,
                    scoped_commands,
                    theme,
                    cx,
                )
            }
            Dialog::ConfirmDeleteGroup {
                id,
                name,
                sessions,
                scoped_commands,
            } => {
                let id = id.clone();
                let name = name.clone();
                let sessions = *sessions;
                let scoped_commands = *scoped_commands;
                self.render_delete_group_dialog(&id, &name, sessions, scoped_commands, theme, cx)
            }
            Dialog::GroupName { .. } => self.render_group_name_dialog(theme, cx),
            Dialog::ConfirmDeleteFiles { entries, .. } => {
                let names: Vec<String> = entries.iter().take(8).map(|e| e.name.clone()).collect();
                let more = entries.len().saturating_sub(names.len());
                let body = format!(
                    "Delete {} item(s)?\n{}{}",
                    entries.len(),
                    names.join("\n"),
                    if more > 0 {
                        format!("\n… and {more} more")
                    } else {
                        String::new()
                    }
                );
                let entries = entries.clone();
                let side = match dialog {
                    Dialog::ConfirmDeleteFiles { side, .. } => side.clone(),
                    _ => unreachable!(),
                };
                self.render_confirm(
                    "Delete Files",
                    &body,
                    "Delete",
                    theme,
                    cx,
                    move |this, _, cx| {
                        this.dialog = None;
                        this.delete_entries_now(side.clone(), entries.clone(), cx);
                    },
                )
            }
            Dialog::ConfirmReplaceBatch {
                local,
                remote,
                items,
                upload,
                message,
                ok_label,
            } => {
                let local = local.clone();
                let remote = remote.clone();
                let items = items.clone();
                let upload = *upload;
                let message = message.clone();
                let ok_label = ok_label.clone();
                self.render_confirm(
                    "Replace existing files?",
                    &message,
                    &ok_label,
                    theme,
                    cx,
                    move |this, _, cx| {
                        this.dialog = None;
                        this.perform_batch_confirm(
                            local.clone(),
                            remote.clone(),
                            items.clone(),
                            upload,
                            cx,
                        );
                    },
                )
            }
            Dialog::PasteWarning { session_id, text } => {
                let id = session_id.clone();
                let text = text.clone();
                self.render_paste_warning(&id, &text, theme, cx)
            }
            Dialog::Input(_) => self.render_input_dialog(theme, cx),
            Dialog::Message { title, body } => self.render_message_dialog(title, body, theme, cx),
            Dialog::About => self.render_about_dialog(theme, cx),
            Dialog::Settings => self.render_settings_dialog(theme, cx),
            Dialog::Display => self.render_display_settings_dialog(theme, cx),
            Dialog::Update => self.render_update_dialog(theme, cx),
            Dialog::Shortcuts { .. } => self.render_shortcuts_dialog(theme, cx),
            Dialog::ImportSessions { data, path } => {
                let body = format!(
                    "Import from {path}?\n\n{} session(s)\n{} group(s)\n{} sender command(s)",
                    data.profiles.len(),
                    data.groups.len(),
                    data.sender_commands.len()
                );
                let data = data.clone();
                self.render_confirm(
                    "Import Sessions",
                    &body,
                    "Import",
                    theme,
                    cx,
                    move |this, _, cx| {
                        this.dialog = None;
                        match this.service.import_app_data(data.clone()) {
                            Ok(summary) => {
                                this.refresh_profiles();
                                this.refresh_sender_commands();
                                this.open_message(
                                "Sessions imported",
                                format!(
                                    "{} session(s), {} group(s) and {} sender command(s) imported.",
                                    summary.profiles, summary.groups, summary.sender_commands
                                ),
                                cx,
                            );
                            }
                            Err(error) => this.toast(format!("Import failed: {error}")),
                        }
                        cx.notify();
                    },
                )
            }
            Dialog::SshConfig { preview, selected } => {
                self.render_ssh_config_dialog(preview, selected, theme, cx)
            }
            Dialog::ConfirmClearHistory => self.render_confirm(
                "Clear Command History",
                "Forget every command remembered for suggestions?",
                "Clear",
                theme,
                cx,
                |this, _, cx| {
                    let _ = this.service.clear_command_history();
                    this.command_history.clear();
                    for session in this.sessions.values_mut() {
                        session.suggestions.clear();
                        session.suggestion_index = -1;
                    }
                    this.dialog = None;
                    this.toast("Command history cleared");
                    cx.notify();
                },
            ),
            Dialog::ConfirmResetSettings => self.render_confirm(
                "Restore Defaults",
                "Reset every setting, including shortcuts, to its default?",
                "Restore",
                theme,
                cx,
                |this, _, cx| {
                    this.settings = crate::settings::Settings::default();
                    let _ = this.settings.save();
                    this.dialog = None;
                    this.refresh_terminal_sizes(cx);
                    this.toast("Settings restored to defaults");
                    cx.notify();
                },
            ),
        };
        div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000088))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if dismiss_on_backdrop {
                        this.cancel_dialog(cx);
                    } else {
                        this.flash_dialog_attention(cx);
                    }
                }),
            )
            .child(
                div()
                    .relative()
                    .left(px(self.dialog_offset.0))
                    .top(px(self.dialog_offset.1))
                    .child(
                        div()
                            .absolute()
                            .top(px(0.0))
                            .left(px(0.0))
                            .right(px(0.0))
                            .h(px(36.0))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.begin_dialog_drag(
                                        f32::from(event.position.x),
                                        f32::from(event.position.y),
                                        cx,
                                    );
                                }),
                            ),
                    )
                    .child(panel),
            )
            .into_any_element()
    }

    /// Asked the first time a session's program sets the clipboard with OSC 52.
    /// Enter allows and Esc denies; the checkbox also makes "allow" the saved
    /// default.
    pub fn render_clipboard_prompt(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(prompt) = self.clipboard_prompt.as_ref() else {
            return div().into_any_element();
        };
        let session = self
            .sessions
            .get(&prompt.session_id)
            .map(|session| session.title())
            .unwrap_or_else(|| self.tr("a session").to_string());
        let text = prompt.text.clone();
        let always = prompt.always;
        let count = text.encode_utf16().count();
        let lines = preview_lines(&text);
        let shown = lines.len().min(6);
        let more = lines.len().saturating_sub(shown);
        let mut preview = div()
            .flex()
            .flex_col()
            .max_h(px(150.0))
            .overflow_hidden()
            .p_2()
            .rounded_sm()
            .bg(rgb(theme.bg_field))
            .text_color(rgb(theme.fg_dim))
            .text_size(px(11.0));
        for line in &lines[..shown] {
            let shown_line: String = if line.chars().count() > 120 {
                let mut truncated: String = line.chars().take(120).collect();
                truncated.push('…');
                truncated
            } else {
                line.clone()
            };
            preview = preview.child(div().child(shown_line));
        }
        if more > 0 {
            preview =
                preview.child(div().text_color(rgb(theme.fg_faint)).child(
                    self.tr_args("… and {count} more lines", &[("count", &more.to_string())]),
                ));
        }
        let body = div()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(12.0))
            .child(
                div()
                    .text_color(rgb(theme.fg))
                    .child(format!(
                        "{} {session} {} {count} {}",
                        self.tr("A program in"),
                        self.tr("wants to copy"),
                        self.tr(
                            "characters to the clipboard. Allowing it lets this session set the clipboard until it closes."
                        ),
                    )),
            )
            .child(preview)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .clickable(cx.listener(|this, _, _, cx| {
                        if let Some(prompt) = this.clipboard_prompt.as_mut() {
                            prompt.always = !prompt.always;
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .size(px(15.0))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(theme.border_strong))
                            .bg(rgb(if always {
                                theme.accent
                            } else {
                                theme.bg_field
                            }))
                            .text_color(rgb(theme.accent_contrast))
                            .text_size(px(11.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if always { "✓" } else { "" }),
                    )
                    .child(
                        div()
                            .text_color(rgb(theme.fg))
                            .text_size(px(11.0))
                            .child(self.tr("Always allow programs to set the clipboard")),
                    ),
            );
        let hint = format!("Enter {} · Esc {}", self.tr("allow"), self.tr("deny"));
        let buttons = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_grow(1.0)
                    .text_color(rgb(theme.fg_faint))
                    .text_size(px(10.0))
                    .child(hint),
            )
            .child(
                ui_button(self.tr("Deny"), theme).clickable(cx.listener(|this, _, _, cx| {
                    this.deny_clipboard_prompt(cx);
                })),
            )
            .child(
                accent_button(self.tr("Allow"), theme).clickable(cx.listener(|this, _, _, cx| {
                    this.allow_clipboard_prompt(cx);
                })),
            )
            .into_any_element();
        let panel = self.dialog_panel(
            self.tr("Allow Clipboard Access"),
            520.0,
            theme,
            body.into_any_element(),
            buttons,
        );
        div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000088))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.deny_clipboard_prompt(cx);
                }),
            )
            .child(
                div()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(panel),
            )
            .into_any_element()
    }

    pub(crate) fn dialog_panel(
        &self,
        title: &str,
        width: f32,
        theme: Theme,
        body: AnyElement,
        buttons: AnyElement,
    ) -> AnyElement {
        self.dialog_panel_with_subtitle(title, None, width, theme, body, buttons)
    }

    pub(crate) fn dialog_panel_with_subtitle(
        &self,
        title: &str,
        subtitle: Option<String>,
        width: f32,
        theme: Theme,
        body: AnyElement,
        buttons: AnyElement,
    ) -> AnyElement {
        let mut heading = div()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .min_w(px(0.0))
            .gap(px(1.0))
            .child(
                div()
                    .text_color(rgb(theme.fg))
                    .text_size(px(14.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title.to_string()),
            );
        if let Some(subtitle) = subtitle {
            heading = heading.child(
                div()
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(11.0))
                    .truncate()
                    .child(subtitle),
            );
        }
        div()
            .w(px(width))
            .max_h(px((self.window_size.1 - 80.0).max(240.0)))
            .flex()
            .flex_col()
            .rounded_md()
            .bg(rgb(theme.menu_bg))
            .border_1()
            .border_color(rgb(if self.dialog_attention {
                theme.red
            } else {
                theme.menu_border
            }))
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(theme.border))
                    .child(heading),
            )
            .child(
                div()
                    .id("dialog-body")
                    .flex_grow(1.0)
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .px_3()
                    .py_2()
                    .child(body),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(rgb(theme.border))
                    .child(buttons),
            )
            .into_any_element()
    }

    fn dialog_field(
        &self,
        key: &str,
        label: &str,
        secret: bool,
        show_secret: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.dialog_field_with_placeholder(key, label, "", secret, show_secret, theme, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn dialog_field_with_placeholder(
        &self,
        key: &str,
        label: &str,
        placeholder: &str,
        secret: bool,
        show_secret: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.form.active.as_deref() == Some(key);
        let value = self.form.get(key).to_string();
        let display = if secret && !show_secret {
            "•".repeat(value.chars().count().min(60))
        } else {
            value.clone()
        };
        let cursor = self
            .form
            .values
            .get(key)
            .map(|text| text.cursor)
            .unwrap_or(0);
        let chars: Vec<char> = display.chars().collect();
        let cursor = cursor.min(chars.len());
        let before: String = chars[..cursor].iter().collect();
        let after: String = chars[cursor..].iter().collect();
        let key_owned = key.to_string();
        let mut input = div()
            .flex()
            .flex_row()
            .items_center()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(theme.bg_field))
            .border_1()
            .border_color(rgb(if active { theme.accent } else { theme.border }))
            .text_color(rgb(theme.fg))
            .text_size(px(12.0))
            .whitespace_nowrap()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.form.focus(&key_owned);
                    this.focus_kind = FocusKind::Dialog;
                    cx.notify();
                }),
            )
            .child(before)
            .child(div().w(px(1.0)).h(px(14.0)).bg(rgb(if active {
                theme.accent
            } else {
                theme.border
            })))
            .child(after);
        if display.is_empty() && !placeholder.is_empty() {
            input = input.child(
                div()
                    .text_color(rgb(theme.fg_faint))
                    .child(placeholder.to_string()),
            );
        }
        input = input.child(div().flex_grow(1.0));
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .flex_grow(1.0)
            .min_w(px(0.0))
            .child(
                div()
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(10.0))
                    .child(label.to_string()),
            )
            .child(input)
            .into_any_element()
    }

    fn dialog_checkbox(
        &self,
        key: &str,
        label: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let checked = self.form.bool(key);
        let key_owned = key.to_string();
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap_2()
            .cursor_pointer()
            .clickable(cx.listener(move |this, _, _, cx| {
                this.session_dialog_toggle(&key_owned, cx);
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .mt(px(1.0))
                    .size(px(14.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(theme.border_strong))
                    .bg(rgb(if checked {
                        theme.accent
                    } else {
                        theme.bg_field
                    }))
                    .text_color(rgb(theme.accent_contrast))
                    .text_size(px(11.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(if checked { "✓" } else { "" }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_color(rgb(theme.fg))
                    .text_size(px(12.0))
                    .child(label.to_string()),
            )
            .into_any_element()
    }

    fn dialog_select_box(&self, label: &str, value: String, theme: Theme) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .flex_grow(1.0)
            .min_w(px(0.0))
            .child(
                div()
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(10.0))
                    .child(label.to_string()),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(rgb(theme.bg_field))
                    .border_1()
                    .border_color(rgb(theme.border))
                    .text_color(rgb(theme.fg))
                    .text_size(px(12.0))
                    .cursor_pointer()
                    .hover(move |style| style.bg(rgb(theme.bg_hover)))
                    .child(div().flex_grow(1.0).min_w(px(0.0)).truncate().child(value))
                    .child(
                        div()
                            .text_color(rgb(theme.fg_faint))
                            .text_size(px(10.0))
                            .child("▾"),
                    ),
            )
    }

    fn session_section_heading(&self, title: &str, subtitle: &str, theme: Theme) -> Div {
        div()
            .flex()
            .flex_row()
            .items_baseline()
            .gap_2()
            .mt_1()
            .child(
                div()
                    .text_color(rgb(theme.fg))
                    .text_size(px(12.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title.to_string()),
            )
            .child(
                div()
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(10.0))
                    .child(subtitle.to_string()),
            )
    }

    fn session_note(&self, text: &str, warning: bool, theme: Theme) -> Div {
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap_1()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(theme.bg_panel_alt))
            .text_color(rgb(if warning { theme.yellow } else { theme.fg_dim }))
            .text_size(px(11.0))
            .child(div().child(if warning { "⚠" } else { "ⓘ" }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .line_height(gpui::relative(1.35))
                    .child(text.to_string()),
            )
    }

    fn session_subkind_picker(
        &self,
        current: SessionKind,
        options: &'static [SessionKind],
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = div().flex().flex_row().items_center().gap_1();
        row = row.child(muted("Protocol", theme));
        for option in options {
            let selected = current == *option;
            let label = match option {
                SessionKind::Ssh => "SSH",
                SessionKind::Telnet => "Telnet",
                SessionKind::Sftp => "SFTP (over SSH)",
                SessionKind::Ftp => "FTP",
                _ => crate::state::kind_label(*option),
            };
            row = row.child(
                div()
                    .px_2()
                    .py(px(2.0))
                    .rounded_sm()
                    .bg(rgb(if selected {
                        theme.accent
                    } else {
                        theme.bg_field
                    }))
                    .text_color(rgb(if selected {
                        theme.accent_contrast
                    } else {
                        theme.fg_dim
                    }))
                    .text_size(px(11.0))
                    .cursor_pointer()
                    .clickable(cx.listener(move |this, _, _, cx| {
                        this.session_dialog_set_kind(*option, cx);
                    }))
                    .child(label),
            );
        }
        row
    }

    fn session_text_fields(
        &self,
        with_locale: bool,
        kind: SessionKind,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let encoding = self.form.get("encoding").to_string();
        let encoding_label = match encoding.as_str() {
            "" | "utf-8" => "UTF-8".to_string(),
            "gb18030" => "GB18030 — Chinese (Simplified)".to_string(),
            "gbk" => "GBK — Chinese (Simplified)".to_string(),
            "big5" => "Big5 — Chinese (Traditional)".to_string(),
            "shift_jis" => "Shift_JIS — Japanese".to_string(),
            "euc-jp" => "EUC-JP — Japanese".to_string(),
            "euc-kr" => "EUC-KR — Korean".to_string(),
            "windows-1252" => "Windows-1252 / ISO-8859-1 — Western".to_string(),
            "windows-1251" => "Windows-1251 — Cyrillic".to_string(),
            "koi8-r" => "KOI8-R — Cyrillic".to_string(),
            other => other.to_string(),
        };
        let backspace = self.form.get("backspace").to_string();
        let backspace_label = if backspace == "controlH" {
            "^H (BS, 0x08)"
        } else {
            "^? (DEL, 0x7f)"
        };
        let mut row = div().flex().flex_row().items_end().gap_2();
        row = row.child(
            self.dialog_select_box("Encoding", encoding_label, theme)
                .clickable(cx.listener(|this, _, _, cx| {
                    this.session_dialog_cycle_encoding(true, cx);
                })),
        );
        row = row.child(
            self.dialog_select_box("Backspace sends", backspace_label.to_string(), theme)
                .clickable(cx.listener(|this, _, _, cx| {
                    let next = if this.form.get("backspace") == "controlH" {
                        "delete"
                    } else {
                        "controlH"
                    };
                    this.form.set("backspace", next);
                    cx.notify();
                })),
        );
        if with_locale {
            row = row.child(self.dialog_field_with_placeholder(
                "locale",
                "Locale",
                "Automatic",
                false,
                true,
                theme,
                cx,
            ));
        }
        out.push(row.into_any_element());
        if with_locale {
            let text = if kind == SessionKind::Ssh {
                "The locale is sent as LANG when the shell starts, so a server with AcceptEnv LANG prints file names in UTF-8 instead of octal escapes. Empty keeps the server's default."
            } else {
                "The locale becomes the shell's LANG. Empty inherits the environment, with a UTF-8 locale filled in when the environment names none."
            };
            out.push(self.session_note(text, false, theme).into_any_element());
        }
        out
    }

    fn session_auth_fields(
        &self,
        state: &SessionDialogState,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let auth = self.form.get("auth").to_string();
        let mut auth_row = div().flex().flex_row().items_center().gap_1();
        auth_row = auth_row.child(muted("Authentication", theme));
        for (key, label) in [
            ("password", "Password"),
            ("key", "Public key"),
            ("agent", "SSH agent"),
        ] {
            let selected = auth == key;
            auth_row = auth_row.child(
                div()
                    .px_2()
                    .py(px(2.0))
                    .rounded_sm()
                    .bg(rgb(if selected {
                        theme.accent
                    } else {
                        theme.bg_field
                    }))
                    .text_color(rgb(if selected {
                        theme.accent_contrast
                    } else {
                        theme.fg_dim
                    }))
                    .text_size(px(11.0))
                    .cursor_pointer()
                    .clickable(cx.listener(move |this, _, _, cx| {
                        this.session_dialog_set_auth(key, cx);
                    }))
                    .child(label),
            );
        }
        if auth != "agent" {
            auth_row = auth_row.child(
                small_button(if state.show_secrets { "Hide" } else { "Show" }, theme).clickable(
                    cx.listener(|this, _, _, cx| {
                        this.session_dialog_toggle_secrets(cx);
                    }),
                ),
            );
        }
        out.push(auth_row.into_any_element());
        match auth.as_str() {
            "key" => {
                out.push(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(self.dialog_field_with_placeholder(
                            "private_key_path",
                            "Private key",
                            "~/.ssh/id_ed25519",
                            false,
                            true,
                            theme,
                            cx,
                        ))
                        .child(self.dialog_field_with_placeholder(
                            "passphrase",
                            "Passphrase",
                            "",
                            true,
                            state.show_secrets,
                            theme,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            "agent" => {}
            _ => {
                let placeholder = if state.editing_id.is_some() {
                    ""
                } else {
                    "Ask on connect"
                };
                out.push(self.dialog_field_with_placeholder(
                    "password",
                    "Password",
                    placeholder,
                    true,
                    state.show_secrets,
                    theme,
                    cx,
                ));
            }
        }
        out
    }

    fn session_jump_fields(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let label = self.session_dialog_jump_label();
        out.push(
            self.dialog_select_box("Jump host", label, theme)
                .clickable(cx.listener(|this, _, _, cx| {
                    this.session_dialog_cycle_jump(cx);
                }))
                .into_any_element(),
        );
        if self.session_dialog_jump_missing() {
            out.push(
                self.session_note(
                    "The selected jump session no longer exists or would loop back here; saving clears it.",
                    true,
                    theme,
                )
                .into_any_element(),
            );
        }
        out.push(
            self.session_note(
                "Connect through a saved SSH session (ProxyJump) to reach a host that is only visible from its network.",
                false,
                theme,
            )
            .into_any_element(),
        );
        out
    }

    fn session_compat_fields(
        &self,
        kind: SessionKind,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        out.push(self.dialog_checkbox(
            "legacy_compat",
            "Legacy device compatibility (SHA-1 kex, CBC, ssh-rsa, non-standard host keys)",
            theme,
            cx,
        ));
        if kind == SessionKind::Ssh {
            out.push(self.dialog_checkbox(
                "auto_sftp",
                "Connect SFTP automatically (browse this server's files in the Filer)",
                theme,
                cx,
            ));
        }
        let legacy = self.form.bool("legacy_compat");
        if legacy {
            out.push(
                self.session_note(
                    "This compatibility mode accepts cryptography old firmware can do — SHA-1 algorithms, or host keys encoded in violation of RFC 4251. Keep it off unless this device needs it.",
                    true,
                    theme,
                )
                .into_any_element(),
            );
            if kind == SessionKind::Ssh && !self.form.bool("auto_sftp") {
                out.push(
                    self.session_note(
                        "SFTP stays off for legacy devices because their SFTP subsystem may hang or be missing. Tick the box above to browse the server's files anyway.",
                        false,
                        theme,
                    )
                    .into_any_element(),
                );
            }
        }
        out
    }

    fn session_behavior_fields(
        &self,
        kind: SessionKind,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let is_file = matches!(kind, SessionKind::Sftp | SessionKind::Ftp);
        out.push(self.dialog_checkbox(
            "confirm_close",
            "Confirm before closing a session",
            theme,
            cx,
        ));
        if !is_file {
            out.push(self.dialog_checkbox(
                "record",
                "Record this session's output to a file",
                theme,
                cx,
            ));
            if self.form.bool("record") {
                let default_dir = self.service.default_recording_dir();
                let placeholder = if default_dir.is_empty() {
                    "Default folder".to_string()
                } else {
                    default_dir
                };
                out.push(
                    div()
                        .flex()
                        .flex_row()
                        .items_end()
                        .gap_2()
                        .child(self.dialog_field_with_placeholder(
                            "record_dir",
                            "Folder",
                            &placeholder,
                            false,
                            true,
                            theme,
                            cx,
                        ))
                        .child(ui_button("Browse…", theme).clickable(
                            cx.listener(|this, _, _, cx| this.session_dialog_browse_record_dir(cx)),
                        ))
                        .into_any_element(),
                );
                let name = self.form.get("name").trim();
                let file_name = if name.is_empty() {
                    self.session_dialog_default_name()
                } else {
                    name.to_string()
                };
                out.push(
                    div()
                        .text_color(rgb(theme.fg_dim))
                        .text_size(px(10.0))
                        .child(format!(
                            "Each connection starts a new file, named {file_name}_<date>_<time>.log."
                        ))
                        .into_any_element(),
                );
                out.push(
                    self.session_note(
                        "The file is the raw output the terminal received, escape sequences included, so it replays in a terminal with cat. What you type appears only as the far end echoes it, so a password entered without echo is not recorded.",
                        false,
                        theme,
                    )
                    .into_any_element(),
                );
            }
        }
        out
    }

    fn render_session_dialog(
        &self,
        state: &SessionDialogState,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kind = state.kind;
        let show_secrets = state.show_secrets;
        let error = state.error.clone();
        let busy = state.connecting_tab_id.is_some();
        let mut body = div().flex().flex_col().gap_2();

        // Four merged protocol cards; SSH/Telnet and (S)FTP keep their current
        // sub-protocol when the active card is clicked again.
        body = body.child(self.session_section_heading("Session", "Identity and protocol", theme));
        let mut cards = div().flex().flex_row().flex_wrap().gap_1();
        for option in [
            SessionKind::Ssh,
            SessionKind::Sftp,
            SessionKind::Local,
            SessionKind::Serial,
        ] {
            let active = group_category(kind) == group_category(option);
            let (label, hint) = match option {
                SessionKind::Ssh => ("SSH / Telnet", "Remote shell"),
                SessionKind::Sftp => ("(S)FTP", "File transfer"),
                SessionKind::Local => ("Shell", "Local shell"),
                SessionKind::Serial => ("Serial", "Device port"),
                _ => ("", ""),
            };
            cards = cards.child(
                div()
                    .w(px(136.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(rgb(if active {
                        theme.accent_soft
                    } else {
                        theme.bg_field
                    }))
                    .border_1()
                    .border_color(rgb(if active { theme.accent } else { theme.border }))
                    .cursor_pointer()
                    .clickable(cx.listener(move |this, _, _, cx| {
                        this.session_dialog_select_protocol(option, cx);
                    }))
                    .child(
                        div()
                            .text_color(rgb(if active { theme.fg } else { theme.fg_dim }))
                            .text_size(px(12.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(label),
                    )
                    .child(
                        div()
                            .text_color(rgb(theme.fg_faint))
                            .text_size(px(10.0))
                            .child(hint),
                    ),
            );
        }
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_color(rgb(theme.fg_dim))
                        .text_size(px(10.0))
                        .child("Protocol"),
                )
                .child(cards),
        );

        // Identity: name and group.
        let default_name = self.session_dialog_default_name();
        body = body.child(
            div()
                .flex()
                .flex_row()
                .gap_2()
                .child(self.dialog_field_with_placeholder(
                    "name",
                    "Name",
                    &default_name,
                    false,
                    true,
                    theme,
                    cx,
                ))
                .child(
                    self.dialog_select_box("Group", self.session_dialog_group_label(), theme)
                        .clickable(cx.listener(|this, _, _, cx| {
                            this.session_dialog_cycle_group(cx);
                        })),
                ),
        );
        if crate::state::flattened_group_choices(&self.groups, kind).is_empty() {
            body = body.child(
                div()
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(10.0))
                    .child("Right-click a heading in the Session panel to create groups."),
            );
        }

        // Session colour: 16 swatches laid out in two rows of eight.
        let current_color = self.form.get("color").to_string();
        let mut swatches = div().flex().flex_row().flex_wrap().gap_1().w(px(160.0));
        for color in SESSION_COLORS {
            let value = color.to_string();
            let selected = current_color == *color;
            swatches = swatches.child(
                div()
                    .size(px(16.0))
                    .rounded_full()
                    .border_2()
                    .border_color(rgb(if selected {
                        theme.fg
                    } else {
                        theme.border_strong
                    }))
                    .bg(rgb(
                        crate::state::color_hex_to_u32(color).unwrap_or(theme.fg_faint)
                    ))
                    .cursor_pointer()
                    .clickable(cx.listener(move |this, _, _, cx| {
                        this.session_dialog_set_color(Some(value.clone()), cx);
                    })),
            );
        }
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .pt(px(2.0))
                        .text_color(rgb(theme.fg_dim))
                        .text_size(px(10.0))
                        .child("Color"),
                )
                .child(swatches),
        );

        match kind {
            SessionKind::Local => {
                body = body.child(self.session_section_heading(
                    "Local shell",
                    "Process and working directory",
                    theme,
                ));
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(self.dialog_field_with_placeholder(
                            "shell",
                            "Shell",
                            if cfg!(target_os = "windows") {
                                "%COMSPEC%"
                            } else {
                                "$SHELL"
                            },
                            false,
                            true,
                            theme,
                            cx,
                        ))
                        .child(self.dialog_field_with_placeholder(
                            "cwd",
                            "Directory",
                            "Home directory",
                            false,
                            true,
                            theme,
                            cx,
                        )),
                );
                for element in self.session_text_fields(true, kind, theme, cx) {
                    body = body.child(element);
                }
            }
            SessionKind::Serial => {
                let data_bits = self.form.get("data_bits").trim().to_string();
                let stop_bits = self.form.get("stop_bits").trim().to_string();
                let parity_code = match self.form.get("parity") {
                    "odd" => "O",
                    "even" => "E",
                    _ => "N",
                };
                let flow = self.form.get("flow_control").to_string();
                let flow_label = match flow.as_str() {
                    "software" => " · XON/XOFF (software) flow",
                    "hardware" => " · RTS/CTS (hardware) flow",
                    _ => " · no flow control",
                };
                body = body.child(self.session_section_heading(
                    "Serial connection",
                    &format!("{data_bits}-{parity_code}-{stop_bits}{flow_label}"),
                    theme,
                ));
                let current_port = self.form.get("port_name").to_string();
                let selected_desc = self
                    .serial_ports
                    .iter()
                    .find(|p| p.port_name == current_port)
                    .and_then(|p| p.description.clone());
                let port_value = if current_port.is_empty() {
                    "Select a port…".to_string()
                } else {
                    current_port.clone()
                };
                let port_hint = if let Some(desc) = selected_desc {
                    desc
                } else if self.serial_ports.is_empty() {
                    "No serial ports detected. Refresh to scan again.".to_string()
                } else {
                    "Choose a detected COM or TTY device.".to_string()
                };
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_end()
                        .gap_2()
                        .child(self.dialog_select_box("Port", port_value, theme).clickable(
                            cx.listener(|this, _, _, cx| {
                                this.session_dialog_cycle_select("port_name", cx);
                            }),
                        ))
                        .child(ui_button("Refresh", theme).clickable(cx.listener(
                            |this, _, _, cx| this.session_dialog_refresh_serial_ports(cx),
                        ))),
                );
                body = body.child(
                    div()
                        .text_color(rgb(theme.fg_dim))
                        .text_size(px(10.0))
                        .child(port_hint),
                );
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_end()
                        .gap_2()
                        .child(self.dialog_field_with_placeholder(
                            "baud_rate",
                            "Baud rate",
                            "115200",
                            false,
                            true,
                            theme,
                            cx,
                        ))
                        .child(ui_button("Common…", theme).clickable(cx.listener(
                            |this, _, _, cx| {
                                this.session_dialog_cycle_select("baud_rate", cx);
                            },
                        ))),
                );
                body = body.child(
                    div()
                        .text_color(rgb(theme.fg_dim))
                        .text_size(px(10.0))
                        .child("Select a common value or enter any custom positive integer."),
                );
                let data_label = format!("{data_bits} bits");
                let stop_label = if stop_bits == "2" { "2 bits" } else { "1 bit" };
                let parity = self.form.get("parity").to_string();
                let parity_label = match parity.as_str() {
                    "odd" => "Odd (O)",
                    "even" => "Even (E)",
                    _ => "None (N)",
                };
                let flow_value_label = match flow.as_str() {
                    "software" => "XON/XOFF (software)",
                    "hardware" => "RTS/CTS (hardware)",
                    _ => "None",
                };
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_end()
                        .gap_2()
                        .child(
                            self.dialog_select_box("Data bits", data_label, theme)
                                .clickable(cx.listener(|this, _, _, cx| {
                                    this.session_dialog_cycle_select("data_bits", cx);
                                })),
                        )
                        .child(
                            self.dialog_select_box("Stop bits", stop_label.to_string(), theme)
                                .clickable(cx.listener(|this, _, _, cx| {
                                    this.session_dialog_cycle_select("stop_bits", cx);
                                })),
                        )
                        .child(
                            self.dialog_select_box("Parity", parity_label.to_string(), theme)
                                .clickable(cx.listener(|this, _, _, cx| {
                                    this.session_dialog_cycle_select("parity", cx);
                                })),
                        )
                        .child(
                            self.dialog_select_box(
                                "Flow control",
                                flow_value_label.to_string(),
                                theme,
                            )
                            .clickable(cx.listener(
                                |this, _, _, cx| {
                                    this.session_dialog_cycle_select("flow_control", cx);
                                },
                            )),
                        ),
                );
                for element in self.session_text_fields(false, kind, theme, cx) {
                    body = body.child(element);
                }
            }
            SessionKind::Ssh | SessionKind::Telnet => {
                body = body.child(self.session_section_heading(
                    if kind == SessionKind::Ssh {
                        "SSH connection"
                    } else {
                        "Telnet connection"
                    },
                    if kind == SessionKind::Ssh {
                        "Server and authentication"
                    } else {
                        "Telnet · login typed at the server's prompt · unencrypted"
                    },
                    theme,
                ));
                body = body.child(self.session_subkind_picker(
                    kind,
                    &[SessionKind::Ssh, SessionKind::Telnet],
                    theme,
                    cx,
                ));
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(self.dialog_field_with_placeholder(
                            "host",
                            "Host",
                            if kind == SessionKind::Ssh {
                                "example.com"
                            } else {
                                "192.168.1.1"
                            },
                            false,
                            true,
                            theme,
                            cx,
                        ))
                        .child(div().w(px(80.0)).child(self.dialog_field_with_placeholder(
                            "port",
                            "Port",
                            if kind == SessionKind::Ssh { "22" } else { "23" },
                            false,
                            true,
                            theme,
                            cx,
                        )))
                        .child(self.dialog_field_with_placeholder(
                            "username",
                            "Username",
                            if kind == SessionKind::Ssh {
                                "user"
                            } else {
                                "Optional"
                            },
                            false,
                            true,
                            theme,
                            cx,
                        )),
                );
                if kind == SessionKind::Ssh {
                    for element in self.session_auth_fields(state, theme, cx) {
                        body = body.child(element);
                    }
                    for element in self.session_jump_fields(theme, cx) {
                        body = body.child(element);
                    }
                    for element in self.session_compat_fields(kind, theme, cx) {
                        body = body.child(element);
                    }
                    for element in self.session_text_fields(true, kind, theme, cx) {
                        body = body.child(element);
                    }
                } else {
                    body = body.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_end()
                            .gap_2()
                            .child(self.dialog_field_with_placeholder(
                                "password",
                                "Password",
                                "Optional",
                                true,
                                show_secrets,
                                theme,
                                cx,
                            ))
                            .child(
                                small_button(if show_secrets { "Hide" } else { "Show" }, theme)
                                    .clickable(cx.listener(|this, _, _, cx| {
                                        this.session_dialog_toggle_secrets(cx);
                                    })),
                            ),
                    );
                    body = body.child(self.session_note(
                        "When the device prints a login prompt (Username:, login:, Password:) within a minute of connecting, the saved answer is typed for you, once. Leave a field empty to type it yourself.",
                        false,
                        theme,
                    ));
                    for element in self.session_text_fields(false, kind, theme, cx) {
                        body = body.child(element);
                    }
                    body = body.child(self.session_note(
                        "Port 23 opens with the usual telnet negotiation. On any other port the connection stays plain until the server negotiates, so text services such as HTTP or SMTP can be tested too; lines are edited and echoed locally until the server echoes them itself.",
                        false,
                        theme,
                    ));
                    body = body.child(self.session_note(
                        "Telnet sends everything you type, passwords included, without encryption. Use it only on a trusted network — choose SSH when the device supports it.",
                        true,
                        theme,
                    ));
                }
            }
            SessionKind::Sftp | SessionKind::Ftp => {
                body = body.child(self.session_section_heading(
                    "(S)FTP connection",
                    if kind == SessionKind::Sftp {
                        "SFTP · encrypted file transfer over SSH"
                    } else {
                        "FTP · passive mode · unencrypted"
                    },
                    theme,
                ));
                body = body.child(self.session_subkind_picker(
                    kind,
                    &[SessionKind::Sftp, SessionKind::Ftp],
                    theme,
                    cx,
                ));
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(self.dialog_field_with_placeholder(
                            "host",
                            "Host",
                            if kind == SessionKind::Sftp {
                                "sftp.example.com"
                            } else {
                                "ftp.example.com"
                            },
                            false,
                            true,
                            theme,
                            cx,
                        ))
                        .child(div().w(px(80.0)).child(self.dialog_field_with_placeholder(
                            "port",
                            "Port",
                            if kind == SessionKind::Sftp {
                                "22"
                            } else {
                                "21"
                            },
                            false,
                            true,
                            theme,
                            cx,
                        )))
                        .child(self.dialog_field_with_placeholder(
                            "username",
                            "Username",
                            if kind == SessionKind::Sftp {
                                "user"
                            } else {
                                "anonymous"
                            },
                            false,
                            true,
                            theme,
                            cx,
                        )),
                );
                if kind == SessionKind::Sftp {
                    for element in self.session_auth_fields(state, theme, cx) {
                        body = body.child(element);
                    }
                    for element in self.session_jump_fields(theme, cx) {
                        body = body.child(element);
                    }
                    for element in self.session_compat_fields(kind, theme, cx) {
                        body = body.child(element);
                    }
                } else {
                    body = body.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_end()
                            .gap_2()
                            .child(self.dialog_field_with_placeholder(
                                "password",
                                "Password",
                                "Optional for anonymous FTP",
                                true,
                                show_secrets,
                                theme,
                                cx,
                            ))
                            .child(
                                small_button(if show_secrets { "Hide" } else { "Show" }, theme)
                                    .clickable(cx.listener(|this, _, _, cx| {
                                        this.session_dialog_toggle_secrets(cx);
                                    })),
                            ),
                    );
                    body = body.child(self.session_note(
                        "Standard FTP sends credentials and file contents without encryption. Use it only on a trusted network — choose SFTP when transport security is required.",
                        true,
                        theme,
                    ));
                }
            }
        }

        body = body.child(self.session_section_heading(
            "Session behavior",
            "Closing and recording",
            theme,
        ));
        for element in self.session_behavior_fields(kind, theme, cx) {
            body = body.child(element);
        }

        if let Some(error) = error {
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(rgb(theme.bg_field))
                    .border_1()
                    .border_color(rgb(theme.red))
                    .text_color(rgb(theme.red))
                    .text_size(px(11.0))
                    .child("⚠")
                    .child(div().flex_1().child(error)),
            );
        }

        let mut buttons =
            div()
                .flex()
                .flex_row()
                .gap_2()
                .child(ui_button(self.tr("Cancel"), theme).clickable(cx.listener(
                    |this, _, _, cx| {
                        this.cancel_dialog(cx);
                    },
                )));
        if state.save_tab_id.is_some() {
            let button: AnyElement = if busy {
                ui_button("Saving…", theme).into_any_element()
            } else {
                accent_button(self.tr("Save"), theme)
                    .clickable(cx.listener(|this, _, _, cx| {
                        this.session_dialog_save(false, cx);
                    }))
                    .into_any_element()
            };
            buttons = buttons.child(button);
        } else {
            let save: AnyElement = if busy {
                ui_button(self.tr("Save"), theme).into_any_element()
            } else {
                ui_button(self.tr("Save"), theme)
                    .clickable(cx.listener(|this, _, _, cx| {
                        this.session_dialog_save(false, cx);
                    }))
                    .into_any_element()
            };
            buttons = buttons.child(save);
            let connect_label = if busy { "Connecting…" } else { "Connect" };
            let connect: AnyElement = if busy {
                ui_button(connect_label, theme).into_any_element()
            } else {
                accent_button(connect_label, theme)
                    .clickable(cx.listener(|this, _, _, cx| {
                        this.session_dialog_save(true, cx);
                    }))
                    .into_any_element()
            };
            buttons = buttons.child(connect);
        }
        let title = if state.save_tab_id.is_some() {
            "Save Session"
        } else if state.editing_id.is_some() {
            "Edit Session"
        } else {
            "New Session"
        };
        self.dialog_panel_with_subtitle(
            title,
            Some(self.session_dialog_summary()),
            640.0,
            theme,
            body.into_any_element(),
            buttons.into_any_element(),
        )
    }

    fn render_host_key_dialog(
        &self,
        change: &edgeterm_core::model::HostKeyChange,
        session_id: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = session_id.to_string();
        let change_id = change.id.clone();
        let body = div()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(12.0))
            .child(
                div()
                    .text_color(rgb(theme.fg))
                    .child(change.message.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded_sm()
                    .bg(rgb(theme.bg_field))
                    .child(muted(format!("Host: {}:{}", change.host, change.port), theme))
                    .child(muted(format!("Key type: {}", change.key_type), theme))
                    .child(
                        div()
                            .text_color(rgb(theme.yellow))
                            .text_size(px(11.0))
                            .child(change.fingerprint.clone()),
                    )
                    .child(muted(
                        format!("Known hosts: {}:{}", change.known_hosts, change.line),
                        theme,
                    ))
                    .child(
                        div()
                            .text_color(rgb(theme.fg_faint))
                            .text_size(px(10.0))
                            .child(change.public_key.clone()),
                    ),
            )
            .child(
                div()
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(11.0))
                    .child(
                        "Only accept the new key after verifying it with the server's administrator.",
                    ),
            )
            .into_any_element();
        let buttons = div()
            .flex()
            .flex_row()
            .gap_2()
            .child(
                ui_button(self.tr("Reject"), theme).clickable(cx.listener(|this, _, _, cx| {
                    this.cancel_dialog(cx);
                })),
            )
            .child(
                accent_button(self.tr("Accept and Reconnect"), theme).clickable(cx.listener(
                    move |this, _, window, cx| {
                        let _ = change_id;
                        let _ = id;
                        this.confirm_dialog(window, cx);
                    },
                )),
            )
            .into_any_element();
        self.dialog_panel(self.tr("Host Key Changed"), 560.0, theme, body, buttons)
    }

    fn render_auth_dialog(
        &self,
        prompt: &edgeterm_core::model::AuthPrompt,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div().flex().flex_col().gap_2();
        body = body.child(
            div()
                .text_color(rgb(theme.fg_dim))
                .text_size(px(11.0))
                .child(format!("{} @ {}", prompt.username, prompt.address)),
        );
        if !prompt.name.is_empty() {
            body = body.child(div().text_size(px(12.0)).child(prompt.name.clone()));
        }
        if !prompt.instructions.is_empty() {
            body = body.child(
                div()
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(11.0))
                    .child(prompt.instructions.clone()),
            );
        }
        for (index, field) in prompt.prompts.iter().enumerate() {
            let key = format!("auth-{index}");
            body =
                body.child(self.dialog_field(&key, &field.prompt, !field.echo, false, theme, cx));
        }
        let buttons = div()
            .flex()
            .flex_row()
            .gap_2()
            .child(
                ui_button(self.tr("Cancel"), theme).clickable(cx.listener(|this, _, _, cx| {
                    this.cancel_dialog(cx);
                })),
            )
            .child(
                accent_button(self.tr("Continue"), theme)
                    .clickable(cx.listener(|this, _, window, cx| this.confirm_dialog(window, cx))),
            )
            .into_any_element();
        self.dialog_panel(
            self.tr("Authentication"),
            460.0,
            theme,
            body.into_any_element(),
            buttons,
        )
    }

    fn render_close_confirm(
        &self,
        session_ids: &[String],
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ids = session_ids.to_vec();
        let mut sessions: Vec<&crate::state::SessionUi> = session_ids
            .iter()
            .filter_map(|id| self.sessions.get(id))
            .collect();
        if sessions.is_empty() {
            // Every pending tab disappeared before the prompt was rendered.
            return div().into_any_element();
        }
        let connecting = sessions
            .iter()
            .any(|s| s.state == crate::state::ConnState::Connecting);
        let connected = sessions
            .iter()
            .any(|s| s.state == crate::state::ConnState::Connected);
        let hint = match (connecting, connected, sessions.len() == 1) {
            (true, true, _) => {
                "Connected sessions will be disconnected and their terminal output discarded; connection attempts will be cancelled."
            }
            (true, false, true) => "The connection attempt will be cancelled.",
            (true, false, false) => "The connection attempts will be cancelled.",
            (false, _, true) => {
                "The session will be disconnected and its terminal output discarded."
            }
            _ => "The sessions will be disconnected and their terminal output discarded.",
        };
        let (title, body) = if sessions.len() == 1 {
            let session = sessions[0];
            (
                "Close Session".to_string(),
                format!(
                    "Close \"{}\"?\n{} · {}\n\n{}",
                    session.title(),
                    session.protocol_label(),
                    session.address(),
                    hint
                ),
            )
        } else {
            let total = sessions.len();
            let listed = sessions.iter().take(6);
            let mut lines = vec![format!("Close {total} sessions?")];
            for session in listed {
                lines.push(format!(
                    "  {} · {} · {}",
                    session.title(),
                    session.protocol_label(),
                    session.address()
                ));
            }
            if total > 6 {
                lines.push(format!("  … and {} more", total - 6));
            }
            lines.push(String::new());
            lines.push(hint.to_string());
            (format!("Close {total} Sessions"), lines.join("\n"))
        };
        sessions.clear();
        self.render_confirm(&title, &body, "Close", theme, cx, move |this, _, cx| {
            this.dialog = None;
            for id in ids.clone() {
                this.close_session_now(&id, cx);
            }
        })
    }

    fn render_confirm<F>(
        &self,
        title: &str,
        body: &str,
        confirm: &str,
        theme: Theme,
        cx: &mut Context<Self>,
        action: F,
    ) -> AnyElement
    where
        F: Fn(&mut Self, &mut gpui::Window, &mut Context<Self>) + 'static,
    {
        let body = div()
            .text_color(rgb(theme.fg))
            .text_size(px(12.0))
            .child(body.to_string())
            .into_any_element();
        let action = std::rc::Rc::new(action);
        let buttons = div()
            .flex()
            .flex_row()
            .gap_2()
            .child(
                ui_button(self.tr("Cancel"), theme).clickable(cx.listener(|this, _, _, cx| {
                    this.cancel_dialog(cx);
                })),
            )
            .child(accent_button(confirm, theme).clickable(cx.listener(
                move |this, _, window, cx| {
                    action(this, window, cx);
                },
            )))
            .into_any_element();
        self.dialog_panel(title, 440.0, theme, body, buttons)
    }

    fn render_paste_warning(
        &self,
        session_id: &str,
        text: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _ = session_id;
        let preview: String = text.chars().take(400).collect();
        let unsafe_controls = text.chars().any(|c| {
            let code = c as u32;
            (code < 0x20 && !matches!(c, '\n' | '\r' | '\t')) || (0x7f..0xa0).contains(&code)
        });
        let mut body = div().flex().flex_col().gap_2().text_size(px(12.0));
        body = body.child(
            div()
                .text_color(rgb(theme.yellow))
                .child(if unsafe_controls {
                    "The clipboard contains control characters that can run commands."
                } else {
                    "The clipboard contains multiple lines or a large amount of text."
                }),
        );
        body = body.child(
            div()
                .max_h(px(180.0))
                .overflow_hidden()
                .p_2()
                .rounded_sm()
                .bg(rgb(theme.bg_field))
                .text_color(rgb(theme.fg_dim))
                .text_size(px(11.0))
                .child(preview),
        );
        let remember = self.paste_warning_remember;
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .cursor_pointer()
                .clickable(cx.listener(|this, _, _, cx| {
                    this.paste_warning_remember = !this.paste_warning_remember;
                    cx.notify();
                }))
                .child(div().child(if remember { "☑" } else { "☐" }))
                .child(
                    div()
                        .text_color(rgb(theme.fg_dim))
                        .child(self.tr("Don’t warn me again")),
                ),
        );
        let buttons = div()
            .flex()
            .flex_row()
            .gap_2()
            .child(
                ui_button(self.tr("Cancel"), theme).clickable(cx.listener(|this, _, _, cx| {
                    this.cancel_dialog(cx);
                })),
            )
            .child(
                accent_button(self.tr("Paste Anyway"), theme).clickable(cx.listener(
                    move |this, _, _, cx| {
                        this.confirm_paste_warning(remember, cx);
                    },
                )),
            )
            .into_any_element();
        self.dialog_panel(
            self.tr("Paste warning"),
            500.0,
            theme,
            body.into_any_element(),
            buttons,
        )
    }

    fn render_input_dialog(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(Dialog::Input(dialog)) = self.dialog.as_ref() else {
            return div().into_any_element();
        };
        let title = dialog.title.clone();
        let fields = dialog.fields.clone();
        let error = dialog.error.clone();
        let mut body = div().flex().flex_col().gap_2();
        for field in &fields {
            body = body.child(self.dialog_field(
                &field.key,
                &field.label,
                field.secret,
                false,
                theme,
                cx,
            ));
        }
        if let Some(error) = error {
            let error = if error == "Enter a group name." {
                self.tr(&error).to_string()
            } else {
                error
            };
            body = body.child(
                div()
                    .text_color(rgb(theme.red))
                    .text_size(px(11.0))
                    .child(error),
            );
        }
        let buttons = div()
            .flex()
            .flex_row()
            .gap_2()
            .child(
                ui_button(self.tr("Cancel"), theme).clickable(cx.listener(|this, _, _, cx| {
                    this.cancel_dialog(cx);
                })),
            )
            .child(
                accent_button(self.tr("OK"), theme).clickable(cx.listener(|this, _, _, cx| {
                    this.submit_dialog_input(cx);
                })),
            )
            .into_any_element();
        self.dialog_panel(&title, 520.0, theme, body.into_any_element(), buttons)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_delete_profile_dialog(
        &self,
        id: &str,
        name: &str,
        kind: SessionKind,
        target: &str,
        scoped_commands: usize,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let command_suffix = match scoped_commands {
            0 => String::new(),
            1 => self.tr(" and its 1 saved Sender command").to_string(),
            n => {
                let count = n.to_string();
                self.tr_args(
                    " and its {count} saved Sender commands",
                    &[("count", count.as_str())],
                )
            }
        };
        let body = div()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(12.0))
            .text_color(rgb(theme.fg))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_1()
                    .child(format!("{} ", self.tr("Delete")))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(name.to_string()),
                    )
                    .child("?"),
            )
            .child(
                div()
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(11.0))
                    .child(format!("{} · {target}", crate::state::kind_key(kind))),
            )
            .child(div().text_color(rgb(theme.fg_dim)).child(format!(
                "{}{}{}",
                self.tr("The saved session, any stored credentials for it"),
                command_suffix,
                self.tr(" will be removed. This cannot be undone.")
            )))
            .into_any_element();
        let owned_id = id.to_string();
        let buttons = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                ui_button(self.tr("Cancel"), theme).clickable(cx.listener(|this, _, _, cx| {
                    this.cancel_dialog(cx);
                })),
            )
            .child(
                danger_button(self.tr("Delete"), theme).clickable(cx.listener(
                    move |this, _, _, cx| {
                        this.dialog = None;
                        this.delete_profile_confirmed(&owned_id, cx);
                    },
                )),
            )
            .into_any_element();
        self.dialog_panel(self.tr("Delete Session"), 440.0, theme, body, buttons)
    }

    fn render_delete_group_dialog(
        &self,
        id: &str,
        name: &str,
        sessions: usize,
        scoped_commands: usize,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let consequence = if self.lang() != "zh-CN" {
            crate::state::group_delete_consequence(sessions, scoped_commands)
        } else {
            let mut contents = Vec::new();
            if sessions > 0 {
                let count = sessions.to_string();
                contents.push(if sessions == 1 {
                    self.tr("1 session").to_string()
                } else {
                    self.tr_args("{count} sessions", &[("count", count.as_str())])
                });
            }
            if scoped_commands > 0 {
                let count = scoped_commands.to_string();
                contents.push(if scoped_commands == 1 {
                    self.tr("1 saved Sender command").to_string()
                } else {
                    self.tr_args(
                        "{count} saved Sender commands",
                        &[("count", count.as_str())],
                    )
                });
            }
            if contents.is_empty() {
                self.tr("It contains no sessions.").to_string()
            } else {
                let joined = contents.join(self.tr(" and "));
                self.tr_args(
                    "Its subgroups, {contents} will be deleted with it. This cannot be undone.",
                    &[("contents", joined.as_str())],
                )
            }
        };
        let body = div()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(12.0))
            .text_color(rgb(theme.fg))
            .child(self.tr_args(
                "Delete the group \"{name}\" and everything in it? {consequence}",
                &[("name", name), ("consequence", consequence.as_str())],
            ))
            .into_any_element();
        let owned_id = id.to_string();
        let buttons = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                ui_button(self.tr("Cancel"), theme).clickable(cx.listener(|this, _, _, cx| {
                    this.cancel_dialog(cx);
                })),
            )
            .child(
                danger_button(self.tr("Delete"), theme).clickable(cx.listener(
                    move |this, _, _, cx| {
                        this.dialog = None;
                        this.delete_group_confirmed(&owned_id, cx);
                    },
                )),
            )
            .into_any_element();
        self.dialog_panel(self.tr("Delete Group"), 440.0, theme, body, buttons)
    }

    fn render_group_name_dialog(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(Dialog::GroupName {
            kind,
            parent_id,
            editing_id,
            error,
        }) = self.dialog.as_ref()
        else {
            return div().into_any_element();
        };
        let kind = *kind;
        let parent_id = parent_id.clone();
        let is_rename = editing_id.is_some();
        let has_parent = parent_id.is_some();
        let error = error.clone();
        let location = crate::state::describe_location(&self.groups, kind, parent_id.as_deref());
        let title = if is_rename {
            "Rename Group"
        } else if has_parent {
            "New Subgroup"
        } else {
            "New Group"
        };
        let submit_label = if is_rename { "Rename" } else { "Create" };
        let mut body = div().flex().flex_col().gap_2();
        body = body.child(self.dialog_field_with_placeholder(
            "name",
            self.tr("Name"),
            self.tr("Group name"),
            false,
            true,
            theme,
            cx,
        ));
        body = body.child(
            div()
                .text_color(rgb(theme.fg_dim))
                .text_size(px(11.0))
                .child(format!("{} {location}", self.tr("In"))),
        );
        if let Some(error) = error {
            let error = if error == "Enter a group name." {
                self.tr(&error).to_string()
            } else {
                error
            };
            body = body.child(
                div()
                    .text_color(rgb(theme.red))
                    .text_size(px(11.0))
                    .child(error),
            );
        }
        let buttons = div()
            .flex()
            .flex_row()
            .gap_2()
            .child(
                ui_button(self.tr("Cancel"), theme).clickable(cx.listener(|this, _, _, cx| {
                    this.cancel_dialog(cx);
                })),
            )
            .child(
                accent_button(self.tr(submit_label), theme).clickable(cx.listener(
                    |this, _, window, cx| {
                        this.confirm_dialog(window, cx);
                    },
                )),
            )
            .into_any_element();
        self.dialog_panel(
            self.tr(title),
            400.0,
            theme,
            body.into_any_element(),
            buttons,
        )
    }
}
