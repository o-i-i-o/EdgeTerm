use std::collections::HashMap;
use std::time::Instant;

use edgeterm_core::model::{DirListing, FileEntry};
use egui::{Color32, Ui};

use crate::theme::{self, Palette, icons};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilerKind {
    Local,
    Remote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileSortKey {
    Name,
    Size,
    Modified,
}

impl FileSortKey {
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Size => "Size",
            Self::Modified => "Modified",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileSort {
    pub key: FileSortKey,
    pub ascending: bool,
}

impl Default for FileSort {
    fn default() -> Self {
        Self {
            key: FileSortKey::Name,
            ascending: true,
        }
    }
}

impl FileSort {
    pub fn toggle(&mut self, key: FileSortKey) {
        if self.key == key {
            self.ascending = !self.ascending;
        } else {
            self.key = key;
            self.ascending = key == FileSortKey::Name;
        }
    }

    pub fn select_key(&mut self, key: FileSortKey) {
        if self.key != key {
            self.key = key;
            self.ascending = key == FileSortKey::Name;
        }
    }
}

#[derive(Debug, Clone)]
pub struct FilerState {
    pub path: String,
    pub path_draft: String,
    pub entries: Vec<FileEntry>,
    pub selection: Vec<String>,
    pub anchor: Option<String>,
    pub sort: FileSort,
    pub loading: bool,
    pub error: Option<String>,
    pub new_name: String,
    pub rename: bool,
    pub creating: bool,
    pub creating_file: bool,
    type_run: Option<(String, Instant)>,
}

impl FilerState {
    pub fn new(path: String) -> Self {
        Self {
            path_draft: path.clone(),
            path,
            entries: Vec::new(),
            selection: Vec::new(),
            anchor: None,
            sort: FileSort::default(),
            loading: false,
            error: None,
            new_name: String::new(),
            rename: false,
            creating: false,
            creating_file: false,
            type_run: None,
        }
    }

    pub fn selected_entries(&self) -> Vec<FileEntry> {
        self.entries
            .iter()
            .filter(|entry| self.selection.contains(&entry.path))
            .cloned()
            .collect()
    }

    pub(crate) fn apply_click(&mut self, path: &str, toggle: bool, range: bool) {
        if toggle {
            if let Some(index) = self.selection.iter().position(|p| p == path) {
                self.selection.remove(index);
            } else {
                self.selection.push(path.to_string());
            }
            self.anchor = Some(path.to_string());
        } else if range
            && let Some(anchor) = self.anchor.as_deref()
            && let Some(from) = self.entries.iter().position(|entry| entry.path == anchor)
            && let Some(to) = self.entries.iter().position(|entry| entry.path == path)
        {
            let (start, end) = if from <= to { (from, to) } else { (to, from) };
            self.selection = self.entries[start..=end]
                .iter()
                .map(|entry| entry.path.clone())
                .collect();
        } else {
            self.selection = vec![path.to_string()];
            self.anchor = Some(path.to_string());
        }
    }

    pub(crate) fn apply_menu_selection(&mut self, path: &str) {
        if !self.selection.contains(&path.to_string()) {
            self.selection = vec![path.to_string()];
            self.anchor = Some(path.to_string());
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct TransferInfo {
    pub transferred: u64,
    pub total: u64,
    pub name: String,
}

#[derive(Default)]
pub struct TransferPanel {
    pub progress: HashMap<String, TransferInfo>,
}

/// What a batch copy into one folder runs into before anything is sent.
#[derive(Debug, Clone)]
pub struct BatchCollisions {
    pub blocked: Option<String>,
    pub existing: Vec<FileEntry>,
}

fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
}

/// Checks `items` against `present` (the destination folder's listing) before
/// anything is sent. A download also refuses a name that is not a plain file
/// name and a local symlink. `fold_case` matches names case-insensitively the
/// way macOS and Windows filesystems do.
pub fn batch_collisions(
    items: &[FileEntry],
    present: &[FileEntry],
    destination: FilerKind,
    fold_case: bool,
) -> BatchCollisions {
    let key = |name: &str| {
        if fold_case {
            name.to_lowercase()
        } else {
            name.to_string()
        }
    };
    let by_name: HashMap<String, &FileEntry> = present
        .iter()
        .map(|entry| (key(&entry.name), entry))
        .collect();
    let mut existing = Vec::new();
    let local = destination == FilerKind::Local;
    for item in items {
        if local && !is_plain_name(&item.name) {
            return BatchCollisions {
                blocked: Some(crate::i18n::tr_with(
                    "“{name}” is not a file name that can be saved here.",
                    &[("name", item.name.clone())],
                )),
                existing: Vec::new(),
            };
        }
        let Some(taken) = by_name.get(&key(&item.name)) else {
            continue;
        };
        if local && taken.is_symlink {
            return BatchCollisions {
                blocked: Some(crate::i18n::tr_with(
                    "Refusing to replace local symlink “{name}”.",
                    &[("name", taken.name.clone())],
                )),
                existing: Vec::new(),
            };
        }
        if taken.is_dir != item.is_dir {
            let key_name = if local {
                if taken.is_dir {
                    "A local folder named “{name}” already exists."
                } else {
                    "A local file named “{name}” already exists."
                }
            } else if taken.is_dir {
                "A remote folder named “{name}” already exists."
            } else {
                "A remote file named “{name}” already exists."
            };
            return BatchCollisions {
                blocked: Some(crate::i18n::tr_with(
                    key_name,
                    &[("name", taken.name.clone())],
                )),
                existing: Vec::new(),
            };
        }
        existing.push(item.clone());
    }
    BatchCollisions {
        blocked: None,
        existing,
    }
}

/// The question asked before a batch replaces or merges into `existing`,
/// and the label of the button that goes ahead.
pub fn replace_prompt(existing: &[FileEntry], destination: FilerKind) -> (String, String) {
    let ok_label = if existing.iter().all(|item| item.is_dir) {
        crate::i18n::tr("Merge")
    } else {
        crate::i18n::tr("Replace")
    };
    let local = destination == FilerKind::Local;
    if existing.len() == 1 {
        let item = &existing[0];
        let key = if item.is_dir {
            if local {
                "Merge into local folder “{name}”? Existing files with the same names will be replaced."
            } else {
                "Merge into remote folder “{name}”? Existing files with the same names will be replaced."
            }
        } else if local {
            "Replace local file “{name}”?"
        } else {
            "Replace remote file “{name}”?"
        };
        return (
            crate::i18n::tr_with(key, &[("name", item.name.clone())]),
            ok_label,
        );
    }
    const PROMPT_NAMES: usize = 5;
    let mut names: Vec<String> = existing
        .iter()
        .take(PROMPT_NAMES)
        .map(|item| format!("“{}”", item.name))
        .collect();
    if existing.len() > PROMPT_NAMES {
        names.push(crate::i18n::tr_with(
            "… and {count} more",
            &[("count", (existing.len() - PROMPT_NAMES).to_string())],
        ));
    }
    let key = if local {
        "{count} items already exist in the local folder: {names}."
    } else {
        "{count} items already exist in the remote folder: {names}."
    };
    let first = crate::i18n::tr_with(
        key,
        &[
            ("count", existing.len().to_string()),
            ("names", names.join(", ")),
        ],
    );
    let second = crate::i18n::tr("Files with the same names will be replaced and folders merged.");
    (format!("{first}\n\n{second}"), ok_label)
}

pub enum FileTableEvent<'a> {
    Open(&'a FileEntry),
    Action(FileAction),
}

pub fn file_table(
    ui: &mut Ui,
    state: &mut FilerState,
    remote: bool,
    palette: Palette,
    open_with_apps: &[String],
    mut on_event: impl FnMut(FileTableEvent<'_>),
) {
    let has_selection = !state.selection.is_empty();
    let can_upload = remote;
    let show_size = ui.available_width() >= 300.0;
    let modifiers = ui.input(|i| i.modifiers);
    let toggle_mod = modifiers.ctrl || modifiers.mac_cmd;

    ui.horizontal(|ui| {
        ui.add_space(6.0);
        if icon_button(ui, icons::NEW_FILE, &crate::i18n::tr("New file"), false).clicked()
            && !state.path.is_empty()
        {
            state.new_name.clear();
            state.error = None;
            state.creating = true;
            state.creating_file = true;
        }
        if icon_button(ui, icons::NEW_FOLDER, &crate::i18n::tr("New folder"), false).clicked()
            && !state.path.is_empty()
        {
            state.new_name.clear();
            state.error = None;
            state.creating = true;
            state.creating_file = false;
        }
        let upload_hint = if can_upload {
            crate::i18n::tr("Upload files or folders")
        } else {
            crate::i18n::tr("Upload files or folders (connected SSH sessions only)")
        };
        let upload_button = ui
            .add_enabled(
                can_upload && !state.path.is_empty(),
                egui::Button::new(
                    egui::RichText::new(icons::CLOUD_UPLOAD)
                        .family(egui::FontFamily::Name(theme::ICON_FONT.into()))
                        .size(14.0)
                        .color(ui.visuals().weak_text_color.unwrap_or(Color32::GRAY)),
                )
                .frame(false)
                .min_size(egui::vec2(24.0, 24.0)),
            )
            .on_hover_text(upload_hint);
        egui::Popup::menu(&upload_button).show(|ui| {
            if ui.button(crate::i18n::tr("Upload files…")).clicked() {
                on_event(FileTableEvent::Action(FileAction::UploadFiles));
                ui.close();
            }
            if ui.button(crate::i18n::tr("Upload folder…")).clicked() {
                on_event(FileTableEvent::Action(FileAction::UploadFolder));
                ui.close();
            }
        });
        let download_hint = if has_selection {
            if state.selection.len() > 1 {
                crate::i18n::tr_with(
                    "Download {count} items",
                    &[("count", state.selection.len().to_string())],
                )
            } else {
                crate::i18n::tr("Download file or folder")
            }
        } else {
            crate::i18n::tr("Download file or folder")
        };
        if icon_button(ui, icons::CLOUD_DOWNLOAD, &download_hint, false).clicked()
            && remote
            && has_selection
        {
            on_event(FileTableEvent::Action(FileAction::DownloadSelected));
        }
        if icon_button(ui, icons::REFRESH, &crate::i18n::tr("Refresh"), false).clicked() {
            on_event(FileTableEvent::Action(FileAction::Refresh));
        }
        let sort_hint = crate::i18n::tr_with(
            "Sort by {key} ({direction}); folders first",
            &[
                ("key", crate::i18n::tr(state.sort.key.label())),
                (
                    "direction",
                    crate::i18n::tr(if state.sort.ascending {
                        "ascending"
                    } else {
                        "descending"
                    }),
                ),
            ],
        );
        let sort_response = icon_button(ui, icons::SORT, &sort_hint, false);
        egui::Popup::menu(&sort_response).show(|ui| {
            ui.label(
                egui::RichText::new(crate::i18n::tr("Sort by"))
                    .small()
                    .strong(),
            );
            for key in [FileSortKey::Name, FileSortKey::Size, FileSortKey::Modified] {
                if ui
                    .radio(state.sort.key == key, crate::i18n::tr(key.label()))
                    .clicked()
                {
                    state.sort.select_key(key);
                    sort_entries(&mut state.entries, state.sort);
                    state.type_run = None;
                    ui.close();
                }
            }
            ui.separator();
            for (ascending, label) in [
                (true, crate::i18n::tr("Ascending")),
                (false, crate::i18n::tr("Descending")),
            ] {
                if ui.radio(state.sort.ascending == ascending, label).clicked() {
                    state.sort.ascending = ascending;
                    sort_entries(&mut state.entries, state.sort);
                    state.type_run = None;
                    ui.close();
                }
            }
        });
        let delete_hint = if state.selection.len() > 1 {
            crate::i18n::tr_with(
                "Delete {count} Items",
                &[("count", state.selection.len().to_string())],
            )
        } else {
            crate::i18n::tr("Delete")
        };
        if icon_button(ui, icons::TRASH, &delete_hint, false).clicked() && has_selection {
            on_event(FileTableEvent::Action(FileAction::DeleteSelected));
        }
    });
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        if icon_button(
            ui,
            icons::ARROW_UP,
            &crate::i18n::tr("Parent folder"),
            false,
        )
        .clicked()
        {
            on_event(FileTableEvent::Action(FileAction::Parent));
        }
        if icon_button(
            ui,
            icons::TARGET,
            &crate::i18n::tr("Terminal folder"),
            false,
        )
        .clicked()
        {
            on_event(FileTableEvent::Action(FileAction::RevealCwd));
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
                on_event(FileTableEvent::Action(FileAction::Go(target)));
            }
        }
        ui.add_space(4.0);
    });
    ui.add_space(3.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        if sort_header(ui, "Name", FileSortKey::Name, state, palette) {
            sort_entries(&mut state.entries, state.sort);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(8.0);
            if sort_header(ui, "Modified", FileSortKey::Modified, state, palette) {
                sort_entries(&mut state.entries, state.sort);
            }
            if show_size && sort_header(ui, "Size", FileSortKey::Size, state, palette) {
                sort_entries(&mut state.entries, state.sort);
            }
        });
    });
    ui.separator();

    if state.creating || state.rename {
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            let label_width = 70.0;
            let response = ui.add(
                egui::TextEdit::singleline(&mut state.new_name)
                    .desired_width((ui.available_width() - label_width).max(60.0))
                    .hint_text(if state.rename {
                        crate::i18n::tr("New name")
                    } else if state.creating_file {
                        crate::i18n::tr("New file name")
                    } else {
                        crate::i18n::tr("New folder name")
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
            let commit = ui.button("✓").clicked()
                || (response.has_focus() && enter)
                || (response.lost_focus() && !state.new_name.trim().is_empty() && enter);
            if commit && !state.new_name.trim().is_empty() {
                let name = state.new_name.trim().to_string();
                let invalid = name == "."
                    || name == ".."
                    || name.contains(['/', '\\'])
                    || name.contains('\0');
                if invalid {
                    let label = if state.creating_file && !state.rename {
                        "file"
                    } else {
                        "folder"
                    };
                    state.error = Some(crate::i18n::tr_with(
                        "\"{name}\" is not a valid {label} name",
                        &[("name", name.clone()), ("label", crate::i18n::tr(label))],
                    ));
                } else if state.creating
                    && !state.rename
                    && state.entries.iter().any(|entry| entry.name == name)
                {
                    state.error = Some(crate::i18n::tr_with(
                        "\"{name}\" already exists in this folder",
                        &[("name", name.clone())],
                    ));
                } else if state.rename {
                    on_event(FileTableEvent::Action(FileAction::Rename(name)));
                    state.rename = false;
                    state.error = None;
                } else {
                    on_event(FileTableEvent::Action(if state.creating_file {
                        FileAction::CreateFile(name)
                    } else {
                        FileAction::Mkdir(name)
                    }));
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

    let mut open_entry: Option<FileEntry> = None;
    let mut context_action = None;
    let mut copy_text: Option<String> = None;
    let mut sort_clicked = false;
    let list_response = egui::ScrollArea::vertical()
        .id_salt(if remote {
            "remote-files"
        } else {
            "local-files"
        })
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let entries = state.entries.clone();
            let list_rect = ui.available_rect_before_wrap();
            for entry in &entries {
                let selected = state.selection.contains(&entry.path);
                let row = file_row(ui, entry, selected, show_size, palette);
                if row.clicked() {
                    state.apply_click(&entry.path, toggle_mod, modifiers.shift);
                    state.type_run = None;
                }
                if row.double_clicked() {
                    open_entry = Some(entry.clone());
                }
                if row.secondary_clicked() {
                    state.apply_menu_selection(&entry.path);
                }
                row.context_menu(|ui| {
                    let picked = state.selected_entries();
                    if picked.len() > 1 {
                        if remote
                            && ui
                                .button(crate::i18n::tr_with(
                                    "Download {count} Items…",
                                    &[("count", picked.len().to_string())],
                                ))
                                .clicked()
                        {
                            context_action = Some(FileAction::DownloadSelected);
                            ui.close();
                        }
                        if ui.button(crate::i18n::tr("Copy Paths")).clicked() {
                            copy_text = Some(
                                picked
                                    .iter()
                                    .map(|e| e.path.as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                            );
                            ui.close();
                        }
                        if ui.button(crate::i18n::tr("Copy Names")).clicked() {
                            copy_text = Some(
                                picked
                                    .iter()
                                    .map(|e| e.name.as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                            );
                            ui.close();
                        }
                        ui.separator();
                        if ui
                            .button(crate::i18n::tr_with(
                                "Delete {count} Items…",
                                &[("count", picked.len().to_string())],
                            ))
                            .clicked()
                        {
                            context_action = Some(FileAction::DeleteSelected);
                            ui.close();
                        }
                    } else {
                        if ui.button(crate::i18n::tr("Open")).clicked() {
                            open_entry = Some(entry.clone());
                            ui.close();
                        }
                        if !entry.is_dir {
                            let other_label = if open_with_apps.is_empty() {
                                crate::i18n::tr("Open With…")
                            } else {
                                crate::i18n::tr("Other…")
                            };
                            if open_with_apps.is_empty() {
                                if ui.button(other_label).clicked() {
                                    context_action = Some(FileAction::OpenWith {
                                        path: entry.path.clone(),
                                        program: None,
                                    });
                                    ui.close();
                                }
                            } else {
                                ui.menu_button(crate::i18n::tr("Open With"), |ui| {
                                    for app in open_with_apps {
                                        if ui.button(app_display_name(app)).clicked() {
                                            context_action = Some(FileAction::OpenWith {
                                                path: entry.path.clone(),
                                                program: Some(app.clone()),
                                            });
                                            ui.close();
                                        }
                                    }
                                    ui.separator();
                                    if ui.button(other_label).clicked() {
                                        context_action = Some(FileAction::OpenWith {
                                            path: entry.path.clone(),
                                            program: None,
                                        });
                                        ui.close();
                                    }
                                });
                            }
                        }
                        if ui.button(crate::i18n::tr("Rename")).clicked() {
                            state.selection = vec![entry.path.clone()];
                            state.anchor = Some(entry.path.clone());
                            state.new_name = entry.name.clone();
                            state.rename = true;
                            ui.close();
                        }
                        if remote && ui.button(crate::i18n::tr("Download…")).clicked() {
                            state.selection = vec![entry.path.clone()];
                            context_action = Some(FileAction::DownloadSelected);
                            ui.close();
                        }
                        ui.separator();
                        if ui.button(crate::i18n::tr("Copy Path")).clicked() {
                            copy_text = Some(entry.path.clone());
                            ui.close();
                        }
                        if ui.button(crate::i18n::tr("Copy Name")).clicked() {
                            copy_text = Some(entry.name.clone());
                            ui.close();
                        }
                        ui.separator();
                        if ui.button(crate::i18n::tr("Delete…")).clicked() {
                            state.selection = vec![entry.path.clone()];
                            context_action = Some(FileAction::DeleteSelected);
                            ui.close();
                        }
                    }
                });
            }
            if entries.is_empty() {
                ui.allocate_space(egui::vec2(ui.available_width(), 24.0));
            }
            // Folder context menu on the empty part of the list.
            let empty_rect = egui::Rect::from_min_max(
                egui::pos2(
                    list_rect.left(),
                    ui.min_rect().bottom().min(list_rect.bottom()),
                ),
                list_rect.max,
            );
            let empty = ui.interact(
                empty_rect,
                ui.scope_id().with(if remote {
                    "remote-empty-list"
                } else {
                    "local-empty-list"
                }),
                egui::Sense::click(),
            );
            empty.context_menu(|ui| {
                ui.menu_button(crate::i18n::tr("Sort by"), |ui| {
                    for key in [FileSortKey::Name, FileSortKey::Size, FileSortKey::Modified] {
                        if ui
                            .radio(state.sort.key == key, crate::i18n::tr(key.label()))
                            .clicked()
                        {
                            state.sort.select_key(key);
                            sort_clicked = true;
                            ui.close();
                        }
                    }
                    ui.separator();
                    for (ascending, label) in [
                        (true, crate::i18n::tr("Ascending")),
                        (false, crate::i18n::tr("Descending")),
                    ] {
                        if ui.radio(state.sort.ascending == ascending, label).clicked() {
                            state.sort.ascending = ascending;
                            sort_clicked = true;
                            ui.close();
                        }
                    }
                });
                ui.separator();
                if ui.button(crate::i18n::tr("New File…")).clicked() && !state.path.is_empty() {
                    state.new_name.clear();
                    state.error = None;
                    state.creating = true;
                    state.creating_file = true;
                    ui.close();
                }
                if ui.button(crate::i18n::tr("New Folder…")).clicked() && !state.path.is_empty() {
                    state.new_name.clear();
                    state.error = None;
                    state.creating = true;
                    state.creating_file = false;
                    ui.close();
                }
                if remote {
                    ui.separator();
                    if ui.button(crate::i18n::tr("Upload Files…")).clicked() {
                        context_action = Some(FileAction::UploadFiles);
                        ui.close();
                    }
                    if ui.button(crate::i18n::tr("Upload Folder…")).clicked() {
                        context_action = Some(FileAction::UploadFolder);
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button(crate::i18n::tr("Copy Folder Path")).clicked()
                    && !state.path.is_empty()
                {
                    copy_text = Some(state.path.clone());
                    ui.close();
                }
                if ui.button(crate::i18n::tr("Refresh")).clicked() {
                    context_action = Some(FileAction::Refresh);
                    ui.close();
                }
            });
            // Type-to-select on the list when the pointer is over it and no
            // text field holds the keyboard.
            if list_rect.contains(ui.ctx().pointer_hover_pos().unwrap_or_default())
                && !ui.ctx().egui_wants_keyboard_input()
            {
                let typed: String = ui.input(|i| {
                    i.events
                        .iter()
                        .filter_map(|event| match event {
                            egui::Event::Text(text) => Some(text.clone()),
                            _ => None,
                        })
                        .collect()
                });
                if !typed.is_empty() {
                    let now = Instant::now();
                    let live = state
                        .type_run
                        .as_ref()
                        .filter(|(_, at)| now.duration_since(*at).as_millis() < 1000);
                    let text = format!(
                        "{}{}",
                        live.map(|(text, _)| text.as_str()).unwrap_or(""),
                        typed
                    );
                    let current = state
                        .anchor
                        .as_ref()
                        .and_then(|anchor| state.entries.iter().position(|e| &e.path == anchor));
                    let found = find_by_prefix(&state.entries, &text, current);
                    if let Some(index) = found {
                        let path = state.entries[index].path.clone();
                        state.selection = vec![path.clone()];
                        state.anchor = Some(path);
                    }
                    state.type_run = Some((text, now));
                }
            }
        });
    let _ = list_response;
    if sort_clicked {
        sort_entries(&mut state.entries, state.sort);
    }
    if state.loading {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(crate::i18n::tr("Loading…"));
        });
    }
    if let Some(entry) = &open_entry {
        on_event(FileTableEvent::Open(entry));
    }
    if let Some(text) = copy_text {
        ui.ctx().copy_text(text);
    }
    if let Some(action) = context_action {
        on_event(FileTableEvent::Action(action));
    }
}

fn sort_header(
    ui: &mut Ui,
    label: &str,
    key: FileSortKey,
    state: &mut FilerState,
    p: Palette,
) -> bool {
    let label = crate::i18n::tr(label);
    let active = state.sort.key == key;
    let arrow = if active {
        if state.sort.ascending { " ↑" } else { " ↓" }
    } else {
        ""
    };
    let response = ui.add(
        egui::Button::new(
            egui::RichText::new(format!("{label}{arrow}"))
                .size(10.0)
                .strong()
                .color(if active { p.dim } else { p.faint }),
        )
        .frame(false),
    );
    let tooltip = crate::i18n::tr_with(
        "Sort by {key} ({direction}); folders first",
        &[
            ("key", label),
            (
                "direction",
                crate::i18n::tr(if state.sort.ascending {
                    "ascending"
                } else {
                    "descending"
                }),
            ),
        ],
    );
    if response.on_hover_text(tooltip).clicked() {
        state.sort.toggle(key);
        state.type_run = None;
        true
    } else {
        false
    }
}

fn find_by_prefix(entries: &[FileEntry], text: &str, current: Option<usize>) -> Option<usize> {
    if entries.is_empty() {
        return None;
    }
    let wanted = text.to_lowercase();
    let start = current.map(|index| index + 1).unwrap_or(0);
    for offset in 0..entries.len() {
        let index = (start + offset) % entries.len();
        if entries[index].name.to_lowercase().starts_with(&wanted) {
            return Some(index);
        }
    }
    None
}

pub(crate) fn file_row(
    ui: &mut Ui,
    entry: &FileEntry,
    selected: bool,
    show_size: bool,
    p: Palette,
) -> egui::Response {
    let width = ui.available_width() - 10.0;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 24.0), egui::Sense::click());
    if selected {
        ui.painter()
            .rect_filled(rect.shrink2(egui::vec2(3.0, 0.0)), 5, p.active);
    } else if response.hovered() {
        ui.painter().rect_filled(
            rect.shrink2(egui::vec2(3.0, 0.0)),
            5,
            theme::tint(p.hover, 150),
        );
    }
    let icon = if entry.is_dir {
        icons::FOLDER
    } else if entry.is_symlink {
        '\u{ea7b}'
    } else {
        '\u{ec5e}'
    };
    let color = if entry.is_dir {
        p.dir
    } else if entry.is_symlink {
        p.symlink
    } else {
        p.dim
    };
    ui.painter().text(
        egui::pos2(rect.left() + 12.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        icon,
        egui::FontId::new(15.0, egui::FontFamily::Name(theme::ICON_FONT.into())),
        color,
    );
    let date_width = 68.0;
    let size_width = if show_size { 56.0 } else { 0.0 };
    let name_left = rect.left() + 35.0;
    let name_right = rect.right() - 10.0 - date_width - size_width;
    let max_chars = (((name_right - name_left) / 7.0).floor() as usize).max(4);
    let mut name: String = entry.name.chars().take(max_chars).collect();
    if entry.name.chars().count() > max_chars {
        name.push('…');
    }
    ui.painter().text(
        egui::pos2(name_left, rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(12.0),
        if selected { p.fg } else { p.dim },
    );
    ui.painter().text(
        egui::pos2(rect.right() - 10.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        entry.modified.map(format_date).unwrap_or_default(),
        egui::FontId::proportional(10.0),
        p.faint,
    );
    if show_size {
        ui.painter().text(
            egui::pos2(rect.right() - 10.0 - date_width, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            if entry.is_dir || entry.is_symlink {
                String::new()
            } else {
                human_size(entry.size)
            },
            egui::FontId::proportional(10.0),
            p.faint,
        );
    }
    response.on_hover_text(entry_title(entry))
}

fn entry_title(entry: &FileEntry) -> String {
    let kind = if entry.is_dir {
        "directory"
    } else if entry.is_symlink {
        "symlink"
    } else {
        "file"
    };
    let mut parts = vec![kind.to_string()];
    if !entry.is_dir && !entry.is_symlink {
        parts.push(human_size(entry.size));
    }
    if let Some(modified) = entry.modified {
        parts.push(format_date(modified));
    }
    if let Some(permissions) = entry.permissions {
        parts.push(format!("{permissions:o}"));
    }
    if let Some(owner) = &entry.owner {
        parts.push(owner.clone());
    }
    format!("{}\n{}", entry.name, parts.join(" · "))
}

pub(crate) fn icon_button(ui: &mut Ui, icon: char, hint: &str, active: bool) -> egui::Response {
    let color = if active {
        ui.visuals().hyperlink_color
    } else {
        ui.visuals().weak_text_color.unwrap_or(Color32::GRAY)
    };
    ui.add(
        egui::Button::new(
            egui::RichText::new(icon)
                .family(egui::FontFamily::Name(theme::ICON_FONT.into()))
                .size(14.0)
                .color(color),
        )
        .frame(false)
        .min_size(egui::vec2(24.0, 24.0)),
    )
    .on_hover_text(hint)
}

#[derive(Debug, Clone)]
pub enum FileAction {
    Parent,
    Home,
    Refresh,
    RevealCwd,
    Go(String),
    Mkdir(String),
    CreateFile(String),
    Rename(String),
    DeleteSelected,
    UploadFiles,
    UploadFolder,
    DownloadSelected,
    OpenWith {
        path: String,
        program: Option<String>,
    },
}

pub fn app_display_name(app: &str) -> String {
    let base = app
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(app);
    let lower = base.to_ascii_lowercase();
    if lower.ends_with(".app") || lower.ends_with(".exe") {
        base[..base.len() - 4].to_string()
    } else {
        base.to_string()
    }
}

pub fn apply_listing(state: &mut FilerState, listing: DirListing) {
    let directory_changed = state.path != listing.path;
    state.path = listing.path;
    state.path_draft = state.path.clone();
    state.entries = listing.entries;
    sort_entries(&mut state.entries, state.sort);
    if directory_changed {
        state.selection.clear();
        state.anchor = None;
        state.rename = false;
        state.creating = false;
        state.type_run = None;
    } else {
        state
            .selection
            .retain(|selected| state.entries.iter().any(|entry| &entry.path == selected));
        if state
            .anchor
            .as_ref()
            .is_some_and(|anchor| !state.entries.iter().any(|entry| &entry.path == anchor))
        {
            state.anchor = None;
        }
    }
    state.loading = false;
    state.error = None;
}

pub fn sort_entries(entries: &mut [FileEntry], sort: FileSort) {
    entries.sort_by(|a, b| {
        if a.is_dir != b.is_dir {
            return if a.is_dir {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Greater
            };
        }
        if sort.key == FileSortKey::Name {
            let order = compare_names(&a.name, &b.name);
            return if sort.ascending {
                order
            } else {
                order.reverse()
            };
        }
        let value = |entry: &FileEntry| {
            if sort.key == FileSortKey::Modified {
                entry.modified
            } else if entry.is_dir || entry.is_symlink {
                None
            } else {
                Some(entry.size as i64)
            }
        };
        let (av, bv) = (value(a), value(b));
        match (av, bv) {
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(_), None) => std::cmp::Ordering::Less,
            (Some(av), Some(bv)) => {
                let order = av.cmp(&bv);
                let ordered = if sort.ascending {
                    order
                } else {
                    order.reverse()
                };
                ordered.then_with(|| compare_names(&a.name, &b.name))
            }
            (None, None) => compare_names(&a.name, &b.name),
        }
    });
}

fn compare_names(a: &str, b: &str) -> std::cmp::Ordering {
    let a = a.to_lowercase();
    let b = b.to_lowercase();
    natural_compare(&a, &b).then_with(|| a.cmp(&b))
}

fn natural_compare(a: &str, b: &str) -> std::cmp::Ordering {
    let mut a_chars = a.chars().peekable();
    let mut b_chars = b.chars().peekable();
    loop {
        match (a_chars.peek().copied(), b_chars.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(ac), Some(bc)) => {
                if ac.is_ascii_digit() && bc.is_ascii_digit() {
                    let mut an = String::new();
                    let mut bn = String::new();
                    while let Some(c) = a_chars.peek().copied().filter(|c| c.is_ascii_digit()) {
                        an.push(c);
                        a_chars.next();
                    }
                    while let Some(c) = b_chars.peek().copied().filter(|c| c.is_ascii_digit()) {
                        bn.push(c);
                        b_chars.next();
                    }
                    let av: u128 = an.trim_start_matches('0').parse().unwrap_or(0);
                    let bv: u128 = bn.trim_start_matches('0').parse().unwrap_or(0);
                    match av.cmp(&bv) {
                        std::cmp::Ordering::Equal => {}
                        other => return other,
                    }
                } else {
                    match ac.cmp(&bc) {
                        std::cmp::Ordering::Equal => {
                            a_chars.next();
                            b_chars.next();
                        }
                        other => return other,
                    }
                }
            }
        }
    }
}

pub fn human_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut value = bytes as f64 / 1024.0;
    let mut unit = units[0];
    for next in &units[1..] {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    if value >= 10.0 {
        format!("{value:.0} {unit}")
    } else {
        format!("{value:.1} {unit}")
    }
}

fn format_date(unix: i64) -> String {
    chrono::DateTime::from_timestamp(unix, 0)
        .map(|time| time.format("%Y/%m/%d").to_string())
        .unwrap_or_default()
}

pub fn entry_summary(entries: &[FileEntry]) -> String {
    let folders = entries.iter().filter(|entry| entry.is_dir).count();
    let links = entries
        .iter()
        .filter(|entry| !entry.is_dir && entry.is_symlink)
        .count();
    let files = entries.len() - folders - links;
    let plural = |count: usize, one: &str, many: &str| -> Option<String> {
        match count {
            0 => None,
            1 => Some(crate::i18n::tr_with(
                "1 {unit}",
                &[("unit", crate::i18n::tr(one))],
            )),
            count => Some(crate::i18n::tr_with(
                "{count} {unit}",
                &[
                    ("count", count.to_string()),
                    ("unit", crate::i18n::tr(many)),
                ],
            )),
        }
    };
    let parts: Vec<String> = [
        plural(folders, "folder", "folders"),
        plural(files, "file", "files"),
        plural(links, "link", "links"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        crate::i18n::tr("0 items")
    } else {
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, is_dir: bool, size: u64, modified: Option<i64>) -> FileEntry {
        FileEntry {
            name: name.into(),
            path: format!("/{name}"),
            is_dir,
            is_symlink: false,
            size,
            modified,
            permissions: None,
            owner: None,
            group: None,
        }
    }

    #[test]
    fn sorting_keeps_folders_first_and_natural_names() {
        let mut entries = vec![
            entry("file10", false, 10, None),
            entry("file2", false, 200, Some(5)),
            entry("docs", true, 0, Some(1)),
        ];
        sort_entries(&mut entries, FileSort::default());
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["docs", "file2", "file10"]);

        let sort = FileSort {
            key: FileSortKey::Size,
            ascending: false,
        };
        sort_entries(&mut entries, sort);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["docs", "file2", "file10"]);
    }

    #[test]
    fn summary_matches_original_singular_and_plural_wording() {
        let entries = vec![
            entry("a", true, 0, None),
            entry("b", false, 0, None),
            entry("c", false, 0, None),
        ];
        let expected = format!(
            "{} · {}",
            crate::i18n::tr_with("1 {unit}", &[("unit", crate::i18n::tr("folder"))],),
            crate::i18n::tr_with(
                "{count} {unit}",
                &[
                    ("count", "2".to_string()),
                    ("unit", crate::i18n::tr("files")),
                ],
            ),
        );
        assert_eq!(entry_summary(&entries), expected);
        assert_eq!(entry_summary(&[]), crate::i18n::tr("0 items"));
    }

    #[test]
    fn batch_collisions_block_kind_mismatch_and_symlinks() {
        let remote_dir = FileEntry {
            is_dir: true,
            ..entry("docs", true, 0, None)
        };
        let remote_file = entry("notes.md", false, 10, None);
        let items = vec![
            entry("docs", false, 5, None),
            entry("new.txt", false, 3, None),
        ];
        let result = batch_collisions(
            &items,
            std::slice::from_ref(&remote_dir),
            FilerKind::Remote,
            false,
        );
        assert!(result.blocked.is_some());
        assert!(result.existing.is_empty());

        let items = vec![
            entry("notes.md", false, 5, None),
            entry("fresh.txt", false, 3, None),
        ];
        let result = batch_collisions(&items, &[remote_file], FilerKind::Remote, false);
        assert!(result.blocked.is_none());
        assert_eq!(result.existing.len(), 1);
        assert_eq!(result.existing[0].name, "notes.md");

        let local_link = FileEntry {
            is_symlink: true,
            ..entry("link", false, 0, None)
        };
        let items = vec![entry("link", false, 1, None)];
        let result = batch_collisions(&items, &[local_link], FilerKind::Local, false);
        assert!(result.blocked.is_some());

        let bad_name = entry("nested/evil", false, 1, None);
        let result = batch_collisions(&[bad_name], &[], FilerKind::Local, false);
        assert!(result.blocked.is_some());

        let folded = entry("NOTES.MD", false, 1, None);
        let result = batch_collisions(
            &[folded],
            &[entry("notes.md", false, 1, None)],
            FilerKind::Local,
            true,
        );
        assert_eq!(result.existing.len(), 1);
    }

    #[test]
    fn replace_prompt_merges_folders_and_counts_items() {
        let folders = vec![entry("a", true, 0, None)];
        let (message, label) = replace_prompt(&folders, FilerKind::Remote);
        assert_eq!(label, crate::i18n::tr("Merge"));
        assert!(message.contains("“a”"));

        let files: Vec<FileEntry> = (0..7)
            .map(|index| entry(&format!("f{index}"), false, 1, None))
            .collect();
        let (message, label) = replace_prompt(&files, FilerKind::Local);
        assert_eq!(label, crate::i18n::tr("Replace"));
        assert!(message.contains("7"));
        assert!(message.contains("2"));
    }

    #[test]
    fn open_with_display_name_strips_bundle_and_executable_suffix() {
        assert_eq!(app_display_name("/usr/bin/code"), "code");
        assert_eq!(
            app_display_name("/Applications/Visual Studio Code.app"),
            "Visual Studio Code"
        );
        assert_eq!(app_display_name("C:\\Tools\\Notepad.EXE"), "Notepad");
        assert_eq!(app_display_name("gedit"), "gedit");
    }
}
