//! Finding the client and probing what it knows.

use super::super::plan::REQUIRED_FLAGS;
use super::super::program::{is_script, missing_flag, version_of};

#[test]
fn the_version_is_read_from_the_first_line() {
    assert_eq!(
        version_of("2.1.358 (Claude Code)\nmore").as_deref(),
        Some("2.1.358")
    );
    assert_eq!(version_of("10.0\n").as_deref(), Some("10.0"));
    for output in ["", "Claude Code 2.1", "2", "2.", "x.1.2"] {
        assert_eq!(version_of(output), None, "{output:?}");
    }
}

#[test]
fn a_flag_is_found_only_as_a_whole_word() {
    let all = REQUIRED_FLAGS.join("\n");
    assert_eq!(missing_flag(&all), None);
    let without = all.replace("--restricted\n", "--restricted-more\n");
    assert_eq!(missing_flag(&without), Some("--restricted"));
    assert_eq!(missing_flag(""), Some(REQUIRED_FLAGS[0]));
}

#[test]
fn a_script_starts_with_a_shebang() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("script");
    let binary = dir.path().join("binary");
    std::fs::write(&script, "#!/bin/sh\n").unwrap();
    std::fs::write(&binary, [0x7f, b'E', b'L', b'F']).unwrap();
    assert!(is_script(&script));
    assert!(!is_script(&binary));
    assert!(!is_script(&dir.path().join("missing")));
}

#[cfg(unix)]
mod resolve {
    //! The probe against stand-ins.

    use std::cell::Cell;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use super::super::super::plan::REQUIRED_FLAGS;
    use super::super::super::program::{PROBE_CACHE, resolve};
    use crate::clients::ExecPlan;
    use crate::error::Error;
    use crate::store::Store;

    /// A stand-in that answers `--version` and `--help`, made from a copy
    /// so that no other test's child holds it open while it is written.
    fn stand_in(dir: &Path, name: &str, version: &str, help: &str) -> PathBuf {
        let text = dir.join(format!("{name}.txt"));
        let path = dir.join(name);
        std::fs::write(
            &text,
            format!(
                "#!/bin/sh\ncase \"$1\" in --version) printf '%s\\n' '{version}';; \
                 *) printf '%s\\n' '{help}';; esac\n"
            ),
        )
        .unwrap();
        let copied = std::process::Command::new("/bin/cp")
            .arg(&text)
            .arg(&path)
            .status();
        assert!(copied.unwrap().success());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// An environment of nothing but this `PATH`.
    fn path_of(dir: &Path) -> impl Fn(&str) -> Option<String> {
        let path = dir.to_string_lossy().into_owned();
        move |name| (name == "PATH").then(|| path.clone())
    }

    #[test]
    fn a_configured_program_is_probed_once_and_then_read_from_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("state")).unwrap();
        let program = stand_in(
            dir.path(),
            "claude",
            "2.1.358 (Claude Code)",
            &REQUIRED_FLAGS.join(" "),
        );
        let calls = Cell::new(0);
        let environment = |plan: ExecPlan| {
            calls.set(calls.get() + 1);
            plan
        };
        let env = path_of(dir.path());
        let configured = program.to_string_lossy().into_owned();
        let found = resolve(&configured, dir.path(), &env, &store, &environment).unwrap();
        assert_eq!(found.version, "2.1.358");
        assert_eq!(found.path, std::fs::canonicalize(&program).unwrap());
        assert_eq!(calls.get(), 2);
        assert!(store.root().join(PROBE_CACHE).is_file());
        let again = resolve(&configured, dir.path(), &env, &store, &environment).unwrap();
        assert_eq!(again, found);
        assert_eq!(calls.get(), 2, "the cache answers the second time");
    }

    #[test]
    fn a_script_found_on_path_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("state")).unwrap();
        stand_in(dir.path(), "claude", "2.1.358", &REQUIRED_FLAGS.join(" "));
        let env = path_of(dir.path());
        let result = resolve("", dir.path(), &env, &store, &|plan| plan);
        assert!(
            matches!(&result, Err(Error::Policy(message)) if message.contains("script")),
            "{result:?}"
        );
    }

    #[test]
    fn a_missing_program_version_or_flag_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("state")).unwrap();
        let env = path_of(dir.path());
        let missing = resolve("", dir.path(), &env, &store, &|plan| plan);
        assert!(
            matches!(&missing, Err(Error::Policy(m)) if m.contains("not found")),
            "{missing:?}"
        );

        let mute = stand_in(dir.path(), "mute", "unknown", &REQUIRED_FLAGS.join(" "));
        let result = resolve(&mute.to_string_lossy(), dir.path(), &env, &store, &|plan| {
            plan
        });
        assert!(
            matches!(&result, Err(Error::Policy(m)) if m.contains("version")),
            "{result:?}"
        );

        let old = stand_in(dir.path(), "old", "1.0.0", "--print --output-format");
        let result = resolve(&old.to_string_lossy(), dir.path(), &env, &store, &|plan| {
            plan
        });
        assert!(
            matches!(&result, Err(Error::Policy(m)) if m.contains("--safe-mode")),
            "{result:?}"
        );
    }
}
