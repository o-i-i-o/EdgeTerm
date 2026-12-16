use std::collections::HashMap;

use edgeterm_core::model::{DirListing, FileEntry};
use egui::{Color32, Ui};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilerKind {
    Local,
    Remote,
}

#[derive(Debug, Clone)]
pub struct FilerState {
    pub path: String,
    pub entries: Vec<FileEntry>,
    pub selected: Option<String>,
    pub loading: bool,
    pub error: Option<String>,
    pub new_name: String,
    pub rename: bool,
    pub creating: bool,
}

impl FilerState {
    pub fn new(path: String) -> Self {
        Self {
            path,
            entries: Vec::new(),
            selected: None,
            loading: false,
            error: None,
            new_name: String::new(),
            rename: false,
            creating: false,
        }
    }
}

#[derive(Default)]
pub struct TransferPanel {
    pub progress: HashMap<String, (u64, u64)>,
}

pub enum FileTableEvent<'a> {
    Open(&'a FileEntry),
    Action(FileAction),
}

pub fn file_table(
    ui: &mut Ui,
    state: &mut FilerState,
    remote: bool,
    mut on_event: impl FnMut(FileTableEvent<'_>),
) {
    ui.horizontal(|ui| {
        if ui.button("↑").on_hover_text("Parent folder").clicked() {
            on_event(FileTableEvent::Action(FileAction::Parent));
        }
        let response = ui.add(
            egui::TextEdit::singleline(&mut state.path)
                .desired_width(f32::INFINITY)
                .hint_text("Path"),
        );
        if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            on_event(FileTableEvent::Action(FileAction::Go(state.path.clone())));
        }
        if ui.button("Go").clicked() {
            on_event(FileTableEvent::Action(FileAction::Go(state.path.clone())));
        }
        if ui.button("Refresh").clicked() {
            on_event(FileTableEvent::Action(FileAction::Refresh));
        }
    });
    ui.horizontal(|ui| {
        if ui.button("New folder").clicked() {
            state.new_name.clear();
            state.creating = true;
        }
        if ui.button("Rename").clicked() && state.selected.is_some() {
            state.new_name = state
                .selected
                .as_deref()
                .and_then(|path| path.rsplit(['/', '\\']).next())
                .unwrap_or_default()
                .to_string();
            state.rename = true;
        }
        if ui.button("Delete").clicked() && state.selected.is_some() {
            on_event(FileTableEvent::Action(FileAction::Delete));
        }
        if remote {
            if ui.button("Upload…").clicked() {
                on_event(FileTableEvent::Action(FileAction::Upload));
            }
            if ui.button("Download…").clicked() && state.selected.is_some() {
                on_event(FileTableEvent::Action(FileAction::Download));
            }
        }
    });
    if state.creating {
        ui.horizontal(|ui| {
            ui.text_edit_singleline(&mut state.new_name);
            if ui.button("Create").clicked() && !state.new_name.trim().is_empty() {
                on_event(FileTableEvent::Action(FileAction::Mkdir(
                    state.new_name.trim().to_string(),
                )));
                state.creating = false;
            }
            if ui.button("Cancel").clicked() {
                state.creating = false;
            }
        });
    }
    if state.rename {
        ui.horizontal(|ui| {
            ui.text_edit_singleline(&mut state.new_name);
            if ui.button("Apply").clicked() {
                on_event(FileTableEvent::Action(FileAction::Rename(
                    state.new_name.clone(),
                )));
                state.rename = false;
            }
            if ui.button("Cancel").clicked() {
                state.rename = false;
            }
        });
    }
    if let Some(error) = &state.error {
        ui.colored_label(Color32::LIGHT_RED, error);
    }
    if state.loading {
        ui.spinner();
    }
    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new(if remote {
                "remote-files"
            } else {
                "local-files"
            })
            .striped(true)
            .num_columns(4)
            .min_col_width(80.0)
            .show(ui, |ui| {
                ui.strong("Name");
                ui.strong("Size");
                ui.strong("Modified");
                ui.strong("Permissions");
                ui.end_row();
                for entry in &state.entries {
                    let selected = state.selected.as_deref() == Some(entry.path.as_str());
                    let label = if entry.is_dir {
                        format!("📁 {}", entry.name)
                    } else if entry.is_symlink {
                        format!("🔗 {}", entry.name)
                    } else {
                        format!("📄 {}", entry.name)
                    };
                    let response = ui.selectable_label(selected, label);
                    if response.clicked() {
                        state.selected = Some(entry.path.clone());
                    }
                    if response.double_clicked() {
                        on_event(FileTableEvent::Open(entry));
                    }
                    ui.label(if entry.is_dir {
                        String::new()
                    } else {
                        human_size(entry.size)
                    });
                    ui.label(entry.modified.map(format_time).unwrap_or_default());
                    ui.label(
                        entry
                            .permissions
                            .map(|p| format!("{p:o}"))
                            .unwrap_or_default(),
                    );
                    ui.end_row();
                    response.context_menu(|ui| {
                        if ui.button("Open").clicked() {
                            on_event(FileTableEvent::Open(entry));
                            ui.close();
                        }
                        if ui.button("Rename").clicked() {
                            state.selected = Some(entry.path.clone());
                            state.new_name = entry.name.clone();
                            state.rename = true;
                            ui.close();
                        }
                        if ui.button("Delete").clicked() {
                            state.selected = Some(entry.path.clone());
                            on_event(FileTableEvent::Action(FileAction::Delete));
                            ui.close();
                        }
                        if remote && ui.button("Download to folder…").clicked() {
                            state.selected = Some(entry.path.clone());
                            on_event(FileTableEvent::Action(FileAction::Download));
                            ui.close();
                        }
                        if !remote && ui.button("Upload to current folder").clicked() {
                            state.selected = Some(entry.path.clone());
                            on_event(FileTableEvent::Action(FileAction::UploadSelected(
                                entry.path.clone(),
                            )));
                            ui.close();
                        }
                    });
                }
            });
        });
}

