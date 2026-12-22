//! Root shell: menu bar, session panel, workspace frame, status bar and the
//! menu/overlay layering. Terminal, file and dialog rendering live in the
//! sibling `ui_*` modules.

use std::cell::Cell;

use gpui::prelude::*;
use gpui::{
    div, px, rgb, AnyElement, App, ClickEvent, Context, Div, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, SharedString, Stateful, Window,
};
use edgeterm_core::model::SessionKind;

use crate::state::{
    ContextAction, ContextItem, ContextMenu, EdgeTermApp, GutterMode, MenuAction, MenuId, MENU_H,
    PANEL_W, FILER_W, SENDER_H,
};
use crate::theme::{Theme, ThemeMode};

pub const STATUS_H: f32 = 26.0;

thread_local! {
    static CLICK_ID: Cell<usize> = const { Cell::new(1) };
}

/// Reset the per-frame element-id sequence at the start of each root render.
/// Assigning deterministic sequential ids keeps hover/click state stable from
/// frame to frame as long as the element tree structure is unchanged.
pub fn reset_click_ids() {
    CLICK_ID.with(|counter| counter.set(1));
}

fn next_click_id() -> usize {
    CLICK_ID.with(|counter| {
        let id = counter.get();
        counter.set(id + 1);
        id
    })
}

/// Adds click listeners to plain `Div`s by assigning a fresh element id, which
/// GPUI's stateful interactivity requires before `on_click` is available.
pub trait ClickExt {
    type Output: IntoElement;
    fn clickable(
        self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self::Output;
}

impl ClickExt for Div {
    type Output = Stateful<Div>;

    fn clickable(
        self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self::Output {
        self.id(next_click_id()).on_click(listener)
    }
}

impl ClickExt for Stateful<Div> {
    type Output = Stateful<Div>;

