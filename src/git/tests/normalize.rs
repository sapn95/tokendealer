use super::*;
use crate::git::normalize::MAX_REMOTE_CHARS;

#[test]
fn an_ssh_url_loses_its_user_and_port() {
    assert_eq!(
        normalize_remote("ssh://git@git.example.com:7999/team/repo.git").as_deref(),
        Some(ORIGIN_SHORT)
    );
}

#[test]
fn an_https_url_loses_its_user_and_password() {
    let url = "https://example-user:example-password@git.example.com/team/repo";
    let short = normalize_remote(url).unwrap();
    assert_eq!(short, ORIGIN_SHORT);
    assert!(!short.contains("example-user"));
    assert!(!short.contains("example-password"));
}

#[test]
fn a_password_with_an_at_sign_does_not_appear() {
    let url = "https://example-user:example@password@git.example.com/team/repo";
    assert_eq!(normalize_remote(url).as_deref(), Some(ORIGIN_SHORT));
}

#[test]
fn a_url_whose_password_holds_a_slash_is_refused() {
    // Split at the first slash, the host would be `example-user` and the
    // path would start with the second half of the password.
    let url = "https://example-user:1234/example-password@git.example.com/team/repo";
    assert_eq!(normalize_remote(url), None);
}

#[test]
fn a_scp_form_with_a_password_is_refused() {
    let url = "example-user:example-password@git.example.com:team/repo";
    assert_eq!(normalize_remote(url), None);
}

#[test]
fn a_port_that_is_not_a_number_is_refused() {
    assert_eq!(
        normalize_remote("https://git.example.com:port/team/repo"),
        None
    );
}

#[test]
fn a_git_url_becomes_host_and_path() {
    assert_eq!(
        normalize_remote("git://git.example.com/team/repo.git").as_deref(),
        Some(ORIGIN_SHORT)
    );
}

#[test]
fn a_scheme_is_read_in_any_case() {
    assert_eq!(
        normalize_remote("HTTPS://git.example.com/team/repo.git").as_deref(),
        Some(ORIGIN_SHORT)
    );
}

#[test]
fn the_host_is_lower_case_and_the_path_keeps_its_case() {
    assert_eq!(
        normalize_remote("https://Git.EXAMPLE.com/Team/Repo.git").as_deref(),
        Some("git.example.com/Team/Repo")
    );
    assert_eq!(
        normalize_remote("git@GIT.example.com:Team/Repo.git").as_deref(),
        Some("git.example.com/Team/Repo")
    );
}

#[test]
fn a_trailing_slash_is_dropped() {
    assert_eq!(
        normalize_remote("https://git.example.com/team/repo/").as_deref(),
        Some(ORIGIN_SHORT)
    );
    assert_eq!(
        normalize_remote("https://git.example.com/team/repo.git/").as_deref(),
        Some(ORIGIN_SHORT)
    );
}

#[test]
fn a_git_suffix_is_dropped() {
    assert_eq!(
        normalize_remote("https://git.example.com/team/repo.git"),
        normalize_remote("https://git.example.com/team/repo")
    );
    assert_eq!(
        normalize_remote("https://git.example.com/team/repo").as_deref(),
        Some(ORIGIN_SHORT)
    );
}

#[test]
fn git_inside_a_name_is_kept() {
    assert_eq!(
        normalize_remote("https://git.example.com/team/repo.github.io").as_deref(),
        Some("git.example.com/team/repo.github.io")
    );
}

#[test]
fn an_absolute_path_in_the_scp_form_has_one_slash_after_the_host() {
    assert_eq!(
        normalize_remote("git@git.example.com:/srv/git/repo.git").as_deref(),
        Some("git.example.com/srv/git/repo")
    );
}

#[test]
fn an_ipv6_host_keeps_its_brackets() {
    let expected = Some("[2001:db8::1]/team/repo");
    assert_eq!(
        normalize_remote("ssh://git@[2001:DB8::1]:7999/team/repo.git").as_deref(),
        expected
    );
    assert_eq!(
        normalize_remote("https://[2001:db8::1]/team/repo.git").as_deref(),
        expected
    );
    assert_eq!(
        normalize_remote("git@[2001:db8::1]:team/repo.git").as_deref(),
        expected
    );
}

#[test]
fn an_ipv6_host_without_brackets_is_refused() {
    assert_eq!(normalize_remote("ssh://2001:db8::1/team/repo.git"), None);
}

