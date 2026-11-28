//! `config init` and `config check`.

use std::fs;
use std::path::Path;

use crate::cli::NAME;
use crate::cli::config::{check, file_in_the_way, init};
use crate::cli::output::Output;
use crate::config;
use crate::paths::Dirs;

/// Where things are on a machine whose configuration file is expected
/// below `root`, in a directory that is not there yet.
fn dirs_below(root: &Path) -> Dirs {
    Dirs {
        home: root.join("home"),
        config_file: root.join("config").join("tokendealer").join("config.toml"),
        state_dir: root.join("state"),
    }
}

#[test]
fn config_init_writes_the_example_and_creates_the_directory_for_it() {
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    init(&dirs, NAME).unwrap();
    assert_eq!(
        fs::read_to_string(&dirs.config_file).unwrap(),
        config::EXAMPLE
    );
}

#[cfg(unix)]
#[test]
fn config_init_makes_the_file_and_its_new_directories_private() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    init(&dirs, NAME).unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dirs.config_file), 0o600);
    let dir = dirs.config_file.parent().unwrap();
    assert_eq!(mode(dir), 0o700);
    assert_eq!(mode(dir.parent().unwrap()), 0o700);
}

#[test]
fn config_init_says_where_the_file_is_and_what_to_run_next() {
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    let expected = format!(
        "{}: written; edit it, then run: tokendealer config check\n",
        dirs.config_file.display()
    );
    assert_eq!(init(&dirs, NAME).unwrap(), Output::text(expected));
}

#[test]
fn config_init_refuses_to_write_over_a_file_that_is_there() {
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    fs::create_dir_all(dirs.config_file.parent().unwrap()).unwrap();
    fs::write(&dirs.config_file, "version = 1\n").unwrap();
    let error = init(&dirs, NAME).unwrap_err();
    assert_eq!(error.exit_code(), 4);
    assert!(error.to_string().contains("is there already"), "{error}");
    assert_eq!(
        fs::read_to_string(&dirs.config_file).unwrap(),
        "version = 1\n"
    );
}

#[test]
fn config_init_below_a_file_says_which_file_is_in_the_way() {
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    // A file where the directory of the configuration should be made.
    let blocker = root.path().join("config");
    fs::write(&blocker, "").unwrap();
    let error = init(&dirs, NAME).unwrap_err();
    let expected = format!(
        "configuration: {} is a file, so no directory can be made there for {}; move the \
             file away, or name another place for the configuration in TOKENDEALER_CONFIG",
        blocker.display(),
        dirs.config_file.display()
    );
    assert_eq!(error.to_string(), expected);
}

#[test]
fn config_init_below_a_file_writes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    let blocker = root.path().join("config");
    fs::write(&blocker, "kept").unwrap();
    assert!(init(&dirs, NAME).is_err());
    assert_eq!(fs::read_to_string(&blocker).unwrap(), "kept");
}

#[test]
fn a_path_without_a_file_on_its_way_has_nothing_in_the_way() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("config").join("tokendealer");
    assert_eq!(file_in_the_way(&dir), None);
}

#[test]
fn what_config_init_writes_is_a_configuration_config_check_accepts() {
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    init(&dirs, NAME).unwrap();
    assert_eq!(check(&dirs, root.path()).unwrap().code, 0);
}

#[test]
fn config_init_creates_no_state_directory() {
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    init(&dirs, NAME).unwrap();
    assert!(!dirs.state_dir.exists());
}
