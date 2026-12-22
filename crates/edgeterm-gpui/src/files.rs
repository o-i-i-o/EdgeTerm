//! File browser state and operations shared by the Filer panel and the
//! dual-pane SFTP/FTP workspace.

use std::path::Path;

use gpui::{Context, MouseDownEvent};
use serde_json::json;

use edgeterm_core::model::DirListing;
use edgeterm_core::transfer_access::TransferKind;

use crate::state::{
    join_path, join_remote, local_parent, remote_parent, BrowserState, Dialog, EdgeTermApp,
    FileItem, FileWorkspace, InputAction, InputDialog, InputField, SideRef, SortKey, TransferUi,
};

impl EdgeTermApp {
    pub fn browser_ref(&self, side: &SideRef) -> Option<&BrowserState> {
        self.browser(side)
    }

    fn browser(&self, side: &SideRef) -> Option<&BrowserState> {
        match side {
            SideRef::FilerLocal => Some(&self.filer.local),
            SideRef::FilerRemote => Some(&self.filer.remote),
            SideRef::SessionLocal(id) => self.file_browsers.get(id).map(|w| &w.local),
            SideRef::SessionRemote(id) => self.file_browsers.get(id).map(|w| &w.remote),
        }
    }

    fn browser_mut(&mut self, side: &SideRef) -> Option<&mut BrowserState> {
        match side {
            SideRef::FilerLocal => Some(&mut self.filer.local),
            SideRef::FilerRemote => Some(&mut self.filer.remote),
            SideRef::SessionLocal(id) => self.file_browsers.get_mut(id).map(|w| &mut w.local),
            SideRef::SessionRemote(id) => self.file_browsers.get_mut(id).map(|w| &mut w.remote),
        }
    }

    pub fn remote_session_for(&self, side: &SideRef) -> Option<String> {
        match side {
            SideRef::FilerRemote => self.filer.remote_session.clone(),
            SideRef::SessionRemote(id) => Some(id.clone()),
            _ => None,
        }
    }

