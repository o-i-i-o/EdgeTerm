//! Workspace rendering: recursive split layout, pane tab strips, terminal
//! screen rows and the find overlay.

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, MouseButton, MouseDownEvent, ScrollDelta, Window, canvas, div, px, rgb,
    rgba,
};

use edgeterm_core::model::SessionKind;

use crate::state::{EdgeTermApp, LayoutNode, SessionUi, SplitDir, SplitDir::*, TabDropZone};
use crate::theme::Theme;
use crate::ui::{ClickExt, accent_button, dot, muted, ui_button};

fn tab_menu_item(
    label: impl Into<String>,
    shortcut: Option<String>,
    disabled: bool,
    action: crate::state::ContextAction,
) -> crate::state::ContextItem {
    crate::state::ContextItem {
        label: label.into(),
        shortcut,
        disabled,
        action,
        separator: false,
        checked: None,
        mark: None,
        children: Vec::new(),
        indent: 0,
    }
}

fn shortcut_or_none(label: String) -> Option<String> {
    (!label.is_empty()).then_some(label)
}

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
            .child({
                let (w, h) = self.workspace_pixels();
                self.render_layout_node(&self.layout, &[], w, h, theme, cx)
            })
            .into_any_element()
    }

    fn render_layout_node(
        &self,
        node: &LayoutNode,
        path: &[usize],
        extent_w: f32,
        extent_h: f32,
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
                let total: f32 = if sizes.len() == children.len() && sizes.iter().sum::<f32>() > 0.0
                {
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
                    let mut wrapper = div()
                        .flex()
                        .flex_grow(weight)
                        .flex_basis(px(0.0))
                        .min_w(px(0.0))
                        .min_h(px(0.0));
                    if index + 1 < count {
                        let drag_path = path.to_vec();
                        let start_sizes = sizes.clone();
                        let dir = *direction;
                        let extent = if dir == Row { extent_w } else { extent_h };
                        let splitter = div()
                            .flex_shrink_0()
                            .bg(rgb(theme.border))
                            .hover(move |style| style.bg(rgb(theme.accent)))
                            .when(dir == Row, |d| d.w(px(5.0)).h_full().cursor_col_resize())
                            .when(dir == Column, |d| d.h(px(5.0)).w_full().cursor_row_resize())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.begin_pane_split_drag(
                                        drag_path.clone(),
                                        index,
                                        dir,
                                        f32::from(event.position.x),
                                        f32::from(event.position.y),
                                        extent,
                                        start_sizes.clone(),
                                        cx,
                                    );
                                }),
                            );
                        wrapper = wrapper.child(self.render_layout_node(
                            child,
                            &{
                                let mut next = path.to_vec();
                                next.push(index);
                                next
                            },
                            extent_w * weight,
                            extent_h * weight,
                            theme,
                            cx,
                        ));
                        container = container.child(wrapper).child(splitter);
                        continue;
                    }
                    let child_path = {
                        let mut next = path.to_vec();
                        next.push(index);
                        next
                    };
                    wrapper = wrapper.child(self.render_layout_node(
                        child,
                        &child_path,
                        extent_w * weight,
                        extent_h * weight,
                        theme,
                        cx,
                    ));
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
        let marker = self
            .tab_drag
            .as_ref()
            .filter(|drag| drag.active)
            .and_then(|drag| drag.target.as_ref())
            .filter(|target| target.pane_id == pane_id)
            .and_then(|target| match target.zone {
                TabDropZone::Strip { index } => Some(index),
                _ => None,
            });
        let strip_map = self.tab_strip_bounds.clone();
        let strip_key = pane_id.to_string();
        let mut strip = div()
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .h(px(28.0))
            .flex_shrink_0()
            .bg(rgb(theme.bg_panel))
            .border_b_1()
            .border_color(rgb(theme.border))
            .overflow_x_hidden()
            .child(
                canvas(
                    move |bounds, _, _| {
                        strip_map.lock().insert(strip_key.clone(), bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .size_full(),
            );
        for (index, tab_id) in pane.tabs.iter().enumerate() {
            if marker == Some(index) {
                strip = strip.child(Self::tab_drop_marker(theme));
            }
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
            let is_dragging = self
                .tab_drag
                .as_ref()
                .is_some_and(|drag| drag.active && drag.tab_id == *tab_id);
            let has_cross_pane_target = is_dragging
                && self
                    .tab_drag
                    .as_ref()
                    .is_some_and(|drag| drag.target.is_some());
            let tab_click = tab_id.clone();
            let tab_close = tab_id.clone();
            let menu_tab = tab_id.clone();
            let drag_tab = tab_id.clone();
            let drag_pane = pane_id.to_string();
            let tab_bounds = self.tab_bounds.clone();
            let bounds_key = tab_id.clone();
            let tab_bg = if selected {
                theme.bg_active
            } else {
                theme.bg_panel
            };
            let tab = div()
                .id(format!("tab-{tab_id}"))
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .h_full()
                .px_2()
                .max_w(px(210.0))
                .flex_shrink_0()
                .bg(rgb(tab_bg))
                .when(selected, |d| d.border_b_2().border_color(rgb(color)))
                .when(has_cross_pane_target, |d| d.opacity(0.55))
                .text_size(px(12.0))
                .text_color(rgb(if selected { theme.fg } else { theme.fg_dim }))
                .cursor_pointer()
                .hover(move |style| style.bg(rgb(theme.bg_hover)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.activate_tab(&tab_click, cx);
                        this.begin_tab_drag(
                            &drag_tab,
                            &drag_pane,
                            f32::from(event.position.x),
                            f32::from(event.position.y),
                            cx,
                        );
                    }),
                )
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
                .child(
                    canvas(
                        move |bounds, _, _| {
                            tab_bounds.lock().insert(bounds_key.clone(), bounds);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .size_full(),
                )
                .child(dot(state_color))
                .when(
                    session.command_activity == crate::state::CommandActivity::Running,
                    |d| d.child(dot(theme.accent)),
                )
                .when(
                    session.command_activity == crate::state::CommandActivity::Complete,
                    |d| d.child(dot(theme.green)),
                )
                .child(div().min_w(px(0.0)).truncate().child(session.title()))
                .child(
                    div()
                        .px_1()
                        .rounded_sm()
                        .text_color(rgb(theme.fg_faint))
                        .hover(move |style| {
                            style
                                .bg(rgb(theme.red))
                                .text_color(rgb(theme.accent_contrast))
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                let _ = event;
                                this.request_close_session(&tab_close, cx);
                            }),
                        )
                        .child("×"),
                );
            strip = strip.child(tab);
        }
        if let Some(marker_index) = marker {
            if marker_index >= pane.tabs.len() {
                strip = strip.child(Self::tab_drop_marker(theme));
            }
        }
        strip = strip.child(div().flex_grow(1.0));
        strip = strip.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .pr_1()
                .child(crate::ui::small_button("◫", theme).clickable(cx.listener(
                    |this, _, _, cx| {
                        this.split_active(SplitDir::Row, cx);
                    },
                )))
                .child(crate::ui::small_button("⬓", theme).clickable(cx.listener(
                    |this, _, _, cx| {
                        this.split_active(SplitDir::Column, cx);
                    },
                )))
                .child(crate::ui::small_button("＋", theme).clickable(cx.listener(
                    |this, _, _, cx| {
                        this.request_new_session(cx);
                    },
                ))),
        );
        strip.into_any_element()
    }

    fn tab_drop_marker(theme: Theme) -> AnyElement {
        div()
            .w(px(2.0))
            .h(px(18.0))
            .flex_shrink_0()
            .bg(rgb(theme.accent))
            .rounded_sm()
            .into_any_element()
    }

    pub fn tab_context_menu(&mut self, id: String, x: f32, y: f32, cx: &mut Context<Self>) {
        self.activate_tab(&id, cx);
        let Some(pane_id) = self
            .sessions
            .get(&id)
            .map(|session| session.pane_id.clone())
        else {
            return;
        };
        let ids = self
            .panes
            .get(&pane_id)
            .map(|pane| pane.tabs.clone())
            .unwrap_or_default();
        let index = ids.iter().position(|tab| tab == &id);
        let len = ids.len();
        let connecting = self
            .sessions
            .get(&id)
            .is_some_and(|session| session.state == crate::state::ConnState::Connecting);
        let close_key = shortcut_or_none(self.settings.shortcuts.label("closeSession"));
        let split_right_key = shortcut_or_none(self.settings.shortcuts.label("splitRight"));
        let split_down_key = shortcut_or_none(self.settings.shortcuts.label("splitDown"));
        let others: Vec<String> = ids.iter().filter(|tab| *tab != &id).cloned().collect();
        let left: Vec<String> = index
            .map(|i| ids.iter().take(i).cloned().collect())
            .unwrap_or_default();
        let right: Vec<String> = index
            .map(|i| ids.iter().skip(i + 1).cloned().collect())
            .unwrap_or_default();
        let mut items = Vec::new();
        items.push(tab_menu_item(
            "Save Session…",
            None,
            connecting || !self.sessions.contains_key(&id),
            crate::state::ContextAction::SaveSessionTab(id.clone()),
        ));
        items.push(crate::state::ContextItem::separator());
        items.push(tab_menu_item(
            "Close",
            close_key,
            false,
            crate::state::ContextAction::CloseTabs(vec![id.clone()]),
        ));
        items.push(tab_menu_item(
            "Close Others",
            None,
            len < 2,
            crate::state::ContextAction::CloseTabs(others),
        ));
        items.push(tab_menu_item(
            "Close to the Left",
            None,
            index.unwrap_or(0) == 0,
            crate::state::ContextAction::CloseTabs(left),
        ));
        items.push(tab_menu_item(
            "Close to the Right",
            None,
            index.is_none() || index.is_some_and(|i| i >= len.saturating_sub(1)),
            crate::state::ContextAction::CloseTabs(right),
        ));
        items.push(tab_menu_item(
            "Close All",
            None,
            false,
            crate::state::ContextAction::CloseTabs(ids),
        ));
        items.push(crate::state::ContextItem::separator());
        items.push(tab_menu_item(
            "Duplicate Tab",
            None,
            false,
            crate::state::ContextAction::DuplicateTab,
        ));
        items.push(tab_menu_item(
            "Split Right",
            split_right_key,
            false,
            crate::state::ContextAction::SplitRight,
        ));
        items.push(tab_menu_item(
            "Split Down",
            split_down_key,
            false,
            crate::state::ContextAction::SplitDown,
        ));
        self.context_menu = Some(crate::state::ContextMenu { x, y, items });
        cx.notify();
    }

    fn render_pane(&self, pane_id: &str, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let is_active = self.active_pane == pane_id;
        let active_tab = self
            .panes
            .get(pane_id)
            .and_then(|pane| pane.active_tab.clone());
        let pane_map = self.pane_bounds.clone();
        let pane_key = pane_id.to_string();
        let mut pane = div()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .min_w(px(0.0))
            .min_h(px(0.0))
            .relative()
            .bg(rgb(theme.term_bg))
            .when(is_active, |d| {
                d.border_1().border_color(rgb(theme.accent_soft))
            })
            .child(
                canvas(
                    move |bounds, _, _| {
                        pane_map.lock().insert(pane_key.clone(), bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .size_full(),
            )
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
        if let Some(zone) = self
            .tab_drag
            .as_ref()
            .filter(|drag| drag.active)
            .and_then(|drag| drag.target.as_ref())
            .filter(|target| target.pane_id == pane_id)
            .map(|target| target.zone.clone())
        {
            let overlay = match zone {
                TabDropZone::Center => Some(div().absolute().size_full()),
                TabDropZone::Left => Some(
                    div()
                        .absolute()
                        .left(px(0.0))
                        .top(px(0.0))
                        .w(gpui::relative(0.5))
                        .h_full(),
                ),
                TabDropZone::Right => Some(
                    div()
                        .absolute()
                        .right(px(0.0))
                        .top(px(0.0))
                        .w(gpui::relative(0.5))
                        .h_full(),
                ),
                TabDropZone::Up => Some(
                    div()
                        .absolute()
                        .left(px(0.0))
                        .top(px(0.0))
                        .w_full()
                        .h(gpui::relative(0.5)),
                ),
                TabDropZone::Down => Some(
                    div()
                        .absolute()
                        .left(px(0.0))
                        .bottom(px(0.0))
                        .w_full()
                        .h(gpui::relative(0.5)),
                ),
                TabDropZone::Strip { .. } => None,
            };
            if let Some(overlay) = overlay {
                pane = pane.child(
                    overlay
                        .bg(rgba((theme.accent << 8) | 0x22))
                        .border_1()
                        .border_color(rgb(theme.accent)),
                );
            }
        }
        pane.into_any_element()
    }

    pub fn render_tab_drag_ghost(&self, theme: Theme) -> Option<AnyElement> {
        let drag = self
            .tab_drag
            .as_ref()
            .filter(|drag| drag.active && drag.target.is_some())?;
        let session = self.sessions.get(&drag.tab_id)?;
        let label = session.title();
        let max_left = (self.window_size.0 - 230.0).max(4.0);
        let max_top = (self.window_size.1 - 34.0).max(4.0);
        Some(
            div()
                .absolute()
                .left(px((drag.x + 14.0).min(max_left).max(4.0)))
                .top(px((drag.y + 14.0).min(max_top).max(4.0)))
                .max_w(px(220.0))
                .px_2()
                .py_1()
                .rounded_sm()
                .bg(rgb(theme.bg_panel))
                .border_1()
                .border_color(rgb(theme.border_strong))
                .shadow_lg()
                .opacity(0.92)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(12.0))
                .text_color(rgb(theme.fg))
                .child(label)
                .into_any_element(),
        )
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
        let bg_image_active =
            self.background_image_path.is_some() && !self.settings.compatibility_mode;
        let alpha = ((self.settings.background_opacity as f32 / 100.0) * 255.0).round() as u32;
        let terminal_bg = if bg_image_active {
            rgba((theme.term_bg << 8) | alpha)
        } else {
            rgb(theme.term_bg)
        };
        let rows = term.render_rows(
            &theme,
            self.cursor_visible || !is_active || self.settings.compatibility_mode,
            &self.find.applied,
            session.selection,
        );
        let mut rows_col = div()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .min_w(px(0.0))
            .min_h(px(0.0))
            .bg(terminal_bg);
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
                .bg(terminal_bg);
            if let Some(gutter) = self.render_gutter_cell(row_index, theme, line_h) {
                row = row.child(gutter);
            }
            for run in runs {
                let cell_bg = if bg_image_active && run.bg == theme.term_bg {
                    rgba((theme.term_bg << 8) | alpha)
                } else {
                    rgb(run.bg)
                };
                let mut span = div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .font_family(
                        self.settings
                            .font_family
                            .clone()
                            .unwrap_or_else(|| "monospace".to_string()),
                    )
                    .text_size(px(font_size))
                    .line_height(px(line_h))
                    .text_color(rgb(run.fg))
                    .bg(cell_bg);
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
            .bg(terminal_bg)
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
            .bg(terminal_bg)
            .child(grid);

        if self.settings.suggestions_enabled && !session.suggestions.is_empty() {
            let (cursor_row, cursor_col) = term.screen().cursor_position();
            let cell_w = (font_size * 0.60).max(4.0);
            let left = (cursor_col as f32 * cell_w).min(font_size * 36.0);
            let top = (cursor_row as f32 + 1.0) * line_h;
            let mut popup = div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .min_w(px(200.0))
                .max_w(px(520.0))
                .flex()
                .flex_col()
                .bg(rgb(theme.menu_bg))
                .border_1()
                .border_color(rgb(theme.menu_border))
                .rounded_sm()
                .text_size(px(12.0))
                .overflow_hidden();
            for (index, candidate) in session.suggestions.iter().enumerate() {
                let selected = index as i32 == session.suggestion_index;
                let sid = session.id.clone();
                popup = popup.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .px_2()
                        .py(px(2.0))
                        .bg(rgb(if selected {
                            theme.bg_active
                        } else {
                            theme.menu_bg
                        }))
                        .text_color(rgb(theme.fg))
                        .cursor_pointer()
                        .hover(move |style| style.bg(rgb(theme.bg_hover)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                let _ = event;
                                this.accept_suggestion(&sid, index, cx);
                            }),
                        )
                        .child(div().truncate().child(candidate.command.clone())),
                );
            }
            area = area.child(popup);
        }

        if !session.ime_preedit.is_empty() {
            let (cursor_row, cursor_col) = term.screen().cursor_position();
            let cell_w = (font_size * 0.60).max(4.0);
            area = area.child(
                div()
                    .absolute()
                    .left(px(cursor_col as f32 * cell_w))
                    .top(px(cursor_row as f32 * line_h))
                    .px(px(1.0))
                    .bg(rgb(theme.bg_panel))
                    .border_b_1()
                    .border_color(rgb(theme.accent))
                    .text_color(rgb(theme.fg))
                    .text_size(px(font_size))
                    .whitespace_nowrap()
                    .child(session.ime_preedit.clone()),
            );
        }

        if let Some(notice) = &session.transfer_notice {
            let (border, fg) = match notice.kind {
                crate::transfer::TransferNoticeKind::Active => (theme.accent, theme.fg),
                crate::transfer::TransferNoticeKind::Success => (theme.green, theme.green),
                crate::transfer::TransferNoticeKind::Error => (theme.red, theme.red),
            };
            area = area.child(
                div()
                    .absolute()
                    .top(px(10.0))
                    .right(px(12.0))
                    .max_w(px(520.0))
                    .overflow_hidden()
                    .px(px(11.0))
                    .py(px(7.0))
                    .border_1()
                    .border_color(rgb(border))
                    .rounded(px(5.0))
                    .bg(rgb(theme.bg_panel))
                    .text_color(rgb(fg))
                    .text_size(px(11.0))
                    .whitespace_nowrap()
                    .child(notice.message.clone()),
            );
        }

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
        if session.profile.kind == SessionKind::Ssh
            && session.state == crate::state::ConnState::Closed
        {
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
            cell = cell.child(div().w(px(66.0)).child(if row_index == 0 {
                stamp
            } else {
                String::new()
            }));
        }
        if self.settings.show_line_numbers {
            cell = cell.child(
                div()
                    .w(px(34.0))
                    .text_right()
                    .child(format!("{}", row_index + 1)),
            );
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
                    .child(crate::ui::small_button("×", theme).clickable(cx.listener(
                        |this, _, _, cx| {
                            this.close_find(cx);
                        },
                    ))),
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