    fn clickable(
        self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self::Output {
        self.on_click(listener)
    }
}

pub fn ui_button(label: impl Into<SharedString>, theme: Theme) -> Div {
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
        .hover(move |style| style.bg(rgb(theme.bg_hover)))
        .child(label.into())
}

pub fn accent_button(label: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .px_3()
        .py_1()
        .rounded_sm()
        .bg(rgb(theme.accent))
        .text_color(rgb(theme.accent_contrast))
        .text_size(px(12.0))
        .cursor_pointer()
        .hover(move |style| style.bg(rgb(theme.accent_soft)))
        .child(label.into())
}

pub fn small_button(label: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .px_1()
        .rounded_sm()
        .text_color(rgb(theme.fg_dim))
        .text_size(px(11.0))
        .cursor_pointer()
        .hover(move |style| {
            style
                .bg(rgb(theme.bg_hover))
                .text_color(rgb(theme.fg))
        })
        .child(label.into())
}

pub fn dot(color: u32) -> Div {
    div()
        .flex_shrink_0()
        .size(px(7.0))
        .rounded_full()
        .bg(rgb(color))
}

pub fn muted(text: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .text_color(rgb(theme.fg_dim))
        .text_size(px(11.0))
        .truncate()
        .child(text.into())
}

fn menu_button(label: &'static str, id: MenuId, theme: Theme, open: bool, cx: &mut Context<EdgeTermApp>) -> Stateful<Div> {
    let bg = if open { theme.bg_active } else { theme.bg_panel };
    div()
        .px_2()
        .h(px(MENU_H))
        .flex()
        .items_center()
        .rounded_sm()
        .bg(rgb(bg))
        .text_color(rgb(theme.fg))
        .text_size(px(12.0))
        .cursor_pointer()
        .hover(move |style| style.bg(rgb(theme.bg_hover)))
        .clickable(cx.listener(move |this, _, _, cx| {
            this.open_menu = if this.open_menu == Some(id) {
                None
            } else {
                Some(id)
            };
            this.context_menu = None;
            cx.notify();
        }))
        .child(label)
}

struct MenuEntry {
    label: &'static str,
    action: Option<MenuAction>,
    shortcut: Option<String>,
    checked: Option<bool>,
    separator: bool,
}

fn entry(label: &'static str, action: MenuAction) -> MenuEntry {
    MenuEntry {
        label,
        action: Some(action),
        shortcut: None,
        checked: None,
        separator: false,
    }
}

fn check_entry(label: &'static str, action: MenuAction, checked: bool) -> MenuEntry {
    MenuEntry {
        label,
        action: Some(action),
        shortcut: None,
        checked: Some(checked),
        separator: false,
    }
}

fn sep() -> MenuEntry {
    MenuEntry {
        label: "",
        action: None,
        shortcut: None,
        checked: None,
        separator: true,
    }
}

impl EdgeTermApp {
    fn menu_entries(&self, menu: MenuId) -> Vec<MenuEntry> {
        let mut out = Vec::new();
        let shortcuts = &self.settings.shortcuts;
        let with_shortcut = |mut e: MenuEntry, id: &str| {
            e.shortcut = Some(shortcuts.label(id)).filter(|s| !s.is_empty());
            e
        };
        match menu {
            MenuId::File => {
                out.push(with_shortcut(
                    entry("New Session...", MenuAction::NewSession),
                    "newSession",
                ));
                out.push(entry("Quick Local Shell", MenuAction::QuickLocal));
                out.push(sep());
                out.push(entry("Import SSH Config...", MenuAction::ImportSshConfig));
                out.push(sep());
                out.push(entry("Export Sessions...", MenuAction::ExportSessions));
                out.push(entry("Import Sessions...", MenuAction::ImportSessions));
                out.push(entry("Export Settings...", MenuAction::ExportSettings));
                out.push(entry("Import Settings...", MenuAction::ImportSettings));
                out.push(sep());
                out.push(entry("Settings...", MenuAction::Settings));
                out.push(entry("Shortcuts...", MenuAction::Shortcuts));
                out.push(sep());
                out.push(entry("Quit", MenuAction::Quit));
            }
            MenuId::Session => {
                out.push(with_shortcut(
                    entry("Close Session", MenuAction::CloseSession),
                    "closeSession",
                ));
                out.push(entry("Reconnect Session", MenuAction::Reconnect));
                out.push(entry("Disconnect Session", MenuAction::Disconnect));
                out.push(sep());
                out.push(with_shortcut(
                    entry("Split Right", MenuAction::SplitRight),
                    "splitRight",
                ));
                out.push(with_shortcut(
                    entry("Split Down", MenuAction::SplitDown),
                    "splitDown",
                ));
                out.push(sep());
                out.push(with_shortcut(
                    entry("Previous Tab", MenuAction::PrevTab),
                    "prevTab",
                ));
                out.push(with_shortcut(
                    entry("Next Tab", MenuAction::NextTab),
                    "nextTab",
                ));
                out.push(sep());
                out.push(entry("Previous Pane", MenuAction::PrevPane));
                out.push(entry("Next Pane", MenuAction::NextPane));
            }
            MenuId::Edit => {
                out.push(with_shortcut(entry("Copy", MenuAction::Copy), "copy"));
                out.push(with_shortcut(entry("Paste", MenuAction::Paste), "paste"));
                out.push(with_shortcut(
                    entry("Select All", MenuAction::SelectAll),
                    "selectAll",
                ));
                out.push(sep());
                out.push(with_shortcut(
                    entry("Clear Buffer", MenuAction::ClearBuffer),
                    "clear",
                ));
                out.push(with_shortcut(
                    entry("Reveal Working Directory", MenuAction::RevealCwd),
                    "revealCwd",
                ));
                out.push(sep());
                out.push(entry("Clear Command History...", MenuAction::ClearHistory));
            }
            MenuId::Search => {
                out.push(with_shortcut(entry("Find...", MenuAction::Find), "find"));
                out.push(with_shortcut(
                    entry("Find Next", MenuAction::FindNext),
                    "findNext",
                ));
            }
            MenuId::View => {
                out.push(check_entry(
                    "Show Session Panel",
                    MenuAction::ToggleSessionsPanel,
                    self.settings.show_session_panel,
                ));
                out.push(check_entry(
                    "Show Filer Panel",
                    MenuAction::ToggleFilerPanel,
                    self.settings.show_filer_panel,
                ));
                out.push(check_entry(
                    "Show Sender Panel",
                    MenuAction::ToggleSenderPanel,
                    self.settings.show_sender_panel,
                ));
                out.push(entry("Reset Panel Layout", MenuAction::ResetPanelLayout));
                out.push(sep());
                for mode in ThemeMode::ALL {
                    out.push(check_entry(
                        match mode {
                            ThemeMode::Dark => "Dark",
                            ThemeMode::Light => "Light",
                            ThemeMode::SerialxDark => "Dark (serialX)",
                            ThemeMode::SerialxLight => "Light (serialX)",
                        },
                        MenuAction::Theme(mode),
                        self.settings.theme == mode,
                    ));
                }
                out.push(sep());
                out.push(check_entry(
                    "English",
                    MenuAction::Language("en"),
                    self.settings.ui_language == "en",
                ));
                out.push(check_entry(
                    "中文",
                    MenuAction::Language("zh-CN"),
                    self.settings.ui_language == "zh-CN",
                ));
                out.push(sep());
                out.push(check_entry(
                    "Copy on Select",
                    MenuAction::ToggleCopyOnSelect,
                    self.settings.copy_on_select,
                ));
                out.push(check_entry(
                    "Paste Warning",
                    MenuAction::TogglePasteWarning,
                    self.settings.paste_warning,
                ));
                out.push(check_entry(
                    "Command Suggestions",
                    MenuAction::ToggleSuggestions,
                    self.settings.suggestions_enabled,
                ));
                out.push(check_entry(
                    "Confirm on Quit",
                    MenuAction::ToggleQuitConfirm,
                    self.settings.quit_confirm,
                ));
                out.push(check_entry(
                    "Right Click Opens Menu",
                    MenuAction::RightClick("menu"),
                    self.settings.right_click == "menu",
                ));
                out.push(sep());
                let gutter = match (self.settings.show_line_numbers, self.settings.show_timestamps) {
                    (true, true) => GutterMode::Both,
                    (true, false) => GutterMode::Line,
                    (false, true) => GutterMode::Time,
                    (false, false) => GutterMode::Off,
                };
                out.push(check_entry(
                    "Gutter: Line + Time",
                    MenuAction::Gutter(GutterMode::Both),
                    gutter == GutterMode::Both,
                ));
                out.push(check_entry(
                    "Gutter: Line Numbers",
                    MenuAction::Gutter(GutterMode::Line),
                    gutter == GutterMode::Line,
                ));
                out.push(check_entry(
                    "Gutter: Timestamps",
                    MenuAction::Gutter(GutterMode::Time),
                    gutter == GutterMode::Time,
                ));
                out.push(check_entry(
                    "Gutter: Off",
                    MenuAction::Gutter(GutterMode::Off),
                    gutter == GutterMode::Off,
                ));
            }
            MenuId::Help => {
                out.push(entry("About EdgeTerm", MenuAction::About));
            }
        }
        out
    }

