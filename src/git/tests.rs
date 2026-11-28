
use super::*;

/// The remote every fixture means when it has just one, and its short form.
const ORIGIN: &str = "git@git.example.com:team/repo.git";
const ORIGIN_SHORT: &str = "git.example.com/team/repo";

/// Write a file and the directories above it.
fn write(path: &Path, content: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// A config file as `git clone` leaves it, with the given remotes.
fn config_with(remotes: &[(&str, &str)]) -> String {
    let mut config =
        String::from("[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = false\n");
    for (name, url) in remotes {
        config.push_str(&format!(
            "[remote \"{name}\"]\n\turl = {url}\n\
                 \tfetch = +refs/heads/*:refs/remotes/{name}/*\n"
        ));
    }
    config.push_str("[branch \"main\"]\n\tremote = origin\n\tmerge = refs/heads/main\n");
    config
}

/// A repository at `root` whose `.git` is a directory with this config.
fn repository(root: &Path, config: impl AsRef<[u8]>) {
    write(&root.join(".git").join("HEAD"), "ref: refs/heads/main\n");
    write(&root.join(".git").join("config"), config);
}

/// A linked worktree of the repository at `main`, as `git worktree add`
/// lays it out, with the given content for its `commondir` file.
fn worktree(main: &Path, tree: &Path, commondir: &str) {
    let git_dir = main.join(".git").join("worktrees").join("feature");
    write(&git_dir.join("HEAD"), "ref: refs/heads/feature\n");
    write(&git_dir.join("commondir"), commondir);
    write(
        &git_dir.join("gitdir"),
        format!("{}\n", tree.join(".git").display()),
    );
    write(
        &tree.join(".git"),
        format!("gitdir: {}\n", git_dir.display()),
    );
}

/// The URLs in a config whose only remote section is written as `header`.
fn urls_below(header: &str) -> Vec<String> {
    remote_urls(&format!("{header}\n\turl = {ORIGIN}\n"))
}

/// The URLs in a config whose only remote has this line for its URL.
fn urls_of_line(line: &str) -> Vec<String> {
    remote_urls(&format!("[remote \"origin\"]\n{line}\n"))
}

#[test]
fn the_root_is_found_from_a_nested_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let nested = root.join("src").join("deep");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    fs::create_dir_all(&nested).unwrap();
    assert_eq!(repo_root(&nested, tmp.path()), Some(root));
}

#[test]
fn a_directory_that_holds_git_is_its_own_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    assert_eq!(repo_root(&root, tmp.path()), Some(root));
}

#[test]
fn the_root_is_the_nearest_of_several() {
    let tmp = tempfile::tempdir().unwrap();
    let outer = tmp.path().join("repo");
    let inner = outer.join("vendor").join("inner");
    repository(&outer, config_with(&[("origin", ORIGIN)]));
    repository(&inner, config_with(&[]));
    fs::create_dir_all(inner.join("src")).unwrap();
    assert_eq!(repo_root(&inner.join("src"), tmp.path()), Some(inner));
}

#[test]
fn a_git_file_marks_a_root_as_a_git_directory_does() {
    let tmp = tempfile::tempdir().unwrap();
    let (main, tree) = (tmp.path().join("main"), tmp.path().join("feature"));
    repository(&main, config_with(&[("origin", ORIGIN)]));
    worktree(&main, &tree, "../..\n");
    fs::create_dir_all(tree.join("src")).unwrap();
    assert_eq!(repo_root(&tree.join("src"), tmp.path()), Some(tree));
}

#[test]
fn a_directory_outside_any_repository_has_no_root() {
    let tmp = tempfile::tempdir().unwrap();
    let plain = tmp.path().join("notes");
    fs::create_dir_all(&plain).unwrap();
    assert_eq!(repo_root(&plain, tmp.path()), None);
}

#[test]
fn the_search_for_a_root_stops_after_64_levels() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    // The directory itself is the first of the 64 levels, so the root is
    // still seen from 63 directories below it.
    let last_seen = (0..63).fold(root.clone(), |dir, _| dir.join("d"));
    let too_deep = last_seen.join("d");
    fs::create_dir_all(&too_deep).unwrap();
    assert_eq!(repo_root(&last_seen, tmp.path()), Some(root));
    assert_eq!(repo_root(&too_deep, tmp.path()), None);
}

