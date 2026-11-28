use super::*;

#[test]
fn the_first_path_entry_that_holds_the_program_wins() {
    let files = only(&["/usr/bin/example-tool", "/opt/example/bin/example-tool"]);
    assert_eq!(
        on_unix(
            "example-tool",
            "/usr/local/bin:/opt/example/bin:/usr/bin",
            &files
        ),
        Some("/opt/example/bin/example-tool".to_string())
    );
}

#[test]
fn a_program_no_path_entry_holds_is_not_found() {
    let files = only(&["/opt/example/bin/other-tool"]);
    assert_eq!(on_unix("example-tool", "/opt/example/bin", &files), None);
}

#[test]
fn an_empty_path_entry_does_not_stand_for_the_current_directory() {
    assert_eq!(
        candidates("example-tool", ":/usr/bin::", "", false),
        ["/usr/bin/example-tool"]
    );
}

#[test]
fn a_relative_path_entry_is_skipped() {
    assert_eq!(
        candidates("example-tool", "bin:.:./tools:../bin:/usr/bin", "", false),
        ["/usr/bin/example-tool"]
    );
}

#[test]
fn on_windows_a_path_entry_without_drive_and_root_is_skipped() {
    assert_eq!(
        candidates(
            "example-tool.exe",
            r"tools;.;C:tools;\tools;C:\Example\bin",
            PATHEXT,
            true
        ),
        [r"C:\Example\bin\example-tool.exe"]
    );
}

