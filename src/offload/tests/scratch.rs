//! The directories runs work in.

use std::path::Path;

use super::super::scratch::{hex, is_run_name, root};

#[test]
fn a_configured_root_is_used_with_the_home_expanded() {
    let none = |_: &str| None;
    assert_eq!(
        root("/srv/runs", Path::new("/h"), &none),
        Path::new("/srv/runs")
    );
    assert_eq!(root("~/runs", Path::new("/h"), &none), Path::new("/h/runs"));
}

#[test]
fn the_default_root_is_below_an_absolute_tmpdir_or_tmp() {
    let relative = |name: &str| (name == "TMPDIR").then(|| "relative".to_string());
    let made = root("", Path::new("/nowhere"), &relative);
    assert!(made.starts_with("/tmp"), "{made:?}");
    assert!(made.to_string_lossy().contains("tokendealer-offload-"));
    let absolute = |name: &str| (name == "TMPDIR").then(|| "/var/t".to_string());
    assert!(root("", Path::new("/nowhere"), &absolute).starts_with("/var/t"));
}

#[test]
fn run_names_are_32_lower_hex_digits() {
    assert_eq!(hex(&[0, 0xab, 0x10]), "00ab10");
    assert!(is_run_name(&"a0".repeat(16)));
    for name in [
        "",
        "work",
        &"A0".repeat(16),
        &"a0".repeat(15),
        &"g0".repeat(16),
    ] {
        assert!(!is_run_name(name), "{name}");
    }
}

#[cfg(unix)]
mod on_disk {
    //! Making, guarding and sweeping the directories.

    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::Path;
    use std::time::Duration;

    use super::super::super::scratch::{
        WORK, is_run_name, lock_for_clean, prepare, random_hex, root_fault, sweep, user_id,
    };
    use crate::error::Error;

    /// The user the tests run as.
    fn me(dir: &Path) -> u32 {
        user_id(dir).unwrap()
    }

    /// Whether `result` is a refusal that says `what`.
    fn refused<T: std::fmt::Debug>(result: &crate::error::Result<T>, what: &str) -> bool {
        matches!(result, Err(Error::Policy(message)) if message.contains(what))
    }

    #[test]
    fn a_run_gets_a_new_private_directory_and_holds_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("runs");
        let owner = me(dir.path());
        let scratch = prepare(&root, owner, false).unwrap();
        assert!(is_run_name(&scratch.id));
        assert_eq!(scratch.work, root.join(&scratch.id).join(WORK));
        assert_eq!(
            scratch.settings,
            root.join(&scratch.id).join("settings.json")
        );
        assert!(scratch.work.is_dir());
        assert_eq!(fs::metadata(&root).unwrap().mode() & 0o777, 0o700);
        assert_eq!(fs::metadata(&scratch.work).unwrap().mode() & 0o777, 0o700);

        assert!(refused(
            &prepare(&root, owner, false),
            "another offload run"
        ));
        assert!(refused(
            &lock_for_clean(&root, owner),
            "another offload run"
        ));
        drop(scratch);
        let second = prepare(&root, owner, false).unwrap();
        assert!(second.work.is_dir());
    }

    #[test]
    fn a_root_that_is_open_a_link_a_file_or_someone_elses_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let owner = me(dir.path());
        let open = dir.path().join("open");
        fs::create_dir(&open).unwrap();
        fs::set_permissions(&open, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(refused(&prepare(&open, owner, false), "open to others"));
        assert!(root_fault(&open, owner).unwrap().contains("open to others"));

        let link = dir.path().join("link");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();
        assert!(refused(
            &prepare(&link, owner, false),
            "not a plain directory"
        ));

        let file = dir.path().join("file");
        fs::write(&file, "").unwrap();
        assert!(refused(
            &prepare(&file, owner, false),
            "not a plain directory"
        ));

        let private = dir.path().join("private");
        fs::create_dir(&private).unwrap();
        fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(refused(
            &prepare(&private, owner + 1, false),
            "someone else"
        ));
        assert_eq!(root_fault(&private, owner), None);
        assert_eq!(root_fault(&dir.path().join("none"), owner), None);
    }

    #[test]
    fn a_sweep_removes_old_runs_and_keeps_marked_ones_longer() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("runs");
        let owner = me(dir.path());
        let plain = prepare(&root, owner, false).unwrap();
        let plain_id = plain.id.clone();
        drop(plain);
        let kept = prepare(&root, owner, true).unwrap();
        let kept_id = kept.id.clone();
        drop(kept);
        fs::create_dir(root.join("not-a-run")).unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("b".repeat(32))).unwrap();

        assert_eq!(
            sweep(&root, owner, Duration::from_secs(3600), false).unwrap(),
            0
        );
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(sweep(&root, owner, Duration::ZERO, false).unwrap(), 1);
        assert!(!root.join(&plain_id).exists());
        assert!(root.join(&kept_id).exists());
        assert_eq!(sweep(&root, owner, Duration::ZERO, true).unwrap(), 1);
        assert!(!root.join(&kept_id).exists());
        assert!(root.join("not-a-run").exists());
        assert!(outside.path().exists());
        assert_eq!(
            sweep(&dir.path().join("none"), owner, Duration::ZERO, true).unwrap(),
            0
        );
    }

    #[test]
    fn no_root_means_nothing_to_lock() {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            lock_for_clean(&dir.path().join("none"), me(dir.path()))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn random_hex_has_the_length_asked_for() {
        let made = random_hex(6).unwrap();
        assert_eq!(made.len(), 12);
        assert_ne!(made, random_hex(6).unwrap());
    }
}