    fn render_menu_dropdown(&self, menu: MenuId, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut panel = div()
            .absolute()
            .top(px(MENU_H))
            .left(px(0.0))
            .min_w(px(230.0))
            .py_1()
            .rounded_sm()
            .bg(rgb(theme.menu_bg))
            .border_1()
            .border_color(rgb(theme.menu_border))
            .shadow_lg()
            .flex()
            .flex_col();
        for item in self.menu_entries(menu) {
            if item.separator {
                panel = panel.child(
                    div()
                        .h(px(1.0))
                        .my_1()
                        .mx_2()
                        .bg(rgb(theme.border)),
                );
                continue;
            }
            let Some(action) = item.action else {
                continue;
            };
            let mut row = div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .text_size(px(12.0))
                .text_color(rgb(theme.fg))
                .cursor_pointer()
                .hover(move |style| style.bg(rgb(theme.bg_hover)))
                .clickable(cx.listener(move |this, _, window, cx| {
                    this.perform_menu_action(action, window, cx);
                }));
            row = row.child(
                div()
                    .w(px(12.0))
                    .text_color(rgb(theme.accent))
                    .child(match item.checked {
                        Some(true) => "✓",
                        _ => "",
                    }),
            );
            row = row.child(div().flex_grow(1.0).child(item.label));
            if let Some(shortcut) = item.shortcut {
                row = row.child(
                    div()
                        .text_color(rgb(theme.fg_faint))
                        .text_size(px(11.0))
                        .child(shortcut),
                );
            }
            panel = panel.child(row);
        }
        panel
    }

