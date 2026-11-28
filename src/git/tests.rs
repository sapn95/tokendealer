use std::fs;
use std::path::Path;

#[cfg(unix)]
use super::owner::*;
use super::repo::*;
use super::*;

mod config;
mod normalize;
mod owner;
mod remotes_at;
mod repo;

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
