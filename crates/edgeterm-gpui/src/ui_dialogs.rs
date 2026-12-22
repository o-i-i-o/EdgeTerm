//! Modal dialogs: session editor, host key, authentication, confirmations,
//! paste warning and generic input dialogs.

use gpui::prelude::*;
use gpui::{div, px, rgb, rgba, AnyElement, Context, MouseButton};

use edgeterm_core::model::SessionKind;

use crate::state::{
    Dialog, EdgeTermApp, FocusKind, SessionDialogState, SESSION_COLORS,
};
use crate::theme::Theme;
use crate::ui::{accent_button, muted, small_button, ui_button, ClickExt};

impl EdgeTermApp {
    pub fn render_dialog(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(dialog) = self.dialog.as_ref() else {
            return div().into_any_element();
        };
        let panel = match dialog {
            Dialog::Session(state) => self.render_session_dialog(state, theme, cx),
            Dialog::HostKey {
                change,
                session_id,
                ..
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
            Dialog::ConfirmDeleteProfile { id, name } => {
                let id = id.clone();
                let body = format!("Delete the saved session \"{name}\"? This cannot be undone.");
                self.render_confirm("Delete Session", &body, "Delete", theme, cx, move |this, _, cx| {
                    let _ = this.service.delete_profile(&id);
                    this.dialog = None;
                    this.refresh_profiles();
                    this.toast("Session deleted");
                    cx.notify();
                })
            }
            Dialog::ConfirmDeleteGroup { id, name } => {
                let id = id.clone();
                let body = format!(
                    "Delete the group \"{name}\" and everything inside it?"
                );
                self.render_confirm("Delete Group", &body, "Delete", theme, cx, move |this, _, cx| {
                    let _ = this.service.delete_session_group(&id);
                    this.dialog = None;
                    this.refresh_profiles();
                    this.toast("Group deleted");
                    cx.notify();
                })
            }
            Dialog::GroupName { editing_id, .. } => {
                let title = if editing_id.is_some() {
                    "Rename Group"
                } else {
                    "New Group"
                };
                self.render_group_name_dialog(title, theme, cx)
            }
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
                self.render_confirm("Delete Files", &body, "Delete", theme, cx, move |this, _, cx| {
                    this.dialog = None;
                    this.delete_entries_now(side.clone(), entries.clone(), cx);
                })
            }
            Dialog::PasteWarning { session_id, text } => {
                let id = session_id.clone();
                let text = text.clone();
                self.render_paste_warning(&id, &text, theme, cx)
            }
            Dialog::Input(_) => self.render_input_dialog(theme, cx),
            Dialog::Message { title, body } => {
                self.render_message_dialog(title, body, theme, cx)
            }
            Dialog::About => self.render_about_dialog(theme, cx),
            Dialog::Settings => self.render_settings_dialog(theme, cx),
            Dialog::Shortcuts { .. } => self.render_shortcuts_dialog(theme, cx),
            Dialog::ImportSessions { data, path } => {
                let body = format!(
                    "Import from {path}?\n\n{} session(s)\n{} group(s)\n{} sender command(s)",
                    data.profiles.len(),
                    data.groups.len(),
                    data.sender_commands.len()
                );
                let data = data.clone();
                self.render_confirm("Import Sessions", &body, "Import", theme, cx, move |this, _, cx| {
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
                })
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
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| {
                cx.stop_propagation();
            }))
            .child(panel)
            .into_any_element()
    }