#[test]
fn an_empty_git_directory_does_not_mark_a_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let nested = root.join("src");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    fs::create_dir_all(nested.join(".git")).unwrap();
    assert_eq!(repo_root(&nested, tmp.path()), Some(root));
}

#[test]
fn a_git_directory_without_a_head_does_not_mark_a_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let nested = root.join("src");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    write(&nested.join(".git").join("config"), config_with(&[]));
    assert_eq!(repo_root(&nested, tmp.path()), Some(root));
}

#[test]
fn a_git_directory_without_a_config_does_not_mark_a_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let nested = root.join("src");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    write(&nested.join(".git").join("HEAD"), "ref: refs/heads/main\n");
    assert_eq!(repo_root(&nested, tmp.path()), Some(root));
}

#[test]
fn a_git_directory_whose_head_is_a_directory_does_not_mark_a_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let nested = root.join("src");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    write(&nested.join(".git").join("config"), config_with(&[]));
    fs::create_dir_all(nested.join(".git").join("HEAD")).unwrap();
    assert_eq!(repo_root(&nested, tmp.path()), Some(root));
}

#[test]
fn a_git_file_that_leads_nowhere_does_not_mark_a_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let nested = root.join("src");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    write(&nested.join(".git"), "gitdir: ../missing\n");
    assert_eq!(repo_root(&nested, tmp.path()), Some(root));
}

#[test]
fn an_empty_git_directory_does_not_hide_the_remotes_of_the_repository_around_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let nested = root.join("src");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    fs::create_dir_all(nested.join(".git")).unwrap();
    assert_eq!(remotes(&nested, tmp.path()), [ORIGIN_SHORT]);
}

#[test]
fn a_nested_repository_keeps_the_remotes_of_the_repository_around_it() {
    let tmp = tempfile::tempdir().unwrap();
    let outer = tmp.path().join("repo");
    let inner = outer.join("vendor").join("inner");
    repository(&outer, config_with(&[("origin", ORIGIN)]));
    repository(&inner, config_with(&[]));
    assert_eq!(repo_root(&inner, tmp.path()), Some(inner.clone()));
    assert_eq!(remotes(&inner, tmp.path()), [ORIGIN_SHORT]);
}

#[test]
fn the_remotes_of_every_enclosing_repository_are_listed_together() {
    let tmp = tempfile::tempdir().unwrap();
    let outer = tmp.path().join("repo");
    let inner = outer.join("vendor").join("inner");
    let fork = "https://code.example.com/example-user/fork.git";
    repository(&outer, config_with(&[("origin", ORIGIN)]));
    repository(&inner, config_with(&[("origin", fork)]));
    let mut expected = vec![
        normalize_remote(fork).unwrap(),
        normalize_remote(ORIGIN).unwrap(),
    ];
    expected.sort();
    assert_eq!(remotes(&inner.join("src"), tmp.path()), expected);
}

#[test]
fn an_enclosing_repository_beyond_64_levels_adds_no_remotes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    // The same bound as for the root: seen from 63 directories below it,
    // not from 64.
    let last_seen = (0..63).fold(root.clone(), |dir, _| dir.join("d"));
    let too_deep = last_seen.join("d");
    fs::create_dir_all(&too_deep).unwrap();
    assert_eq!(remotes(&last_seen, tmp.path()), [ORIGIN_SHORT]);
    assert_eq!(remotes(&too_deep, tmp.path()), Vec::<String>::new());
}

#[test]
fn remotes_are_found_from_a_nested_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let nested = root.join("src").join("deep");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    fs::create_dir_all(&nested).unwrap();
    assert_eq!(remotes(&nested, tmp.path()), [ORIGIN_SHORT]);
}

#[test]
fn remotes_are_sorted() {
    let tmp = tempfile::tempdir().unwrap();
    let listed = [
        ("origin", "git@git.example.com:team/repo.git"),
        ("upstream", "https://git.example.com/platform/repo.git"),
        ("fork", "https://github.com/example-user/repo.git"),
    ];
    repository(tmp.path(), config_with(&listed));
    let mut expected: Vec<String> = listed
        .iter()
        .filter_map(|(_, url)| normalize_remote(url))
        .collect();
    assert!(!expected.is_sorted());
    expected.sort();
    assert_eq!(remotes(tmp.path(), tmp.path()), expected);
}

