//! The `require` entries of a pot.

use super::*;

/// The [`POTS`] with a `require` entry on `kiro-work`.
fn pots_with_proof(entry: &str) -> String {
    let require = format!("reserve_percent = 10\nrequire = [{entry}]");
    POTS.replacen("reserve_percent = 10", &require, 1)
}

/// A `require` entry for the account file of the Kiro stand-in.
const PROOF: &str = "{ file = \"~/.example-kiro/account.json\", contains = \
                         \"example-work-login\" }";

/// A machine whose `kiro-work` pot has the [`PROOF`] entry, and the
/// directory the account file belongs in.
fn machine_with_proof() -> (Machine, PathBuf) {
    let machine = Machine::new("", &pots_with_proof(PROOF));
    let dir = machine.dir(".example-kiro");
    (machine, dir)
}

#[test]
fn a_pot_whose_required_file_holds_its_text_takes_the_task() {
    let (machine, dir) = machine_with_proof();
    let account = "{\"login\": \"example-work-login\"}";
    fs::write(dir.join("account.json"), account).unwrap();
    let repo = machine.dir("work/repo");
    let decision = chosen(&machine, &request(&repo)).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_pot_whose_required_file_is_missing_gets_no_task() {
    let (machine, _dir) = machine_with_proof();
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request(&repo)));
    let expected = "the pot kiro-work requires the file ~/.example-kiro/account.json, which \
                        is not there as a regular file; sign the client in to the account the \
                        pot is meant for, or correct the require entry";
    assert_eq!(reason, expected);
}

#[test]
fn a_directory_in_place_of_a_required_file_does_not_hold() {
    let (machine, dir) = machine_with_proof();
    fs::create_dir(dir.join("account.json")).unwrap();
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.contains("which is not there as a regular file"));
}

#[test]
fn a_required_file_without_its_text_does_not_hold() {
    let (machine, dir) = machine_with_proof();
    let account = "{\"login\": \"example-user\"}";
    fs::write(dir.join("account.json"), account).unwrap();
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.contains("which does not hold the text the entry asks for"));
    assert!(!reason.contains("example-work-login"));
}

#[test]
fn a_required_file_is_searched_up_to_one_mebibyte() {
    let (machine, dir) = machine_with_proof();
    let filler = " ".repeat(usize::try_from(MAX_REQUIRE_BYTES).unwrap());
    fs::write(dir.join("account.json"), filler + "example-work-login").unwrap();
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.contains("which does not hold the text the entry asks for"));
}

#[test]
fn a_required_file_without_a_text_only_has_to_be_there() {
    let entry = "{ file = \"~/.example-kiro/account.json\" }";
    let machine = Machine::new("", &pots_with_proof(entry));
    fs::write(machine.dir(".example-kiro").join("account.json"), "{}").unwrap();
    let repo = machine.dir("work/repo");
    assert!(chosen(&machine, &request(&repo)).is_ok());
}

#[test]
fn a_required_file_named_by_a_relative_path_does_not_hold() {
    // The tests run in the directory of the crate, where this file is.
    let entry = Require {
        file: "Cargo.toml".to_string(),
        contains: None,
    };
    assert!(Path::new(&entry.file).is_file());
    let fault = require_fault(&entry, Path::new("/home/example-user"));
    assert_eq!(fault, Some("which is not an absolute path"));
}

#[test]
fn a_file_that_cannot_be_opened_contains_nothing() {
    let machine = machine();
    let missing = machine.dir("work").join("missing.json");
    assert!(!file_contains(&missing, "example-work-login"));
}
