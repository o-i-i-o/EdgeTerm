//! Dual-pane file browser for FTP / SFTP file sessions, modelled on
//! `src/components/FtpPane.tsx`: remote server on the left, local machine on
//! the right, selection-driven transfers between them.

use edgeterm_core::model::FileEntry;
use egui::{Color32, Ui};

use crate::FilerKey;
use crate::filer::{self, FileAction, FilerState};
use crate::i18n;
use crate::theme::{self, Palette, icons};

fn icon_text(icon: char) -> egui::RichText {
    egui::RichText::new(icon)
        .family(egui::FontFamily::Name(theme::ICON_FONT.into()))
        .size(14.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferDirection {
    Upload,
    Download,
}

pub enum FileSessionEvent {
    Action { key: FilerKey, action: FileAction },
    Open { key: FilerKey, entry: FileEntry },
    Transfer { direction: TransferDirection },
}

pub struct FileSessionView<'a> {
    pub protocol: &'a str,
    pub address: &'a str,
    pub state: &'a str,
    pub message: Option<&'a str>,
    pub remote: &'a mut FilerState,
    pub local: &'a mut FilerState,
    pub remote_key: FilerKey,
    pub local_key: FilerKey,
    pub palette: Palette,
}

#[allow(clippy::too_many_arguments)]
fn draw_browser(
    ui: &mut Ui,
    rect: egui::Rect,
    title: &str,
    subtitle: &str,
    state: &mut FilerState,
    remote: bool,
    key: &FilerKey,
    palette: Palette,
    events: &mut Vec<FileSessionEvent>,
) {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    let ui = &mut child;

    // Title row with per-side actions.
    ui.horizontal_top(|ui| {
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(title).strong());
            ui.label(egui::RichText::new(subtitle).small().color(palette.faint));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
            ui.add_space(4.0);
            let selected = state.selected_entries();
            let sole = (selected.len() == 1).then(|| selected[0].clone());
            let delete_hint = if remote {
                i18n::tr("Delete remote item")
            } else {
                i18n::tr("Delete local item")
            };
            if ui
                .add_enabled(
                    sole.is_some(),
                    egui::Button::new(icon_text(icons::TRASH)).frame(false),
                )
                .on_hover_text(delete_hint)
                .clicked()
            {
                events.push(FileSessionEvent::Action {
                    key: key.clone(),
                    action: FileAction::DeleteSelected,
                });
            }
            let rename_hint = if remote {
                i18n::tr("Rename remote item")
            } else {
                i18n::tr("Rename local item")
            };
            if ui
                .add_enabled(
                    sole.is_some(),
                    egui::Button::new(icon_text(icons::EDIT)).frame(false),
                )
                .on_hover_text(rename_hint)
                .clicked()
                && let Some(entry) = sole
            {
                state.selection = vec![entry.path.clone()];
                state.anchor = Some(entry.path.clone());
                state.new_name = entry.name;
                state.rename = true;
                state.creating = false;
                state.error = None;
            }
            let new_folder_hint = if remote {
                i18n::tr("New remote folder")
            } else {
                i18n::tr("New local folder")
            };
            if ui
                .add_enabled(
                    !state.path.is_empty(),
                    egui::Button::new(icon_text(icons::NEW_FOLDER)).frame(false),
                )
                .on_hover_text(new_folder_hint)
                .clicked()
            {
                state.new_name.clear();
                state.error = None;
                state.creating = true;
                state.creating_file = false;
                state.rename = false;
            }
            if filer::icon_button(ui, icons::REFRESH, &i18n::tr("Refresh"), false).clicked() {
                events.push(FileSessionEvent::Action {
                    key: key.clone(),
                    action: FileAction::Refresh,
                });
            }
        });
    });

    // Path row.
    ui.horizontal_top(|ui| {
        ui.add_space(4.0);
        if filer::icon_button(ui, icons::ARROW_UP, &i18n::tr("Parent folder"), false).clicked() {
            events.push(FileSessionEvent::Action {
                key: key.clone(),
                action: FileAction::Parent,
            });
        }
        if filer::icon_button(ui, icons::TARGET, &i18n::tr("Home folder"), false).clicked() {
            events.push(FileSessionEvent::Action {
                key: key.clone(),
                action: FileAction::Home,
            });
        }
        let response = ui.add(
            egui::TextEdit::singleline(&mut state.path_draft)
                .desired_width(f32::INFINITY)
                .font(egui::TextStyle::Monospace),
        );
        if response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            state.path_draft = state.path.clone();
            response.surrender_focus();
        }
        if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let target = state.path_draft.trim().to_string();
            if !target.is_empty() {
                events.push(FileSessionEvent::Action {
                    key: key.clone(),
                    action: FileAction::Go(target),
                });
            }
        }
        ui.add_space(4.0);
    });

    if state.creating || state.rename {
        ui.horizontal_top(|ui| {
            ui.add_space(8.0);
            let response = ui.add(
                egui::TextEdit::singleline(&mut state.new_name)
                    .desired_width((ui.available_width() - 34.0).max(60.0))
                    .hint_text(if state.rename {
                        i18n::tr("New name")
                    } else {
                        i18n::tr("New folder name")
                    }),
            );
            if !response.has_focus() && ui.memory(|m| m.focused().is_none()) {
                response.request_focus();
            }
            if response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                state.creating = false;
                state.rename = false;
                state.error = None;
            }
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            let commit = ui.button("✓").clicked() || (response.has_focus() && enter);
            if commit && !state.new_name.trim().is_empty() {
                let name = state.new_name.trim().to_string();
                let invalid = name == "."
                    || name == ".."
                    || name.contains(['/', '\\'])
                    || name.contains('\0');
                if invalid {
                    state.error = Some(i18n::tr_with(
                        "\"{name}\" is not a valid {label} name",
                        &[("name", name.clone()), ("label", i18n::tr("folder"))],
                    ));
                } else if state.rename {
                    events.push(FileSessionEvent::Action {
                        key: key.clone(),
                        action: FileAction::Rename(name),
                    });
                    state.rename = false;
                    state.error = None;
                } else if state.entries.iter().any(|entry| entry.name == name) {
                    state.error = Some(i18n::tr_with(
                        "\"{name}\" already exists in this folder",
                        &[("name", name.clone())],
                    ));
                } else {
                    events.push(FileSessionEvent::Action {
                        key: key.clone(),
                        action: FileAction::Mkdir(name),
                    });
                    state.creating = false;
                    state.error = None;
                }
            }
        });
    }
    if let Some(error) = &state.error {
        ui.horizontal_top(|ui| {
            ui.add_space(8.0);
            ui.colored_label(palette.red, error);
        });
    }
    ui.separator();

    let modifiers = ui.input(|i| i.modifiers);
    let toggle_mod = modifiers.ctrl || modifiers.mac_cmd;
    let mut open_entry: Option<FileEntry> = None;
    let mut context_action: Option<FileAction> = None;
    let mut copy_text: Option<String> = None;
    egui::ScrollArea::vertical()
        .id_salt(if remote {
            "ftp-remote-files"
        } else {
            "ftp-local-files"
        })
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let entries = state.entries.clone();
            if entries.is_empty() && !state.loading {
                ui.add_space(12.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        egui::RichText::new(i18n::tr("This folder is empty"))
                            .small()
                            .color(palette.faint),
                    );
                });
            }
            for entry in &entries {
                let selected = state.selection.contains(&entry.path);
                let row = filer::file_row(ui, entry, selected, true, palette);
                if row.clicked() {
                    state.apply_click(&entry.path, toggle_mod, modifiers.shift);
                }
                if row.double_clicked() {
                    open_entry = Some(entry.clone());
                }
                if row.secondary_clicked() {
                    state.apply_menu_selection(&entry.path);
                }
                row.context_menu(|ui| {
                    if ui.button(i18n::tr("Open")).clicked() {
                        open_entry = Some(entry.clone());
                        ui.close();
                    }
                    if ui.button(i18n::tr("Rename")).clicked() {
                        state.selection = vec![entry.path.clone()];
                        state.anchor = Some(entry.path.clone());
                        state.new_name = entry.name.clone();
                        state.rename = true;
                        state.creating = false;
                        ui.close();
                    }
                    if ui.button(i18n::tr("Copy Path")).clicked() {
                        copy_text = Some(entry.path.clone());
                        ui.close();
                    }
                    if ui.button(i18n::tr("Copy Name")).clicked() {
                        copy_text = Some(entry.name.clone());
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(i18n::tr("Delete…")).clicked() {
                        state.selection = vec![entry.path.clone()];
                        state.anchor = Some(entry.path.clone());
                        context_action = Some(FileAction::DeleteSelected);
                        ui.close();
                    }
                });
            }
        });
    if state.loading {
        ui.horizontal_top(|ui| {
            ui.add_space(8.0);
            ui.spinner();
            ui.label(
                egui::RichText::new(i18n::tr("Loading…"))
                    .small()
                    .color(palette.dim),
            );
        });
    }
    if let Some(entry) = open_entry {
        if entry.is_dir {
            events.push(FileSessionEvent::Action {
                key: key.clone(),
                action: FileAction::Go(entry.path.clone()),
            });
        } else {
            events.push(FileSessionEvent::Open {
                key: key.clone(),
                entry,
            });
        }
    }
    if let Some(text) = copy_text {
        ui.ctx().copy_text(text);
    }
    if let Some(action) = context_action {
        events.push(FileSessionEvent::Action {
            key: key.clone(),
            action,
        });
    }
}

