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

use crate::panel_dock::{DockSlot, PanelName};
use crate::state::{
    ContextAction, ContextItem, ContextMark, ContextMenu, EdgeTermApp, GutterMode, MenuAction,
    MenuId, MENU_H,
};
use crate::theme::{Theme, ThemeMode};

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

fn menu_button(
    label: SharedString,
    id: MenuId,
    theme: Theme,
    open: bool,
    cx: &mut Context<EdgeTermApp>,
) -> Stateful<Div> {
    let bg = if open { theme.bg_active } else { theme.bg_panel };
    div()
        .id(next_click_id())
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
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            if *hovered
                && this.open_menu.is_some()
                && this.open_menu != Some(id)
                && this.dialog.is_none()
            {
                this.open_menu = Some(id);
                this.open_submenu = None;
                cx.notify();
            }
        }))
        .clickable(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.open_menu = if this.open_menu == Some(id) {
                None
            } else {
                Some(id)
            };
            this.open_submenu = None;
            this.context_menu = None;
            cx.notify();
        }))
        .child(label.to_string())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuMark {
    Check,
    Radio,
}

#[derive(Clone)]
struct MenuEntry {
    label: SharedString,
    action: Option<MenuAction>,
    shortcut: Option<String>,
    checked: Option<bool>,
    mark: Option<MenuMark>,
    disabled: bool,
    separator: bool,
    children: Vec<MenuEntry>,
}

fn entry(label: impl Into<SharedString>, action: MenuAction) -> MenuEntry {
    MenuEntry {
        label: label.into(),
        action: Some(action),
        shortcut: None,
        checked: None,
        mark: None,
        disabled: false,
        separator: false,
        children: Vec::new(),
    }
}

fn check_entry(label: impl Into<SharedString>, action: MenuAction, checked: bool) -> MenuEntry {
    MenuEntry {
        label: label.into(),
        action: Some(action),
        shortcut: None,
        checked: Some(checked),
        mark: Some(MenuMark::Check),
        disabled: false,
        separator: false,
        children: Vec::new(),
    }
}

fn radio_entry(label: impl Into<SharedString>, action: MenuAction, checked: bool) -> MenuEntry {
    MenuEntry {
        label: label.into(),
        action: Some(action),
        shortcut: None,
        checked: Some(checked),
        mark: Some(MenuMark::Radio),
        disabled: false,
        separator: false,
        children: Vec::new(),
    }
}

fn submenu(label: impl Into<SharedString>, children: Vec<MenuEntry>) -> MenuEntry {
    MenuEntry {
        label: label.into(),
        action: None,
        shortcut: None,
        checked: None,
        mark: None,
        disabled: false,
        separator: false,
        children,
    }
}

fn sep() -> MenuEntry {
    MenuEntry {
        label: "".into(),
        action: None,
        shortcut: None,
        checked: None,
        mark: None,
        disabled: false,
        separator: true,
        children: Vec::new(),
    }
}

impl MenuEntry {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl EdgeTermApp {
    fn active_has_terminal(&self) -> bool {
        self.active_session()
            .map(|session| {
                !session.is_file_session()
                    && matches!(
                        session.state,
                        crate::state::ConnState::Connected | crate::state::ConnState::Connecting
                    )
            })
            .unwrap_or(false)
    }

