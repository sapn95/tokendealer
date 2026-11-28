//! Reading the remotes of the repositories below a directory.

use std::fs;
use std::path::Path;

use super::support::Fake;
use crate::setup::{MAX_GROUPS, RemoteGroup, scan, scan_counting};

/// A repository at `dir` (below the home directory) with these remote URLs.
fn repo(fake: &Fake, dir: &str, urls: &[&str]) {
    let git = fake.make(dir).join(".git");
    fs::create_dir_all(&git).unwrap();
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let mut config = String::from("[core]\n\tbare = false\n");
    for (index, url) in urls.iter().enumerate() {
        config.push_str(&format!("[remote \"r{index}\"]\n\turl = {url}\n"));
    }
    fs::write(git.join("config"), config).unwrap();
}

/// The keys and counts of the groups of a scan of `dir` below the home
/// directory.
fn groups(fake: &Fake, dir: &str) -> Vec<(String, usize)> {
    let found = scan(&fake.home().join(dir), &fake.home());
    found.into_iter().map(|g| (g.key, g.repos)).collect()
}

#[test]
fn remotes_are_grouped_by_host_and_owner_with_the_biggest_group_first() {
    let fake = Fake::new();
    repo(&fake, "src/a", &["https://git.example.com/team/a.git"]);
    repo(&fake, "src/b", &["git@git.example.com:team/b.git"]);
    repo(
        &fake,
        "src/c",
        &["ssh://git@code.example.com:7999/example-user/c.git"],
    );
    let found = scan(&fake.home().join("src"), &fake.home());
    assert_eq!(
        found,
        [
            RemoteGroup {
                key: "git.example.com/team".to_string(),
                pattern: "git.example.com/team/*".to_string(),
                repos: 2,
            },
            RemoteGroup {
                key: "code.example.com/example-user".to_string(),
                pattern: "code.example.com/example-user/*".to_string(),
                repos: 1,
            },
        ]
    );
}

#[test]
fn a_repository_with_two_remotes_counts_once_in_each_group_and_once_in_one() {
    let fake = Fake::new();
    repo(
        &fake,
        "src/a",
        &[
            "https://git.example.com/team/a.git",
            "https://git.example.com/team/a-mirror.git",
            "https://code.example.com/example-user/a.git",
        ],
    );
    assert_eq!(
        groups(&fake, "src"),
        [
            ("code.example.com/example-user".to_string(), 1),
            ("git.example.com/team".to_string(), 1),
        ]
    );
}

#[test]
fn a_remote_with_no_owner_belongs_to_its_host() {
    let fake = Fake::new();
    repo(&fake, "src/a", &["https://git.example.com/solo.git"]);
    repo(&fake, "src/b", &["https://other.example.com"]);
    let found = scan(&fake.home().join("src"), &fake.home());
    assert_eq!(found[0].pattern, "git.example.com/*");
    assert_eq!(found[1].key, "other.example.com");
}

#[test]
fn credentials_in_a_remote_never_reach_a_group() {
    let fake = Fake::new();
    repo(
        &fake,
        "src/a",
        &["https://user:secret@git.example.com/team/a.git"],
    );
    let found = scan(&fake.home().join("src"), &fake.home());
    assert_eq!(found[0].key, "git.example.com/team");
}

#[test]
fn repositories_without_a_url_remote_give_no_group() {
    let fake = Fake::new();
    repo(&fake, "src/a", &[]);
    repo(&fake, "src/b", &["/srv/local/repo.git"]);
    assert!(groups(&fake, "src").is_empty());
}

#[test]
fn the_named_directory_may_itself_be_a_repository() {
    let fake = Fake::new();
    repo(&fake, "src", &["https://git.example.com/team/a.git"]);
    assert_eq!(
        groups(&fake, "src"),
        [("git.example.com/team".to_string(), 1)]
    );
}

#[test]
fn a_repository_is_not_searched_for_more_repositories() {
    let fake = Fake::new();
    repo(
        &fake,
        "src/outer",
        &["https://git.example.com/team/outer.git"],
    );
    repo(
        &fake,
        "src/outer/vendor/inner",
        &["https://code.example.com/o/inner.git"],
    );
    assert_eq!(
        groups(&fake, "src"),
        [("git.example.com/team".to_string(), 1)]
    );
}