    pub(crate) fn dialog_panel(&self, title: &str, width: f32, theme: Theme, body: AnyElement, buttons: AnyElement) -> AnyElement {
        div()
            .w(px(width))
            .max_h(px((self.window_size.1 - 80.0).max(240.0)))
            .flex()
            .flex_col()
            .rounded_md()
            .bg(rgb(theme.menu_bg))
            .border_1()
            .border_color(rgb(theme.menu_border))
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
                    .child(
                        div()
                            .flex_grow(1.0)
                            .text_color(rgb(theme.fg))
                            .text_size(px(14.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title.to_string()),
                    ),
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

    fn dialog_field(&self, key: &str, label: &str, secret: bool, show_secret: bool, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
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
                    .child(
                        div()
                            .w(px(1.0))
                            .h(px(14.0))
                            .bg(rgb(if active { theme.accent } else { theme.border })),
                    )
                    .child(after)
                    .child(div().flex_grow(1.0)),
            )
            .into_any_element()
    }

    fn dialog_checkbox(&self, key: &str, label: &str, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let checked = self.form.bool(key);
        let key_owned = key.to_string();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .clickable(cx.listener(move |this, _, _, cx| {
                this.session_dialog_toggle(&key_owned, cx);
            }))
            .child(
                div()
                    .size(px(14.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(theme.border_strong))
                    .bg(rgb(if checked { theme.accent } else { theme.bg_field }))
                    .text_color(rgb(theme.accent_contrast))
                    .text_size(px(11.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(if checked { "✓" } else { "" }),
            )
            .child(
                div()
                    .text_color(rgb(theme.fg))
                    .text_size(px(12.0))
                    .child(label.to_string()),
            )
            .into_any_element()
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
        let mut body = div().flex().flex_col().gap_2();
        // Kind selector.
        let mut kinds = div().flex().flex_row().flex_wrap().gap_1();
        for option in [
            SessionKind::Local,
            SessionKind::Ssh,
            SessionKind::Sftp,
            SessionKind::Ftp,
            SessionKind::Telnet,
            SessionKind::Serial,
        ] {
            let selected = kind == option;
            kinds = kinds.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(rgb(if selected { theme.accent } else { theme.bg_field }))
                    .text_color(rgb(if selected {
                        theme.accent_contrast
                    } else {
                        theme.fg_dim
                    }))
                    .text_size(px(11.0))
                    .cursor_pointer()
                    .clickable(cx.listener(move |this, _, _, cx| {
                        this.session_dialog_set_kind(option, cx);
                    }))
                    .child(crate::state::kind_label(option)),
            );
        }
        body = body.child(kinds);
        body = body.child(
            div()
                .flex()
                .flex_row()
                .gap_2()
                .child(self.dialog_field("name", "Name", false, true, theme, cx))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .w(px(160.0))
                        .child(
                            div()
                                .text_color(rgb(theme.fg_dim))
                                .text_size(px(10.0))
                                .child("Group"),
                        )
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgb(theme.bg_field))
                                .border_1()
                                .border_color(rgb(theme.border))
                                .text_color(rgb(theme.fg))
                                .text_size(px(12.0))
                                .cursor_pointer()
                                .clickable(cx.listener(|this, _, _, cx| {
                                    this.session_dialog_cycle_group(cx);
                                }))
                                .child(
                                    self.form
                                        .get("group")
                                        .to_string()
                                        .split('/')
                                        .next()
                                        .and_then(|_| {
                                            let id = self.form.get("group");
                                            if id.is_empty() {
                                                None
                                            } else {
                                                self.group_name(id).map(|s| s.to_string())
                                            }
                                        })
                                        .unwrap_or_else(|| "Ungrouped".into()),
                                ),
                        ),
                ),
        );
        // Colour swatches.
        let mut swatches = div().flex().flex_row().items_center().gap_1();
        swatches = swatches.child(muted("Color", theme));
        let current_color = self.form.get("color").to_string();
        swatches = swatches.child(
            div()
                .size(px(14.0))
                .rounded_full()
                .border_1()
                .border_color(rgb(theme.border_strong))
                .bg(rgb(theme.bg_field))
                .cursor_pointer()
                .clickable(cx.listener(|this, _, _, cx| {
                    this.session_dialog_set_color(None, cx);
                }))
                .child(""),
        );
        for color in SESSION_COLORS {
            let value = color.to_string();
            let selected = current_color == *color;
            swatches = swatches.child(
                div()
                    .size(px(14.0))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(if selected {
                        theme.accent
                    } else {
                        theme.border_strong
                    }))
                    .bg(rgb(crate::state::color_hex_to_u32(color).unwrap_or(theme.fg_faint)))
                    .cursor_pointer()
                    .clickable(cx.listener(move |this, _, _, cx| {
                        this.session_dialog_set_color(Some(value.clone()), cx);
                    })),
            );
        }
        body = body.child(swatches);

