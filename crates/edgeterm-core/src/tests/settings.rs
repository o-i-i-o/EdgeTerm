//! Portable mode configuration directory.

use super::*;

#[test]
fn portable_mode_requires_a_data_directory_next_to_the_executable() {
    let dir = temp_dir("portable");

    assert_eq!(portable_data_dir_in(&dir), None);

    std::fs::write(dir.join("data"), b"").expect("write plain file");
    // A plain file named `data` is not the marker.
    assert_eq!(portable_data_dir_in(&dir), None);

    std::fs::remove_file(dir.join("data")).expect("remove file");
    std::fs::create_dir(dir.join("data")).expect("create data dir");
    assert_eq!(portable_data_dir_in(&dir), Some(dir.join("data")));

    std::fs::remove_dir_all(&dir).ok();
}