    fn menu_entries(&self, menu: MenuId) -> Vec<MenuEntry> {
        let shortcuts = &self.settings.shortcuts;
        let with_shortcut = |mut e: MenuEntry, id: &str| {
            e.shortcut = Some(shortcuts.label(id)).filter(|s| !s.is_empty());
            e
        };
        let active_id = self.active_session_id();
        let active_state = self.active_session().map(|s| s.state);
        let active_is_file = self.active_is_file_session();
        let can_reveal = self
            .active_session()
            .map(|session| {
                !(session.profile.kind == SessionKind::Ssh && !session.supports_remote_files())
                    && !session.is_file_session()
            })
            .unwrap_or(false);
        let gutter = match (self.settings.show_line_numbers, self.settings.show_timestamps) {
            (true, true) => GutterMode::Both,
            (true, false) => GutterMode::Line,
            (false, true) => GutterMode::Time,
            (false, false) => GutterMode::Off,
        };
        let mut out = Vec::new();
        match menu {
            MenuId::Session => {
                out.push(with_shortcut(
                    entry(self.tr("New Session..."), MenuAction::NewSession),
                    "newSession",
                ));
                out.push(sep());
                out.push(with_shortcut(
                    entry(self.tr("Previous Session"), MenuAction::PrevTab),
                    "prevTab",
                ));
                out.push(with_shortcut(
                    entry(self.tr("Next Session"), MenuAction::NextTab),
                    "nextTab",
                ));
                out.push(with_shortcut(
                    entry(self.tr("Previous Pane"), MenuAction::PrevPane),
                    "prevPane",
                ));
                out.push(with_shortcut(
                    entry(self.tr("Next Pane"), MenuAction::NextPane),
                    "nextPane",
                ));
                out.push(sep());
                let reconnect = matches!(
                    active_state,
                    Some(crate::state::ConnState::Closed | crate::state::ConnState::Error)
                );
                let connection_entry = if reconnect {
                    entry(self.tr("Reconnect Session"), MenuAction::Reconnect)
                } else {
                    entry(self.tr("Disconnect Session"), MenuAction::Disconnect)
                }
                .disabled(active_id.is_none());
                out.push(connection_entry);
                out.push(
                    with_shortcut(
                        entry(self.tr("Close Session"), MenuAction::CloseSession),
                        "closeSession",
                    )
                    .disabled(active_id.is_none()),
                );
                out.push(submenu(
                    self.tr("File Transfer"),
                    vec![
                        entry(self.tr("Send via XMODEM..."), MenuAction::XmodemSend(128))
                            .disabled(!self.active_has_terminal()),
                        entry(self.tr("Send via XMODEM-1K..."), MenuAction::XmodemSend(1024))
                            .disabled(!self.active_has_terminal()),
                        entry(
                            self.tr("Receive via XMODEM..."),
                            MenuAction::XmodemReceive,
                        )
                        .disabled(!self.active_has_terminal()),
                        entry(self.tr("Cancel Transfer"), MenuAction::CancelTransfer)
                            .disabled(!self.active_has_terminal()),
                    ],
                ));
                out.push(sep());
                out.push(submenu(
                    self.tr("Timestamp & Line"),
                    vec![
                        radio_entry(
                            self.tr("Timestamp + Line Number"),
                            MenuAction::Gutter(GutterMode::Both),
                            gutter == GutterMode::Both,
                        ),
                        radio_entry(
                            self.tr("Line Number Only"),
                            MenuAction::Gutter(GutterMode::Line),
                            gutter == GutterMode::Line,
                        ),
                        radio_entry(
                            self.tr("Timestamp Only"),
                            MenuAction::Gutter(GutterMode::Time),
                            gutter == GutterMode::Time,
                        ),
                        radio_entry(
                            self.tr("No Gutter"),
                            MenuAction::Gutter(GutterMode::Off),
                            gutter == GutterMode::Off,
                        ),
                    ],
                ));
                out.push(sep());
                out.push(entry(
                    self.tr("Export Sessions..."),
                    MenuAction::ExportSessions,
                ));
                out.push(entry(
                    self.tr("Import Sessions..."),
                    MenuAction::ImportSessions,
                ));
                out.push(entry(
                    self.tr("Import OpenSSH Config..."),
                    MenuAction::ImportSshConfig,
                ));
            }
            MenuId::Edit => {
                out.push(with_shortcut(
                    entry(self.tr("Copy"), MenuAction::Copy),
                    "copy",
                ));
                out.push(with_shortcut(
                    entry(self.tr("Paste"), MenuAction::Paste),
                    "paste",
                ));
                out.push(with_shortcut(
                    entry(self.tr("Select All"), MenuAction::SelectAll),
                    "selectAll",
                ));
                out.push(sep());
                out.push(check_entry(
                    self.tr("Copy on Select"),
                    MenuAction::ToggleCopyOnSelect,
                    self.settings.copy_on_select,
                ));
                out.push(check_entry(
                    self.tr("Warn Before Multi-line Paste"),
                    MenuAction::TogglePasteWarning,
                    self.settings.paste_warning,
                ));
                out.push(submenu(
                    self.tr("Programs Can Set Clipboard"),
                    vec![
                        radio_entry(
                            self.tr("Ask"),
                            MenuAction::ProgramClipboard("ask"),
                            self.settings.program_clipboard == "ask",
                        ),
                        radio_entry(
                            self.tr("Allow"),
                            MenuAction::ProgramClipboard("allow"),
                            self.settings.program_clipboard == "allow",
                        ),
                        radio_entry(
                            self.tr("Deny"),
                            MenuAction::ProgramClipboard("deny"),
                            self.settings.program_clipboard == "deny",
                        ),
                    ],
                ));
                #[cfg(not(target_os = "macos"))]
                {
                    out.push(submenu(
                        self.tr("Right Click"),
                        vec![
                            radio_entry(
                                self.tr("Show Menu"),
                                MenuAction::RightClick("menu"),
                                self.settings.right_click == "menu",
                            ),
                            radio_entry(
                                self.tr(if self.settings.copy_on_select {
                                    "Paste"
                                } else {
                                    "Copy or Paste"
                                }),
                                MenuAction::RightClick("copyPaste"),
                                self.settings.right_click == "copyPaste",
                            ),
                        ],
                    ));
                }
                out.push(sep());
                out.push(with_shortcut(
                    entry(self.tr("Clear Buffer"), MenuAction::ClearBuffer),
                    "clear",
                ));
                out.push(sep());
                out.push(check_entry(
                    self.tr("Command Suggestions"),
                    MenuAction::ToggleSuggestions,
                    self.settings.suggestions_enabled,
                ));
                out.push(entry(
                    self.tr("Clear Command History..."),
                    MenuAction::ClearHistory,
                ));
            }
            MenuId::Search => {
                out.push(with_shortcut(
                    entry(self.tr("Find..."), MenuAction::Find),
                    "find",
                ));
                out.push(with_shortcut(
                    entry(self.tr("Find Next"), MenuAction::FindNext),
                    "findNext",
                ));
            }
            MenuId::View => {
                out.push(
                    with_shortcut(
                        check_entry(
                            self.tr("Session"),
                            MenuAction::ToggleSessionsPanel,
                            self.settings.show_session_panel,
                        ),
                        "panelSessions",
                    ),
                );
                out.push(with_shortcut(
                    check_entry(
                        self.tr("Filer"),
                        MenuAction::ToggleFilerPanel,
                        self.settings.show_filer_panel,
                    ),
                    "panelFiler",
                ));
                out.push(with_shortcut(
                    check_entry(
                        self.tr("Sender"),
                        MenuAction::ToggleSenderPanel,
                        self.settings.show_sender_panel,
                    ),
                    "panelSender",
                ));
                let mut layout_entries = Vec::new();
                for (index, panel) in PanelName::ALL.into_iter().enumerate() {
                    if index > 0 {
                        layout_entries.push(sep());
                    }
                    for dock in DockSlot::ALL {
                        let label = format!(
                            "{} on {}",
                            self.tr(panel.label()),
                            self.tr(dock.label())
                        );
                        layout_entries.push(radio_entry(
                            label,
                            MenuAction::MovePanel(panel, dock),
                            self.settings.dock_of(panel) == dock,
                        ));
                    }
                }
                layout_entries.push(sep());
                layout_entries.push(entry(
                    self.tr("Reset Panel Layout"),
                    MenuAction::ResetPanelLayout,
                ));
                out.push(submenu(self.tr("Panel Layout"), layout_entries));
                out.push(sep());
                out.push(
                    with_shortcut(
                        entry(self.tr("Split Right"), MenuAction::SplitRight),
                        "splitRight",
                    )
                    .disabled(active_id.is_none()),
                );
                out.push(
                    with_shortcut(
                        entry(self.tr("Split Down"), MenuAction::SplitDown),
                        "splitDown",
                    )
                    .disabled(active_id.is_none()),
                );
                out.push(sep());
                out.push(
                    with_shortcut(
                        entry(
                            self.tr("Reveal Working Directory in Filer"),
                            MenuAction::RevealCwd,
                        ),
                        "revealCwd",
                    )
                    .disabled(!can_reveal || active_is_file),
                );
                out.push(sep());
                out.push(submenu(
                    self.tr("Theme"),
                    ThemeMode::ALL
                        .into_iter()
                        .map(|mode| {
                            radio_entry(
                                self.tr(mode.label()),
                                MenuAction::Theme(mode),
                                self.settings.theme == mode,
                            )
                        })
                        .collect(),
                ));
                out.push(submenu(
                    self.tr("Language"),
                    vec![
                        radio_entry(
                            "English",
                            MenuAction::Language("en"),
                            self.settings.ui_language == "en",
                        ),
                        radio_entry(
                            "简体中文",
                            MenuAction::Language("zh-CN"),
                            self.settings.ui_language == "zh-CN",
                        ),
                    ],
                ));
                out.push(sep());
                out.push(check_entry(
                    self.tr("Confirm Before Quitting"),
                    MenuAction::ToggleQuitConfirm,
                    self.settings.quit_confirm,
                ));
                out.push(entry(
                    self.tr("Display Settings..."),
                    MenuAction::Settings,
                ));
                out.push(entry(
                    self.tr("Keyboard Shortcuts..."),
                    MenuAction::Shortcuts,
                ));
            }
            MenuId::Help => {
                out.push(entry(self.tr("Tutorial"), MenuAction::Tutorial));
                out.push(entry(
                    self.tr("Check for Updates..."),
                    MenuAction::CheckUpdates,
                ));
                out.push(sep());
                out.push(entry(
                    self.tr("Export Settings..."),
                    MenuAction::ExportSettings,
                ));
                out.push(entry(
                    self.tr("Import Settings..."),
                    MenuAction::ImportSettings,
                ));
                out.push(sep());
                out.push(entry(
                    self.tr("Restore Default Settings..."),
                    MenuAction::RestoreDefaultSettings,
                ));
                out.push(sep());
                out.push(entry(self.tr("About EdgeTerm"), MenuAction::About));
            }
        }
        out
    }

