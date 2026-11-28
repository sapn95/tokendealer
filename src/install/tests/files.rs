//! Reading the files `install` is about to change.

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
