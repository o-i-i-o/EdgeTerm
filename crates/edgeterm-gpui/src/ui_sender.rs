//! Sender panel rendering: the editor, target/ending controls and the saved
//! command tag library.

use gpui::prelude::*;
use gpui::{div, px, rgb, AnyElement, Context, MouseButton, MouseDownEvent};

use edgeterm_core::model::SavedCommand;

use crate::state::{
    line_ending_label, sender_color_hex, EdgeTermApp, FocusKind, SENDER_COLOR_NAMES,
};
use crate::theme::Theme;
use crate::ui::{muted, small_button, ClickExt};

impl EdgeTermApp {
    fn render_text_field(
        &self,
        value: &str,
        cursor: usize,
        focused: bool,
        theme: Theme,
        placeholder: &str,
        height: f32,
        multiline: bool,
    ) -> gpui::Div {
        let mut field = div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .px_2()
            .py_1()
            .h(px(height))
            .overflow_hidden()
            .rounded_sm()
            .bg(rgb(theme.bg_field))
            .border_1()
            .border_color(rgb(if focused { theme.accent } else { theme.border }))
            .text_color(rgb(theme.fg))
            .text_size(px(12.0))
            .whitespace_nowrap();
        if value.is_empty() {
            field = field.child(
                div()
                    .text_color(rgb(theme.fg_faint))
                    .child(placeholder.to_string()),
            );
            if focused {
                field = field.child(
                    div()
                        .absolute()
                        .left(px(8.0))
                        .top(px(4.0))
                        .w(px(1.0))
                        .h(px(14.0))
                        .bg(rgb(theme.accent)),
                );
            }
            return field;
        }
        let chars: Vec<char> = value.chars().collect();
        let cursor = cursor.min(chars.len());
        let mut offset = 0;
        let segments: Vec<String> = if multiline {
            let mut lines = Vec::new();
            let mut current = String::new();
            for ch in &chars {
                if *ch == '\n' {
                    lines.push(current.clone());
                    current.clear();
                } else {
                    current.push(*ch);
                }
            }
            lines.push(current);
            lines
        } else {
            vec![value.to_string()]
        };
        let mut cursor_line = 0;
        let mut cursor_col = 0;
        {
            let mut seen = 0;
            for (index, line) in segments.iter().enumerate() {
                let len = line.chars().count();
                if cursor <= seen + len {
                    cursor_line = index;
                    cursor_col = cursor - seen;
                    break;
                }
                seen += len + 1;
            }
        }
        for (index, line) in segments.iter().enumerate() {
            let mut row = div().flex().flex_row().h(px(16.0)).flex_shrink_0();
            if focused && index == cursor_line {
                let chars: Vec<char> = line.chars().collect();
                let col = cursor_col.min(chars.len());
                let before: String = chars[..col].iter().collect();
                let after: String = chars[col..].iter().collect();
                row = row
                    .child(div().child(before))
                    .child(
                        div()
                            .w(px(1.0))
                            .h(px(14.0))
                            .bg(rgb(theme.accent)),
                    )
                    .child(div().child(after));
            } else {
                row = row.child(div().child(line.clone()));
            }
            field = field.child(row);
            offset += 1;
        }
        let _ = offset;
        field
    }