    fn render_menu_bar(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut bar = div()
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .h(px(MENU_H))
            .bg(rgb(theme.bg_panel))
            .border_b_1()
            .border_color(rgb(theme.border))
            .child(
                div()
                    .mr_2()
                    .text_color(rgb(theme.accent))
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("EdgeTerm"),
            );
        let menus = [
            ("File", MenuId::File),
            ("Session", MenuId::Session),
            ("Edit", MenuId::Edit),
            ("Search", MenuId::Search),
            ("View", MenuId::View),
            ("Help", MenuId::Help),
        ];
        for (label, id) in menus {
            let open = self.open_menu == Some(id);
            let mut wrapper = div().relative().child(menu_button(label, id, theme, open, cx));
            if open {
                wrapper = wrapper.child(self.render_menu_dropdown(id, theme, cx));
            }
            bar = bar.child(wrapper);
        }
        bar = bar.child(div().flex_grow(1.0));
        let title = self
            .active_session()
            .map(|session| format!("{} — {}", session.title(), session.address()))
            .unwrap_or_else(|| "EdgeTerm".to_string());
        bar.child(
            div()
                .text_color(rgb(theme.fg_dim))
                .text_size(px(11.0))
                .truncate()
                .child(title),
        )
    }

    pub fn profile_context_menu(&mut self, id: String, x: f32, y: f32, cx: &mut Context<Self>) {
        let Some(profile) = self.profiles.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        self.context_menu = Some(ContextMenu {
            x,
            y,
            items: vec![
                ContextItem {
                    label: format!("Open {}", profile.name),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::ProfileConnect(id.clone()),
                },
                ContextItem {
                    label: "Edit Session...".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::ProfileEdit(id.clone()),
                },
                ContextItem {
                    label: "Duplicate".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::ProfileDuplicate(id.clone()),
                },
                ContextItem {
                    label: "Delete".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::ProfileDelete(id),
                },
            ],
        });
        cx.notify();
    }

    pub fn group_context_menu(&mut self, id: String, x: f32, y: f32, cx: &mut Context<Self>) {
        self.context_menu = Some(ContextMenu {
            x,
            y,
            items: vec![
                ContextItem {
                    label: "New Session...".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::GroupNewProfile(id.clone()),
                },
                ContextItem {
                    label: "New Subgroup...".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::GroupNewSubgroup(id.clone()),
                },
                ContextItem {
                    label: "Rename Group...".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::GroupEdit(id.clone()),
                },
                ContextItem {
                    label: "Delete Group".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::GroupDelete(id),
                },
            ],
        });
        cx.notify();
    }

