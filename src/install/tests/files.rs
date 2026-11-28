//! Reading the files `install` is about to change.

use std::io;

use super::*;

#[test]
fn a_missing_file_reads_as_none() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(read_text(&dir.path().join("missing.json")).unwrap(), None);
}

#[test]
fn a_text_file_reads_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, "{\r\n  \"example\": \"Büro\"\r\n}").unwrap();
    let text = read_text(&path).unwrap();
    assert_eq!(text.as_deref(), Some("{\r\n  \"example\": \"Büro\"\r\n}"));
}

#[test]
fn a_file_at_the_size_limit_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.json");
    fs::write(&path, vec![b' '; MAX_TEXT_BYTES]).unwrap();
    let text = read_text(&path).unwrap().unwrap();
    assert_eq!(text.len(), MAX_TEXT_BYTES);
}

#[test]
fn a_file_above_the_size_limit_is_refused_with_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.json");
    fs::write(&path, vec![b' '; MAX_TEXT_BYTES + 1]).unwrap();
    let error = read_text(&path).unwrap_err();
    assert!(matches!(error, Error::Io { path: named, .. } if named == path));
}

#[test]
fn a_file_that_is_not_text_is_refused_with_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, [b'{', 0xff, b'}']).unwrap();
    let error = read_text(&path).unwrap_err();
    assert!(matches!(error, Error::Io { path: named, .. } if named == path));
}

// diff

#[test]
fn a_write_that_fails_part_way_removes_the_file_it_created() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let failed = create_filled(&path, |file| {
        std::io::Write::write_all(file, b"half")?;
        Err(io::Error::other("disk full"))
    });
    assert!(failed.is_err());
    assert!(!path.exists());
}

#[test]
fn a_file_that_was_there_is_not_removed_by_a_refused_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path, "mine\n").unwrap();
    let refused = write_new_private(&path, "new\n").unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine\n");
}