    fn render_sender_tag(&self, command: &SavedCommand, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let id = command.id.clone();
        let send_id = command.id.clone();
        let edit_id = command.id.clone();
        let delete_id = command.id.clone();
        let menu_id = command.id.clone();
        let tint = command
            .color
            .as_deref()
            .map(|name| sender_color_hex(&theme, name))
            .unwrap_or(theme.bg_field);
        let fg = if command.color.is_some() {
            theme.accent_contrast
        } else {
            theme.fg
        };
        let editing = self.sender.editing_id.as_deref() == Some(command.id.as_str());
        div()
            .id(format!("sender-tag-{id}"))
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_1()
            .py(px(1.0))
            .rounded_sm()
            .bg(rgb(if editing { theme.bg_active } else { theme.bg_panel }))
            .border_1()
            .border_color(rgb(theme.border))
            .text_size(px(11.0))
            .text_color(rgb(fg))
            .cursor_pointer()
            .hover(move |style| style.bg(rgb(theme.bg_hover)))
            .clickable(cx.listener(move |this, _, _, cx| {
                this.send_saved_command(&send_id, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.sender_context_menu(
                        &menu_id,
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        cx,
                    );
                }),
            )
            .child(
                div()
                    .px_1()
                    .rounded_sm()
                    .bg(rgb(tint))
                    .text_color(rgb(if command.color.is_some() {
                        theme.accent_contrast
                    } else {
                        theme.fg_dim
                    }))
                    .child(command.name.clone()),
            )
            .child(
                div()
                    .text_color(rgb(theme.fg_faint))
                    .text_size(px(9.0))
                    .child(line_ending_label(command.ending)),
            )
            .child(
                small_button("✎", theme).clickable(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.edit_saved_command(&edit_id, cx);
                })),
            )
            .child(
                small_button("×", theme).clickable(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.delete_saved_command(&delete_id, cx);
                })),
            )
            .into_any_element()
    }

    fn render_sender_header(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let can_compact = self.sender_can_compact();
        let compact = self.sender_compact();
        let mut header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_2()
            .h(px(22.0))
            .flex_shrink_0()
            .border_b_1()
            .border_color(rgb(theme.border))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.begin_panel_drag(
                        crate::panel_dock::PanelName::Sender,
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        cx,
                    );
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.panel_header_context_menu(
                        crate::panel_dock::PanelName::Sender,
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        cx,
                    );
                }),
            )
            .child(
                div()
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(self.tr("Sender")),
            )
            .child(muted(
                format!(
                    "{} connected",
                    self.sessions
                        .values()
                        .filter(|s| s.state == crate::state::ConnState::Connected)
                        .count()
                ),
                theme,
            ))
            .child(div().flex_grow(1.0));
        if can_compact {
            header = header.child(
                small_button(if compact { "▴" } else { "▾" }, theme).clickable(
                    cx.listener(|this, _, _, cx| this.toggle_sender_compact(cx)),
                ),
            );
        }
        header
    }

    fn render_sender_compact(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let commands: Vec<SavedCommand> = self.visible_sender_commands();
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .size_full()
            .bg(rgb(theme.bg_panel))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.begin_panel_drag(
                        crate::panel_dock::PanelName::Sender,
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        cx,
                    );
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.panel_header_context_menu(
                        crate::panel_dock::PanelName::Sender,
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        cx,
                    );
                }),
            )
            .child(
                div()
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(self.tr("Sender")),
            );
        for command in commands.iter().take(12) {
            let id = command.id.clone();
            row = row.child(
                div()
                    .px_1()
                    .rounded_sm()
                    .bg(rgb(theme.bg_field))
                    .border_1()
                    .border_color(rgb(theme.border))
                    .text_size(px(10.0))
                    .text_color(rgb(theme.fg))
                    .cursor_pointer()
                    .clickable(cx.listener(move |this, _, _, cx| {
                        this.send_saved_command(&id, cx);
                    }))
                    .child(command.name.clone()),
            );
        }
        row = row
            .child(div().flex_grow(1.0))
            .child(
                small_button("▴", theme).clickable(cx.listener(|this, _, _, cx| {
                    this.toggle_sender_compact(cx);
                })),
            );
        row.into_any_element()
    }

    pub fn render_sender_panel(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        if self.sender_compact() {
            return self.render_sender_compact(theme, cx);
        }
        let focus = self.focus_kind.clone();
        let input_focused = focus == FocusKind::SenderInput;
        let name_focused = focus == FocusKind::SenderName;
        let search_focused = focus == FocusKind::SenderSearch;
        let ending = line_ending_label(self.sender.ending);
        let scope = self.sender_scope_label();
        let commands: Vec<SavedCommand> = self.visible_sender_commands();
        let pages = self.sender_page_count();
        let page = self.sender.page + 1;
        let target_label = self.sender_target_label();
        let mut tags = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap_1()
            .content_start();
        for command in &commands {
            tags = tags.child(self.render_sender_tag(command, theme, cx));
        }
        if commands.is_empty() {
            tags = tags.child(
                div()
                    .text_color(rgb(theme.fg_faint))
                    .text_size(px(11.0))
                    .child("No saved commands in this scope"),
            );
        }
        let mut tag_col = div()
            .flex_grow(1.0)
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_grow(1.0)
                            .text_color(rgb(theme.fg_dim))
                            .text_size(px(10.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("SAVED COMMANDS"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .w(px(110.0))
                                    .child(self.render_text_field(
                                        &self.sender.search.value,
                                        self.sender.search.cursor,
                                        search_focused,
                                        theme,
                                        "Search",
                                        20.0,
                                        false,
                                    )),
                            )
                            .child(
                                small_button("◀", theme).clickable(cx.listener(
                                    |this, _, _, cx| this.sender_prev_page(cx),
                                )),
                            )
                            .child(
                                div()
                                    .text_color(rgb(theme.fg_faint))
                                    .text_size(px(10.0))
                                    .child(format!("{page}/{pages}")),
                            )
                            .child(
                                small_button("▶", theme).clickable(cx.listener(
                                    |this, _, _, cx| this.sender_next_page(cx),
                                )),
                            ),
                    ),
            )
            .child(
                div()
                    .id("sender-tags")
                    .flex_grow(1.0)
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .child(tags),
            );
        if self.sender.schedule.is_some() {
            let stop = small_button("Stop", theme);
            tag_col = tag_col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(muted(
                        self.schedule_status().unwrap_or_default(),
                        theme,
                    ))
                    .child(stop.clickable(cx.listener(|this, _, _, cx| {
                        this.stop_sender(cx);
                    }))),
            );
        }
        let mut editor = div()
            .w(px(430.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_1()
            .pr_2()
            .border_r_1()
            .border_color(rgb(theme.border))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .w(px(150.0))
                            .child(self.render_text_field(
                                &self.sender.name.value,
                                self.sender.name.cursor,
                                name_focused,
                                theme,
                                "Command name",
                                22.0,
                                false,
                            )),
                    )
                    .child(
                        small_button(self.tr("Save"), theme).clickable(cx.listener(
                            |this, _, _, cx| this.save_sender_command(cx),
                        )),
                    )
                    .child(
                        small_button(self.tr("Send"), theme).clickable(cx.listener(
                            |this, _, _, cx| this.send_sender_text(cx),
                        )),
                    ),
            )
            .child(
                div()
                    .flex_grow(1.0)
                    .min_h(px(0.0))
                    .child(self.render_text_field(
                        &self.sender.input.value,
                        self.sender.input.cursor,
                        input_focused,
                        theme,
                        "Type a command, then Enter to send (Ctrl+Enter for a newline)…",
                        64.0,
                        true,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(
                        small_button(format!("Target: {target_label}"), theme).clickable(
                            cx.listener(|this, _, _, cx| {
                                this.toggle_sender_target(cx);
                            }),
                        ),
                    )
                    .child(
                        small_button(format!("Ending: {ending}"), theme).clickable(
                            cx.listener(|this, _, _, cx| {
                                this.cycle_sender_ending(cx);
                            }),
                        ),
                    )
                    .child(
                        small_button(format!("Scope: {scope}"), theme).clickable(
                            cx.listener(|this, _, _, cx| {
                                this.sender_scope_cycle(cx);
                            }),
                        ),
                    )
                    .child(
                        small_button("Color", theme).clickable(cx.listener(
                            |this, _, _, cx| this.cycle_sender_color(cx),
                        )),
                    )
                    .child(div().flex_grow(1.0))
                    .child(
                        small_button(self.tr("Repeat"), theme).clickable(cx.listener(
                            |this, _, _, cx| this.open_sender_repeat_dialog(cx),
                        )),
                    )
                    .child(
                        small_button(self.tr("Clear"), theme).clickable(cx.listener(
                            |this, _, _, cx| this.sender_clear(cx),
                        )),
                    )
                    .child(
                        small_button(self.tr("Save"), theme).clickable(cx.listener(
                            |this, _, _, cx| this.save_sender_command(cx),
                        )),
                    )
                    .child(
                        small_button("Stop", theme).clickable(cx.listener(
                            |this, _, _, cx| this.stop_sender(cx),
                        )),
                    ),
            );
        if let Some(error) = &self.sender.error {
            editor = editor.child(
                div()
                    .text_color(rgb(theme.red))
                    .text_size(px(10.0))
                    .truncate()
                    .child(error.clone()),
            );
        }
        let body = div()
            .flex()
            .flex_row()
            .flex_grow(1.0)
            .min_h(px(0.0))
            .p_1()
            .gap_1()
            .child(editor)
            .child(tag_col);
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(theme.bg_panel))
            .child(self.render_sender_header(theme, cx))
            .child(body)
            .into_any_element()
    }

    pub fn sender_color_names() -> &'static [&'static str] {
        SENDER_COLOR_NAMES
    }
}
