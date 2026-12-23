//! Settings, shortcut editor, about/message boxes and the SSH config import
//! chooser.

use gpui::prelude::*;
use gpui::{AnyElement, Context, div, px, rgb};

use crate::dialogs::next_theme;
use crate::shortcuts::COMMANDS;
use crate::state::{Dialog, DisplaySettingsDraft, EdgeTermApp, FocusKind};
use crate::theme::Theme;
use crate::ui::{ClickExt, accent_button, muted, small_button, ui_button};

impl EdgeTermApp {
    fn settings_toggle(
        &self,
        key: &str,
        label: &str,
        value: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key_owned = key.to_string();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .py(px(2.0))
            .cursor_pointer()
            .clickable(cx.listener(move |this, _, _, cx| {
                this.toggle_setting(&key_owned, cx);
            }))
            .child(
                div()
                    .size(px(15.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(theme.border_strong))
                    .bg(rgb(if value { theme.accent } else { theme.bg_field }))
                    .text_color(rgb(theme.accent_contrast))
                    .text_size(px(11.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(if value { "✓" } else { "" }),
            )
            .child(
                div()
                    .text_color(rgb(theme.fg))
                    .text_size(px(12.0))
                    .child(label.to_string()),
            )
            .into_any_element()
    }

    fn settings_stepper(
        &self,
        label: &str,
        value: String,
        theme: Theme,
        cx: &mut Context<Self>,
        down: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        up: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .py(px(2.0))
            .child(
                div()
                    .w(px(160.0))
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(11.0))
                    .child(label.to_string()),
            )
            .child(
                small_button("−", theme).clickable(cx.listener(move |this, _, _, cx| {
                    down(this, cx);
                })),
            )
            .child(
                div()
                    .min_w(px(90.0))
                    .text_color(rgb(theme.fg))
                    .text_size(px(11.0))
                    .child(value),
            )
            .child(
                small_button("＋", theme).clickable(cx.listener(move |this, _, _, cx| {
                    up(this, cx);
                })),
            )
            .into_any_element()
    }

    pub fn render_settings_dialog(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut body = div().flex().flex_col().gap_2().text_size(px(12.0));
        // Appearance.
        body = body.child(muted("APPEARANCE", theme));
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(160.0))
                        .text_color(rgb(theme.fg_dim))
                        .text_size(px(11.0))
                        .child("Theme"),
                )
                .child(
                    small_button(self.settings.theme.label(), theme)
                        .clickable(cx.listener(|this, _, _, cx| this.cycle_theme(cx))),
                )
                .child(muted(
                    format!("next: {}", next_theme(self.settings.theme).label()),
                    theme,
                )),
        );
        body = body.child(self.settings_stepper(
            "Font size",
            format!("{:.1} px", self.settings.font_size),
            theme,
            cx,
            |this, cx| this.adjust_font_size(-1.0, cx),
            |this, cx| this.adjust_font_size(1.0, cx),
        ));
        body = body.child(self.settings_stepper(
            "Line height",
            format!("{:.2}×", self.settings.line_height),
            theme,
            cx,
            |this, cx| this.adjust_line_height(-0.05, cx),
            |this, cx| this.adjust_line_height(0.05, cx),
        ));
        body = body.child(self.settings_stepper(
            "Scrollback",
            format!("{} lines", self.settings.terminal_scrollback),
            theme,
            cx,
            |this, cx| this.adjust_scrollback(-5_000, cx),
            |this, cx| this.adjust_scrollback(5_000, cx),
        ));
        let mut language_row = div()
            .flex()
            .flex_row()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .w(px(160.0))
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(11.0))
                    .child(self.tr("UI Language")),
            );
        for language in crate::i18n::available_languages() {
            let selected = self.settings.ui_language == language.code;
            let button = if selected {
                accent_button(language.label, theme)
            } else {
                small_button(language.label, theme)
            };
            let code = language.code;
            language_row =
                language_row.child(button.clickable(cx.listener(move |this, _, _, cx| {
                    this.set_language(code, cx);
                })));
        }
        body = body.child(language_row);
        let i18n_dir =
            crate::i18n::config_dir(self.settings.i18n_dir.as_deref().map(std::path::Path::new));
        body =
            body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(160.0))
                            .text_color(rgb(theme.fg_dim))
                            .text_size(px(11.0))
                            .child(self.tr("i18n Directory")),
                    )
                    .child(
                        div()
                            .min_w(px(0.0))
                            .flex_grow(1.0)
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(rgb(theme.fg_faint))
                            .child(i18n_dir.display().to_string()),
                    )
                    .child(small_button(self.tr("Reload Languages"), theme).clickable(
                        cx.listener(|this, _, _, cx| {
                            this.reload_i18n(cx);
                        }),
                    )),
            );

        // Terminal behaviour.
        body = body.child(muted("TERMINAL", theme));
        let mut toggles = div().flex().flex_row().flex_wrap().gap_4();
        for (key, label, value) in [
            (
                "cursor_blink",
                "Blinking cursor",
                self.settings.cursor_blink,
            ),
            (
                "copy_on_select",
                "Copy on select",
                self.settings.copy_on_select,
            ),
            (
                "paste_warning",
                "Warn before pasting",
                self.settings.paste_warning,
            ),
            (
                "suggestions_enabled",
                "Command suggestions",
                self.settings.suggestions_enabled,
            ),
            (
                "semantic_highlight",
                "Semantic highlighting",
                self.settings.semantic_highlight,
            ),
            (
                "show_line_numbers",
                "Line-number gutter",
                self.settings.show_line_numbers,
            ),
            (
                "show_timestamps",
                "Timestamp gutter",
                self.settings.show_timestamps,
            ),
            (
                "default_record",
                "Record sessions",
                self.settings.default_record,
            ),
        ] {
            toggles = toggles.child(self.settings_toggle(key, label, value, theme, cx));
        }
        body = body.child(toggles);
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(160.0))
                        .text_color(rgb(theme.fg_dim))
                        .text_size(px(11.0))
                        .child("Right click"),
                )
                .child(
                    small_button(
                        if self.settings.right_click == "menu" {
                            "Show menu"
                        } else {
                            "Copy / paste"
                        },
                        theme,
                    )
                    .clickable(cx.listener(|this, _, _, cx| this.cycle_right_click(cx))),
                ),
        );
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(160.0))
                        .text_color(rgb(theme.fg_dim))
                        .text_size(px(11.0))
                        .child("Backspace sends"),
                )
                .child(
                    small_button(
                        if self.settings.default_backspace == "controlH" {
                            "Ctrl+H (0x08)"
                        } else {
                            "DEL (0x7F)"
                        },
                        theme,
                    )
                    .clickable(cx.listener(|this, _, _, cx| this.cycle_default_backspace(cx))),
                ),
        );
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(160.0))
                        .text_color(rgb(theme.fg_dim))
                        .text_size(px(11.0))
                        .child("Default encoding"),
                )
                .child(
                    small_button(
                        self.settings
                            .default_encoding
                            .clone()
                            .unwrap_or_else(|| "Auto (UTF-8)".into()),
                        theme,
                    )
                    .clickable(cx.listener(|this, _, _, cx| this.cycle_default_encoding(cx))),
                ),
        );
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(160.0))
                        .text_color(rgb(theme.fg_dim))
                        .text_size(px(11.0))
                        .child("Default locale"),
                )
                .child(
                    small_button(
                        self.settings
                            .default_locale
                            .clone()
                            .unwrap_or_else(|| "Auto".into()),
                        theme,
                    )
                    .clickable(cx.listener(|this, _, _, cx| this.cycle_default_locale(cx))),
                ),
        );

        // Layout and closing.
        body = body.child(muted("LAYOUT", theme));
        let mut panels = div().flex().flex_row().flex_wrap().gap_4();
        for (key, label, value) in [
            (
                "show_session_panel",
                "Session panel",
                self.settings.show_session_panel,
            ),
            (
                "show_filer_panel",
                "Filer panel",
                self.settings.show_filer_panel,
            ),
            (
                "show_sender_panel",
                "Sender panel",
                self.settings.show_sender_panel,
            ),
            (
                "confirm_close",
                "Confirm on close",
                self.settings.confirm_close,
            ),
            (
                "quit_confirm",
                "Confirm on quit",
                self.settings.quit_confirm,
            ),
        ] {
            panels = panels.child(self.settings_toggle(key, label, value, theme, cx));
        }
        body = body.child(panels);
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(muted("Command history", theme))
                .child(
                    small_button("Clear...", theme)
                        .clickable(cx.listener(|this, _, _, cx| this.request_clear_history(cx))),
                ),
        );

        let buttons = div()
            .flex()
            .flex_row()
            .gap_2()
            .child(
                ui_button(self.tr("Restore Defaults"), theme)
                    .clickable(cx.listener(|this, _, _, cx| this.request_reset_settings(cx))),
            )
            .child(div().flex_grow(1.0))
            .child(
                accent_button(self.tr("Close"), theme).clickable(cx.listener(
                    |this, _, window, cx| {
                        this.confirm_dialog(window, cx);
                    },
                )),
            )
            .into_any_element();
        self.dialog_panel("Settings", 640.0, theme, body.into_any_element(), buttons)
    }

    fn font_family_row(
        &self,
        panel: bool,
        draft: &DisplaySettingsDraft,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = if panel {
            draft.panel_font_family.clone()
        } else {
            draft.buffer_font_family.clone()
        };
        let mut choices = div().flex().flex_row().flex_wrap().gap_1().items_center();
        let mut default_btn = small_button(self.tr("Default"), theme);
        if current.is_empty() {
            default_btn = default_btn
                .bg(rgb(theme.accent))
                .text_color(rgb(theme.accent_contrast));
        }
        choices = choices.child(default_btn.clickable(cx.listener(move |this, _, _, cx| {
            this.set_display_font_family(panel, String::new(), cx);
        })));
        let mut shown: Vec<String> = Vec::new();
        if !current.is_empty() {
            shown.push(current.clone());
        }
        for font in &draft.system_fonts {
            if shown.len() >= 10 {
                break;
            }
            if !shown.contains(font) {
                shown.push(font.clone());
            }
        }
        for font in shown {
            let selected = current == font;
            let mut btn = small_button(font.clone(), theme);
            if selected {
                btn = btn
                    .bg(rgb(theme.accent))
                    .text_color(rgb(theme.accent_contrast));
            }
            let family = font.clone();
            choices = choices.child(btn.clickable(cx.listener(move |this, _, _, cx| {
                this.set_display_font_family(panel, family.clone(), cx);
            })));
        }
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap_2()
            .py(px(2.0))
            .child(
                div()
                    .w(px(160.0))
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(11.0))
                    .child(if panel {
                        self.tr("Panel font")
                    } else {
                        self.tr("Buffer font")
                    }),
            )
            .child(choices)
            .into_any_element()
    }

    pub fn render_display_settings_dialog(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(draft) = self.display_draft.as_ref() else {
            return div().into_any_element();
        };
        let mut body = div().flex().flex_col().gap_2().text_size(px(12.0));
        body = body.child(muted(self.tr("PANEL"), theme));
        body = body.child(self.settings_stepper(
            self.tr("Panel font size"),
            format!("{:.0} px", draft.panel_font_size),
            theme,
            cx,
            |this, cx| this.adjust_display_panel_font(-1.0, cx),
            |this, cx| this.adjust_display_panel_font(1.0, cx),
        ));
        body = body.child(self.font_family_row(true, draft, theme, cx));

        body = body.child(muted(self.tr("TERMINAL"), theme));
        body = body.child(self.settings_stepper(
            self.tr("Buffer font size"),
            format!("{:.0} px", draft.buffer_font_size),
            theme,
            cx,
            |this, cx| this.adjust_display_buffer_font(-1.0, cx),
            |this, cx| this.adjust_display_buffer_font(1.0, cx),
        ));
        body = body.child(self.font_family_row(false, draft, theme, cx));
        body = body.child(self.settings_stepper(
            self.tr("Scrollback"),
            format!("{} lines", draft.terminal_scrollback),
            theme,
            cx,
            |this, cx| this.adjust_display_scrollback(-5_000, cx),
            |this, cx| this.adjust_display_scrollback(5_000, cx),
        ));
        let cursor_label = match draft.cursor_style.as_str() {
            "underline" => self.tr("Underline"),
            "bar" => self.tr("Bar"),
            _ => self.tr("Block"),
        };
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(160.0))
                        .text_color(rgb(theme.fg_dim))
                        .text_size(px(11.0))
                        .child(self.tr("Cursor")),
                )
                .child(
                    small_button(cursor_label, theme).clickable(
                        cx.listener(|this, _, _, cx| this.cycle_display_cursor_style(cx)),
                    ),
                )
                .child(
                    small_button(
                        if draft.cursor_blink {
                            self.tr("Blinking")
                        } else {
                            self.tr("Steady")
                        },
                        theme,
                    )
                    .clickable(cx.listener(|this, _, _, cx| this.toggle_display_cursor_blink(cx))),
                ),
        );

        body = body.child(muted(self.tr("BACKGROUND"), theme));
        let image_label = if draft.background_image.is_empty() {
            self.tr("None").to_string()
        } else {
            draft.background_image.clone()
        };
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(160.0))
                        .text_color(rgb(theme.fg_dim))
                        .text_size(px(11.0))
                        .child(self.tr("Background image")),
                )
                .child(
                    div()
                        .text_color(rgb(theme.fg))
                        .text_size(px(11.0))
                        .child(image_label),
                )
                .child(
                    small_button(self.tr("Choose Image…"), theme)
                        .clickable(cx.listener(|this, _, _, cx| this.pick_display_background(cx))),
                )
                .when(!draft.background_image.is_empty(), |row| {
                    row.child(small_button(self.tr("Remove"), theme).clickable(
                        cx.listener(|this, _, _, cx| this.remove_display_background(cx)),
                    ))
                }),
        );
        body = body.child(self.settings_stepper(
            self.tr("Image visibility"),
            format!("{}%", draft.background_opacity),
            theme,
            cx,
            |this, cx| this.adjust_display_opacity(-5, cx),
            |this, cx| this.adjust_display_opacity(5, cx),
        ));
        let fit_label = match draft.background_fit.as_str() {
            "contain" => self.tr("Contain"),
            "repeat" => self.tr("Repeat"),
            _ => self.tr("Cover"),
        };
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(160.0))
                        .text_color(rgb(theme.fg_dim))
                        .text_size(px(11.0))
                        .child(self.tr("Image fit")),
                )
                .child(small_button(fit_label, theme).clickable(
                    cx.listener(|this, _, _, cx| this.cycle_display_background_fit(cx)),
                )),
        );

        body = body.child(muted(self.tr("COMPATIBILITY"), theme));
        let compat = draft.compatibility_mode;
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .py(px(2.0))
                .cursor_pointer()
                .clickable(cx.listener(|this, _, _, cx| this.toggle_display_compatibility(cx)))
                .child(
                    div()
                        .size(px(15.0))
                        .rounded_sm()
                        .border_1()
                        .border_color(rgb(theme.border_strong))
                        .bg(rgb(if compat { theme.accent } else { theme.bg_field }))
                        .text_color(rgb(theme.accent_contrast))
                        .text_size(px(11.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(if compat { "✓" } else { "" }),
                )
                .child(
                    div()
                        .text_color(rgb(theme.fg))
                        .text_size(px(12.0))
                        .child(self.tr("Startup compatibility mode")),
                ),
        );
        body = body.child(muted(
            self.tr("Ignores the background image and turns off visual effects on startup."),
            theme,
        ));
        if let Some(error) = &draft.error {
            body = body.child(
                div()
                    .text_color(rgb(theme.red))
                    .text_size(px(11.0))
                    .child(error.clone()),
            );
        }

        let buttons = div()
            .flex()
            .flex_row()
            .gap_2()
            .child(
                ui_button(self.tr("Restore Defaults"), theme)
                    .clickable(cx.listener(|this, _, _, cx| this.reset_display_settings(cx))),
            )
            .child(div().flex_grow(1.0))
            .child(
                ui_button(self.tr("Cancel"), theme)
                    .clickable(cx.listener(|this, _, _, cx| this.cancel_display_settings(cx))),
            )
            .child(
                accent_button(self.tr("Apply"), theme)
                    .clickable(cx.listener(|this, _, _, cx| this.apply_display_settings(cx))),
            )
            .into_any_element();
        self.dialog_panel(
            self.tr("Display Settings"),
            640.0,
            theme,
            body.into_any_element(),
            buttons,
        )
    }

    pub fn render_update_dialog(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        use crate::updater::{RELEASES_URL, UpdateState};
        let mut body = div().flex().flex_col().gap_2().text_size(px(12.0));
        let mut release_url: Option<String> = None;
        match &self.update_state {
            UpdateState::Idle | UpdateState::Checking => {
                body = body.child(muted(self.tr("Checking for updates…"), theme));
            }
            UpdateState::UpToDate { current } => {
                body = body.child(
                    div()
                        .text_color(rgb(theme.fg))
                        .child(format!("EdgeTerm {current} is up to date.")),
                );
            }
            UpdateState::Available { current, release } => {
                release_url = Some(release.url.clone());
                body = body.child(div().text_color(rgb(theme.fg)).child(format!(
                    "Version {} is available — you have {current}.",
                    release.version
                )));
                if !release.body.trim().is_empty() {
                    let notes: Vec<&str> = release.body.lines().take(12).collect();
                    body = body.child(
                        div()
                            .text_color(rgb(theme.fg_dim))
                            .text_size(px(11.0))
                            .child(notes.join("\n")),
                    );
                }
                body = body.child(muted(
                    "Download the new version from the releases page.",
                    theme,
                ));
            }
            UpdateState::Error { message } => {
                release_url = Some(RELEASES_URL.to_string());
                body = body.child(
                    div()
                        .text_color(rgb(theme.red))
                        .text_size(px(12.0))
                        .child(message.clone()),
                );
            }
        }
        let buttons = div()
            .flex()
            .flex_row()
            .gap_2()
            .child(div().flex_grow(1.0))
            .when_some(release_url, |row, url| {
                row.child(
                    ui_button(self.tr("Open Releases"), theme).clickable(cx.listener(
                        move |this, _, _, cx| {
                            this.open_release_page(&url, cx);
                        },
                    )),
                )
            })
            .child(
                accent_button(self.tr("Close"), theme).clickable(cx.listener(|this, _, _, cx| {
                    this.dialog = None;
                    this.focus_kind = FocusKind::Terminal;
                    cx.notify();
                })),
            )
            .into_any_element();
        self.dialog_panel(
            self.tr("Check for Updates"),
            520.0,
            theme,
            body.into_any_element(),
            buttons,
        )
    }

    pub fn render_shortcuts_dialog(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(Dialog::Shortcuts { recording, message }) = self.dialog.as_ref() else {
            return div().into_any_element();
        };
        let recording = recording.clone();
        let message = message.clone();
        let table = self
            .shortcuts_draft
            .as_ref()
            .unwrap_or(&self.settings.shortcuts);
        let mut body = div().flex().flex_col().gap_1().text_size(px(12.0));
        body = body.child(muted(
            "Click a binding, then press the new key combination. Escape cancels recording.",
            theme,
        ));
        for command in COMMANDS {
            let id = command.id.to_string();
            let is_recording = recording.as_deref() == Some(command.id);
            let label = table.label(command.id);
            let clear_id = command.id.to_string();
            let binding = if is_recording {
                "Press keys…".to_string()
            } else if label.is_empty() {
                "Unassigned".to_string()
            } else {
                label
            };
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .py(px(2.0))
                    .border_b_1()
                    .border_color(rgb(theme.border))
                    .child(
                        div()
                            .w(px(170.0))
                            .text_color(rgb(theme.fg))
                            .child(command.label),
                    )
                    .child(
                        div()
                            .flex_grow(1.0)
                            .text_color(rgb(theme.fg_faint))
                            .text_size(px(10.0))
                            .child(command.hint),
                    )
                    .child(
                        div()
                            .min_w(px(120.0))
                            .px_2()
                            .py(px(2.0))
                            .rounded_sm()
                            .bg(rgb(if is_recording {
                                theme.accent
                            } else {
                                theme.bg_field
                            }))
                            .text_color(rgb(if is_recording {
                                theme.accent_contrast
                            } else {
                                theme.fg
                            }))
                            .text_size(px(11.0))
                            .cursor_pointer()
                            .clickable(cx.listener(move |this, _, _, cx| {
                                this.start_shortcut_recording(&id, cx);
                            }))
                            .child(binding),
                    )
                    .child(small_button("Clear", theme).clickable(cx.listener(
                        move |this, _, _, cx| {
                            this.clear_shortcut(&clear_id, cx);
                        },
                    ))),
            );
        }
        if let Some(message) = message {
            body = body.child(
                div()
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(11.0))
                    .child(message),
            );
        }
        let buttons = div()
            .flex()
            .flex_row()
            .gap_2()
            .child(
                ui_button(self.tr("Restore Defaults"), theme)
                    .clickable(cx.listener(|this, _, _, cx| this.reset_shortcuts(cx))),
            )
            .child(div().flex_grow(1.0))
            .child(
                ui_button(self.tr("Cancel"), theme).clickable(cx.listener(|this, _, _, cx| {
                    this.cancel_dialog(cx);
                })),
            )
            .child(
                accent_button(self.tr("Save"), theme)
                    .clickable(cx.listener(|this, _, window, cx| this.confirm_dialog(window, cx))),
            )
            .into_any_element();
        self.dialog_panel("Shortcuts", 700.0, theme, body.into_any_element(), buttons)
    }

    pub fn render_about_dialog(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let body = div()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(12.0))
            .child(
                div()
                    .text_color(rgb(theme.accent))
                    .text_size(px(20.0))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("EdgeTerm"),
            )
            .child(muted(
                format!("Version {}", env!("CARGO_PKG_VERSION")),
                theme,
            ))
            .child(
                div()
                    .text_color(rgb(theme.fg))
                    .child("A fast terminal, SSH, SFTP/FTP, Telnet and serial client."),
            )
            .child(div().text_color(rgb(theme.fg_dim)).child(
                "Pure Rust rewrite on GPUI — sessions, file browser, sender, themes and shortcuts.",
            ))
            .child(muted(
                "Original EdgeTerm: Tauri + React. This build shares the same core service.",
                theme,
            ))
            .into_any_element();
        let buttons = div()
            .flex()
            .flex_row()
            .gap_2()
            .child(accent_button(self.tr("OK"), theme).clickable(cx.listener(
                |this, _, window, cx| {
                    this.confirm_dialog(window, cx);
                },
            )))
            .into_any_element();
        self.dialog_panel("About EdgeTerm", 480.0, theme, body, buttons)
    }

    pub fn render_message_dialog(
        &self,
        title: &str,
        body: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let body = div()
            .text_color(rgb(theme.fg))
            .text_size(px(12.0))
            .child(body.to_string())
            .into_any_element();
        let buttons = div()
            .flex()
            .flex_row()
            .gap_2()
            .child(accent_button(self.tr("OK"), theme).clickable(cx.listener(
                |this, _, window, cx| {
                    this.confirm_dialog(window, cx);
                },
            )))
            .into_any_element();
        self.dialog_panel(title, 480.0, theme, body, buttons)
    }

    fn toggle_ssh_alias(&mut self, alias: &str, cx: &mut Context<Self>) {
        if let Some(Dialog::SshConfig { selected, .. }) = self.dialog.as_mut() {
            if !selected.remove(alias) {
                selected.insert(alias.to_string());
            }
        }
        cx.notify();
    }

    pub fn render_ssh_config_dialog(
        &self,
        preview: &edgeterm_core::ssh_config::SshConfigPreview,
        selected: &std::collections::BTreeSet<String>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div().flex().flex_col().gap_1().text_size(px(12.0));
        body = body.child(muted(format!("File: {}", preview.path), theme));
        body = body.child(muted(
            format!(
                "{} host(s) found — untick any you do not want.",
                preview.entries.len()
            ),
            theme,
        ));
        for entry in &preview.entries {
            let alias = entry.alias.clone();
            let checked = selected.contains(&entry.alias);
            let existing = entry.existing_name.clone();
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(rgb(if checked {
                        theme.bg_active
                    } else {
                        theme.bg_field
                    }))
                    .cursor_pointer()
                    .clickable(cx.listener(move |this, _, _, cx| {
                        this.toggle_ssh_alias(&alias, cx);
                    }))
                    .child(
                        div()
                            .size(px(14.0))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(theme.border_strong))
                            .bg(rgb(if checked {
                                theme.accent
                            } else {
                                theme.bg_panel
                            }))
                            .text_color(rgb(theme.accent_contrast))
                            .text_size(px(10.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if checked { "✓" } else { "" }),
                    )
                    .child(
                        div()
                            .w(px(130.0))
                            .text_color(rgb(theme.fg))
                            .child(entry.alias.clone()),
                    )
                    .child(
                        div()
                            .flex_grow(1.0)
                            .text_color(rgb(theme.fg_dim))
                            .text_size(px(11.0))
                            .truncate()
                            .child(format!(
                                "{}@{}:{} · {}{}",
                                entry.username,
                                entry.host,
                                entry.port,
                                match entry.auth {
                                    edgeterm_core::model::AuthKind::Password => "password",
                                    edgeterm_core::model::AuthKind::PublicKey => "key",
                                    edgeterm_core::model::AuthKind::Agent => "agent",
                                },
                                existing
                                    .map(|name| format!(" · updates {name}"))
                                    .unwrap_or_default()
                            )),
                    ),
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
                accent_button(self.tr("Import"), theme)
                    .clickable(cx.listener(|this, _, window, cx| this.confirm_dialog(window, cx))),
            )
            .into_any_element();
        self.dialog_panel(
            "Import SSH Config",
            720.0,
            theme,
            body.into_any_element(),
            buttons,
        )
    }

    pub fn settings_dialog_open(&self) -> bool {
        matches!(self.dialog, Some(Dialog::Settings))
    }

    pub fn shortcut_dialog_recording(&self) -> Option<String> {
        match &self.dialog {
            Some(Dialog::Shortcuts { recording, .. }) => recording.clone(),
            _ => None,
        }
    }

    pub fn settings_focus_dialog(&mut self, cx: &mut Context<Self>) {
        self.focus_kind = FocusKind::Dialog;
        cx.notify();
    }
}