#[derive(Debug, Clone)]
pub enum FileAction {
    Parent,
    Refresh,
    Go(String),
    Mkdir(String),
    Rename(String),
    Delete,
    Upload,
    UploadSelected(String),
    Download,
}

pub fn apply_listing(state: &mut FilerState, listing: DirListing) {
    let directory_changed = state.path != listing.path;
    state.path = listing.path;
    state.entries = listing.entries;
    if directory_changed {
        state.selected = None;
        state.rename = false;
        state.creating = false;
    } else if state
        .selected
        .as_ref()
        .is_none_or(|selected| !state.entries.iter().any(|entry| &entry.path == selected))
    {
        state.selected = None;
    }
    state.loading = false;
    state.error = None;
}

pub trait EntryParent {
    fn parent_path_matches(&self, directory: &str, remote: bool) -> bool;
}

impl EntryParent for FileEntry {
    fn parent_path_matches(&self, directory: &str, remote: bool) -> bool {
        if remote {
            let parent = self
                .path
                .rsplit_once('/')
                .map(|(parent, _)| if parent.is_empty() { "/" } else { parent })
                .unwrap_or("");
            parent.trim_end_matches('/') == directory.trim_end_matches('/')
                || (parent == "/" && directory == "/")
        } else {
            std::path::Path::new(&self.path)
                .parent()
                .is_some_and(|parent| parent == std::path::Path::new(directory))
        }
    }
}

pub fn human_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let value = bytes as f64;
    if value < KIB {
        format!("{bytes} B")
    } else if value < KIB * KIB {
        format!("{:.1} KiB", value / KIB)
    } else if value < KIB * KIB * KIB {
        format!("{:.1} MiB", value / KIB / KIB)
    } else {
        format!("{:.1} GiB", value / KIB / KIB / KIB)
    }
}

fn format_time(unix: i64) -> String {
    chrono::DateTime::from_timestamp(unix, 0)
        .map(|time| time.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}
