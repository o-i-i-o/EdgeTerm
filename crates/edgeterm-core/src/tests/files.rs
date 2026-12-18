//! Local file work: dropping entries into the Filer, copying, listing,
//! and the transfer commands' path whitelist.

#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn dropping_a_folder_on_the_filer_merges_it_into_the_shown_directory() {
    let dir = temp_dir("copy-into");
    let source = dir.join("project");
    std::fs::create_dir_all(source.join("src")).unwrap();
    std::fs::write(source.join("README.md"), b"hello").unwrap();
    std::fs::write(source.join("src/main.rs"), vec![7; 40]).unwrap();
    let destination = dir.join("shown");
    // An existing folder of the same name is merged into, and a file already
    // there is replaced — the rules a download into a local folder follows.
    std::fs::create_dir_all(destination.join("project")).unwrap();
    std::fs::write(destination.join("project/keep.txt"), b"kept").unwrap();
    std::fs::write(destination.join("project/README.md"), b"stale").unwrap();

    let summary = fs_local::copy_into(
        source.to_str().unwrap(),
        destination.to_str().unwrap(),
        &silent_progress(),
    )
    .unwrap();

    assert_eq!(summary.files, 2);
    assert_eq!(summary.skipped, 0);
    let copied = destination.join("project");
    assert_eq!(std::fs::read(copied.join("README.md")).unwrap(), b"hello");
    assert_eq!(
        std::fs::read(copied.join("src/main.rs")).unwrap(),
        vec![7; 40]
    );
    assert_eq!(std::fs::read(copied.join("keep.txt")).unwrap(), b"kept");

    std::fs::remove_dir_all(&dir).unwrap();
}