#[test]
fn two_spellings_of_one_remote_are_listed_once() {
    let tmp = tempfile::tempdir().unwrap();
    let listed = [
        ("origin", ORIGIN),
        ("origin-https", "https://git.example.com/team/repo.git"),
    ];
    repository(tmp.path(), config_with(&listed));
    assert_eq!(remotes(tmp.path(), tmp.path()), [ORIGIN_SHORT]);
}

#[test]
fn a_remote_that_is_a_local_path_is_left_out() {
    let tmp = tempfile::tempdir().unwrap();
    let listed = [("origin", ORIGIN), ("backup", "/srv/backup/repo.git")];
    repository(tmp.path(), config_with(&listed));
    assert_eq!(remotes(tmp.path(), tmp.path()), [ORIGIN_SHORT]);
}

#[test]
fn a_repository_without_a_remote_has_no_remotes() {
    let tmp = tempfile::tempdir().unwrap();
    repository(tmp.path(), config_with(&[]));
    assert_eq!(remotes(tmp.path(), tmp.path()), Vec::<String>::new());
}

#[test]
fn a_directory_outside_any_repository_has_no_remotes() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(remotes(tmp.path(), tmp.path()), Vec::<String>::new());
}

#[test]
fn a_linked_worktree_has_the_remotes_of_its_main_repository() {
    let tmp = tempfile::tempdir().unwrap();
    let (main, tree) = (tmp.path().join("main"), tmp.path().join("feature"));
    repository(&main, config_with(&[("origin", ORIGIN)]));
    worktree(&main, &tree, "../..\n");
    fs::create_dir_all(tree.join("src")).unwrap();
    assert_eq!(remotes(&tree.join("src"), tmp.path()), [ORIGIN_SHORT]);
}

#[test]
fn a_commondir_may_be_an_absolute_path() {
    let tmp = tempfile::tempdir().unwrap();
    let (main, tree) = (tmp.path().join("main"), tmp.path().join("feature"));
    repository(&main, config_with(&[("origin", ORIGIN)]));
    worktree(&main, &tree, &format!("{}\n", main.join(".git").display()));
    assert_eq!(remotes(&tree, tmp.path()), [ORIGIN_SHORT]);
}

#[test]
fn a_submodule_has_its_own_remotes_and_those_of_the_repository_around_it() {
    let tmp = tempfile::tempdir().unwrap();
    let parent = tmp.path().join("parent");
    let module_url = "https://git.example.com/team/library.git";
    let module_dir = parent.join(".git").join("modules").join("lib");
    repository(&parent, config_with(&[("origin", ORIGIN)]));
    write(&module_dir.join("HEAD"), "ref: refs/heads/main\n");
    write(
        &module_dir.join("config"),
        config_with(&[("origin", module_url)]),
    );
    // The pointer is relative, as `git submodule add` writes it.
    write(
        &parent.join("lib").join(".git"),
        "gitdir: ../.git/modules/lib\n",
    );
    fs::create_dir_all(parent.join("lib").join("src")).unwrap();
    let mut expected = vec![
        normalize_remote(module_url).unwrap(),
        normalize_remote(ORIGIN).unwrap(),
    ];
    expected.sort();
    assert_eq!(
        remotes(&parent.join("lib").join("src"), tmp.path()),
        expected
    );
}

#[test]
fn a_git_file_that_points_at_a_missing_directory_gives_no_remotes() {
    let tmp = tempfile::tempdir().unwrap();
    let (main, tree) = (tmp.path().join("main"), tmp.path().join("feature"));
    repository(&main, config_with(&[("origin", ORIGIN)]));
    worktree(&main, &tree, "../..\n");
    assert_eq!(remotes(&tree, tmp.path()), [ORIGIN_SHORT]);
    // What is left of a worktree after its main repository was deleted.
    fs::remove_dir_all(&main).unwrap();
    assert_eq!(remotes(&tree, tmp.path()), Vec::<String>::new());
}

#[test]
fn a_git_file_without_a_gitdir_line_gives_no_remotes() {
    let tmp = tempfile::tempdir().unwrap();
    write(&tmp.path().join(".git"), "not a pointer\n");
    assert_eq!(remotes(tmp.path(), tmp.path()), Vec::<String>::new());
}

#[test]
fn a_config_that_is_not_utf8_still_gives_its_remotes() {
    let tmp = tempfile::tempdir().unwrap();
    // A name typed in Latin-1: 0xE4 is `ä` there and invalid in UTF-8.
    let mut config = b"[user]\n\tname = Ex\xE4mple\n".to_vec();
    config.extend_from_slice(config_with(&[("origin", ORIGIN)]).as_bytes());
    repository(tmp.path(), config);
    assert_eq!(remotes(tmp.path(), tmp.path()), [ORIGIN_SHORT]);
}