        match kind {
            SessionKind::Local => {
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(self.dialog_field("shell", "Shell (empty = default)", false, true, theme, cx))
                        .child(self.dialog_field("cwd", "Working directory", false, true, theme, cx)),
                );
            }
            SessionKind::Serial => {
                let port = self.form.get("port_name").to_string();
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_end()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .flex_grow(1.0)
                                .child(
                                    div()
                                        .text_color(rgb(theme.fg_dim))
                                        .text_size(px(10.0))
                                        .child("Serial port"),
                                )
                                .child(
                                    div()
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(theme.bg_field))
                                        .border_1()
                                        .border_color(rgb(theme.border))
                                        .text_color(rgb(theme.fg))
                                        .text_size(px(12.0))
                                        .cursor_pointer()
                                        .clickable(cx.listener(|this, _, _, cx| {
                                            if this.serial_ports.is_empty() {
                                                this.toast("No serial ports were found");
                                                cx.notify();
                                                return;
                                            }
                                            let current = this.form.get("port_name").to_string();
                                            let index = this
                                                .serial_ports
                                                .iter()
                                                .position(|p| p.port_name == current)
                                                .unwrap_or(0);
                                            let next = (index + 1) % this.serial_ports.len();
                                            let name = this.serial_ports[next].port_name.clone();
                                            this.form.set("port_name", name);
                                            cx.notify();
                                        }))
                                        .child(if port.is_empty() {
                                            "Select a port".to_string()
                                        } else {
                                            port
                                        }),
                                ),
                        )
                        .child(self.dialog_field("baud_rate", "Baud", false, true, theme, cx))
                        .child(self.dialog_field("data_bits", "Data", false, true, theme, cx))
                        .child(self.dialog_field("stop_bits", "Stop", false, true, theme, cx))
                        .child(self.dialog_field("parity", "Parity", false, true, theme, cx))
                        .child(self.dialog_field("flow_control", "Flow", false, true, theme, cx)),
                );
            }
            _ => {
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(self.dialog_field("host", "Host", false, true, theme, cx))
                        .child(
                            div().w(px(90.0)).child(self.dialog_field(
                                "port", "Port", false, true, theme, cx,
                            )),
                        )
                        .child(self.dialog_field(
                            "username", "Username", false, true, theme, cx,
                        )),
                );
                if matches!(kind, SessionKind::Ssh | SessionKind::Sftp) {
                    let auth = self.form.get("auth").to_string();
                    let mut auth_row = div().flex().flex_row().items_center().gap_1();
                    auth_row = auth_row.child(muted("Authentication", theme));
                    for (key, label) in [
                        ("password", "Password"),
                        ("key", "Public key"),
                        ("agent", "Agent"),
                    ] {
                        let selected = auth == key;
                        auth_row = auth_row.child(
                            div()
                                .px_2()
                                .py(px(2.0))
                                .rounded_sm()
                                .bg(rgb(if selected { theme.accent } else { theme.bg_field }))
                                .text_color(rgb(if selected {
                                    theme.accent_contrast
                                } else {
                                    theme.fg_dim
                                }))
                                .text_size(px(11.0))
                                .cursor_pointer()
                                .clickable(cx.listener(move |this, _, _, cx| {
                                    this.form.set("auth", key);
                                    cx.notify();
                                }))
                                .child(label),
                        );
                    }
                    auth_row = auth_row.child(small_button(
                        if show_secrets { "Hide" } else { "Show" },
                        theme,
                    )
                    .clickable(cx.listener(|this, _, _, cx| {
                        this.session_dialog_toggle_secrets(cx);
                    })));
                    body = body.child(auth_row);
                    if auth == "key" {
                        body = body.child(
                            div()
                                .flex()
                                .flex_row()
                                .gap_2()
                                .child(self.dialog_field(
                                    "private_key_path",
                                    "Private key file",
                                    false,
                                    true,
                                    theme,
                                    cx,
                                ))
                                .child(self.dialog_field(
                                    "passphrase",
                                    "Passphrase",
                                    true,
                                    show_secrets,
                                    theme,
                                    cx,
                                )),
                        );
                    } else if auth == "password" {
                        body = body.child(
                            div()
                                .flex()
                                .flex_row()
                                .gap_2()
                                .child(self.dialog_field(
                                    "password",
                                    "Password (saved only if entered)",
                                    true,
                                    show_secrets,
                                    theme,
                                    cx,
                                )),
                        );
                    }
                    let jump = self.form.get("jump_profile_id").to_string();
                    let jump_name = self
                        .profiles
                        .iter()
                        .find(|p| p.id == jump)
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| "None".into());
                    body = body.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(muted("Jump host", theme))
                            .child(
                                small_button(jump_name, theme).clickable(cx.listener(
                                    |this, _, _, cx| this.session_dialog_cycle_jump(cx),
                                )),
                            )
                            .child(self.dialog_checkbox(
                                "auto_sftp",
                                "Enable file browser",
                                theme,
                                cx,
                            )),
                    );
                    let mut compat = div().flex().flex_row().gap_3().child(
                        self.dialog_checkbox(
                            "legacy_compat",
                            "Legacy device compatibility (SHA-1 kex, CBC, ssh-rsa, non-standard host keys)",
                            theme,
                            cx,
                        ),
                    );
                    if kind == SessionKind::Ssh {
                        compat = compat.child(self.dialog_checkbox(
                            "auto_sftp",
                            "Connect SFTP automatically",
                            theme,
                            cx,
                        ));
                    }
                    body = body.child(compat);
                    if self.form.bool("legacy_compat") {
                        body = body.child(
                            div()
                                .text_color(rgb(theme.yellow))
                                .text_size(px(11.0))
                                .child(
                                    "Compatibility mode accepts SHA-1 algorithms and non-standard host keys; keep it off unless this device needs it.",
                                ),
                        );
                    }
                } else {
                    body = body.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_end()
                            .gap_2()
                            .child(self.dialog_field(
                                "password",
                                if kind == SessionKind::Ftp {
                                    "Password (optional for anonymous FTP)"
                                } else {
                                    "Password (optional)"
                                },
                                true,
                                show_secrets,
                                theme,
                                cx,
                            ))
                            .child(
                                small_button(
                                    if show_secrets { "Hide" } else { "Show" },
                                    theme,
                                )
                                .clickable(cx.listener(|this, _, _, cx| {
                                    this.session_dialog_toggle_secrets(cx);
                                })),
                            ),
                    );
                    body = body.child(
                        div()
                            .text_color(rgb(theme.yellow))
                            .text_size(px(11.0))
                            .child(if kind == SessionKind::Ftp {
                                "FTP sends credentials and file contents without encryption. Use SFTP when transport security is required."
                            } else {
                                "Telnet sends everything you type, passwords included, without encryption. Use it only on a trusted network."
                            }),
                    );
                }
            }
        }

        // Terminal text and recording options apply to terminal sessions only.
        let is_file_session = matches!(kind, SessionKind::Sftp | SessionKind::Ftp);
        if !is_file_session {
            let encoding = self.form.get("encoding").to_string();
            let backspace = self.form.get("backspace").to_string();
            let mut terminal_row = div()
                .flex()
                .flex_row()
                .items_end()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_color(rgb(theme.fg_dim))
                                .text_size(px(10.0))
                                .child("Encoding"),
                        )
                        .child(
                            small_button(
                                if encoding.is_empty() {
                                    "Default (UTF-8)".to_string()
                                } else {
                                    encoding.clone()
                                },
                                theme,
                            )
                            .clickable(cx.listener(|this, _, _, cx| {
                                this.session_dialog_cycle_encoding(true, cx);
                            })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_color(rgb(theme.fg_dim))
                                .text_size(px(10.0))
                                .child("Backspace"),
                        )
                        .child(
                            small_button(
                                if backspace == "controlH" {
                                    "Ctrl+H (0x08)"
                                } else {
                                    "DEL (0x7F)"
                                },
                                theme,
                            )
                            .clickable(cx.listener(|this, _, _, cx| {
                                let next = if this.form.get("backspace") == "controlH" {
                                    "delete"
                                } else {
                                    "controlH"
                                };
                                this.form.set("backspace", next);
                                cx.notify();
                            })),
                        ),
                );
            if matches!(kind, SessionKind::Local | SessionKind::Ssh) {
                terminal_row = terminal_row
                    .child(self.dialog_field("locale", "Locale (LANG)", false, true, theme, cx));
            }
            body = body.child(terminal_row);
        }
        let mut behavior = div()
            .flex()
            .flex_row()
            .gap_3()
            .child(self.dialog_checkbox("confirm_close", "Confirm before closing", theme, cx));
        if !is_file_session {
            behavior = behavior
                .child(self.dialog_checkbox("record", "Record session output", theme, cx));
        }
        body = body.child(behavior);
        if !is_file_session && self.form.bool("record") {
            body = body.child(self.dialog_field(
                "record_dir",
                "Recording folder (empty = default)",
                false,
                true,
                theme,
                cx,
            ));
        }
        if let Some(error) = error {
            body = body.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(rgb(theme.bg_field))
                    .border_1()
                    .border_color(rgb(theme.red))
                    .text_color(rgb(theme.red))
                    .text_size(px(11.0))
                    .child(error),
            );
        }
        let mut buttons = div()
            .flex()
            .flex_row()
            .gap_2()
            .child(
                ui_button(self.tr("Cancel"), theme).clickable(cx.listener(|this, _, _, cx| {
                    this.cancel_dialog(cx);
                })),
            );
        if state.save_tab_id.is_some() {
            buttons = buttons.child(
                accent_button(self.tr("Save"), theme).clickable(cx.listener(
                    |this, _, _, cx| this.session_dialog_save(false, cx),
                )),
            );
        } else {
            buttons = buttons
                .child(
                    ui_button(self.tr("Save"), theme).clickable(cx.listener(
                        |this, _, _, cx| this.session_dialog_save(false, cx),
                    )),
                )
                .child(
                    accent_button(self.tr("Connect"), theme).clickable(cx.listener(
                        |this, _, _, cx| this.session_dialog_save(true, cx),
                    )),
                );
        }
        let title = if state.save_tab_id.is_some() {
            "Save Session"
        } else if state.editing_id.is_some() {
            "Edit Session"
        } else {
            "New Session"
        };
        self.dialog_panel(
            title,
            620.0,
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
            body = body.child(self.dialog_field(
                &key,
                &field.prompt,
                !field.echo,
                false,
                theme,
                cx,
            ));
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
                accent_button(self.tr("Continue"), theme).clickable(cx.listener(
                    |this, _, window, cx| this.confirm_dialog(window, cx),
                )),
            )
            .into_any_element();
        self.dialog_panel(self.tr("Authentication"), 460.0, theme, body.into_any_element(), buttons)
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
            (true, true, _) => "Connected sessions will be disconnected and their terminal output discarded; connection attempts will be cancelled.",
            (true, false, true) => "The connection attempt will be cancelled.",
            (true, false, false) => "The connection attempts will be cancelled.",
            (false, _, true) => "The session will be disconnected and its terminal output discarded.",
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
            .child(
                accent_button(confirm, theme).clickable(cx.listener(
                    move |this, _, window, cx| {
                        action(this, window, cx);
                    },
                )),
            )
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
        let id = session_id.to_string();
        let payload = text.to_string();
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
                        this.dialog = None;
                        this.paste_text(id.clone(), payload.clone(), true, cx);
                    },
                )),
            )
            .into_any_element();
        self.dialog_panel(self.tr("Paste warning"), 500.0, theme, body.into_any_element(), buttons)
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

    fn render_group_name_dialog(&self, title: &str, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let body = self
            .dialog_field("name", "Group name", false, true, theme, cx);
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
                accent_button(self.tr("Save"), theme).clickable(cx.listener(|this, _, window, cx| {
                    this.confirm_dialog(window, cx);
                })),
            )
            .into_any_element();
        self.dialog_panel(title, 400.0, theme, body, buttons)
    }

}
