//! Checks missing files, the size limit, permissions and that a failed save keeps the old file.

use super::*;

#[test]
fn a_saved_value_loads_and_a_missing_file_is_none() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("value.json");
    assert_eq!(load::<Vec<u32>>(&path, 64).unwrap(), None);
    save(&path, &vec![1, 2, 3], 64).unwrap();
    assert_eq!(load::<Vec<u32>>(&path, 64).unwrap(), Some(vec![1, 2, 3]));
}

#[test]
fn a_value_over_the_limit_is_not_saved_and_the_old_file_stays() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("value.json");
    save(&path, &vec![1], 16).unwrap();
    assert!(save(&path, &vec![0; 100], 16).is_err());
    assert_eq!(load::<Vec<u32>>(&path, 16).unwrap(), Some(vec![1]));
    let names: Vec<_> = std::fs::read_dir(directory.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["value.json"]);
}

#[test]
fn a_file_over_the_limit_is_invalid_data() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("value.json");
    std::fs::write(&path, vec![b' '; 17]).unwrap();
    assert_eq!(
        read(&path, 16).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );
    assert_eq!(read(&path, 17).unwrap().unwrap().len(), 17);
}

#[test]
fn a_missing_parent_directory_is_an_error() {
    let directory = tempfile::tempdir().unwrap();
    assert!(replace(&directory.path().join("absent/value.json"), b"1").is_err());
}

#[cfg(any(macos, linux))]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[cfg(any(macos, linux))]
#[test]
fn a_new_file_gets_the_permissions_of_an_ordinary_write() {
    let directory = tempfile::tempdir().unwrap();
    let ordinary = directory.path().join("ordinary.json");
    std::fs::write(&ordinary, b"1").unwrap();
    let path = directory.path().join("value.json");
    replace(&path, b"1").unwrap();
    assert_eq!(mode(&path), mode(&ordinary));
}

#[cfg(any(macos, linux))]
#[test]
fn a_replaced_file_keeps_its_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("value.json");
    std::fs::write(&path, b"1").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    replace(&path, b"2").unwrap();
    assert_eq!(mode(&path), 0o640);
}
