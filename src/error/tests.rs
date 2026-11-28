use super::*;

#[test]
fn exit_codes_tell_a_refusal_from_a_broken_setup() {
    let io = Error::io(Path::new("x"), io::Error::other("boom"));
    let codes = [
        io.exit_code(),
        Error::Usage(String::new()).exit_code(),
        Error::Policy(String::new()).exit_code(),
        Error::Config(String::new()).exit_code(),
        Error::Client(String::new()).exit_code(),
    ];
    assert_eq!(codes, [1, 2, 3, 4, 5]);
}

#[test]
fn an_io_error_names_its_path() {
    let error = Error::io(Path::new("some/file.json"), io::Error::other("boom"));
    assert_eq!(error.to_string(), "some/file.json: boom");
}

#[test]
fn each_kind_says_what_it_is_first_except_a_usage_error() {
    let words = |error: Error| error.to_string();
    assert_eq!(words(Error::Config("x".into())), "configuration: x");
    assert_eq!(words(Error::Policy("x".into())), "refused: x");
    assert_eq!(words(Error::Client("x".into())), "client: x");
    assert_eq!(words(Error::Usage("x".into())), "x");
}

#[test]
fn only_an_io_error_has_a_cause_behind_it() {
    use std::error::Error as _;
    let io = Error::io(Path::new("x"), io::Error::other("boom"));
    assert_eq!(
        io.source().map(ToString::to_string),
        Some("boom".to_string())
    );
    assert!(Error::Config(String::new()).source().is_none());
    assert!(Error::Policy(String::new()).source().is_none());
    assert!(Error::Client(String::new()).source().is_none());
    assert!(Error::Usage(String::new()).source().is_none());
}
