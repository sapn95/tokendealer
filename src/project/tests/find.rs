//! The walk up from a directory to its project file.

use super::*;
use crate::project::find::{MAX_LEVELS, nearest};

#[test]
fn the_file_in_the_directory_itself_is_found() {
    let tree = Tree::new();
    let dir = tree.dir("home/repo");
    let file = tree.project(&dir, "");
    assert_eq!(nearest(&dir, &tree.home()), Some(file));
}

#[test]
fn the_file_of_a_directory_above_is_found() {
    let tree = Tree::new();
    let file = tree.project(&tree.dir("home/repo"), "");
    let deep = tree.dir("home/repo/src/deeper");
    assert_eq!(nearest(&deep, &tree.home()), Some(file));
}

#[test]
fn the_nearest_file_wins_over_one_farther_up() {
    let tree = Tree::new();
    tree.project(&tree.dir("home/repo"), "");
    let near = tree.project(&tree.dir("home/repo/sub"), "");
    let deep = tree.dir("home/repo/sub/deeper");
    assert_eq!(nearest(&deep, &tree.home()), Some(near));
}

#[test]
fn a_directory_without_a_file_above_it_finds_none() {
    let tree = Tree::new();
    assert_eq!(nearest(&tree.dir("home/repo"), &tree.home()), None);
}

#[test]
fn the_search_stops_before_the_home_directory() {
    let tree = Tree::new();
    tree.project(&tree.home(), "");
    assert_eq!(nearest(&tree.dir("home/repo/src"), &tree.home()), None);
    assert_eq!(nearest(&tree.home(), &tree.home()), None);
}

#[test]
fn nothing_above_the_home_directory_is_looked_at() {
    let tree = Tree::new();
    tree.project(&tree.root, "");
    assert_eq!(nearest(&tree.dir("home/repo"), &tree.home()), None);
}

#[test]
fn a_directory_outside_the_home_directory_is_searched_up_to_the_root() {
    let tree = Tree::new();
    let file = tree.project(&tree.dir("srv"), "");
    let deep = tree.dir("srv/example/src");
    assert_eq!(nearest(&deep, &tree.home()), Some(file));
}

#[test]
fn the_root_of_the_file_system_is_never_looked_in() {
    assert_eq!(
        nearest(Path::new("/"), Path::new("/nonexistent-home")),
        None
    );
}

#[test]
fn a_directory_of_the_files_name_is_no_file() {
    let tree = Tree::new();
    let outer = tree.project(&tree.dir("home/repo"), "");
    let inner = tree.dir("home/repo/sub");
    fs::create_dir_all(inner.join(FILE_NAME)).unwrap();
    assert_eq!(nearest(&inner, &tree.home()), Some(outer));
}

#[test]
fn the_search_goes_no_deeper_than_sixty_four_directories() {
    let tree = Tree::new();
    let top = tree.dir("home/top");
    let file = tree.project(&top, "");
    let mut deep = top;
    for level in 1..MAX_LEVELS {
        deep = deep.join(format!("d{level}"));
    }
    fs::create_dir_all(&deep).unwrap();
    // Sixty-four directories from the bottom to the top, the top included.
    assert_eq!(nearest(&deep, &tree.home()), Some(file));
    let deeper = deep.join("one-too-many");
    fs::create_dir_all(&deeper).unwrap();
    assert_eq!(nearest(&deeper, &tree.home()), None);
}

#[test]
fn a_relative_directory_has_no_file() {
    assert_eq!(
        nearest(Path::new("repo"), Path::new("/home/example-user")),
        None
    );
    assert_eq!(
        nearest(Path::new(""), Path::new("/home/example-user")),
        None
    );
}

#[test]
fn the_nearest_file_wins_even_when_it_is_the_one_that_is_not_read() {
    let tree = Tree::new();
    tree.project(&tree.dir("home/repo"), "profile = \"work\"\n");
    let near = tree.project(&tree.dir("home/repo/sub"), "");
    mode(&near, 0o666);
    let found = tree.found(&config(), &tree.dir("home/repo/sub"));
    if cfg!(unix) {
        assert!(matches!(found, Found::Ignored { .. }), "{found:?}");
    }
}