#[test]
fn a_host_without_a_path_is_the_host_alone() {
    assert_eq!(
        normalize_remote("https://git.example.com/").as_deref(),
        Some("git.example.com")
    );
    assert_eq!(
        normalize_remote("https://git.example.com").as_deref(),
        Some("git.example.com")
    );
}

#[test]
fn a_url_without_a_host_is_refused() {
    assert_eq!(normalize_remote("https:///team/repo.git"), None);
    assert_eq!(
        normalize_remote("https://example-user@/team/repo.git"),
        None
    );
    assert_eq!(normalize_remote("ssh://[]/team/repo.git"), None);
    assert_eq!(normalize_remote(":team/repo.git"), None);
}

#[test]
fn a_file_url_is_a_local_path() {
    assert_eq!(normalize_remote("file:///srv/git/repo.git"), None);
    assert_eq!(normalize_remote("file://localhost/srv/git/repo.git"), None);
    assert_eq!(normalize_remote("FILE:///srv/git/repo.git"), None);
}

#[test]
fn a_local_path_is_refused() {
    assert_eq!(normalize_remote("/srv/git/repo.git"), None);
    assert_eq!(normalize_remote("../repo.git"), None);
    assert_eq!(normalize_remote("repo.git"), None);
}

#[test]
fn a_local_path_with_a_colon_behind_a_slash_is_refused() {
    assert_eq!(normalize_remote("./archive:2026/repo.git"), None);
    assert_eq!(normalize_remote("/srv/git://mirror/repo.git"), None);
}

#[test]
fn a_windows_drive_path_is_a_local_path() {
    assert_eq!(normalize_remote("C:\\repos\\x"), None);
    assert_eq!(normalize_remote("C:/repos/x"), None);
    assert_eq!(normalize_remote("c:repos"), None);
}

#[test]
fn a_windows_network_path_is_a_local_path() {
    assert_eq!(
        normalize_remote("\\\\files.example.com\\share\\repo.git"),
        None
    );
    assert_eq!(normalize_remote("\\\\?\\C:\\repos\\x"), None);
}

#[test]
fn a_host_of_one_letter_with_a_user_is_not_a_drive() {
    assert_eq!(
        normalize_remote("git@c:team/repo.git").as_deref(),
        Some("c/team/repo")
    );
}

#[test]
fn empty_text_is_refused() {
    assert_eq!(normalize_remote(""), None);
    assert_eq!(normalize_remote("   "), None);
}

#[test]
fn a_url_with_a_control_character_is_refused() {
    // An escape sequence that would recolour a terminal.
    assert_eq!(
        normalize_remote("https://git.example.com/team/\u{1b}[31mrepo"),
        None
    );
}

#[test]
fn a_remote_with_a_blank_or_an_unusual_character_is_refused() {
    let refused = [
        "https://git.example.com/team/repo name.git",
        "https://git.example.com/team/repo\tname.git",
        "git@git.example.com:team/`touch example`.git",
        "git@git.example.com:team/$(example).git",
        "https://git.example.com/team/repo?ignore=all",
        "https://git.example.com/team/rëpo.git",
        "https://git.example.com/team/re\u{202e}po.git",
    ];
    for url in refused {
        assert_eq!(normalize_remote(url), None, "{url}");
    }
}

#[test]
fn a_remote_longer_than_200_characters_is_refused() {
    let start = "git.example.com/";
    let fits = format!("{start}{}", "a".repeat(MAX_REMOTE_CHARS - start.len()));
    let too_long = format!("{fits}a");
    assert_eq!(normalize_remote(&format!("https://{fits}")), Some(fits));
    assert_eq!(normalize_remote(&format!("https://{too_long}")), None);
}

#[test]
fn a_password_with_unusual_characters_does_not_drop_the_remote() {
    for url in [
        "https://example-user:pa!ss@git.example.com/team/repo.git",
        "https://example-user:pa ss$(x)`y`@git.example.com/team/repo.git",
    ] {
        assert_eq!(
            normalize_remote(url).as_deref(),
            Some(ORIGIN_SHORT),
            "{url}"
        );
    }
}

#[test]
fn a_repository_above_home_is_not_asked_from_inside_home() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let notes = home.join("notes");
    repository(tmp.path(), config_with(&[("origin", ORIGIN)]));
    fs::create_dir_all(&notes).unwrap();
    assert_eq!(remotes(&notes, &home), Vec::<String>::new());
    assert_eq!(repo_root(&notes, &home), None);
}