    fn render_menu_list(
        &self,
        entries: &[MenuEntry],
        theme: Theme,
        in_submenu: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let show_check = entries.iter().any(|entry| entry.checked.is_some());
        let mut elements = Vec::new();
        for (index, item) in entries.iter().enumerate() {
            if item.separator {
                elements.push(
                    div()
                        .h(px(1.0))
                        .my_1()
                        .mx_2()
                        .bg(rgb(theme.border))
                        .into_any_element(),
                );
                continue;
            }
            if !item.children.is_empty() {
                let open = self.open_submenu == Some(index);
                let fg = if item.disabled {
                    theme.fg_faint
                } else {
                    theme.fg
                };
                let mut row = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .text_size(px(12.0))
                    .text_color(rgb(fg))
                    .when(!item.disabled, |d| d.cursor_pointer())
                    .when(!item.disabled, |d| {
                        d.hover(move |style| style.bg(rgb(theme.bg_hover)))
                    });
                if show_check {
                    row = row.child(div().w(px(14.0)));
                }
                row = row.child(div().flex_grow(1.0).child(item.label.clone()));
                row = row.child(
                    div()
                        .text_color(rgb(theme.fg_faint))
                        .text_size(px(11.0))
                        .child("›"),
                );
                let sub_index = index;
                let mut wrapper = div()
                    .id(next_click_id())
                    .relative()
                    .child(row)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            if this.open_submenu != Some(sub_index) {
                                this.open_submenu = Some(sub_index);
                                cx.notify();
                            }
                        }
                    }));
                if open {
                    wrapper = wrapper.child(
                        self.render_menu_panel(&item.children, theme, true, cx)
                            .absolute()
                            .left(px(228.0))
                            .top(px(-4.0)),
                    );
                }
                elements.push(wrapper.into_any_element());
                continue;
            }
            let disabled = item.disabled;
            let fg = if disabled { theme.fg_faint } else { theme.fg };
            let mut row = div()
                .id(next_click_id())
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .text_size(px(12.0))
                .text_color(rgb(fg))
                .when(!in_submenu, |d| {
                    d.on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if *hovered && this.open_submenu.is_some() {
                            this.open_submenu = None;
                            cx.notify();
                        }
                    }))
                })
                .when(!disabled, |d| d.cursor_pointer());
            if show_check {
                let mark = match (&item.mark, item.checked) {
                    (Some(MenuMark::Radio), Some(true)) => "●",
                    (_, Some(true)) => "✓",
                    _ => "",
                };
                row = row.child(
                    div()
                        .w(px(14.0))
                        .text_color(rgb(theme.accent))
                        .child(mark),
                );
            }
            row = row.child(div().flex_grow(1.0).child(item.label.clone()));
            if let Some(shortcut) = &item.shortcut {
                row = row.child(
                    div()
                        .text_color(rgb(theme.fg_faint))
                        .text_size(px(11.0))
                        .child(shortcut.clone()),
                );
            }
            if let Some(action) = item.action.filter(|_| !disabled) {
                elements.push(
                    row.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .hover(move |style| style.bg(rgb(theme.bg_hover)))
                    .clickable(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.perform_menu_action(action, window, cx);
                    }))
                    .into_any_element(),
                );
            } else {
                elements.push(row.into_any_element());
            }
        }
        elements
    }

    fn render_menu_panel(
        &self,
        entries: &[MenuEntry],
        theme: Theme,
        in_submenu: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut panel = div()
            .min_w(px(230.0))
            .py_1()
            .rounded_sm()
            .bg(rgb(theme.menu_bg))
            .border_1()
            .border_color(rgb(theme.menu_border))
            .shadow_lg()
            .flex()
            .flex_col();
        for row in self.render_menu_list(entries, theme, in_submenu, cx) {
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
            (self.tr("Session").to_string(), MenuId::Session),
            (self.tr("Edit").to_string(), MenuId::Edit),
            (self.tr("Search").to_string(), MenuId::Search),
            (self.tr("View").to_string(), MenuId::View),
            (self.tr("Help").to_string(), MenuId::Help),
        ];
        for (label, id) in menus {
            let open = self.open_menu == Some(id);
            let anchors = self.menu_anchors.clone();
            let wrapper = div()
                .relative()
                .child(menu_button(label.into(), id, theme, open, cx))
                .on_children_prepainted(move |bounds, _, _| {
                    if let Some(bounds) = bounds.first().copied() {
                        anchors.lock().insert(id, bounds);
                    }
                });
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
                
                    separator: false,
                    checked: None,
                    mark: None,
                },
                ContextItem {
                    label: "Edit Session...".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::ProfileEdit(id.clone()),
                
                    separator: false,
                    checked: None,
                    mark: None,
                },
                ContextItem {
                    label: "Duplicate".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::ProfileDuplicate(id.clone()),
                
                    separator: false,
                    checked: None,
                    mark: None,
                },
                ContextItem {
                    label: "Delete".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::ProfileDelete(id),
                
                    separator: false,
                    checked: None,
                    mark: None,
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
                
                    separator: false,
                    checked: None,
                    mark: None,
                },
                ContextItem {
                    label: "New Subgroup...".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::GroupNewSubgroup(id.clone()),
                
                    separator: false,
                    checked: None,
                    mark: None,
                },
                ContextItem {
                    label: "Rename Group...".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::GroupEdit(id.clone()),
                
                    separator: false,
                    checked: None,
                    mark: None,
                },
                ContextItem {
                    label: "Delete Group".into(),
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::GroupDelete(id),
                
                    separator: false,
                    checked: None,
                    mark: None,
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

    pub(crate) fn render_session_panel(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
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
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme.bg_panel))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(rgb(theme.border))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            this.begin_panel_drag(
                                PanelName::Sessions,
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
                                PanelName::Sessions,
                                f32::from(event.position.x),
                                f32::from(event.position.y),
                                cx,
                            );
                        }),
                    )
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

    fn render_toast(&self, theme: Theme) -> Option<Div> {
        let toast = self.toast.as_ref()?;
        Some(
            div()
                .absolute()
                .right(px(18.0))
                .bottom(px(12.0))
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
        div()
            .flex_grow(1.0)
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .child(center)
            .into_any_element()
    }

    fn render_dock_with_size(
        &self,
        dock: DockSlot,
        panels: &[PanelName],
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let width = self.dock_side_width();
        let height = self.bottom_dock_height();
        let inner = self.render_dock_area(dock, panels, theme, cx);
        match dock {
            DockSlot::Left | DockSlot::Right => div()
                .w(px(width))
                .h_full()
                .flex_shrink_0()
                .min_h(px(0.0))
                .flex()
                .flex_col()
                .child(inner),
            DockSlot::Bottom => div()
                .h(px(height))
                .w_full()
                .flex_shrink_0()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .child(inner),
        }
    }

    fn render_app_body(&self, theme: Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let left = self.dock_panels(DockSlot::Left);
        let right = self.dock_panels(DockSlot::Right);
        let bottom = self.dock_panels(DockSlot::Bottom);

        let mut main = div()
            .flex()
            .flex_row()
            .flex_grow(1.0)
            .min_w(px(0.0))
            .min_h(px(0.0));
        if !left.is_empty() {
            main = main
                .child(self.render_dock_with_size(DockSlot::Left, &left, theme, cx))
                .child(self.render_dock_splitter(DockSlot::Left, theme, cx));
        }
        main = main.child(self.render_workspace_frame(theme, window, cx));
        if !right.is_empty() {
            main = main
                .child(self.render_dock_splitter(DockSlot::Right, theme, cx))
                .child(self.render_dock_with_size(DockSlot::Right, &right, theme, cx));
        }

        let mut body = div()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .min_h(px(0.0))
            .child(main);
        if !bottom.is_empty() {
            body = body
                .child(self.render_dock_splitter(DockSlot::Bottom, theme, cx))
                .child(self.render_dock_with_size(DockSlot::Bottom, &bottom, theme, cx));
        }
        body
    }

    fn render_context_menu(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.context_menu.as_ref()?;
        let max_x = (self.window_size.0 - 220.0).max(4.0);
        let max_y = (self.window_size.1 - 60.0).max(4.0);
        let mut panel = div()
            .id(next_click_id())
            .absolute()
            .left(px(menu.x.min(max_x).max(4.0)))
            .top(px(menu.y.min(max_y).max(4.0)))
            .min_w(px(200.0))
            .py_1()
            .rounded_sm()
            .bg(rgb(theme.menu_bg))
            .border_1()
            .border_color(rgb(theme.menu_border))
            .shadow_lg()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .on_mouse_down(MouseButton::Right, cx.listener(|_, _, _, cx| cx.stop_propagation()));
        let show_check = menu.items.iter().any(|item| item.checked.is_some());
        for item in &menu.items {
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
                .text_color(rgb(fg));
            if show_check {
                let mark = match (&item.mark, item.checked) {
                    (Some(ContextMark::Radio), Some(true)) => "●",
                    (_, Some(true)) => "✓",
                    _ => "",
                };
                row = row.child(
                    div()
                        .w(px(14.0))
                        .text_color(rgb(theme.accent))
                        .child(mark),
                );
            }
            row = row.child(div().flex_grow(1.0).child(item.label.clone()));
            if let Some(shortcut) = &item.shortcut {
                row = row.child(
                    div()
                        .text_color(rgb(theme.fg_faint))
                        .text_size(px(11.0))
                        .child(shortcut.clone()),
                );
            }
            let row: AnyElement = if !disabled {
                row.id(next_click_id())
                    .cursor_pointer()
                    .hover(move |style| style.bg(rgb(theme.bg_hover)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.perform_context_action(action.clone(), cx);
                    }))
                    .into_any_element()
            } else {
                row.into_any_element()
            };
            panel = panel.child(row);
        }
        Some(panel.into_any_element())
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
                if this.drag.is_some() {
                    this.drag_mouse_move(
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        cx,
                    );
                }
                if this.tab_drag.is_some() {
                    this.tab_drag_mouse_move(
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        cx,
                    );
                }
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
                    if this.drag.is_some() {
                        this.drag_mouse_up(cx);
                    }
                    if this.tab_drag.is_some() {
                        this.tab_drag_mouse_up(cx);
                    }
                    if let Some(id) = this.selecting.clone() {
                        this.terminal_mouse_up(&id, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.context_menu.is_some() || this.open_menu.is_some() {
                        this.context_menu = None;
                        this.open_menu = None;
                        this.open_submenu = None;
                        cx.notify();
                    }
                }),
            )
            .child(self.render_menu_bar(theme, cx));

        root = root.child(self.render_app_body(theme, window, cx));

        if let Some(id) = self.open_menu {
            let entries = self.menu_entries(id);
            let left = self
                .menu_anchors
                .lock()
                .get(&id)
                .map(|bounds| f32::from(bounds.left()))
                .unwrap_or(8.0);
            let max_left = (self.window_size.0 - 240.0).max(4.0);
            root = root.child(
                self.render_menu_panel(&entries, theme, false, cx)
                    .absolute()
                    .top(px(MENU_H))
                    .left(px(left.min(max_left).max(4.0))),
            );
        }
        if let Some(ghost) = self.render_tab_drag_ghost(theme) {
            root = root.child(ghost);
        }
        if let Some(toast) = self.render_toast(theme) {
            root = root.child(toast);
        }
        if let Some(menu) = self.render_context_menu(theme, cx) {
            root = root.child(menu);
        }
        if let Some(overlay) = self.render_panel_drop_overlay(theme) {
            root = root.child(overlay);
        }
        if self.find.open {
            root = root.child(self.render_find_overlay(theme, cx));
        }
        if self.dialog.is_some() {
            root = root.child(self.render_dialog(theme, cx));
        }
        root
    }
}
