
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