#[test]
fn a_config_is_read_up_to_one_mebibyte() {
    let tmp = tempfile::tempdir().unwrap();
    let limit = usize::try_from(CONFIG_LIMIT).unwrap();
    assert_eq!(limit, 1024 * 1024);
    let comment = "# padding\n";
    let config = [
        config_with(&[("origin", ORIGIN)]),
        comment.repeat(limit / comment.len()),
        config_with(&[("late", "git@git.example.com:team/late.git")]),
    ]
    .concat();
    repository(tmp.path(), config);
    assert_eq!(remotes(tmp.path(), tmp.path()), [ORIGIN_SHORT]);
}

#[test]
fn a_config_of_exactly_one_mebibyte_is_read_whole() {
    let tmp = tempfile::tempdir().unwrap();
    let limit = usize::try_from(CONFIG_LIMIT).unwrap();
    // The URL is the last thing in the file, with no newline after it.
    let tail = format!("[remote \"origin\"]\n\turl = {ORIGIN}");
    let config = format!("#{}\n{tail}", "x".repeat(limit - tail.len() - 2));
    assert_eq!(config.len(), limit);
    repository(tmp.path(), config);
    assert_eq!(remotes(tmp.path(), tmp.path()), [ORIGIN_SHORT]);
}

#[test]
fn a_line_cut_by_the_bound_is_dropped_rather_than_read_short() {
    let tmp = tempfile::tempdir().unwrap();
    let limit = usize::try_from(CONFIG_LIMIT).unwrap();
    let tail = "[remote \"origin\"]\n\turl = git@git.example.com:team/repo-private.git\n";
    // The bound falls behind `team/repo`, which on its own is another
    // repository.
    let kept = tail.find("-private").unwrap();
    let config = format!("#{}\n{tail}", "x".repeat(limit - kept - 2));
    assert_eq!(
        config.get(..limit).map(|cut| cut.ends_with("team/repo")),
        Some(true)
    );
    repository(tmp.path(), config);
    assert_eq!(remotes(tmp.path(), tmp.path()), Vec::<String>::new());
}

#[test]
fn a_url_key_in_a_remote_section_counts() {
    assert_eq!(urls_below("[remote \"origin\"]"), [ORIGIN]);
}

#[test]
fn every_remote_section_counts() {
    let upstream = "https://git.example.com/platform/repo.git";
    let config = config_with(&[("origin", ORIGIN), ("upstream", upstream)]);
    assert_eq!(remote_urls(&config), [ORIGIN, upstream]);
}

#[test]
fn a_remote_with_several_urls_gives_all_of_them() {
    let mirror = "https://mirror.example.com/team/repo.git";
    let config = format!("[remote \"origin\"]\n\turl = {ORIGIN}\n\turl = {mirror}\n");
    assert_eq!(remote_urls(&config), [ORIGIN, mirror]);
}

#[test]
fn a_section_name_is_read_in_any_case() {
    assert_eq!(urls_below("[REMOTE \"origin\"]"), [ORIGIN]);
    assert_eq!(urls_below("[Remote \"origin\"]"), [ORIGIN]);
}

#[test]
fn spaces_and_tabs_around_a_section_header_do_not_matter() {
    assert_eq!(urls_below("[remote \t  \"origin\"]"), [ORIGIN]);
    assert_eq!(urls_below(" \t[remote \"origin\"]  "), [ORIGIN]);
}

#[test]
fn an_escaped_quote_does_not_end_a_subsection_name() {
    assert_eq!(urls_below("[remote \"the \\\"old\\\" one\"]"), [ORIGIN]);
    assert_eq!(urls_below("[remote \"back\\\\slash\"]"), [ORIGIN]);
}

#[test]
fn a_bracket_in_a_subsection_name_does_not_end_the_header() {
    assert_eq!(urls_below("[remote \"a]b\"]"), [ORIGIN]);
}

#[test]
fn the_old_dotted_header_names_a_remote_too() {
    assert_eq!(urls_below("[remote.origin]"), [ORIGIN]);
}

#[test]
fn a_remote_section_without_a_name_does_not_count() {
    assert_eq!(urls_below("[remote]"), Vec::<String>::new());
}