#[test]
fn a_path_entry_that_ends_in_a_separator_gets_no_second_one() {
    assert_eq!(
        candidates("example-tool", "/usr/bin/", "", false),
        ["/usr/bin/example-tool"]
    );
    assert_eq!(
        candidates("example-tool.exe", r"C:\Example\bin\", PATHEXT, true),
        [r"C:\Example\bin\example-tool.exe"]
    );
}

#[test]
fn path_entries_are_split_at_the_separator_of_the_platform() {
    assert_eq!(
        candidates("example-tool", "/opt/a;b:/usr/bin", "", false),
        ["/opt/a;b/example-tool", "/usr/bin/example-tool"]
    );
    assert_eq!(
        candidates("example-tool.exe", r"C:\Example;D:\Tools", PATHEXT, true),
        [r"C:\Example\example-tool.exe", r"D:\Tools\example-tool.exe"]
    );
}

#[test]
fn on_windows_a_quoted_path_entry_loses_its_quotes_and_may_hold_a_semicolon() {
    let path = r#""C:\Program Files\Tools";"D:\Odd;Dir";C:\Example"#;
    assert_eq!(
        candidates("example-tool.exe", path, PATHEXT, true),
        [
            r"C:\Program Files\Tools\example-tool.exe",
            r"D:\Odd;Dir\example-tool.exe",
            r"C:\Example\example-tool.exe",
        ]
    );
}

#[test]
fn off_windows_a_quote_in_a_path_entry_is_an_ordinary_character() {
    assert_eq!(
        candidates("example-tool", r#"/opt/"a;b":/usr/bin"#, "", false),
        [r#"/opt/"a;b"/example-tool"#, "/usr/bin/example-tool"]
    );
}

#[test]
fn off_windows_a_name_is_tried_as_it_is_whatever_pathext_says() {
    assert_eq!(
        candidates("example-tool", "/usr/bin", PATHEXT, false),
        ["/usr/bin/example-tool"]
    );
}

#[test]
fn on_windows_extensions_are_tried_in_pathext_order() {
    assert_eq!(
        on_windows("example-tool", r"C:\Example", ".CMD;.EXE", &anything),
        Some(r"C:\Example\example-tool.cmd".to_string())
    );
    assert_eq!(
        on_windows("example-tool", r"C:\Example", ".EXE;.CMD", &anything),
        Some(r"C:\Example\example-tool.exe".to_string())
    );
}

#[test]
fn on_windows_every_extension_is_tried_in_one_entry_before_the_next_entry() {
    let files = only(&[r"C:\First\example-tool.cmd", r"D:\Second\example-tool.exe"]);
    assert_eq!(
        on_windows("example-tool", r"C:\First;D:\Second", ".EXE;.CMD", &files),
        Some(r"C:\First\example-tool.cmd".to_string())
    );
}

#[test]
fn on_windows_only_the_four_extensions_a_process_starts_from_are_tried() {
    assert_eq!(
        candidates(
            "example-tool",
            r"C:\Example",
            ".JS;.com;.VBS;.Exe;.PS1;.BAT;.MSC;.cmd",
            true
        ),
        [
            r"C:\Example\example-tool.com",
            r"C:\Example\example-tool.exe",
            r"C:\Example\example-tool.bat",
            r"C:\Example\example-tool.cmd",
        ]
    );
}

#[test]
fn on_windows_a_name_is_never_tried_without_an_extension() {
    let files = only(&[r"C:\Example\example-tool"]);
    assert_eq!(
        on_windows("example-tool", r"C:\Example", PATHEXT, &files),
        None
    );
    assert_eq!(
        on_windows("example-tool", r"C:\Example", ".JS;.VBS", &anything),
        None
    );
}

#[test]
fn on_windows_a_name_with_a_runnable_extension_is_tried_as_it_is() {
    for name in [
        "example-tool.com",
        "example-tool.exe",
        "example-tool.bat",
        "example-tool.CMD",
    ] {
        assert_eq!(
            candidates(name, r"C:\Example", PATHEXT, true),
            [format!(r"C:\Example\{name}")]
        );
    }
}

#[test]
fn on_windows_a_dot_in_a_name_is_not_yet_an_extension() {
    assert_eq!(
        on_windows("example-tool3.11", r"C:\Example", ".EXE", &anything),
        Some(r"C:\Example\example-tool3.11.exe".to_string())
    );
}

#[test]
fn on_windows_a_pathext_that_is_not_set_counts_as_the_four_extensions() {
    assert_eq!(
        candidates("example-tool", r"C:\Example", "", true),
        [
            r"C:\Example\example-tool.com",
            r"C:\Example\example-tool.exe",
            r"C:\Example\example-tool.bat",
            r"C:\Example\example-tool.cmd",
        ]
    );
}

#[test]
fn a_relative_name_with_a_separator_is_refused() {
    for name in [
        "bin/example-tool",
        "./example-tool",
        "../bin/example-tool",
        "example-tool/",
    ] {
        assert_eq!(on_unix(name, "/usr/bin", &anything), None, "{name}");
    }
    for name in [
        r"bin\example-tool.exe",
        r".\example-tool.exe",
        "bin/example-tool.exe",
        "C:example-tool.exe",
        r"\Example\example-tool.exe",
    ] {
        assert_eq!(
            on_windows(name, r"C:\Example", PATHEXT, &anything),
            None,
            "{name}"
        );
    }
}

#[test]
fn an_absolute_name_is_checked_where_it_points_and_not_searched() {
    let elsewhere = only(&["/usr/bin/opt/example/bin/example-tool"]);
    assert_eq!(
        on_unix("/opt/example/bin/example-tool", "/usr/bin", &elsewhere),
        None
    );
    assert_eq!(
        on_unix("/opt/example/bin/example-tool", "/usr/bin", &anything),
        Some("/opt/example/bin/example-tool".to_string())
    );
}

#[test]
fn on_windows_an_absolute_name_gets_its_extension_like_any_other() {
    assert_eq!(
        candidates(r"C:\Example\example-tool", r"D:\Tools", ".EXE;.CMD", true),
        [
            r"C:\Example\example-tool.exe",
            r"C:\Example\example-tool.cmd"
        ]
    );
    assert_eq!(
        candidates(r"\\example-host\share\example-tool.cmd", "", PATHEXT, true),
        [r"\\example-host\share\example-tool.cmd"]
    );
}

#[test]
fn an_empty_name_is_no_program() {
    assert_eq!(on_unix("", "/usr/bin", &anything), None);
    assert_eq!(on_windows("", r"C:\Example", PATHEXT, &anything), None);
}

#[test]
fn without_a_path_nothing_is_found() {
    assert_eq!(find_program("example-tool", &env_of(&[])), None);
}

/// A file named `name` in `dir` with the permission bits `mode`. It is
/// only looked at, never started.
#[cfg(unix)]
fn file_with_mode(dir: &Path, name: &str, mode: u32) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    fs::write(&path, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
    path
}

/// Two directories below a tempdir and the `PATH` that lists the first
/// before the second.
#[cfg(unix)]
fn two_entries(tmp: &Path) -> (PathBuf, PathBuf, String) {
    let (first, second) = (tmp.join("first"), tmp.join("second"));
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();
    let path = format!("{}:{}", first.display(), second.display());
    (first, second, path)
}

#[cfg(unix)]
#[test]
fn a_file_with_an_execute_bit_is_found_on_path() {
    let tmp = tempfile::tempdir().unwrap();
    let (first, _, path) = two_entries(tmp.path());
    let tool = file_with_mode(&first, "example-tool", 0o700);
    let env = env_of(&[("PATH", &path)]);
    assert_eq!(find_program("example-tool", &env), Some(tool));
}

#[cfg(unix)]
#[test]
fn a_file_without_an_execute_bit_is_passed_over() {
    let tmp = tempfile::tempdir().unwrap();
    let (first, second, path) = two_entries(tmp.path());
    file_with_mode(&first, "example-tool", 0o644);
    let tool = file_with_mode(&second, "example-tool", 0o755);
    let env = env_of(&[("PATH", &path)]);
    assert_eq!(find_program("example-tool", &env), Some(tool));
}

#[cfg(unix)]
#[test]
fn a_directory_with_the_name_of_the_program_is_passed_over() {
    let tmp = tempfile::tempdir().unwrap();
    let (first, second, path) = two_entries(tmp.path());
    fs::create_dir(first.join("example-tool")).unwrap();
    let tool = file_with_mode(&second, "example-tool", 0o755);
    let env = env_of(&[("PATH", &path)]);
    assert_eq!(find_program("example-tool", &env), Some(tool));
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_to_a_program_is_found() {
    let tmp = tempfile::tempdir().unwrap();
    let (first, second, path) = two_entries(tmp.path());
    let tool = file_with_mode(&second, "example-tool-1.2", 0o755);
    std::os::unix::fs::symlink(tool, first.join("example-tool")).unwrap();
    let env = env_of(&[("PATH", &path)]);
    assert_eq!(
        find_program("example-tool", &env),
        Some(first.join("example-tool"))
    );
}