/// A remote entry staged for a drag is a copy of a server's file, and the OS
/// temporary folder is shared with every local user: the folders it lands in
/// must exclude them.
#[cfg(unix)]
#[test]
fn drag_staging_folders_are_owner_only() {
    use std::os::unix::fs::PermissionsExt as _;

    let staged = fs_local::drag_staging_path("report.txt").expect("stage a copy");
    let dir = staged.parent().expect("the per-drag folder");
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(dir), 0o700);
    assert_eq!(
        mode(dir.parent().unwrap()),
        0o700,
        "the EdgeTerm folder above it too"
    );
    assert_eq!(staged.file_name().unwrap(), "report.txt");

    // A folder an earlier build created with the default mode is closed on
    // the next run rather than refused.
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    fs_local::private_dir(dir).expect("an existing folder is kept");
    assert_eq!(mode(dir), 0o700);

    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn dropping_an_item_on_the_folder_it_lives_in_leaves_it_alone() {
    let dir = temp_dir("copy-self");
    let file = dir.join("notes.txt");
    std::fs::write(&file, b"original").unwrap();

    // Copying a path onto itself would truncate it, so it is skipped instead.
    let summary = fs_local::copy_into(
        file.to_str().unwrap(),
        dir.to_str().unwrap(),
        &silent_progress(),
    )
    .unwrap();
    assert_eq!((summary.files, summary.skipped), (0, 1));
    assert_eq!(std::fs::read(&file).unwrap(), b"original");

    let folder = dir.join("tree");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("inner.txt"), b"inner").unwrap();
    let summary = fs_local::copy_into(
        folder.to_str().unwrap(),
        dir.to_str().unwrap(),
        &silent_progress(),
    )
    .unwrap();
    assert_eq!((summary.files, summary.skipped), (0, 1));
    assert_eq!(std::fs::read(folder.join("inner.txt")).unwrap(), b"inner");

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_copy_refuses_a_destination_inside_its_own_source() {
    let dir = temp_dir("copy-loop");
    let source = dir.join("outer");
    std::fs::create_dir_all(source.join("inner")).unwrap();

    assert!(
        fs_local::copy_into(
            source.to_str().unwrap(),
            source.join("inner").to_str().unwrap(),
            &silent_progress(),
        )
        .is_err()
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[test]
fn a_copy_follows_file_links_skips_directory_links_and_never_writes_through_one() {
    let dir = temp_dir("copy-links");
    let source = dir.join("tree");
    std::fs::create_dir_all(source.join("real")).unwrap();
    std::fs::write(source.join("real/data.bin"), vec![1; 10]).unwrap();
    std::os::unix::fs::symlink(source.join("real/data.bin"), source.join("alias.bin")).unwrap();
    std::os::unix::fs::symlink(&source, source.join("loop")).unwrap();
    std::os::unix::fs::symlink(source.join("missing"), source.join("dangling")).unwrap();
    let destination = dir.join("shown");
    std::fs::create_dir_all(&destination).unwrap();

    let summary = fs_local::copy_into(
        source.to_str().unwrap(),
        destination.to_str().unwrap(),
        &silent_progress(),
    )
    .unwrap();

    assert_eq!((summary.files, summary.skipped), (2, 0));
    let copied = destination.join("tree");
    assert!(copied.join("alias.bin").is_file());
    assert!(copied.join("real/data.bin").is_file());
    assert!(!copied.join("loop").exists());
    assert!(!copied.join("dangling").exists());

    // A link already sitting where a file would land must not be written
    // through: the write would land wherever it points.
    let outside = dir.join("outside.txt");
    std::fs::write(&outside, b"untouched").unwrap();
    let planted = dir.join("planted");
    std::fs::create_dir_all(&planted).unwrap();
    std::os::unix::fs::symlink(&outside, planted.join("notes.txt")).unwrap();
    std::fs::write(dir.join("notes.txt"), b"new").unwrap();
    assert!(
        fs_local::copy_into(
            dir.join("notes.txt").to_str().unwrap(),
            planted.to_str().unwrap(),
            &silent_progress(),
        )
        .is_err()
    );
    assert_eq!(std::fs::read(&outside).unwrap(), b"untouched");

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn local_listing_reports_directories_and_sizes() {
    let dir = temp_dir("fs");
    std::fs::create_dir(dir.join("subdir")).unwrap();
    std::fs::write(dir.join("hello.txt"), b"0123456789").unwrap();

    let listing = fs_local::list(dir.to_str().unwrap()).expect("list");
    let names: Vec<&str> = listing.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, vec!["subdir", "hello.txt"]);

    let file = &listing.entries[1];
    assert!(!file.is_dir);
    assert_eq!(file.size, 10);
    assert!(file.modified.is_some());

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn local_parent_walks_up_one_level() {
    assert_eq!(fs_local::parent_of("/home/lijian/notes"), "/home/lijian");
    // The root has no parent to walk to.
    assert_eq!(fs_local::parent_of("/"), "/");
}

/// `fs_local::remove` with a sink and cancel flag that ignore both.
fn remove_entry(path: &str, is_dir: bool, recursive: bool) -> crate::error::Result<()> {
    struct IgnoreProgress;
    impl crate::session::ProgressSink for IgnoreProgress {
        fn send(&self, _: crate::session::TransferProgress) {}
    }
    fs_local::remove(
        path,
        is_dir,
        recursive,
        &IgnoreProgress,
        &crate::session::transfer::CancelFlag::default(),
    )
}

#[test]
fn local_file_operations_are_non_recursive_unless_asked() {
    let dir = temp_dir("local-operations");
    let folder = dir.join("folder");
    fs_local::mkdir(folder.to_str().unwrap()).expect("create folder");

    let original = folder.join("original.txt");
    let renamed = folder.join("renamed.txt");
    std::fs::write(&original, b"data").unwrap();
    fs_local::rename(original.to_str().unwrap(), renamed.to_str().unwrap()).expect("rename file");

    assert!(
        remove_entry(folder.to_str().unwrap(), true, false).is_err(),
        "non-empty directories must never be removed unless the caller asks"
    );
    remove_entry(renamed.to_str().unwrap(), false, false).expect("remove file");
    remove_entry(folder.to_str().unwrap(), true, false).expect("remove empty folder");

    std::fs::create_dir_all(folder.join("nested")).unwrap();
    std::fs::write(folder.join("nested/file.txt"), b"data").unwrap();
    remove_entry(folder.to_str().unwrap(), true, true).expect("remove folder tree");
    assert!(!folder.exists());

    std::fs::remove_dir_all(&dir).ok();
}

/// A recursive delete removes a link that points at a folder, but never the
/// folder it points at.
#[cfg(unix)]
#[test]
fn a_recursive_delete_unlinks_a_folder_symlink_without_following_it() {
    let dir = temp_dir("local-remove-link");
    let target = dir.join("target");
    fs_local::mkdir(target.to_str().unwrap()).expect("create target");
    std::fs::write(target.join("keep.txt"), b"keep").unwrap();
    let tree = dir.join("tree");
    fs_local::mkdir(tree.to_str().unwrap()).expect("create tree");
    std::os::unix::fs::symlink(&target, tree.join("link")).unwrap();

    remove_entry(tree.to_str().unwrap(), true, true).expect("remove tree");

    assert!(!tree.exists());
    assert!(
        target.join("keep.txt").exists(),
        "the link's target must be left alone"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn zmodem_file_io_uses_bounded_chunks_and_preserves_offsets() {
    const CHUNK_SIZE: usize = transfer_io::CHUNK_SIZE;

    let dir = temp_dir("zmodem-file-io");
    let path = dir.join("payload.bin");
    let path_string = path.to_string_lossy().into_owned();
    let access = TransferAccess::default();
    assert!(
        transfer_io::create_file(&access, &path_string)
            .await
            .is_err(),
        "a path the dialog never returned must be refused"
    );
    access.grant(path.clone(), TransferKind::Write);
    access.grant(path.clone(), TransferKind::Read);

    transfer_io::create_file(&access, &path_string)
        .await
        .expect("create target");

    let first = vec![0x5a; CHUNK_SIZE];
    let second = vec![0xa5; 17];
    transfer_io::write_chunk(&access, &path_string, 0, &B64.encode(&first))
        .await
        .expect("write first chunk");
    transfer_io::write_chunk(
        &access,
        &path_string,
        CHUNK_SIZE as u64,
        &B64.encode(&second),
    )
    .await
    .expect("write second chunk");
    transfer_io::finish_file(&access, &path_string, (first.len() + second.len()) as u64)
        .await
        .expect("finish target");

    let info = transfer_io::file_info(&access, &path_string)
        .await
        .expect("read metadata");
    assert_eq!(info.name, "payload.bin");
    assert_eq!(info.size, (first.len() + second.len()) as u64);

    let encoded = transfer_io::read_chunk(&access, &path_string, CHUNK_SIZE as u64, 17)
        .await
        .expect("read second chunk");
    assert_eq!(B64.decode(encoded).unwrap(), second);
    assert!(
        transfer_io::read_chunk(&access, &path_string, 0, (CHUNK_SIZE + 1) as u32)
            .await
            .is_err(),
        "reads larger than the fixed application chunk must be rejected"
    );
    assert!(
        transfer_io::write_chunk(
            &access,
            &path_string,
            0,
            &B64.encode(vec![0; CHUNK_SIZE + 1])
        )
        .await
        .is_err(),
        "writes larger than the fixed application chunk must be rejected"
    );

    std::fs::remove_dir_all(&dir).ok();
}

/// A receive writes to a name the dialog returned, but a name is not a file:
/// anything that can write the folder could put a link there and have the
/// download land somewhere else.
#[cfg(unix)]
#[tokio::test]
async fn a_link_planted_at_the_destination_is_refused() {
    let dir = temp_dir("zmodem-link");
    let elsewhere = dir.join("elsewhere.txt");
    std::fs::write(&elsewhere, b"untouched").unwrap();
    let link = dir.join("payload.bin");
    std::os::unix::fs::symlink(&elsewhere, &link).unwrap();

    let access = TransferAccess::default();
    access.grant(link.clone(), TransferKind::Write);
    let link_string = link.to_string_lossy().into_owned();

    assert!(
        transfer_io::create_file(&access, &link_string)
            .await
            .is_err(),
        "a link at the destination must not be written through"
    );
    assert_eq!(std::fs::read(&elsewhere).unwrap(), b"untouched");
    assert!(
        transfer_io::write_chunk(&access, &link_string, 0, &B64.encode(b"x"))
            .await
            .is_err()
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn transfers_accept_only_paths_the_dialog_returned() {
    let access = TransferAccess::default();
    let picked = std::env::temp_dir().join("edgeterm-picked.bin");
    let picked_string = picked.to_string_lossy().into_owned();

    assert!(access.require(&picked_string, TransferKind::Read).is_err());
    access.grant(picked.clone(), TransferKind::Read);
    assert_eq!(
        access.require(&picked_string, TransferKind::Read).unwrap(),
        picked
    );
    assert!(
        access.require(&picked_string, TransferKind::Write).is_err(),
        "a read pick is not a write grant"
    );

    // A pick covers exactly that file: a neighbour in the same directory, a
    // relative path and a traversal are all refused.
    let neighbour = std::env::temp_dir().join("edgeterm-other.bin");
    assert!(
        access
            .require(&neighbour.to_string_lossy(), TransferKind::Read)
            .is_err()
    );
    assert!(
        access
            .require("edgeterm-picked.bin", TransferKind::Read)
            .is_err()
    );
    let traversal = format!("{}/../etc/passwd", std::env::temp_dir().display());
    assert!(access.require(&traversal, TransferKind::Read).is_err());
}

#[test]
fn ordinary_transfer_grants_cover_only_the_picked_tree_or_write_parent() {
    let root = temp_dir("transfer-scope");
    let chosen_dir = root.join("chosen");
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir_all(chosen_dir.join("nested")).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let source = chosen_dir.join("nested/source.txt");
    let unrelated = elsewhere.join("secret.txt");
    std::fs::write(&source, b"source").unwrap();
    std::fs::write(&unrelated, b"secret").unwrap();

    let access = TransferAccess::default();
    assert!(
        access
            .require_transfer(source.to_str().unwrap(), TransferKind::Read)
            .is_err()
    );
    access.grant_directory(chosen_dir.clone(), TransferKind::Read);
    access.grant_directory(chosen_dir.clone(), TransferKind::Write);
    assert!(
        access
            .require_transfer(source.to_str().unwrap(), TransferKind::Read)
            .is_ok(),
        "a picked folder covers descendants for upload"
    );
    assert!(
        access
            .require_transfer(chosen_dir.to_str().unwrap(), TransferKind::Write)
            .is_ok(),
        "a picked folder itself can be a directory download destination"
    );
    assert!(
        access
            .require_transfer(
                &chosen_dir.join("new.txt").to_string_lossy(),
                TransferKind::Write
            )
            .is_ok(),
        "a picked destination folder authorizes direct children being downloaded"
    );
    assert!(
        access
            .require_transfer(
                &chosen_dir.join("nested/new.txt").to_string_lossy(),
                TransferKind::Write
            )
            .is_ok(),
        "recursive directory downloads may create nested paths"
    );
    assert!(
        access
            .require_transfer(source.to_str().unwrap(), TransferKind::Write)
            .is_ok(),
        "the destination-folder grant permits replacing a file within it"
    );

    let save_as = root.join("save-as.txt");
    access.grant(save_as.clone(), TransferKind::Write);
    assert!(
        access
            .require_transfer(save_as.to_str().unwrap(), TransferKind::Write)
            .is_ok()
    );
    assert!(
        access
            .require_transfer(
                &root.join("other.txt").to_string_lossy(),
                TransferKind::Write
            )
            .is_err()
    );
    assert!(
        access
            .require_transfer(unrelated.to_str().unwrap(), TransferKind::Read)
            .is_err()
    );

    std::fs::remove_dir_all(&root).ok();
}