#[test]
fn a_header_that_cannot_be_read_starts_no_remote() {
    assert_eq!(urls_below("[remote \"origin\""), Vec::<String>::new());
    assert_eq!(urls_below("[remote \"origin]"), Vec::<String>::new());
    assert_eq!(urls_below("[remote origin]"), Vec::<String>::new());
}

#[test]
fn a_header_that_cannot_be_read_ends_the_remote_before_it() {
    let config = format!("[remote \"origin\"]\n[broken\n\turl = {ORIGIN}\n");
    assert_eq!(remote_urls(&config), Vec::<String>::new());
}

#[test]
fn a_url_key_in_another_section_is_ignored() {
    let config = format!(
        "[submodule \"lib\"]\n\turl = https://git.example.com/team/library.git\n\
             [url \"git@git.example.com:\"]\n\tinsteadOf = https://git.example.com/\n\
             [remote-settings \"origin\"]\n\turl = https://git.example.com/team/other.git\n\
             [remote \"origin\"]\n\turl = {ORIGIN}\n\
             [branch \"main\"]\n\turl = https://git.example.com/team/branch.git\n"
    );
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_url_key_before_any_section_is_ignored() {
    let config = format!(
        "url = https://git.example.com/team/stray.git\n[remote \"origin\"]\n\turl = {ORIGIN}\n"
    );
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn pushurl_is_ignored() {
    let config = format!(
        "[remote \"origin\"]\n\tpushurl = git@push.example.com:team/repo.git\n\
             \turl = {ORIGIN}\n"
    );
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_key_is_read_in_any_case() {
    assert_eq!(urls_of_line(&format!("\tURL = {ORIGIN}")), [ORIGIN]);
}

#[test]
fn blanks_around_a_key_and_its_value_do_not_matter() {
    assert_eq!(urls_of_line(&format!("url={ORIGIN}")), [ORIGIN]);
    assert_eq!(
        urls_of_line(&format!(" \t url \t = \t {ORIGIN} \t ")),
        [ORIGIN]
    );
}

#[test]
fn a_key_may_follow_its_header_on_the_same_line() {
    let config = format!("[remote \"origin\"] url = {ORIGIN}\n");
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_key_without_a_value_is_not_a_url() {
    assert_eq!(urls_of_line("\turl"), Vec::<String>::new());
}

#[test]
fn a_comment_line_is_ignored() {
    let config = format!(
        "[remote \"origin\"]\n\t# url = https://git.example.com/team/hash.git\n\
             \t; url = https://git.example.com/team/semicolon.git\n\turl = {ORIGIN}\n"
    );
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_comment_after_a_value_is_not_part_of_it() {
    assert_eq!(
        urls_of_line(&format!("\turl = {ORIGIN} # the main one")),
        [ORIGIN]
    );
    assert_eq!(
        urls_of_line(&format!("\turl = {ORIGIN} ; the main one")),
        [ORIGIN]
    );
}

#[test]
fn a_comment_after_a_header_is_ignored() {
    assert_eq!(
        urls_below("[remote \"origin\"] # url = elsewhere"),
        [ORIGIN]
    );
}

#[test]
fn quotes_around_a_value_are_not_part_of_it() {
    assert_eq!(urls_of_line(&format!("\turl = \"{ORIGIN}\"")), [ORIGIN]);
}

#[test]
fn a_quoted_value_keeps_its_blanks_and_comment_characters() {
    let url = "https://git.example.com/team/a repo; #1 ";
    assert_eq!(urls_of_line(&format!("\turl = \"{url}\" # note")), [url]);
}

#[test]
fn an_escaped_character_in_a_value_stands_for_itself() {
    assert_eq!(
        urls_of_line("\turl = \"https://git.example.com/team/a\\\"b\\\\c\""),
        ["https://git.example.com/team/a\"b\\c"]
    );
}

#[test]
fn a_backslash_at_the_end_of_a_line_continues_the_value() {
    let (first, second) = ORIGIN.split_at(ORIGIN.len() / 2);
    let config = format!(
        "[remote \"origin\"]\n\turl = {first}\\\n{second}\n\
             \tfetch = +refs/heads/*:refs/remotes/origin/*\n"
    );
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_continued_value_of_another_key_hides_no_url() {
    let config = format!(
        "[remote \"origin\"]\n\tfetch = +refs/heads/*:\\\nrefs/remotes/origin/*\n\
             \turl = {ORIGIN}\n"
    );
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_comment_that_ends_in_a_backslash_does_not_swallow_the_next_line() {
    let config = format!("[remote \"origin\"]\n\t# C:\\repos\\\n\turl = {ORIGIN}\n");
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn crlf_line_endings_are_read_like_lf() {
    let config = config_with(&[("origin", ORIGIN)]).replace('\n', "\r\n");
    assert!(config.contains("\r\n"));
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_byte_order_mark_before_the_first_header_is_skipped() {
    let config = format!("\u{feff}[remote \"origin\"]\n\turl = {ORIGIN}\n");
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn the_scp_form_becomes_host_and_path() {
    assert_eq!(normalize_remote(ORIGIN).as_deref(), Some(ORIGIN_SHORT));
    assert_eq!(
        normalize_remote("git.example.com:team/repo").as_deref(),
        Some(ORIGIN_SHORT)
    );
}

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

#[test]
fn a_repository_above_home_is_asked_from_outside_home() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let elsewhere = tmp.path().join("elsewhere");
    repository(tmp.path(), config_with(&[("origin", ORIGIN)]));
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&elsewhere).unwrap();
    assert_eq!(remotes(&elsewhere, &home), [ORIGIN_SHORT]);
}

#[test]
fn a_repository_at_home_itself_is_asked_from_inside_home() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let notes = home.join("notes");
    repository(&home, config_with(&[("origin", ORIGIN)]));
    fs::create_dir_all(&notes).unwrap();
    assert_eq!(remotes(&notes, &home), [ORIGIN_SHORT]);
}

#[test]
fn the_root_of_a_file_system_never_holds_a_repository() {
    assert!(is_volume_root(Path::new("/")));
    assert!(!is_volume_root(Path::new("/home")));
    if cfg!(windows) {
        assert!(is_volume_root(Path::new("C:\\")));
        assert!(!is_volume_root(Path::new("C:\\work")));
    }
}

#[cfg(unix)]
#[test]
fn a_repository_of_another_user_is_not_asked() {
    use std::os::unix::fs::MetadataExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    let mine = fs::metadata(tmp.path()).unwrap().uid();
    let other = Owner {
        uid: Uid::Of(mine.wrapping_add(1)),
    };
    assert_eq!(
        remotes_owned_by(&root, tmp.path(), other),
        Vec::<String>::new()
    );
    let me = Owner { uid: Uid::Of(mine) };
    assert_eq!(remotes_owned_by(&root, tmp.path(), me), [ORIGIN_SHORT]);
    let nested = root.join("src");
    assert_eq!(
        skipped_by(&nested, tmp.path(), other),
        Some(OwnerSkip::OtherUser)
    );
    assert_eq!(skipped_by(&nested, tmp.path(), me), None);
    let unknown = Owner { uid: Uid::Unknown };
    assert_eq!(
        skipped_by(&nested, tmp.path(), unknown),
        Some(OwnerSkip::HomeOwnerUnknown)
    );
}

#[cfg(unix)]
#[test]
fn without_an_owner_of_home_no_repository_is_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    let missing = tmp.path().join("no-such-home");
    assert_eq!(Owner::of(&missing), Owner { uid: Uid::Unknown });
    assert_eq!(remotes(&root, &missing), Vec::<String>::new());
}

#[test]
fn include_sections_are_seen() {
    assert!(includes("[include]\n\tpath = ~/example.inc\n"));
    assert!(includes(
        "[core]\n\tbare = false\n[includeIf \"gitdir:~/work/\"]\n\tpath = x\n"
    ));
    assert!(includes("  [Include]\n"));
    assert!(includes("\u{feff}[INCLUDEIF \"onbranch:main\"]\n"));
    assert!(!includes(&config_with(&[("origin", ORIGIN)])));
    assert!(!includes("[includes]\n"));
    assert!(!includes("\tpath = [include]\n"));
}

#[test]
fn a_repository_with_an_include_is_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let config = format!(
        "{}[include]\n\tpath = ~/example.inc\n",
        config_with(&[("origin", ORIGIN)])
    );
    repository(&root, config);
    assert!(has_include(&root.join("src"), tmp.path()));
    let plain = tmp.path().join("plain");
    repository(&plain, config_with(&[("origin", ORIGIN)]));
    assert!(!has_include(&plain, tmp.path()));
}