    pub fn side_path(&self, side: &SideRef) -> String {
        self.browser(side)
            .map(|b| b.path.clone())
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| {
                if self.remote_session_for(side).is_some() {
                    "/".into()
                } else {
                    self.service.local_home()
                }
            })
    }

    pub fn side_is_remote(&self, side: &SideRef) -> bool {
        self.remote_session_for(side).is_some()
    }

    pub fn side_title(&self, side: &SideRef) -> String {
        match side {
            SideRef::FilerLocal | SideRef::SessionLocal(_) => "Local Computer".into(),
            SideRef::FilerRemote => self
                .filer
                .remote_session
                .as_ref()
                .and_then(|id| self.sessions.get(id))
                .map(|s| {
                    format!(
                        "{} Server — {}",
                        s.profile.protocol().to_uppercase(),
                        s.profile.name
                    )
                })
                .unwrap_or_else(|| "Remote".into()),
            SideRef::SessionRemote(id) => self
                .sessions
                .get(id)
                .map(|s| {
                    format!(
                        "{} Server — {}",
                        s.profile.protocol().to_uppercase(),
                        s.profile.name
                    )
                })
                .unwrap_or_else(|| "Remote".into()),
        }
    }

    pub fn ensure_file_workspace(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.file_browsers.contains_key(session_id) {
            return;
        }
        let local = BrowserState {
            path: self.service.local_home(),
            ..Default::default()
        };
        let remote = BrowserState {
            path: "/".into(),
            ..Default::default()
        };
        self.file_browsers.insert(
            session_id.to_string(),
            FileWorkspace {
                local,
                remote,
            },
        );
        let home = self.service.local_home();
        self.load_local_browser(SideRef::SessionLocal(session_id.to_string()), home, cx);
    }

    pub fn load_file_workspace_remote(
        &mut self,
        session_id: &str,
        path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !self.file_browsers.contains_key(session_id) {
            self.ensure_file_workspace(session_id, cx);
        }
        self.load_remote_browser(SideRef::SessionRemote(session_id.to_string()), path, cx);
    }

    pub fn load_local_browser(&mut self, side: SideRef, path: String, cx: &mut Context<Self>) {
        let path = if path.trim().is_empty() {
            self.service.local_home()
        } else {
            path
        };
        let result = self.service.local_list(&path);
        if let Some(browser) = self.browser_mut(&side) {
            browser.loading = false;
            match result {
                Ok(listing) => browser.set_listing(listing),
                Err(error) => browser.error = Some(error.to_string()),
            }
        }
        cx.notify();
    }

    pub fn load_remote_browser(
        &mut self,
        side: SideRef,
        path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(session_id) = self.remote_session_for(&side) else {
            if let Some(browser) = self.browser_mut(&side) {
                browser.error = Some("No remote session is connected".into());
                browser.loading = false;
            }
            return;
        };
        let connected = self
            .sessions
            .get(&session_id)
            .map(|s| s.state == crate::state::ConnState::Connected)
            .unwrap_or(false);
        if !connected {
            if let Some(browser) = self.browser_mut(&side) {
                browser.error = Some("Session disconnected — reconnect to browse files".into());
                browser.loading = false;
            }
            cx.notify();
            return;
        }
        if let Some(browser) = self.browser_mut(&side) {
            browser.loading = true;
            browser.error = None;
        }
        let service = self.service.clone();
        let sid = session_id.clone();
        let target = path.filter(|p| !p.trim().is_empty());
        let handle = crate::state::runtime().spawn(async move {
            let path = match target {
                Some(path) => path,
                None => service.sftp_home(&sid).await.map_err(|e| e.to_string())?,
            };
            let listing = service.sftp_list(&sid, path).await.map_err(|e| e.to_string())?;
            Ok::<DirListing, String>(listing)
        });
        let side_for_update = side.clone();
        cx.spawn(async move |this, cx| {
            let result = handle.await;
            let _ = this.update(cx, |app, cx| {
                if app.remote_session_for(&side_for_update) != Some(session_id.clone()) {
                    return;
                }
                if let Some(browser) = app.browser_mut(&side_for_update) {
                    browser.loading = false;
                    match result {
                        Ok(Ok(listing)) => browser.set_listing(listing),
                        Ok(Err(error)) => browser.error = Some(error),
                        Err(error) => browser.error = Some(format!("file task failed: {error}")),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_side(&mut self, side: SideRef, cx: &mut Context<Self>) {
        let path = self.side_path(&side);
        if self.side_is_remote(&side) {
            self.load_remote_browser(side, Some(path), cx);
        } else {
            self.load_local_browser(side, path, cx);
        }
    }

    pub fn side_parent(&self, side: &SideRef) -> String {
        let path = self.side_path(side);
        if self.side_is_remote(side) {
            remote_parent(&path)
        } else {
            local_parent(&path)
        }
    }

    pub fn navigate_side_up(&mut self, side: SideRef, cx: &mut Context<Self>) {
        let parent = self.side_parent(&side);
        if self.side_is_remote(&side) {
            self.load_remote_browser(side, Some(parent), cx);
        } else {
            self.load_local_browser(side, parent, cx);
        }
    }

    pub fn navigate_side_home(&mut self, side: SideRef, cx: &mut Context<Self>) {
        if self.side_is_remote(&side) {
            self.load_remote_browser(side, None, cx);
        } else {
            let home = self.service.local_home();
            self.load_local_browser(side, home, cx);
        }
    }

    pub fn open_side_path_prompt(&mut self, side: SideRef, cx: &mut Context<Self>) {
        let path = self.side_path(&side);
        self.open_input_dialog(
            self.tr("Open Folder").to_string(),
            vec![InputField {
                key: "path".into(),
                label: self.tr("Path").to_string(),
                secret: false,
            }],
            InputAction::FilerPath(side),
            vec![("path".to_string(), path)],
            cx,
        );
    }

    pub fn create_folder_prompt(&mut self, side: SideRef, cx: &mut Context<Self>) {
        self.open_input_dialog(
            self.tr("New Folder").to_string(),
            vec![InputField {
                key: "name".into(),
                label: self.tr("Name").to_string(),
                secret: false,
            }],
            InputAction::FilerMkdir(side),
            Vec::new(),
            cx,
        );
    }

    pub fn create_file_prompt(&mut self, side: SideRef, cx: &mut Context<Self>) {
        self.open_input_dialog(
            self.tr("New File").to_string(),
            vec![InputField {
                key: "name".into(),
                label: self.tr("Name").to_string(),
                secret: false,
            }],
            InputAction::FilerNewFile(side),
            Vec::new(),
            cx,
        );
    }

    pub fn rename_entry_prompt(&mut self, side: SideRef, cx: &mut Context<Self>) {
        let Some(item) = self
            .browser(&side)
            .and_then(|browser| browser.selected_items().into_iter().next())
        else {
            self.toast("Select one item to rename");
            return;
        };
        self.open_input_dialog(
            self.tr("Rename").to_string(),
            vec![InputField {
                key: "name".into(),
                label: self.tr("Name").to_string(),
                secret: false,
            }],
            InputAction::FilerRename {
                side,
                from: item.path.clone(),
                is_dir: item.is_dir,
            },
            vec![("name".to_string(), item.name)],
            cx,
        );
    }

    pub fn delete_entry_prompt(&mut self, side: SideRef, cx: &mut Context<Self>) {
        let entries = self
            .browser(&side)
            .map(|browser| browser.selected_items())
            .unwrap_or_default();
        if entries.is_empty() {
            self.toast("Select items to delete");
            return;
        }
        self.dialog = Some(Dialog::ConfirmDeleteFiles { side, entries });
        self.focus_kind = crate::state::FocusKind::Dialog;
        cx.notify();
    }

    pub fn open_upload_prompt(&mut self, remote: SideRef, cx: &mut Context<Self>) {
        let remote_dir = self.side_path(&remote);
        self.open_input_dialog(
            self.tr("Upload").to_string(),
            vec![InputField {
                key: "path".into(),
                label: self.tr("Local file or folder").to_string(),
                secret: false,
            }],
            InputAction::FilerUpload {
                remote,
                remote_dir,
            },
            vec![("path".to_string(), String::new())],
            cx,
        );
    }

    pub fn file_entry_clicked(
        &mut self,
        side: SideRef,
        item: FileItem,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<String> = self
            .browser(&side)
            .map(|browser| {
                browser
                    .sorted_entries()
                    .into_iter()
                    .map(|entry| entry.path.clone())
                    .collect()
            })
            .unwrap_or_default();
        if let Some(browser) = self.browser_mut(&side) {
            let ctrl = event.modifiers.control || event.modifiers.platform;
            let shift = event.modifiers.shift;
            if ctrl {
                if !browser.selected.remove(&item.path) {
                    browser.selected.insert(item.path.clone());
                    browser.anchor = Some(item.path.clone());
                }
            } else if shift {
                if let Some(anchor) = browser.anchor.clone() {
                    let start = paths.iter().position(|p| p == &anchor);
                    let end = paths.iter().position(|p| p == &item.path);
                    if let (Some(start), Some(end)) = (start, end) {
                        let (lo, hi) = if start <= end {
                            (start, end)
                        } else {
                            (end, start)
                        };
                        browser.selected.clear();
                        for path in &paths[lo..=hi] {
                            browser.selected.insert(path.clone());
                        }
                    } else {
                        browser.selected.clear();
                        browser.selected.insert(item.path.clone());
                    }
                } else {
                    browser.selected.clear();
                    browser.selected.insert(item.path.clone());
                    browser.anchor = Some(item.path.clone());
                }
            } else {
                browser.selected.clear();
                browser.selected.insert(item.path.clone());
                browser.anchor = Some(item.path.clone());
            }
        }
        if event.click_count >= 2 {
            self.activate_file_entry(side, item, cx);
        }
        cx.notify();
    }

    pub fn activate_file_entry(&mut self, side: SideRef, item: FileItem, cx: &mut Context<Self>) {
        if item.is_dir {
            if self.side_is_remote(&side) {
                self.load_remote_browser(side, Some(item.path), cx);
            } else {
                self.load_local_browser(side, item.path, cx);
            }
            return;
        }
        if self.side_is_remote(&side) {
            self.download_items(
                side,
                vec![item],
                cx,
            );
        } else if let Err(error) = self.service.open_local_path(&item.path) {
            self.toast(format!("Cannot open file: {error}"));
        }
        cx.notify();
    }

    pub fn cycle_sort(&mut self, side: SideRef, cx: &mut Context<Self>) {
        if let Some(browser) = self.browser_mut(&side) {
            if browser.ascending {
                browser.ascending = false;
            } else {
                browser.ascending = true;
                browser.sort_key = match browser.sort_key {
                    SortKey::Name => SortKey::Size,
                    SortKey::Size => SortKey::Modified,
                    SortKey::Modified => SortKey::Name,
                };
            }
        }
        cx.notify();
    }

    pub fn download_selected(&mut self, remote: SideRef, cx: &mut Context<Self>) {
        let items = self
            .browser(&remote)
            .map(|browser| browser.selected_items())
            .unwrap_or_default();
        if items.is_empty() {
            self.toast("Select remote items to download");
            return;
        }
        self.download_items(remote, items, cx);
    }

    pub fn download_items(
        &mut self,
        remote: SideRef,
        items: Vec<FileItem>,
        cx: &mut Context<Self>,
    ) {
        let Some(session_id) = self.remote_session_for(&remote) else {
            self.toast("No remote session");
            return;
        };
        let dest_side = match &remote {
            SideRef::FilerRemote => SideRef::FilerLocal,
            SideRef::SessionRemote(id) => SideRef::SessionLocal(id.clone()),
            _ => return,
        };
        let dest_dir = self.side_path(&dest_side);
        if dest_dir.is_empty() {
            self.toast("Choose a local destination folder first");
            return;
        }
        let transfer_id = self.begin_transfer(format!(
            "Download {} item{}",
            items.len(),
            if items.len() == 1 { "" } else { "s" }
        ));
        let service = self.service.clone();
        let dest_for_task = dest_dir.clone();
        let items_for_task = items.clone();
        let transfer_for_task = transfer_id.clone();
        let handle = crate::state::runtime().spawn(async move {
            for item in items_for_task {
                let local = join_path(&dest_for_task, &item.name);
                service.grant_transfer_path(&local, TransferKind::Write);
                service
                    .sftp_download(
                        &session_id,
                        item.path.clone(),
                        local,
                        Some(transfer_for_task.clone()),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
            }
            Ok::<(), String>(())
        });
        let remote_for_update = remote.clone();
        let dest_for_update = dest_side.clone();
        cx.spawn(async move |this, cx| {
            let result = handle.await;
            let _ = this.update(cx, |app, cx| {
                app.finish_transfer(&transfer_id, result);
                app.refresh_side(remote_for_update, cx);
                app.refresh_side(dest_for_update, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn upload_selected(
        &mut self,
        local: SideRef,
        remote: SideRef,
        cx: &mut Context<Self>,
    ) {
        let items = self
            .browser(&local)
            .map(|browser| browser.selected_items())
            .unwrap_or_default();
        if items.is_empty() {
            self.toast("Select local items to upload");
            return;
        }
        let remote_dir = self.side_path(&remote);
        let Some(session_id) = self.remote_session_for(&remote) else {
            self.toast("No remote session");
            return;
        };
        let transfer_id = self.begin_transfer(format!(
            "Upload {} item{}",
            items.len(),
            if items.len() == 1 { "" } else { "s" }
        ));
        let service = self.service.clone();
        let remote_for_task = remote_dir.clone();
        let items_for_task = items.clone();
        let transfer_for_task = transfer_id.clone();
        let handle = crate::state::runtime().spawn(async move {
            for item in items_for_task {
                let target = join_remote(&remote_for_task, &item.name);
                service.grant_transfer_path(&item.path, TransferKind::Read);
                service
                    .sftp_upload(
                        &session_id,
                        item.path.clone(),
                        target,
                        Some(transfer_for_task.clone()),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
            }
            Ok::<(), String>(())
        });
        let local_for_update = local.clone();
        let remote_for_update = remote.clone();
        cx.spawn(async move |this, cx| {
            let result = handle.await;
            let _ = this.update(cx, |app, cx| {
                app.finish_transfer(&transfer_id, result);
                app.refresh_side(local_for_update, cx);
                app.refresh_side(remote_for_update, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn upload_local_path(
        &mut self,
        remote: SideRef,
        remote_dir: String,
        local_path: String,
        cx: &mut Context<Self>,
    ) {
        let Some(session_id) = self.remote_session_for(&remote) else {
            self.toast("No remote session");
            return;
        };
        let name = Path::new(&local_path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| local_path.clone());
        let target = join_remote(&remote_dir, &name);
        let transfer_id = self.begin_transfer(format!("Upload {name}"));
        let service = self.service.clone();
        let local_for_task = local_path.clone();
        let transfer_for_task = transfer_id.clone();
        let handle = crate::state::runtime().spawn(async move {
            service.grant_transfer_path(&local_for_task, TransferKind::Read);
            service
                .sftp_upload(&session_id, local_for_task, target, Some(transfer_for_task))
                .await
                .map_err(|error| error.to_string())
        });
        let remote_for_update = remote.clone();
        cx.spawn(async move |this, cx| {
            let result = handle.await;
            let _ = this.update(cx, |app, cx| {
                app.finish_transfer(&transfer_id, result);
                app.refresh_side(remote_for_update, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn begin_transfer(&mut self, label: String) -> String {
        let id = format!("transfer-{}", self.transfer_counter);
        self.transfer_counter += 1;
        self.transfers.insert(
            id.clone(),
            TransferUi {
                label,
                transferred: 0,
                total: 0,
                done: false,
                error: None,
            },
        );
        id
    }

    pub fn finish_transfer(&mut self, id: &str, result: Result<Result<(), String>, tokio::task::JoinError>) {
        let error = match result {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(error),
            Err(error) => Some(format!("transfer task failed: {error}")),
        };
        if let Some(transfer) = self.transfers.get_mut(id) {
            transfer.done = true;
            transfer.error = error.clone();
        }
        if let Some(error) = error {
            self.toast(error);
        } else {
            self.toast("Transfer complete");
        }
    }

    pub fn delete_entries_now(
        &mut self,
        side: SideRef,
        entries: Vec<FileItem>,
        cx: &mut Context<Self>,
    ) {
        if entries.is_empty() {
            return;
        }
        let Some(remote_session) = self.remote_session_for(&side) else {
            // Local deletion.
            let service = self.service.clone();
            let transfer_id = self.begin_transfer(format!("Delete {} items", entries.len()));
            let items = entries.clone();
            let handle = crate::state::runtime().spawn(async move {
                for item in items {
                    service.local_remove(&item.path, item.is_dir, true, None).map_err(|e| e.to_string())?;
                }
                Ok::<(), String>(())
            });
            let side_for_update = side.clone();
            cx.spawn(async move |this, cx| {
                let result = handle.await;
                let _ = this.update(cx, |app, cx| {
                    app.finish_transfer(&transfer_id, result);
                    app.refresh_side(side_for_update, cx);
                    cx.notify();
                });
            })
            .detach();
            return;
        };
        let service = self.service.clone();
        let transfer_id = self.begin_transfer(format!("Delete {} items", entries.len()));
        let transfer_for_task = transfer_id.clone();
        let items = entries.clone();
        let handle = crate::state::runtime().spawn(async move {
            for item in items {
                service
                    .sftp_remove(
                        &remote_session,
                        item.path,
                        item.is_dir,
                        true,
                        Some(transfer_for_task.clone()),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
            }
            Ok::<(), String>(())
        });
        let side_for_update = side.clone();
        cx.spawn(async move |this, cx| {
            let result = handle.await;
            let _ = this.update(cx, |app, cx| {
                app.finish_transfer(&transfer_id, result);
                app.refresh_side(side_for_update, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn submit_file_input(
        &mut self,
        action: &InputAction,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match action {
            InputAction::FilerPath(side) => {
                let path = self.form.get("path").trim().to_string();
                if self.side_is_remote(side) {
                    self.load_remote_browser(side.clone(), Some(path), cx);
                } else {
                    self.load_local_browser(side.clone(), path, cx);
                }
                Ok(())
            }
            InputAction::FilerMkdir(side) => {
                let name = self.form.get("name").trim().to_string();
                if name.is_empty() {
                    return Err("Enter a folder name".into());
                }
                let base = self.side_path(side);
                let target = if self.side_is_remote(side) {
                    join_remote(&base, &name)
                } else {
                    join_path(&base, &name)
                };
                if let Some(session_id) = self.remote_session_for(side) {
                    let service = self.service.clone();
                    let side = side.clone();
                    let target_for_task = target.clone();
                    let handle = crate::state::runtime().spawn(async move {
                        service
                            .sftp_mkdir(&session_id, target_for_task)
                            .await
                            .map_err(|e| e.to_string())
                    });
                    cx.spawn(async move |this, cx| {
                        let result = handle.await;
                        let _ = this.update(cx, |app, cx| {
                            match result {
                                Ok(Ok(())) => {
                                    app.refresh_side(side.clone(), cx);
                                }
                                Ok(Err(error)) => app.toast(error),
                                Err(error) => app.toast(format!("mkdir failed: {error}")),
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                } else {
                    self.service.local_mkdir(&target).map_err(|e| e.to_string())?;
                    self.refresh_side(side.clone(), cx);
                }
                Ok(())
            }
            InputAction::FilerNewFile(side) => {
                let name = self.form.get("name").trim().to_string();
                if name.is_empty() {
                    return Err("Enter a file name".into());
                }
                let base = self.side_path(side);
                let target = if self.side_is_remote(side) {
                    join_remote(&base, &name)
                } else {
                    join_path(&base, &name)
                };
                if let Some(session_id) = self.remote_session_for(side) {
                    let service = self.service.clone();
                    let side = side.clone();
                    let target_for_task = target.clone();
                    let handle = crate::state::runtime().spawn(async move {
                        service
                            .sftp_create_file(&session_id, target_for_task)
                            .await
                            .map_err(|e| e.to_string())
                    });
                    cx.spawn(async move |this, cx| {
                        let result = handle.await;
                        let _ = this.update(cx, |app, cx| {
                            match result {
                                Ok(Ok(())) => app.refresh_side(side.clone(), cx),
                                Ok(Err(error)) => app.toast(error),
                                Err(error) => app.toast(format!("create failed: {error}")),
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                } else {
                    self.service
                        .local_create_file(&target)
                        .map_err(|e| e.to_string())?;
                    self.refresh_side(side.clone(), cx);
                }
                Ok(())
            }
            InputAction::FilerRename {
                side,
                from,
                is_dir: _,
            } => {
                let name = self.form.get("name").trim().to_string();
                if name.is_empty() {
                    return Err("Enter a new name".into());
                }
                let parent = if self.side_is_remote(side) {
                    remote_parent(from)
                } else {
                    local_parent(from)
                };
                let target = if self.side_is_remote(side) {
                    join_remote(&parent, &name)
                } else {
                    join_path(&parent, &name)
                };
                if let Some(session_id) = self.remote_session_for(side) {
                    let service = self.service.clone();
                    let side = side.clone();
                    let from = from.clone();
                    let target_for_task = target.clone();
                    let handle = crate::state::runtime().spawn(async move {
                        service
                            .sftp_rename(&session_id, from, target_for_task)
                            .await
                            .map_err(|e| e.to_string())
                    });
                    cx.spawn(async move |this, cx| {
                        let result = handle.await;
                        let _ = this.update(cx, |app, cx| {
                            match result {
                                Ok(Ok(())) => app.refresh_side(side.clone(), cx),
                                Ok(Err(error)) => app.toast(error),
                                Err(error) => app.toast(format!("rename failed: {error}")),
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                } else {
                    self.service
                        .local_rename(from, &target)
                        .map_err(|e| e.to_string())?;
                    self.refresh_side(side.clone(), cx);
                }
                Ok(())
            }
            InputAction::FilerUpload { remote, remote_dir } => {
                let local = self.form.get("path").trim().to_string();
                if local.is_empty() {
                    return Err("Enter a local path to upload".into());
                }
                if !Path::new(&local).exists() {
                    return Err("That local path does not exist".into());
                }
                self.upload_local_path(remote.clone(), remote_dir.clone(), local, cx);
                Ok(())
            }
            _ => Err("Unsupported input action".into()),
        }
    }

    /// Debug-friendly payload used by settings export.
    pub fn settings_json(&self) -> serde_json::Value {
        serde_json::to_value(&self.settings).unwrap_or_else(|_| json!({}))
    }

    pub fn open_input_dialog(
        &mut self,
        title: String,
        fields: Vec<InputField>,
        action: InputAction,
        defaults: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        self.form.clear();
        for field in &fields {
            self.form.set(&field.key, String::new());
            self.form.focus(&field.key);
        }
        for (key, value) in defaults {
            self.form.set(&key, value);
        }
        self.form.active = fields.first().map(|f| f.key.clone());
        self.dialog = Some(Dialog::Input(InputDialog {
            title,
            fields,
            action,
            error: None,
        }));
        self.focus_kind = crate::state::FocusKind::Dialog;
        cx.notify();
    }
}
