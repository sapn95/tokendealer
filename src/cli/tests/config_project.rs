//! `config check` and `config init --project`: the project file.

use std::fs;
use std::path::{Path, PathBuf};

use clap::Parser;

use super::support::{CONFIG, args};
use crate::cli::NAME;
use crate::cli::args::{Cli, Command, ConfigAction};
use crate::cli::config::{check, init_project};
use crate::cli::config_report::project_report;
use crate::cli::output::Output;
use crate::paths::Dirs;
use crate::project::{self, FILE_NAME, Found, Untrusted};

/// A machine with the configuration of the fixtures, below `root`.
fn machine(root: &Path) -> Dirs {
    let dirs = Dirs {
        home: root.join("home"),
        config_file: root.join("config.toml"),
        state_dir: root.join("state"),
    };
    fs::create_dir_all(&dirs.home).unwrap();
    fs::write(&dirs.config_file, CONFIG).unwrap();
    dirs
}

/// A project file in `dir`, for its owner alone.
fn project_file(dir: &Path, text: &str) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let file = dir.join(FILE_NAME);
    fs::write(&file, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    }
    file
}

/// The last line of an output, which is where the project file is said.
fn last_lines(output: &Output) -> Vec<String> {
    output
        .stdout
        .lines()
        .skip_while(|line| !line.starts_with("project file"))
        .map(str::to_string)
        .collect()
}

#[test]
fn config_check_says_nothing_of_a_project_file_where_there_is_none() {
    let root = tempfile::tempdir().unwrap();
    let dirs = machine(root.path());
    let output = check(&dirs, &dirs.home).unwrap();
    assert_eq!(output.code, 0);
    assert_eq!(last_lines(&output), Vec::<String>::new());
    assert!(!output.stdout.contains("project file"), "{output:?}");
}

#[test]
fn config_check_names_the_project_file_that_applies_and_what_it_sets() {
    let root = tempfile::tempdir().unwrap();
    let dirs = machine(root.path());
    let repo = dirs.home.join("repo");
    let file = project_file(
        &repo,
        "profile = \"work\"\n[settings]\non_mismatch = \"handover\"\n",
    );
    fs::create_dir_all(repo.join("src")).unwrap();
    let output = check(&dirs, &repo.join("src")).unwrap();
    let file = crate::dealer::resolved_dir(&file);
    let expected = [
        format!("project file: {} applies", file.display()),
        "  profile = work".to_string(),
        "  on_mismatch = handover".to_string(),
    ];
    assert_eq!(output.code, 0);
    assert_eq!(last_lines(&output), expected);
}

#[test]
fn config_check_keeps_its_report_of_the_configuration_in_front() {
    let root = tempfile::tempdir().unwrap();
    let dirs = machine(root.path());
    let output = check(&dirs, &dirs.home).unwrap();
    assert!(
        output
            .stdout
            .starts_with(&format!("{}: ok\n", dirs.config_file.display()))
    );
}

#[test]
fn config_check_fails_for_a_project_file_that_is_not_valid_and_says_where() {
    let root = tempfile::tempdir().unwrap();
    let dirs = machine(root.path());
    let repo = dirs.home.join("repo");
    project_file(&repo, "# one\n[settings]\ntexts = 1\n");
    let output = check(&dirs, &repo).unwrap();
    assert_eq!(output.code, 4);
    let lines = last_lines(&output);
    assert!(
        lines[0].contains("is not valid: ") && lines[0].contains("line 3"),
        "{lines:?}"
    );
    assert!(
        output.stderr.starts_with("tokendealer: configuration: "),
        "{output:?}"
    );
    assert!(
        output.stdout.contains(": ok\n"),
        "the configuration was read: {output:?}"
    );
}

#[cfg(unix)]
#[test]
fn config_check_says_why_a_project_file_is_not_read_and_does_not_fail() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let dirs = machine(root.path());
    let repo = dirs.home.join("repo");
    let file = project_file(&repo, "profile = \"work\"\n");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o666)).unwrap();
    let output = check(&dirs, &repo).unwrap();
    assert_eq!(output.code, 0);
    let lines = last_lines(&output);
    assert!(
        lines[0].contains("is not read: group or others may write to it"),
        "{lines:?}"
    );
}

#[test]
fn the_report_of_each_kind_of_find_is_one_block_of_lines() {
    let file = PathBuf::from("/home/example-user/repo/.tokendealer.toml");
    let shown = |found: &Found| project_report(found);
    assert_eq!(shown(&Found::Nothing), "");
    let ignored = Found::Ignored {
        file: file.clone(),
        why: Untrusted::Owner,
    };
    assert!(shown(&ignored).contains("is not read: it does not belong to the owner"));
    let broken = Found::Broken {
        file: file.clone(),
        message: "line 1: unknown key".to_string(),
    };
    assert!(shown(&broken).ends_with("is not valid: line 1: unknown key\n"));
    let applied = Found::Applied {
        file,
        changes: vec!["brief = false".to_string()],
    };
    assert!(shown(&applied).ends_with("applies\n  brief = false\n"));
}

#[test]
fn config_init_project_writes_the_commented_example_into_the_directory() {
    let root = tempfile::tempdir().unwrap();
    let output = init_project(root.path(), NAME).unwrap();
    let file = root.path().join(FILE_NAME);
    assert_eq!(fs::read_to_string(&file).unwrap(), project::EXAMPLE);
    let line = format!(
        "{}: written; edit it, then run: tokendealer config check\n",
        file.display()
    );
    assert_eq!(output, Output::text(line));
}

#[cfg(unix)]
#[test]
fn config_init_project_makes_a_file_the_owner_alone_can_write() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    init_project(root.path(), NAME).unwrap();
    let mode = fs::metadata(root.path().join(FILE_NAME))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn config_init_project_never_writes_over_a_file() {
    let root = tempfile::tempdir().unwrap();
    let file = project_file(root.path(), "profile = \"work\"\n");
    let error = init_project(root.path(), NAME).unwrap_err();
    assert_eq!(error.exit_code(), 4);
    assert!(
        error
            .to_string()
            .contains("is there already and is not written over"),
        "{error}"
    );
    assert_eq!(fs::read_to_string(file).unwrap(), "profile = \"work\"\n");
}

#[test]
fn config_init_project_in_a_directory_that_is_not_there_is_an_io_error() {
    let root = tempfile::tempdir().unwrap();
    let error = init_project(&root.path().join("missing"), NAME).unwrap_err();
    assert_eq!(error.exit_code(), 1);
}

#[test]
fn what_config_init_project_writes_is_a_valid_project_file() {
    let root = tempfile::tempdir().unwrap();
    let dirs = machine(root.path());
    let repo = dirs.home.join("repo");
    fs::create_dir_all(&repo).unwrap();
    init_project(&repo, NAME).unwrap();
    let output = check(&dirs, &repo).unwrap();
    assert_eq!(output.code, 0);
    let file = crate::dealer::resolved_dir(&repo).join(FILE_NAME);
    assert_eq!(
        last_lines(&output),
        [format!("project file: {} applies", file.display())]
    );
}

#[test]
fn the_command_line_takes_init_with_and_without_project() {
    let parse = |extra: &[&str]| {
        let mut line = vec!["tokendealer", "config", "init"];
        line.extend(extra);
        match Cli::try_parse_from(args(&line)).unwrap().command {
            Command::Config {
                action: ConfigAction::Init { project },
            } => project,
            other => panic!("expected config init, got {other:?}"),
        }
    };
    assert!(!parse(&[]));
    assert!(parse(&["--project"]));
}
