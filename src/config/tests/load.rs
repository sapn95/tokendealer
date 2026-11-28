//! Reading a configuration file from disk.

use super::*;

/// A fresh directory next to the test binary, so that a test leaves
/// nothing outside the cargo target directory. It is deleted when dropped.
fn scratch_dir() -> tempfile::TempDir {
    let binary = std::env::current_exe().unwrap();
    tempfile::tempdir_in(binary.parent().unwrap()).unwrap()
}

/// Write `bytes` as a configuration file in a fresh directory. The
/// directory is returned too, because dropping it deletes the file.
fn file_with(bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = scratch_dir();
    let file = dir.path().join("config.toml");
    std::fs::write(&file, bytes).unwrap();
    (dir, file)
}

/// The message of the configuration error that loading `file` ends in.
fn load_refusal(file: &Path) -> String {
    match Config::load(file) {
        Err(Error::Config(message)) => message,
        other => panic!("expected a configuration error, got {other:?}"),
    }
}

#[test]
fn a_file_loads_into_what_its_text_parses_into() {
    let (_dir, file) = file_with(EXAMPLE.as_bytes());
    assert_eq!(
        Config::load(&file).unwrap(),
        Config::parse(EXAMPLE).unwrap()
    );
}

#[test]
fn a_missing_file_points_to_the_command_that_writes_one() {
    let dir = scratch_dir();
    let file = dir.path().join("config.toml");
    let expected = format!(
        "no configuration file at {}; write one with `tokendealer config init`, or print \
             the example with `tokendealer config example`",
        file.display()
    );
    assert_eq!(load_refusal(&file), expected);
}

#[test]
fn a_file_that_is_not_text_is_refused_with_its_path() {
    let (_dir, file) = file_with(b"version = 1 # \xff\xfe");
    let expected = format!("{} is not UTF-8 text", file.display());
    assert_eq!(load_refusal(&file), expected);
}

/// The byte order mark as UTF-8 writes it.
const UTF8_MARK: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// `text` as Windows PowerShell 5.1 writes redirected output: UTF-16,
/// low byte first, behind a byte order mark.
fn utf16_le(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().flat_map(u16::to_le_bytes);
    UTF16_LE_MARK.into_iter().chain(units).collect()
}

#[test]
fn a_file_behind_a_utf8_byte_order_mark_is_read_without_the_mark() {
    let bytes = [&UTF8_MARK[..], VALID.as_bytes()].concat();
    let (_dir, file) = file_with(&bytes);
    assert_eq!(Config::load(&file).unwrap(), Config::parse(VALID).unwrap());
}

#[test]
fn the_text_of_a_file_does_not_start_with_its_byte_order_mark() {
    let bytes = [&UTF8_MARK[..], b"version = 1"].concat();
    let text = text_of(Path::new("config.toml"), bytes).unwrap();
    assert_eq!(text, "version = 1");
}

#[test]
fn a_byte_order_mark_does_not_shift_the_line_of_an_error() {
    let text = "version = 1\ncolour = \"red\"\n";
    let bytes = [&UTF8_MARK[..], text.as_bytes()].concat();
    let (_dir, file) = file_with(&bytes);
    let expected = format!("{}: line 2: unknown key;", file.display());
    let message = load_refusal(&file);
    assert!(message.starts_with(&expected), "{message}");
}

#[test]
fn a_utf16_file_is_refused_with_what_it_is_and_how_it_usually_happens() {
    let (_dir, file) = file_with(&utf16_le(EXAMPLE));
    let expected = format!(
        "{} is UTF-16 text, and a configuration has to be UTF-8. This is what Windows \
             PowerShell writes when output is redirected with `>`; write the file with \
             `| Out-File -Encoding utf8` instead",
        file.display()
    );
    assert_eq!(load_refusal(&file), expected);
}

#[test]
fn utf16_is_known_by_its_byte_order_mark_in_either_order() {
    assert!(is_utf16(&utf16_le("version = 1")));
    assert!(is_utf16(&[0xFE, 0xFF, 0x00, b'v']));
}

#[test]
fn text_without_a_utf16_byte_order_mark_is_not_taken_for_utf16() {
    let with_utf8_mark = [&UTF8_MARK[..], b"version = 1"].concat();
    assert!(!is_utf16(b"version = 1"));
    assert!(!is_utf16(&with_utf8_mark));
    assert!(!is_utf16(b""));
    assert!(!is_utf16(&[0xFF]));
}

#[test]
fn the_utf8_byte_order_mark_is_the_character_that_is_skipped() {
    assert_eq!(BYTE_ORDER_MARK.to_string().as_bytes(), UTF8_MARK);
}

#[test]
fn a_path_that_cannot_be_read_as_a_file_is_refused_with_its_path() {
    // A directory stands in for every path that opens or reads badly.
    let dir = scratch_dir();
    let message = load_refusal(dir.path());
    let expected = format!("cannot read {}: ", dir.path().display());
    assert!(message.starts_with(&expected), "{message}");
}

#[test]
fn an_invalid_file_is_refused_with_its_path_in_front() {
    let (_dir, file) = file_with(with("warn_at = [80, 95]", "warn_at = [0]").as_bytes());
    let expected = format!(
        "{}: settings.warn_at holds 0; each value must be 1 to 99",
        file.display()
    );
    assert_eq!(load_refusal(&file), expected);
}

/// [`VALID`] padded with a comment to exactly `bytes` bytes.
fn padded_to(bytes: u64) -> Vec<u8> {
    let mut text = format!("{VALID}# ").into_bytes();
    text.resize(usize::try_from(bytes).unwrap(), b'x');
    text
}

#[test]
fn a_file_of_exactly_the_size_limit_is_read() {
    let (_dir, file) = file_with(&padded_to(MAX_BYTES));
    assert_eq!(Config::load(&file).unwrap(), Config::parse(VALID).unwrap());
}

#[test]
fn a_file_one_byte_over_the_size_limit_is_refused() {
    let (_dir, file) = file_with(&padded_to(MAX_BYTES + 1));
    let message = load_refusal(&file);
    assert!(
        message.contains(&format!("larger than {MAX_BYTES} bytes")),
        "{message}"
    );
}
