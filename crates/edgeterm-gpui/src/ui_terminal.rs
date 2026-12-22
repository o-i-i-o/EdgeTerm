//! Workspace rendering: recursive split layout, pane tab strips, terminal
//! screen rows and the find overlay.

use gpui::prelude::*;
use gpui::{
    div, px, rgb, AnyElement, Context, MouseButton, MouseDownEvent, ScrollDelta, Window,
};

use edgeterm_core::model::SessionKind;

use crate::state::{EdgeTermApp, LayoutNode, SessionUi, SplitDir, SplitDir::*};
use crate::theme::Theme;
use crate::ui::{accent_button, dot, muted, ui_button, ClickExt};

impl EdgeTermApp {
    pub fn render_workspace(
        &self,
        theme: Theme,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex_grow(1.0)
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .bg(rgb(theme.bg_app))
            .child(self.render_layout_node(&self.layout, theme, cx))
            .into_any_element()
    }

    fn render_layout_node(
        &self,
        node: &LayoutNode,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            LayoutNode::Leaf(pane_id) => self.render_pane(pane_id, theme, cx),
            LayoutNode::Split {
                direction,
                children,
                sizes,
            } => {
                let total: f32 = if sizes.len() == children.len() && sizes.iter().sum::<f32>() > 0.0 {
                    sizes.iter().sum()
                } else {
                    children.len() as f32
                };
                let mut container = div()
                    .flex()
                    .flex_row()
                    .flex_grow(1.0)
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .when(*direction == Column, |d| d.flex_col());
                let count = children.len();
                for (index, child) in children.iter().enumerate() {
                    let weight = sizes.get(index).copied().unwrap_or(1.0) / total;
                    let has_divider = index + 1 < count;
                    let mut wrapper = div()
                        .flex()
                        .flex_grow(weight)
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .child(self.render_layout_node(child, theme, cx));
                    if has_divider {
                        wrapper = wrapper.when(*direction == Row, |d| {
                            d.border_r_1().border_color(rgb(theme.border))
                        });
                        wrapper = wrapper.when(*direction == Column, |d| {
                            d.border_b_1().border_color(rgb(theme.border))
                        });
                    }
                    container = container.child(wrapper);
                }
                container.into_any_element()
            }
        }
    }

    fn render_tab_strip(&self, pane_id: &str, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(pane) = self.panes.get(pane_id) else {
            return div().into_any_element();
        };
        let active_id = pane.active_tab.clone();
        let mut strip = div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(28.0))
            .flex_shrink_0()
            .bg(rgb(theme.bg_panel))
            .border_b_1()
            .border_color(rgb(theme.border))
            .overflow_x_hidden();
        for tab_id in &pane.tabs {
            let Some(session) = self.sessions.get(tab_id) else {
                continue;
            };
            let selected = active_id.as_deref() == Some(tab_id.as_str());
            let color = session
                .profile
                .color
                .as_deref()
                .and_then(crate::state::color_hex_to_u32)
                .unwrap_or(theme.accent);
            let state_color = match session.state {
                crate::state::ConnState::Connected => theme.green,
                crate::state::ConnState::Connecting => theme.yellow,
                crate::state::ConnState::Error => theme.red,
                crate::state::ConnState::Closed => theme.fg_faint,
            };
            let tab_click = tab_id.clone();
            let tab_close = tab_id.clone();
            let menu_tab = tab_id.clone();
            let tab_bg = if selected { theme.bg_active } else { theme.bg_panel };
            strip = strip.child(
                div()
                    .id(format!("tab-{tab_id}"))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .h_full()
                    .px_2()
                    .max_w(px(210.0))
                    .bg(rgb(tab_bg))
                    .when(selected, |d| d.border_b_2().border_color(rgb(color)))
                    .text_size(px(12.0))
                    .text_color(rgb(if selected { theme.fg } else { theme.fg_dim }))
                    .cursor_pointer()
                    .hover(move |style| style.bg(rgb(theme.bg_hover)))
                    .clickable(cx.listener(move |this, _, _, cx| {
                        this.activate_tab(&tab_click, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.tab_context_menu(
                                menu_tab.clone(),
                                f32::from(event.position.x),
                                f32::from(event.position.y),
                                cx,
                            );
                        }),
                    )
                    .child(dot(state_color))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .truncate()
                            .child(session.title()),
                    )
                    .child(
                        div()
                            .px_1()
                            .rounded_sm()
                            .text_color(rgb(theme.fg_faint))
                            .hover(move |style| {
                                style.bg(rgb(theme.red)).text_color(rgb(theme.accent_contrast))
                            })
                            .clickable(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.request_close_session(&tab_close, cx);
                            }))
                            .child("×"),
                    ),
            );
        }
        strip = strip.child(div().flex_grow(1.0));
        strip = strip.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .pr_1()
                .child(
                    crate::ui::small_button("◫", theme)
                        .clickable(cx.listener(|this, _, _, cx| {
                            this.split_active(SplitDir::Row, cx);
                        })),
                )
                .child(
                    crate::ui::small_button("⬓", theme)
                        .clickable(cx.listener(|this, _, _, cx| {
                            this.split_active(SplitDir::Column, cx);
                        })),
                )
                .child(
                    crate::ui::small_button("＋", theme)
                        .clickable(cx.listener(|this, _, _, cx| {
                            this.request_new_session(cx);
                        })),
                ),
        );
        strip.into_any_element()
    }

    pub fn tab_context_menu(&mut self, id: String, x: f32, y: f32, cx: &mut Context<Self>) {
        use crate::state::{ContextAction, ContextItem, ContextMenu};
        self.context_menu = Some(ContextMenu {
            x,
            y,
            items: vec![
                ContextItem {
                    label: "Close Session".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::CloseSession,
                },
                ContextItem {
                    label: "Split Right".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::SplitRight,
                },
                ContextItem {
                    label: "Split Down".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::SplitDown,
                },
                ContextItem {
                    label: "Duplicate Tab".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::DuplicateTab,
                },
            ],
        });
        self.activate_tab(&id, cx);
        cx.notify();
    }

    fn render_pane(&self, pane_id: &str, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let is_active = self.active_pane == pane_id;
        let active_tab = self
            .panes
            .get(pane_id)
            .and_then(|pane| pane.active_tab.clone());
        let mut pane = div()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .min_w(px(0.0))
            .min_h(px(0.0))
            .relative()
            .bg(rgb(theme.term_bg))
            .when(is_active, |d| d.border_1().border_color(rgb(theme.accent_soft)))
            .child(self.render_tab_strip(pane_id, theme, cx));
        match active_tab.and_then(|id| self.sessions.get(&id)) {
            Some(session) => {
                if session.is_file_session() {
                    pane = pane.child(self.render_file_workspace(session, theme, cx));
                } else {
                    pane = pane.child(self.render_terminal(session, is_active, theme, cx));
                }
            }
            None => {
                pane = pane.child(self.render_empty_pane(theme, cx));
            }
        }
        pane.into_any_element()
    }

    fn render_empty_pane(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .items_center()
            .justify_center()
            .gap_3()
            .bg(rgb(theme.bg_app))
            .child(
                div()
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(16.0))
                    .child(self.tr("No session is open")),
            )
            .child(
                div()
                    .text_color(rgb(theme.fg_faint))
                    .text_size(px(12.0))
                    .child(self.tr("Select a session to connect")),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(
                        accent_button(self.tr("New Session..."), theme).clickable(cx.listener(
                            |this, _, _, cx| {
                                this.request_new_session(cx);
                            },
                        )),
                    )
                    .child(
                        ui_button(self.tr("Quick Local Shell"), theme).clickable(cx.listener(
                            |this, _, _, cx| {
                                this.open_quick_local_shell(cx);
                            },
                        )),
                    ),
            )
            .into_any_element()
    }

    fn render_terminal(
        &self,
        session: &SessionUi,
        is_active: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(term) = session.term.as_ref() else {
            return self.render_empty_pane(theme, cx);
        };
        let font_size = self.settings.font_size;
        let line_h = (font_size * self.settings.line_height).max(8.0);
        let rows = term.render_rows(
            &theme,
            self.cursor_visible || !is_active,
            &self.find.applied,
            session.selection,
        );
        let mut rows_col = div()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .min_w(px(0.0))
            .min_h(px(0.0))
            .bg(rgb(theme.term_bg));
        if self.settings.show_line_numbers || self.settings.show_timestamps {
            rows_col = rows_col.child(self.render_gutter_header(theme));
        }
        for (row_index, runs) in rows.into_iter().enumerate() {
            let mut row = div()
                .flex()
                .flex_row()
                .h(px(line_h))
                .flex_shrink_0()
                .whitespace_nowrap()
                .bg(rgb(theme.term_bg));
            if let Some(gutter) = self.render_gutter_cell(row_index, theme, line_h) {
                row = row.child(gutter);
            }
            for run in runs {
                let mut span = div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(font_size))
                    .line_height(px(line_h))
                    .text_color(rgb(run.fg))
                    .bg(rgb(run.bg));
                if run.bold {
                    span = span.font_weight(gpui::FontWeight::BOLD);
                }
                if run.italic {
                    span = span.italic();
                }
                if run.underline {
                    span = span.underline();
                }
                row = row.child(span.child(run.text));
            }
            rows_col = rows_col.child(row);
        }

        let bounds_map = self.terminal_bounds.clone();
        let capture_id = session.id.clone();
        let click_id = session.id.clone();
        let click_id_right = session.id.clone();
        let scroll_id = session.id.clone();
        let grid = div()
            .relative()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_hidden()
            .bg(rgb(theme.term_bg))
            .on_children_prepainted(move |bounds, _, _| {
                if let Some(bounds) = bounds.first().copied() {
                    bounds_map.lock().insert(capture_id.clone(), bounds);
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.terminal_mouse_down(&click_id, event, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.terminal_mouse_down(&click_id_right, event, cx);
                }),
            )
            .on_scroll(cx.listener(move |this, event: &gpui::ScrollEvent, _, cx| {
                let lines = match event.delta {
                    ScrollDelta::Lines(point) => -point.y.round() as i32,
                    ScrollDelta::Pixels(point) => {
                        -(f32::from(point.y) / line_h.max(8.0)).round() as i32
                    }
                };
                if lines != 0 {
                    this.terminal_scrolled(&scroll_id, lines, cx);
                }
            }))
            .child(rows_col);

        let mut area = div()
            .relative()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .min_w(px(0.0))
            .min_h(px(0.0))
            .bg(rgb(theme.term_bg))
            .child(grid);

        if let Some(message) = &session.message {
            if matches!(
                session.state,
                crate::state::ConnState::Closed
                    | crate::state::ConnState::Error
                    | crate::state::ConnState::Connecting
            ) {
                area = area.child(
                    div()
                        .absolute()
                        .bottom(px(6.0))
                        .left(px(8.0))
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(theme.bg_panel))
                        .border_1()
                        .border_color(rgb(if session.state == crate::state::ConnState::Error {
                            theme.red
                        } else {
                            theme.border
                        }))
                        .text_color(rgb(theme.fg_dim))
                        .text_size(px(11.0))
                        .child(message.clone()),
                );
            }
        }
        if session.profile.kind == SessionKind::Ssh && session.state == crate::state::ConnState::Closed {
            area = area.child(
                div()
                    .absolute()
                    .top(px(6.0))
                    .right(px(8.0))
                    .flex()
                    .flex_row()
                    .gap_1()
                    .child(
                        ui_button(self.tr("Reconnect Session"), theme).clickable(cx.listener({
                            let id = session.id.clone();
                            move |this, _, _, cx| this.reconnect_session(&id, cx)
                        })),
                    ),
            );
        }
        area.into_any_element()
    }

    fn render_gutter_header(&self, theme: Theme) -> AnyElement {
        let mut bar = div()
            .flex()
            .flex_row()
            .flex_shrink_0()
            .px_1()
            .bg(rgb(theme.bg_panel_alt))
            .border_b_1()
            .border_color(rgb(theme.border))
            .text_color(rgb(theme.fg_faint))
            .text_size(px(10.0));
        if self.settings.show_timestamps {
            bar = bar.child(div().w(px(74.0)).child("TIME"));
        }
        if self.settings.show_line_numbers {
            bar = bar.child(div().w(px(40.0)).text_right().child("LINE"));
        }
        bar.into_any_element()
    }

    fn render_gutter_cell(&self, row_index: usize, theme: Theme, line_h: f32) -> Option<gpui::Div> {
        if !self.settings.show_line_numbers && !self.settings.show_timestamps {
            return None;
        }
        let mut cell = div()
            .flex()
            .flex_row()
            .flex_shrink_0()
            .h(px(line_h))
            .line_height(px(line_h))
            .px_1()
            .bg(rgb(theme.bg_panel))
            .text_color(rgb(theme.fg_faint))
            .text_size(px((self.settings.font_size * 0.8).max(8.0)));
        if self.settings.show_timestamps {
            let stamp = chrono::Local::now().format("%H:%M:%S").to_string();
            cell = cell.child(div().w(px(66.0)).child(if row_index == 0 { stamp } else { String::new() }));
        }
        if self.settings.show_line_numbers {
            cell = cell.child(div().w(px(34.0)).text_right().child(format!("{}", row_index + 1)));
        }
        Some(cell)
    }

    pub fn render_find_overlay(&self, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let query = &self.find.query;
        let chars: Vec<char> = query.value.chars().collect();
        let cursor = query.cursor.min(chars.len());
        let before: String = chars[..cursor].iter().collect();
        let after: String = chars[cursor..].iter().collect();
        let matches = if self.find.applied.is_empty() {
            String::new()
        } else {
            format!("{} match(es)", self.find.matches)
        };
        div()
            .absolute()
            .top(px(crate::state::MENU_H + 8.0))
            .right(px(12.0))
            .w(px(300.0))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_md()
            .bg(rgb(theme.menu_bg))
            .border_1()
            .border_color(rgb(theme.accent))
            .shadow_lg()
            .text_size(px(12.0))
            .text_color(rgb(theme.fg))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(div().flex_grow(1.0).child(self.tr("Find...")))
                    .child(
                        crate::ui::small_button("×", theme).clickable(cx.listener(|this, _, _, cx| {
                            this.close_find(cx);
                        })),
                    ),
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
                    .border_color(rgb(theme.border))
                    .whitespace_nowrap()
                    .child(before)
                    .child(
                        div()
                            .w(px(1.0))
                            .h(px(14.0))
                            .bg(rgb(theme.accent))
                            .child(" "),
                    )
                    .child(after),
            )
            .child(
                div()
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(11.0))
                    .child(if matches.is_empty() {
                        "Enter apply · Esc close".to_string()
                    } else {
                        format!("{matches} · Esc close")
                    }),
            )
    }
}

/// Placeholder import guard so unused `muted` helper stays intentional.
#[allow(dead_code)]
fn _keep_imports(theme: Theme) -> gpui::Div {
    muted("", theme)
}
