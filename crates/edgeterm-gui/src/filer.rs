use std::collections::HashMap;

use edgeterm_core::model::{DirListing, FileEntry};
use egui::{Color32, Ui};

use crate::theme::{self, Palette, icons};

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
    pub creating_file: bool,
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
            creating_file: false,
        }
    }

    fn selected_entry(&self) -> Option<&FileEntry> {
        self.selected
            .as_ref()
            .and_then(|path| self.entries.iter().find(|entry| &entry.path == path))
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
    palette: Palette,
    mut on_event: impl FnMut(FileTableEvent<'_>),
) {
    let selected = state.selected_entry();
    let has_selection = selected.is_some();
    let can_upload = remote;
    ui.horizontal_top(|ui| {
        ui.add_space(6.0);
        if icon_button(ui, icons::NEW_FILE, "New file", false).clicked() {
            state.new_name.clear();
            state.creating = true;
            state.creating_file = true;
        }
        if icon_button(ui, icons::NEW_FOLDER, "New folder", false).clicked() {
            state.new_name.clear();
            state.creating = true;
            state.creating_file = false;
        }
        if icon_button(ui, icons::CLOUD_UPLOAD, "Upload files or folders", false).clicked()
            && can_upload
        {
            on_event(FileTableEvent::Action(FileAction::Upload));
        }
        if icon_button(ui, icons::CLOUD_DOWNLOAD, "Download file or folder", false).clicked()
            && remote
            && has_selection
        {
            on_event(FileTableEvent::Action(FileAction::Download));
        }
        if icon_button(ui, icons::REFRESH, "Refresh", false).clicked() {
            on_event(FileTableEvent::Action(FileAction::Refresh));
        }
        if icon_button(ui, icons::SORT, "Sort by name; folders first", false).clicked() {
            state.entries.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
        if icon_button(ui, icons::TRASH, "Delete", false).clicked() && has_selection {
            on_event(FileTableEvent::Action(FileAction::Delete));
        }
    });
    ui.add_space(2.0);
    ui.horizontal_top(|ui| {
        ui.add_space(6.0);
        if icon_button(ui, icons::ARROW_UP, "Parent folder", false).clicked() {
            on_event(FileTableEvent::Action(FileAction::Parent));
        }
        if icon_button(ui, icons::TARGET, "Terminal folder", false).clicked() {
            on_event(FileTableEvent::Action(FileAction::RevealCwd));
        }
        let response = ui.add(
            egui::TextEdit::singleline(&mut state.path)
                .desired_width(f32::INFINITY)
                .font(egui::TextStyle::Monospace),
        );
        if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            on_event(FileTableEvent::Action(FileAction::Go(state.path.clone())));
        }
        ui.add_space(4.0);
    });
    ui.add_space(3.0);
    ui.horizontal_top(|ui| {
        ui.add_space(14.0);
        ui.label(
            egui::RichText::new("NAME")
                .size(10.0)
                .strong()
                .color(palette.faint),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
            ui.add_space(12.0);
            ui.label(
                egui::RichText::new("MODIFIED")
                    .size(10.0)
                    .strong()
                    .color(palette.faint),
            );
            ui.add_space(54.0);
            ui.label(
                egui::RichText::new("SIZE")
                    .size(10.0)
                    .strong()
                    .color(palette.faint),
            );
        });
    });
    ui.separator();

    if state.creating || state.rename {
        ui.horizontal_top(|ui| {
            ui.add_space(12.0);
            let response = ui.add(
                egui::TextEdit::singleline(&mut state.new_name)
                    .desired_width(ui.available_width() - 70.0)
                    .hint_text(if state.creating_file {
                        "New file name"
                    } else {
                        "New folder name"
                    }),
            );
            if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                state.creating = false;
                state.rename = false;
            }
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("✓").clicked() || (response.has_focus() && enter))
                && !state.new_name.trim().is_empty()
            {
                if state.rename {
                    on_event(FileTableEvent::Action(FileAction::Rename(
                        state.new_name.trim().to_string(),
                    )));
                    state.rename = false;
                } else {
                    on_event(FileTableEvent::Action(if state.creating_file {
                        FileAction::CreateFile(state.new_name.trim().to_string())
                    } else {
                        FileAction::Mkdir(state.new_name.trim().to_string())
                    }));
                    state.creating = false;
                }
            }
        });
    }
    if let Some(error) = &state.error {
        ui.colored_label(palette.red, error);
    }

    let mut open_entry: Option<FileEntry> = None;
    let mut context_action = None;
    egui::ScrollArea::vertical()
        .id_salt(if remote {
            "remote-files"
        } else {
            "local-files"
        })
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let entries = state.entries.clone();
            for entry in &entries {
                let selected = state.selected.as_deref() == Some(entry.path.as_str());
                let row = file_row(ui, entry, selected, palette);
                if row.clicked() {
                    state.selected = Some(entry.path.clone());
                }
                if row.double_clicked() {
                    open_entry = Some(entry.clone());
                }
                row.context_menu(|ui| {
                    if ui.button("Open").clicked() {
                        open_entry = Some(entry.clone());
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
                        context_action = Some(FileAction::Delete);
                        ui.close();
                    }
                    if remote && ui.button("Download to folder…").clicked() {
                        state.selected = Some(entry.path.clone());
                        context_action = Some(FileAction::Download);
                        ui.close();
                    }
                    if !remote && ui.button("Upload to current folder").clicked() {
                        context_action = Some(FileAction::UploadSelected(entry.path.clone()));
                        ui.close();
                    }
                });
            }
        });
    if state.loading {
        ui.horizontal_top(|ui| {
            ui.spinner();
            ui.label("Loading…");
        });
    }
    if let Some(entry) = &open_entry {
        on_event(FileTableEvent::Open(entry));
    }
    if let Some(action) = context_action {
        on_event(FileTableEvent::Action(action));
    }
}

fn file_row(ui: &mut Ui, entry: &FileEntry, selected: bool, p: Palette) -> egui::Response {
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
    let name = entry.name.chars().take(42).collect::<String>();
    ui.painter().text(
        egui::pos2(rect.left() + 35.0, rect.center().y),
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
    ui.painter().text(
        egui::pos2(rect.right() - 92.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        if entry.is_dir {
            String::new()
        } else {
            human_size(entry.size)
        },
        egui::FontId::proportional(10.0),
        p.faint,
    );
    response
}

fn icon_button(ui: &mut Ui, icon: char, hint: &str, active: bool) -> egui::Response {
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
    Refresh,
    RevealCwd,
    Go(String),
    Mkdir(String),
    CreateFile(String),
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

fn format_date(unix: i64) -> String {
    chrono::DateTime::from_timestamp(unix, 0)
        .map(|time| time.format("%Y/%m/%d").to_string())
        .unwrap_or_default()
}

pub fn entry_counts(entries: &[FileEntry]) -> (usize, usize) {
    let folders = entries.iter().filter(|entry| entry.is_dir).count();
    (folders, entries.len() - folders)
}
