//! File browser rendering shared by the Filer side panel and the dual-pane
//! SFTP/FTP workspace.

use gpui::prelude::*;
use gpui::{AnyElement, Context, MouseButton, MouseDownEvent, div, px, rgb};

use edgeterm_core::model::{FileEntry, SessionKind};

use crate::state::{
    BrowserState, ContextAction, ContextItem, ContextMenu, EdgeTermApp, FILER_W, FileItem,
    SessionUi, SideRef, format_bytes,
};
use crate::theme::Theme;
use crate::ui::{ClickExt, muted, small_button, ui_button};

impl EdgeTermApp {
    pub fn file_context_menu(
        &mut self,
        side: SideRef,
        item: Option<FileItem>,
        x: f32,
        y: f32,
        cx: &mut Context<Self>,
    ) {
        let remote = self.side_is_remote(&side);
        let mut items = Vec::new();
        if let Some(item) = item {
            items.push(ContextItem {
                label: if item.is_dir {
                    format!("Open {}", item.name)
                } else {
                    format!("Download {}", item.name)
                },
                shortcut: None,
                disabled: false,
                action: ContextAction::FileOpen(side.clone(), item.clone()),

                separator: false,
                checked: None,
                mark: None,
                children: Vec::new(),
                indent: 0,
            });
            if !remote && !item.is_dir {
                let recent = &self.settings.open_with_apps;
                let mut children = Vec::new();
                for app in recent {
                    children.push(ContextItem {
                        label: app.clone(),
                        shortcut: None,
                        disabled: false,
                        action: ContextAction::FileOpenWith(
                            side.clone(),
                            item.clone(),
                            app.clone(),
                        ),
                        separator: false,
                        checked: None,
                        mark: None,
                        children: Vec::new(),
                        indent: 0,
                    });
                }
                children.push(ContextItem {
                    label: if recent.is_empty() {
                        "Open With…".into()
                    } else {
                        "Other…".into()
                    },
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::FileOpenWithDialog(side.clone(), item.clone()),
                    separator: false,
                    checked: None,
                    mark: None,
                    children: Vec::new(),
                    indent: 0,
                });
                items.push(ContextItem {
                    label: if recent.is_empty() {
                        "Open With".into()
                    } else {
                        "Open With".into()
                    },
                    shortcut: None,
                    disabled: false,
                    action: ContextAction::FileOpenWithDialog(side.clone(), item.clone()),
                    separator: false,
                    checked: None,
                    mark: None,
                    children,
                    indent: 0,
                });
            }
            items.push(ContextItem {
                label: "Rename...".into(),
                shortcut: None,
                disabled: false,
                action: ContextAction::FileRename(side.clone()),

                separator: false,
                checked: None,
                mark: None,
                children: Vec::new(),
                indent: 0,
            });
            items.push(ContextItem {
                label: "Delete".into(),
                shortcut: None,
                disabled: false,
                action: ContextAction::FileDelete(side.clone()),

                separator: false,
                checked: None,
                mark: None,
                children: Vec::new(),
                indent: 0,
            });
            items.push(ContextItem {
                label: String::new(),
                shortcut: None,
                disabled: true,
                action: ContextAction::FileRefresh(side.clone()),

                separator: false,
                checked: None,
                mark: None,
                children: Vec::new(),
                indent: 0,
            });
        }
        items.push(ContextItem {
            label: "New Folder...".into(),
            shortcut: None,
            disabled: false,
            action: ContextAction::FileMkdir(side.clone()),

            separator: false,
            checked: None,
            mark: None,
            children: Vec::new(),
            indent: 0,
        });
        items.push(ContextItem {
            label: "New File...".into(),
            shortcut: None,
            disabled: remote,
            action: ContextAction::FileNewFile(side.clone()),

            separator: false,
            checked: None,
            mark: None,
            children: Vec::new(),
            indent: 0,
        });
        items.push(ContextItem {
            label: "Refresh".into(),
            shortcut: None,
            disabled: false,
            action: ContextAction::FileRefresh(side.clone()),

            separator: false,
            checked: None,
            mark: None,
            children: Vec::new(),
            indent: 0,
        });
        items.push(ContextItem {
            label: "Open Folder...".into(),
            shortcut: None,
            disabled: false,
            action: ContextAction::FilePathPrompt(side.clone()),

            separator: false,
            checked: None,
            mark: None,
            children: Vec::new(),
            indent: 0,
        });
        if remote {
            items.push(ContextItem {
                label: "Upload...".into(),
                shortcut: None,
                disabled: false,
                action: ContextAction::FileUpload(side.clone()),

                separator: false,
                checked: None,
                mark: None,
                children: Vec::new(),
                indent: 0,
            });
            items.push(ContextItem {
                label: "Download Selected".into(),
                shortcut: None,
                disabled: false,
                action: ContextAction::FileDownload(side.clone()),

                separator: false,
                checked: None,
                mark: None,
                children: Vec::new(),
                indent: 0,
            });
        }
        items.retain(|item| !item.label.is_empty());
        self.context_menu = Some(ContextMenu { x, y, items });
        cx.notify();
    }

