use super::*;

#[test]
fn the_remotes_of_one_repository_are_read_and_nothing_around_it() {
    let tmp = tempfile::tempdir().unwrap();
    let outer = tmp.path().join("repo");
    let inner = outer.join("vendor").join("inner");
    repository(&outer, config_with(&[("origin", ORIGIN)]));
    repository(
        &inner,
        config_with(&[("b", "https://other.example.com/o/b.git"), ("a", ORIGIN)]),
    );
    assert_eq!(
        remotes_at(&inner, tmp.path()),
        ["git.example.com/team/repo", "other.example.com/o/b"]
    );
    assert_eq!(remotes_at(&outer, tmp.path()), [ORIGIN_SHORT]);
}

#[test]
fn a_directory_that_is_not_the_top_of_a_working_tree_has_no_remotes_of_its_own() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    fs::create_dir_all(root.join("src")).unwrap();
    assert!(remotes_at(&root.join("src"), tmp.path()).is_empty());
    assert!(remotes_at(&tmp.path().join("missing"), tmp.path()).is_empty());
}
