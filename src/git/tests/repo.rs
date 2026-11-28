use super::*;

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
fn a_value_continued_into_a_line_cut_by_the_bound_is_dropped_whole() {
    let tmp = tempfile::tempdir().unwrap();
    let limit = usize::try_from(CONFIG_LIMIT).unwrap();
    let tail = "[remote \"origin\"]\n\turl = git@git.example.com:team/repo\\\n-private.git\n";
    // The bound falls inside the second line, so the first one ends in a
    // backslash and nothing follows it.
    let kept = tail.find("-private").unwrap() + 2;
    let config = format!("#{}\n{tail}", "x".repeat(limit - kept - 2));
    assert_eq!(
        config.get(..limit).map(|cut| cut.ends_with("-p")),
        Some(true)
    );
    repository(tmp.path(), config);
    assert_eq!(remotes(tmp.path(), tmp.path()), Vec::<String>::new());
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