    fn render_browser_toolbar(
        &self,
        side: &SideRef,
        browser: &BrowserState,
        theme: Theme,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let remote = self.side_is_remote(side);
        let path = browser.display_path().to_string();
        let mut bar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_1()
            .py_1()
            .border_b_1()
            .border_color(rgb(theme.border));
        let icon = |label: &'static str, action: ContextAction| {
            small_button(label, theme).clickable(cx.listener(move |this, _, _, cx| {
                this.perform_context_action(action.clone(), cx);
            }))
        };
        bar = bar
            .child(icon("↑", ContextAction::FileUp(side.clone())))
            .child(icon("⌂", ContextAction::FileHome(side.clone())))
            .child(icon("⟳", ContextAction::FileRefresh(side.clone())))
            .child(icon("＋▣", ContextAction::FileMkdir(side.clone())));
        if !remote {
            bar = bar.child(icon("＋▤", ContextAction::FileNewFile(side.clone())));
        }
        bar = bar.child(icon("✎", ContextAction::FileRename(side.clone())));
        bar = bar.child(icon("🗑", ContextAction::FileDelete(side.clone())));
        if remote {
            bar = bar.child(icon("⇧", ContextAction::FileUpload(side.clone())));
            bar = bar.child(icon("⇩", ContextAction::FileDownload(side.clone())));
        }
        let path_side = side.clone();
        bar = bar.child(
            div()
                .flex_grow(1.0)
                .min_w(px(0.0))
                .px_1()
                .py_1()
                .rounded_sm()
                .bg(rgb(theme.bg_field))
                .text_color(rgb(theme.fg_dim))
                .text_size(px(11.0))
                .truncate()
                .cursor_pointer()
                .hover(move |style| style.bg(rgb(theme.bg_hover)))
                .clickable(cx.listener(move |this, _, _, cx| {
                    this.open_side_path_prompt(path_side.clone(), cx);
                }))
                .child(path),
        );
        if compact {
            bar = bar.child(icon("⇅", ContextAction::FileToggleSort(side.clone())));
        }
        bar.into_any_element()
    }

    fn render_browser_entries(
        &self,
        side: &SideRef,
        browser: &BrowserState,
        theme: Theme,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entries: Vec<FileEntry> = browser.sorted_entries().into_iter().cloned().collect();
        let mut list = div().flex().flex_col().py_1();
        if entries.is_empty() {
            list = list.child(
                div()
                    .px_2()
                    .py_3()
                    .text_color(rgb(theme.fg_faint))
                    .text_size(px(11.0))
                    .child(if browser.loading {
                        "Loading…".to_string()
                    } else if let Some(error) = &browser.error {
                        error.clone()
                    } else {
                        "Empty folder".to_string()
                    }),
            );
        }
        for entry in entries {
            let selected = browser.selected.contains(&entry.path);
            let item = FileItem {
                path: entry.path.clone(),
                name: entry.name.clone(),
                is_dir: entry.is_dir,
            };
            let click_side = side.clone();
            let click_item = item.clone();
            let menu_side = side.clone();
            let menu_item = item.clone();
            let name_color = if entry.is_dir {
                theme.dir_label
            } else if entry.is_symlink {
                theme.symlink_label
            } else {
                theme.fg
            };
            let size_text = if entry.is_dir {
                String::new()
            } else {
                format_bytes(entry.size)
            };
            let modified = entry
                .modified
                .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
                .map(|time| {
                    time.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            let mut row = div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .px_2()
                .py(px(2.0))
                .text_size(px(12.0))
                .text_color(rgb(name_color))
                .bg(rgb(if selected {
                    theme.bg_active
                } else {
                    theme.bg_panel
                }))
                .cursor_pointer()
                .hover(move |style| style.bg(rgb(theme.bg_hover)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.file_entry_clicked(click_side.clone(), click_item.clone(), event, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.file_entry_menu_clicked(&menu_side, &menu_item, cx);
                        this.file_context_menu(
                            menu_side.clone(),
                            Some(menu_item.clone()),
                            f32::from(event.position.x),
                            f32::from(event.position.y),
                            cx,
                        );
                    }),
                )
                .child(
                    div()
                        .w(px(14.0))
                        .text_color(rgb(if entry.is_dir {
                            theme.dir_label
                        } else {
                            theme.fg_faint
                        }))
                        .child(if entry.is_dir { "▸" } else { "·" }),
                )
                .child(
                    div()
                        .flex_grow(1.0)
                        .min_w(px(0.0))
                        .truncate()
                        .child(entry.name.clone()),
                );
            if !compact {
                row = row
                    .child(
                        div()
                            .w(px(64.0))
                            .flex_shrink_0()
                            .text_right()
                            .text_color(rgb(theme.fg_faint))
                            .text_size(px(11.0))
                            .child(size_text),
                    )
                    .child(
                        div()
                            .w(px(104.0))
                            .flex_shrink_0()
                            .text_color(rgb(theme.fg_faint))
                            .text_size(px(10.0))
                            .truncate()
                            .child(modified),
                    );
            } else if !size_text.is_empty() {
                row = row.child(
                    div()
                        .flex_shrink_0()
                        .text_color(rgb(theme.fg_faint))
                        .text_size(px(10.0))
                        .child(size_text),
                );
            }
            list = list.child(row);
        }
        div()
            .id(format!("browser-{:?}", side))
            .flex_grow(1.0)
            .min_h(px(0.0))
            .overflow_y_scroll()
            .child(list)
            .into_any_element()
    }

    fn render_browser(
        &self,
        side: &SideRef,
        theme: Theme,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(browser) = self.browser_ref(side) else {
            return div().into_any_element();
        };
        let title = self.side_title(side);
        let selected = browser.selected.len();
        let footer = if let Some(error) = &browser.error {
            error.clone()
        } else if browser.loading {
            "Loading…".to_string()
        } else {
            let total = browser
                .listing
                .as_ref()
                .map(|listing| listing.entries.len())
                .unwrap_or(0);
            if selected > 0 {
                format!("{selected} of {total} selected")
            } else {
                format!("{total} item(s)")
            }
        };
        div()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .min_w(px(0.0))
            .min_h(px(0.0))
            .bg(rgb(theme.bg_panel))
            .border_1()
            .border_color(rgb(theme.border))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .bg(rgb(theme.bg_panel_alt))
                    .border_b_1()
                    .border_color(rgb(theme.border))
                    .child(
                        div()
                            .flex_grow(1.0)
                            .text_color(rgb(theme.fg))
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .truncate()
                            .child(title),
                    )
                    .child(muted(
                        if matches!(side, SideRef::FilerRemote | SideRef::SessionRemote(_)) {
                            "remote"
                        } else {
                            "local"
                        },
                        theme,
                    )),
            )
            .child(self.render_browser_toolbar(side, browser, theme, compact, cx))
            .child(self.render_browser_entries(side, browser, theme, compact, cx))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .border_t_1()
                    .border_color(rgb(theme.border))
                    .text_color(rgb(if browser.error.is_some() {
                        theme.red
                    } else {
                        theme.fg_faint
                    }))
                    .text_size(px(10.0))
                    .truncate()
                    .child(footer),
            )
            .into_any_element()
    }

    pub fn render_filer_panel(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let side = if self.filer.show_local {
            SideRef::FilerLocal
        } else {
            SideRef::FilerRemote
        };
        let has_remote = self.filer.remote_session.is_some();
        let local_tab = self.filer.show_local;
        let remote_tab = !self.filer.show_local;
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(theme.bg_panel))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(rgb(theme.border))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            this.begin_panel_drag(
                                crate::panel_dock::PanelName::Filer,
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
                                crate::panel_dock::PanelName::Filer,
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
                            .child(self.tr("Filer")),
                    )
                    .child(
                        div()
                            .px_2()
                            .py(px(2.0))
                            .rounded_sm()
                            .bg(rgb(if local_tab {
                                theme.accent
                            } else {
                                theme.bg_field
                            }))
                            .text_color(rgb(if local_tab {
                                theme.accent_contrast
                            } else {
                                theme.fg_dim
                            }))
                            .text_size(px(10.0))
                            .cursor_pointer()
                            .clickable(cx.listener(|this, _, _, cx| {
                                this.filer.show_local = true;
                                let home = this.service.local_home();
                                this.load_local_browser(SideRef::FilerLocal, home, cx);
                            }))
                            .child(self.tr("Local")),
                    )
                    .child(
                        div()
                            .px_2()
                            .py(px(2.0))
                            .rounded_sm()
                            .bg(rgb(if remote_tab {
                                theme.accent
                            } else {
                                theme.bg_field
                            }))
                            .text_color(rgb(if remote_tab {
                                theme.accent_contrast
                            } else if has_remote {
                                theme.fg_dim
                            } else {
                                theme.fg_faint
                            }))
                            .text_size(px(10.0))
                            .cursor_pointer()
                            .clickable(cx.listener(|this, _, _, cx| {
                                if this.filer.remote_session.is_none() {
                                    this.toast("Connect an SSH session to browse its files");
                                    cx.notify();
                                    return;
                                }
                                this.filer.show_local = false;
                                this.load_remote_browser(SideRef::FilerRemote, None, cx);
                            }))
                            .child(self.tr("Remote")),
                    ),
            )
            .child(
                div()
                    .flex_grow(1.0)
                    .min_h(px(0.0))
                    .p_1()
                    .child(self.render_browser(&side, theme, true, cx)),
            )
            .into_any_element()
    }

    pub fn render_file_workspace(
        &self,
        session: &SessionUi,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let local_side = SideRef::SessionLocal(session.id.clone());
        let remote_side = SideRef::SessionRemote(session.id.clone());
        let protocol = session.profile.protocol().to_uppercase();
        let local = self.render_browser(&local_side, theme, false, cx);
        let remote = self.render_browser(&remote_side, theme, false, cx);
        let transfer = if session.profile.kind == SessionKind::Sftp
            || session.profile.kind == SessionKind::Ftp
        {
            let upload_side = remote_side.clone();
            let local_for_upload = local_side.clone();
            let download_side = remote_side.clone();
            div()
                .flex()
                .flex_col()
                .justify_center()
                .gap_2()
                .px_1()
                .child(
                    small_button("⇧", theme).clickable(cx.listener(move |this, _, _, cx| {
                        this.upload_selected(local_for_upload.clone(), upload_side.clone(), cx);
                    })),
                )
                .child(
                    small_button("⇩", theme).clickable(cx.listener(move |this, _, _, cx| {
                        this.download_selected(download_side.clone(), cx);
                    })),
                )
        } else {
            div()
        };
        let mut content = div()
            .flex()
            .flex_row()
            .flex_grow(1.0)
            .min_w(px(0.0))
            .min_h(px(0.0))
            .p_1()
            .gap_1()
            .child(div().flex_grow(1.0).min_w(px(0.0)).child(local))
            .child(transfer)
            .child(div().flex_grow(1.0).min_w(px(0.0)).child(remote));
        if !session.supports_remote_files() && session.state == crate::state::ConnState::Connected {
            content = content.child(
                div()
                    .absolute()
                    .top(px(40.0))
                    .right(px(12.0))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(rgb(theme.menu_bg))
                    .border_1()
                    .border_color(rgb(theme.yellow))
                    .text_color(rgb(theme.fg))
                    .text_size(px(11.0))
                    .child(format!(
                        "{protocol} browsing is not available for this session"
                    )),
            );
        }
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .min_w(px(0.0))
            .min_h(px(0.0))
            .bg(rgb(theme.bg_app))
            .child(content)
            .into_any_element()
    }

    pub fn filer_panel_width() -> f32 {
        FILER_W
    }

    pub fn local_file_items(&self) -> Vec<FileItem> {
        self.filer.local.selected_items()
    }

    pub fn select_all_local_files(&mut self, cx: &mut Context<Self>) {
        if let Some(listing) = &self.filer.local.listing {
            let paths: Vec<String> = listing.entries.iter().map(|e| e.path.clone()).collect();
            self.filer.local.selected = paths.into_iter().collect();
        }
        cx.notify();
    }

    pub fn browser_entries_count(&self, side: &SideRef) -> usize {
        self.browser_ref(side)
            .and_then(|browser| browser.listing.as_ref())
            .map(|listing| listing.entries.len())
            .unwrap_or(0)
    }

    pub fn browser_error(&self, side: &SideRef) -> Option<String> {
        self.browser_ref(side)
            .and_then(|browser| browser.error.clone())
    }

    pub fn browser_selected(&self, side: &SideRef) -> usize {
        self.browser_ref(side)
            .map(|browser| browser.selected.len())
            .unwrap_or(0)
    }

    pub fn browser_path(&self, side: &SideRef) -> String {
        self.side_path(side)
    }

    pub fn file_upload_button(
        &self,
        theme: Theme,
        side: SideRef,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        ui_button("Upload", theme)
            .clickable(cx.listener(move |this, _, _, cx| {
                this.open_upload_prompt(side.clone(), cx);
            }))
            .into_any_element()
    }
}