pub fn show(ui: &mut Ui, view: FileSessionView<'_>, events: &mut Vec<FileSessionEvent>) {
    let palette = view.palette;
    let protocol_upper = view.protocol.to_uppercase();
    let address = view.address.to_string();
    let state = view.state.to_string();
    let message = view.message.map(str::to_string);
    let remote_key = view.remote_key.clone();
    let local_key = view.local_key.clone();
    if state != "connected" {
        ui.vertical_centered(|ui| {
            ui.add_space(80.0);
            let heading = if state == "connecting" {
                i18n::tr_with(
                    "Connecting to {protocol}…",
                    &[("protocol", protocol_upper.clone())],
                )
            } else {
                i18n::tr_with(
                    "{protocol} unavailable",
                    &[("protocol", protocol_upper.clone())],
                )
            };
            ui.label(egui::RichText::new(heading).strong().size(15.0));
            ui.label(
                egui::RichText::new(message.as_deref().unwrap_or(&address)).color(palette.dim),
            );
        });
        return;
    }
    let available = ui.available_rect_before_wrap();
    if available.width() <= 2.0 || available.height() <= 2.0 {
        return;
    }
    let footer_height = 34.0_f32;
    let rail_width = 96.0_f32;
    let gap = 6.0_f32;
    let body_height = (available.height() - footer_height).max(1.0);
    let side_width = ((available.width() - rail_width - gap * 2.0) / 2.0).max(1.0);
    let remote_rect = egui::Rect::from_min_size(available.min, egui::vec2(side_width, body_height));
    let rail_rect = egui::Rect::from_min_size(
        egui::pos2(remote_rect.right() + gap, available.top()),
        egui::vec2(rail_width, body_height),
    );
    let local_rect = egui::Rect::from_min_size(
        egui::pos2(rail_rect.right() + gap, available.top()),
        egui::vec2(
            (available.right() - rail_rect.right() - gap).max(1.0),
            body_height,
        ),
    );
    let footer_rect = egui::Rect::from_min_max(
        egui::pos2(available.left(), available.top() + body_height),
        available.max,
    );

    let remote_title = i18n::tr_with("{protocol} Server", &[("protocol", protocol_upper.clone())]);
    let local_title = i18n::tr("Local Computer");
    let local_selected = view.local.selection.len();
    let remote_selected = view.remote.selection.len();

    draw_browser(
        ui,
        remote_rect,
        &remote_title,
        &address,
        view.remote,
        true,
        &remote_key,
        palette,
        events,
    );

    {
        let mut rail_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rail_rect)
                .layout(egui::Layout::top_down(egui::Align::Center)),
        );
        rail_ui.set_clip_rect(rail_rect);
        rail_ui.add_space((rail_rect.height() * 0.30).max(12.0));
        let upload_hint = if local_selected > 1 {
            i18n::tr_with(
                "Upload {count} selected local items",
                &[("count", local_selected.to_string())],
            )
        } else {
            i18n::tr("Upload selected local file or folder")
        };
        if rail_ui
            .add_enabled(
                local_selected > 0,
                egui::Button::new(format!("← {}", i18n::tr("Upload"))),
            )
            .on_hover_text(upload_hint)
            .clicked()
        {
            events.push(FileSessionEvent::Transfer {
                direction: TransferDirection::Upload,
            });
        }
        rail_ui.add_space(8.0);
        let download_hint = if remote_selected > 1 {
            i18n::tr_with(
                "Download {count} selected {protocol} items",
                &[
                    ("count", remote_selected.to_string()),
                    ("protocol", protocol_upper.clone()),
                ],
            )
        } else {
            i18n::tr_with(
                "Download selected {protocol} file or folder",
                &[("protocol", protocol_upper.clone())],
            )
        };
        if rail_ui
            .add_enabled(
                remote_selected > 0,
                egui::Button::new(format!("{} →", i18n::tr("Download"))),
            )
            .on_hover_text(download_hint)
            .clicked()
        {
            events.push(FileSessionEvent::Transfer {
                direction: TransferDirection::Download,
            });
        }
    }

    draw_browser(
        ui,
        local_rect,
        &local_title,
        &i18n::tr("This device"),
        view.local,
        false,
        &local_key,
        palette,
        events,
    );

    let painter = ui.painter_at(footer_rect);
    painter.rect_filled(footer_rect, 0.0, palette.panel_alt);
    let (label, color): (String, Color32) = if let Some(error) = view
        .remote
        .error
        .clone()
        .or_else(|| view.local.error.clone())
    {
        (error, palette.red)
    } else {
        (
            i18n::tr_with(
                "Select local items to upload or {protocol} items to download; {modifier}-click or Shift-click selects several.",
                &[
                    ("protocol", protocol_upper.clone()),
                    (
                        "modifier",
                        if cfg!(target_os = "macos") {
                            "⌘".into()
                        } else {
                            "Ctrl".into()
                        },
                    ),
                ],
            ),
            palette.dim,
        )
    };
    painter.text(
        egui::pos2(footer_rect.left() + 10.0, footer_rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(11.0),
        color,
    );
}