#[test]
fn only_a_few_levels_below_the_named_directory_are_looked_at() {
    let fake = Fake::new();
    repo(
        &fake,
        "src/a/b/c",
        &["https://git.example.com/team/near.git"],
    );
    repo(
        &fake,
        "src/a/b/c/d/e",
        &["https://git.example.com/team/far.git"],
    );
    repo(
        &fake,
        "src/x/y/z/w",
        &["https://code.example.com/o/far.git"],
    );
    assert_eq!(
        groups(&fake, "src"),
        [("git.example.com/team".to_string(), 1)]
    );
}

#[test]
fn hidden_directories_and_build_output_are_not_entered() {
    let fake = Fake::new();
    repo(
        &fake,
        "src/.cache/a",
        &["https://git.example.com/hidden/a.git"],
    );
    repo(
        &fake,
        "src/node_modules/a",
        &["https://git.example.com/modules/a.git"],
    );
    repo(
        &fake,
        "src/target/a",
        &["https://git.example.com/target/a.git"],
    );
    repo(
        &fake,
        "src/real",
        &["https://git.example.com/team/real.git"],
    );
    assert_eq!(
        groups(&fake, "src"),
        [("git.example.com/team".to_string(), 1)]
    );
}

#[test]
fn a_repository_around_the_named_directory_is_not_read() {
    let fake = Fake::new();
    repo(
        &fake,
        "src",
        &["https://git.example.com/around/everything.git"],
    );
    fake.make("src/plain/deeper");
    assert!(groups(&fake, "src/plain").is_empty());
}

#[test]
fn a_repository_beside_the_named_directory_is_not_read() {
    let fake = Fake::new();
    repo(&fake, "beside", &["https://git.example.com/beside/a.git"]);
    fake.make("named");
    assert!(groups(&fake, "named").is_empty());
}

#[cfg(unix)]
#[test]
fn a_link_is_not_followed_out_of_the_named_directory() {
    let fake = Fake::new();
    repo(
        &fake,
        "elsewhere/a",
        &["https://git.example.com/elsewhere/a.git"],
    );
    fake.make("src");
    std::os::unix::fs::symlink(fake.home().join("elsewhere"), fake.home().join("src/link"))
        .unwrap();
    assert!(groups(&fake, "src").is_empty());
}

#[test]
fn a_directory_that_is_not_there_gives_no_group() {
    let fake = Fake::new();
    assert!(scan(Path::new("/nonexistent/example"), &fake.home()).is_empty());
}

#[test]
fn no_more_groups_than_the_limit_are_offered() {
    let fake = Fake::new();
    for number in 0..MAX_GROUPS + 5 {
        let url = format!("https://git.example.com/owner{number:02}/repo.git");
        repo(&fake, &format!("src/r{number:02}"), &[&url]);
    }
    assert_eq!(groups(&fake, "src").len(), MAX_GROUPS);
}

#[test]
fn a_scan_stops_after_the_directories_it_may_visit() {
    let fake = Fake::new();
    for number in 0..5_100 {
        fake.make(&format!("src/d{number:05}"));
    }
    repo(
        &fake,
        "src/zzzz",
        &["https://git.example.com/team/late.git"],
    );
    // The walk gives up before the last directory; it neither fails nor hangs.
    assert!(groups(&fake, "src").is_empty());
}

#[cfg(unix)]
#[test]
fn a_directory_that_cannot_be_listed_is_counted_and_the_rest_still_scanned() {
    use std::os::unix::fs::PermissionsExt;
    let fake = Fake::new();
    repo(&fake, "src/open/a", &["https://git.example.com/team/a.git"]);
    let closed = fake.make("src/closed");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    let (groups, unreadable) = scan_counting(&fake.home().join("src"), &fake.home());
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).unwrap();
    let keys: Vec<String> = groups.into_iter().map(|group| group.key).collect();
    assert_eq!(keys, ["git.example.com/team"]);
    assert_eq!(unreadable, 1);
}

#[test]
fn a_scan_that_read_everything_counts_nothing_left_out() {
    let fake = Fake::new();
    repo(&fake, "src/a", &["https://git.example.com/team/a.git"]);
    let (_, unreadable) = scan_counting(&fake.home().join("src"), &fake.home());
    assert_eq!(unreadable, 0);
}
