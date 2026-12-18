//! Copies of remote files handed to a local editor.

#![allow(clippy::unwrap_used)]

use super::*;

/// The temporary folder is shared with the rest of the machine, so the copies
/// this module keeps in it are the only ones a cleanup may remove.

#[test]
fn remote_edit_cleanup_leaves_foreign_entries_alone() {
    let root = temp_dir("remote-edit-clean");
    let leftover = root.join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&leftover).unwrap();
    std::fs::write(leftover.join("sshd_config"), b"PasswordAuthentication no\n").unwrap();

    let unsent = root.join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&unsent).unwrap();
    std::fs::write(unsent.join(".unsynced"), b"").unwrap();

    let foreign = root.join("someone-elses-notes");
    std::fs::create_dir_all(&foreign).unwrap();

    #[cfg(unix)]
    let link = {
        let link = root.join(uuid::Uuid::new_v4().to_string());
        std::os::unix::fs::symlink(&foreign, &link).unwrap();
        link
    };

    remote_edit::clean_leftovers_in(&root);

    assert!(!leftover.exists(), "a synced copy is removed");
    assert!(unsent.join(".unsynced").exists(), "unsent copies are kept");
    assert!(foreign.exists(), "an entry this module did not name stays");
    #[cfg(unix)]
    assert!(!link.exists(), "a link is removed, not followed");
    assert!(foreign.exists(), "following the link would have emptied it");

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn unsaved_state_keeps_dirty_pending_changed_and_missing_copies() {
    let root = temp_dir("remote-edit-state");
    let local = root.join("sshd_config");
    std::fs::write(&local, b"original").unwrap();
    let baseline = remote_edit::snapshot(&local);

    assert!(!remote_edit::copy_has_unsaved_changes(
        &local, baseline, false, false,
    ));
    assert!(remote_edit::copy_has_unsaved_changes(
        &local, baseline, true, false,
    ));
    assert!(remote_edit::copy_has_unsaved_changes(
        &local, baseline, false, true,
    ));

    std::fs::write(&local, b"editor save not uploaded").unwrap();
    assert!(remote_edit::copy_has_unsaved_changes(
        &local, baseline, false, false,
    ));
    assert!(remote_edit::copy_has_unsaved_changes(
        &local, None, false, false,
    ));
    std::fs::remove_file(&local).unwrap();
    assert!(remote_edit::copy_has_unsaved_changes(
        &local, baseline, false, false,
    ));

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn first_watch_requires_a_path_issued_for_the_same_session_and_remote() {
    let edits = remote_edit::RemoteEdits::default();
    let (path, reuse) = edits
        .local_path("session-a", "/etc/sshd_config", "sshd_config")
        .unwrap();
    assert!(!reuse);
    assert!(
        edits
            .authorized_local("session-a", "/etc/sshd_config", &path)
            .is_ok()
    );
    assert!(
        edits
            .authorized_local("session-b", "/etc/sshd_config", &path)
            .is_err()
    );
    assert!(
        edits
            .authorized_local("session-a", "/etc/other", &path)
            .is_err()
    );

    let retry = edits
        .local_path("session-a", "/etc/sshd_config", "sshd_config")
        .unwrap();
    assert_eq!(retry, (path.clone(), false));
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[test]
fn edit_paths_are_bound_to_a_backend_uuid_directory() {
    let edits = remote_edit::RemoteEdits::default();
    let root = std::env::temp_dir().join("EdgeTerm").join("edit");
    let uuid = uuid::Uuid::new_v4().to_string();
    let authorized = root.join(&uuid).join("notes.txt");
    assert!(edits.authorized_new_copy(&authorized).is_ok());

    assert!(
        edits
            .authorized_new_copy(&root.join("someone-else").join("notes.txt"))
            .is_err()
    );
    assert!(
        edits
            .authorized_new_copy(
                &std::env::temp_dir()
                    .join(format!("edgeterm-{uuid}"))
                    .join("notes.txt")
            )
            .is_err()
    );
    assert!(
        edits
            .authorized_new_copy(&root.join(&uuid).join("..").join("notes.txt"))
            .is_err()
    );
}