    fn render_profile_row(&self, profile: &edgeterm_core::model::SessionProfile, theme: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = profile.id.clone();
        let open_id = id.clone();
        let menu_id = id.clone();
        let edit_id = id.clone();
        let dup_id = id.clone();
        let color = profile
            .color
            .as_deref()
            .and_then(crate::state::color_hex_to_u32)
            .unwrap_or(theme.fg_faint);
        let active = self
            .active_session()
            .map(|session| {
                (!profile.id.is_empty() && session.profile.id == profile.id)
                    || (profile.id.is_empty() && session.profile.name == profile.name)
            })
            .unwrap_or(false);
        let bg = if active { theme.bg_active } else { theme.bg_panel };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(bg))
            .cursor_pointer()
            .hover(move |style| style.bg(rgb(theme.bg_hover)))
            .clickable(cx.listener(move |this, _, _, cx| {
                this.open_profile_by_id(&open_id, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.profile_context_menu(
                        menu_id.clone(),
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        cx,
                    );
                }),
            )
            .child(dot(color))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_grow(1.0)
                    .min_w(px(0.0))
                    .child(
                        div()
                            .text_color(rgb(theme.fg))
                            .text_size(px(12.0))
                            .truncate()
                            .child(profile.name.clone()),
                    )
                    .child(muted(profile.address(), theme)),
            )
            .child(
                small_button("✎", theme).clickable(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.edit_profile(&edit_id, cx);
                })),
            )
            .child(
                small_button("⧉", theme).clickable(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.duplicate_profile(&dup_id, cx);
                })),
            )
            .child(
                small_button("⋯", theme).clickable(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.profile_context_menu(
                        id.clone(),
                        this.window_size.0 * 0.35,
                        this.window_size.1 * 0.35,
                        cx,
                    );
                })),
            )
    }

    fn render_group_node(
        &self,
        kind: SessionKind,
        group_id: &str,
        depth: usize,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(group) = self.groups.iter().find(|g| g.id == group_id) else {
            return div();
        };
        let collapsed = self.collapsed_groups.contains(group_id);
        let gid = group.id.clone();
        let add_id = group.id.clone();
        let menu_id = group.id.clone();
        let arrow = if collapsed { "▸" } else { "▾" };
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_1()
            .py_1()
            .rounded_sm()
            .cursor_pointer()
            .hover(move |style| style.bg(rgb(theme.bg_hover)))
            .clickable(cx.listener(move |this, _, _, cx| {
                this.toggle_group_collapsed(&gid, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.group_context_menu(
                        menu_id.clone(),
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        cx,
                    );
                }),
            )
            .child(
                div()
                    .text_color(rgb(theme.fg_faint))
                    .text_size(px(10.0))
                    .child(arrow),
            )
            .child(
                div()
                    .flex_grow(1.0)
                    .text_color(rgb(theme.fg_dim))
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .truncate()
                    .child(group.name.clone()),
            )
            .child(
                small_button("＋", theme).clickable(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(group) = this.groups.iter().find(|g| g.id == add_id).cloned() {
                        this.open_session_dialog(None, group.kind, Some(group.id), cx);
                    }
                })),
            );
        let mut col = div().flex().flex_col().child(header);
        if !collapsed && depth < 4 {
            let subgroups: Vec<String> = self
                .groups
                .iter()
                .filter(|g| g.kind == kind && g.parent_id.as_deref() == Some(group_id))
                .map(|g| g.id.clone())
                .collect();
            for subgroup in subgroups {
                col = col.child(
                    div()
                        .pl(px(10.0))
                        .child(self.render_group_node(kind, &subgroup, depth + 1, theme, cx)),
                );
            }
            for profile in self.profiles_in_group(kind, Some(group_id)) {
                col = col.child(
                    div()
                        .pl(px(12.0))
                        .child(self.render_profile_row(profile, theme, cx)),
                );
            }
        }
        col
    }

    fn render_session_panel(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut list = div().flex().flex_col().gap_1().p_2();
        list = list.child(
            div()
                .flex()
                .flex_row()
                .gap_1()
                .child(
                    ui_button(self.tr("Quick Local Shell"), theme)
                        .flex_grow(1.0)
                        .text_center()
                        .clickable(cx.listener(|this, _, _, cx| {
                            this.open_quick_local_shell(cx);
                        })),
                )
                .child(
                    ui_button("＋", theme).clickable(cx.listener(|this, _, _, cx| {
                        this.request_new_session(cx);
                    })),
                ),
        );
        for kind in [
            SessionKind::Local,
            SessionKind::Ssh,
            SessionKind::Sftp,
            SessionKind::Ftp,
            SessionKind::Telnet,
            SessionKind::Serial,
        ] {
            let key = format!("kind:{}", crate::state::kind_key(kind));
            let collapsed = self.collapsed_groups.contains(&key);
            let arrow = if collapsed { "▸" } else { "▾" };
            let toggle_key = key.clone();
            let new_kind = kind;
            list = list.child(
                div()
                    .mt_2()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .px_1()
                    .cursor_pointer()
                    .clickable(cx.listener(move |this, _, _, cx| {
                        if !this.collapsed_groups.remove(&toggle_key) {
                            this.collapsed_groups.insert(toggle_key.clone());
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_color(rgb(theme.fg_faint))
                            .text_size(px(10.0))
                            .child(arrow),
                    )
                    .child(
                        div()
                            .flex_grow(1.0)
                            .text_color(rgb(theme.fg_faint))
                            .text_size(px(10.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(crate::state::kind_label(kind).to_uppercase()),
                    )
                    .child(
                        small_button("＋", theme).clickable(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_session_dialog(None, new_kind, None, cx);
                        })),
                    ),
            );
            if collapsed {
                continue;
            }
            let root_groups: Vec<String> = self
                .groups
                .iter()
                .filter(|g| g.kind == kind && g.parent_id.is_none())
                .map(|g| g.id.clone())
                .collect();
            for group in root_groups {
                list = list.child(self.render_group_node(kind, &group, 0, theme, cx));
            }
            for profile in self.profiles_in_group(kind, None) {
                list = list.child(self.render_profile_row(profile, theme, cx));
            }
            let empty = self.profiles_in_group(kind, None).is_empty()
                && !self.groups.iter().any(|g| g.kind == kind);
            if empty {
                list = list.child(
                    div()
                        .pl(px(12.0))
                        .text_color(rgb(theme.fg_faint))
                        .text_size(px(11.0))
                        .child(self.tr("No saved sessions")),
                );
            }
        }
        list = list.child(div().h(px(6.0)));
        list = list.child(
            div().flex().flex_row().gap_1().child(
                ui_button(self.tr("New Group"), theme)
                    .flex_grow(1.0)
                    .text_center()
                    .clickable(cx.listener(|this, _, _, cx| {
                        this.open_group_name_dialog(SessionKind::Ssh, None, None, None, cx);
                    })),
            ),
        );
        div()
            .w(px(PANEL_W))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(theme.bg_panel))
            .border_r_1()
            .border_color(rgb(theme.border))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(rgb(theme.border))
                    .child(
                        div()
                            .flex_grow(1.0)
                            .text_color(rgb(theme.fg_dim))
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(self.tr("Sessions")),
                    )
                    .child(
                        small_button("⟳", theme).clickable(cx.listener(|this, _, _, cx| {
                            this.refresh_profiles();
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .id("session-scroll")
                    .flex_grow(1.0)
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .child(list),
            )
    }

    fn render_status_bar(&self, theme: Theme) -> Div {
        let active = self.active_session();
        let left = active
            .map(|session| {
                format!(
                    "{}  ·  {}  ·  {}",
                    session.title(),
                    session.state.label(),
                    session.address()
                )
            })
            .unwrap_or_else(|| "No session".to_string());
        let transfers: Vec<String> = self
            .transfers
            .values()
            .filter(|transfer| !transfer.done)
            .map(|transfer| {
                let pct = if transfer.total > 0 {
                    (transfer.transferred * 100 / transfer.total).min(100)
                } else {
                    0
                };
                format!("{} {pct}%", transfer.label)
            })
            .collect();
        let right = if !transfers.is_empty() {
            transfers.join("  ·  ")
        } else if let Some(status) = self.schedule_status() {
            status
        } else if let Some(toast) = &self.toast {
            toast.clone()
        } else {
            format!(
                "{} · {} session{}",
                self.settings.theme.label(),
                self.sessions.len(),
                if self.sessions.len() == 1 { "" } else { "s" }
            )
        };
        div()
            .h(px(STATUS_H))
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .px_3()
            .bg(rgb(theme.bg_panel))
            .border_t_1()
            .border_color(rgb(theme.border))
            .text_size(px(11.0))
            .text_color(rgb(theme.fg_dim))
            .child(div().flex_grow(1.0).truncate().child(left))
            .child(div().text_color(rgb(theme.fg_faint)).truncate().child(right))
    }

    fn render_toast(&self, theme: Theme) -> Option<Div> {
        let toast = self.toast.as_ref()?;
        Some(
            div()
                .absolute()
                .right(px(18.0))
                .bottom(px(STATUS_H + 12.0))
                .max_w(px(460.0))
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(theme.menu_bg))
                .border_1()
                .border_color(rgb(theme.accent))
                .shadow_lg()
                .text_color(rgb(theme.fg))
                .text_size(px(12.0))
                .child(toast.clone()),
        )
    }

    fn render_workspace_frame(&self, theme: Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let center = self.render_workspace(theme, window, cx);
        let mut col = div()
            .flex_grow(1.0)
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .child(center);
        if self.settings.show_sender_panel {
            col = col.child(
                div()
                    .h(px(SENDER_H))
                    .flex_shrink_0()
                    .child(self.render_sender_panel(theme, cx)),
            );
        }
        col.into_any_element()
    }

    fn render_filer_panel_if_needed(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        if !self.settings.show_filer_panel || self.active_is_file_session() {
            return None;
        }
        Some(
            div()
                .w(px(FILER_W))
                .flex_shrink_0()
                .h_full()
                .child(self.render_filer_panel(theme, cx)),
        )
    }

    fn render_backdrop(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.open_menu.is_none() && self.context_menu.is_none() {
            return None;
        }
        Some(
            div()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .size_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if this.context_menu.is_some() {
                            this.context_menu = None;
                        } else {
                            this.open_menu = None;
                        }
                        cx.notify();
                    }),
                ),
        )
    }

    fn render_context_menu(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let menu = self.context_menu.as_ref()?;
        let mut panel = div()
            .absolute()
            .left(px(menu.x.min(self.window_size.0 - 220.0).max(4.0)))
            .top(px(menu.y.min(self.window_size.1 - 40.0).max(4.0)))
            .min_w(px(200.0))
            .py_1()
            .rounded_sm()
            .bg(rgb(theme.menu_bg))
            .border_1()
            .border_color(rgb(theme.menu_border))
            .shadow_lg()
            .flex()
            .flex_col();
        for item in &menu.items {
            let action = item.action.clone();
            let disabled = item.disabled;
            let fg = if disabled { theme.fg_faint } else { theme.fg };
            let mut row = div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .text_size(px(12.0))
                .text_color(rgb(fg))
                .cursor_pointer()
                .child(div().flex_grow(1.0).child(item.label.clone()));
            if let Some(shortcut) = &item.shortcut {
                row = row.child(
                    div()
                        .text_color(rgb(theme.fg_faint))
                        .text_size(px(11.0))
                        .child(shortcut.clone()),
                );
            }
            let row: AnyElement = if !disabled {
                row.hover(move |style| style.bg(rgb(theme.bg_hover)))
                    .clickable(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.perform_context_action(action.clone(), cx);
                    }))
                    .into_any_element()
            } else {
                row.into_any_element()
            };
            panel = panel.child(row);
        }
        Some(panel)
    }
}

impl Render for EdgeTermApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        reset_click_ids();
        let theme = self.theme();
        self.update_window_size(window, cx);

        let mut root = div()
            .id("edgeterm-root")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme.bg_app))
            .text_color(rgb(theme.fg))
            .font_family(
                self.settings
                    .font_family
                    .clone()
                    .unwrap_or_else(|| "monospace".to_string()),
            )
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.on_key_down(event, window, cx);
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(id) = this.selecting.clone() {
                    this.terminal_mouse_move(
                        &id,
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        cx,
                    );
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if let Some(id) = this.selecting.clone() {
                        this.terminal_mouse_up(&id, cx);
                    }
                }),
            )
            .child(self.render_menu_bar(theme, cx));

        let mut middle = div()
            .flex()
            .flex_row()
            .flex_grow(1.0)
            .min_h(px(0.0));
        if self.settings.show_session_panel {
            middle = middle.child(self.render_session_panel(theme, cx));
        }
        middle = middle.child(self.render_workspace_frame(theme, window, cx));
        if let Some(filer) = self.render_filer_panel_if_needed(theme, cx) {
            middle = middle.child(filer);
        }
        root = root.child(middle);
        root = root.child(self.render_status_bar(theme));

        if let Some(backdrop) = self.render_backdrop(cx) {
            root = root.child(backdrop);
        }
        if let Some(toast) = self.render_toast(theme) {
            root = root.child(toast);
        }
        if let Some(menu) = self.render_context_menu(theme, cx) {
            root = root.child(menu);
        }
        if self.find.open {
            root = root.child(self.render_find_overlay(theme, cx));
        }
        if self.dialog.is_some() {
            root = root.child(self.render_dialog(theme, cx));
        }
        if self.open_menu.is_some() {
            // The dropdown itself is rendered by the menu bar wrapper; this
            // transparent layer keeps it above the workspace.
            root = root.child(div().absolute().top(px(0.0)).left(px(0.0)).size_full());
        }
        root
    }
}
