//! Which profile a session or a directory belongs to.
//!
//! The answer comes from the source that is hardest to get wrong: a rule in
//! the configuration beats a pin, and a pin beats the default. The user wrote
//! the rule, in a file of their own. A pin can be set by whoever can run a
//! command, the assistant included, so a pin only answers where no rule does;
//! it can never move a directory out of the profile a rule gives it. When
//! nothing answers, the result is `None` and the caller decides whether to
//! ask, to refuse or to carry on.

use std::path::{Path, PathBuf};

use crate::config::{Config, Profile};
use crate::glob;
use crate::paths::{expand_tilde_on, is_absolute, normalize, normalize_on, same_dir};
use crate::store::{Pins, Session};

/// Why a profile was chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// It was pinned to this session, and no rule said otherwise.
    SessionPin,
    /// It was pinned to this directory, or one above it, and no rule said
    /// otherwise.
    DirPin(String),
    /// A remote of the repository matched a rule.
    Remote {
        /// The rule that matched.
        pattern: String,
        /// The remote it matched, as `host/path`.
        remote: String,
    },
    /// The directory, or one above it, matched a rule.
    Path {
        /// The rule that matched.
        pattern: String,
    },
    /// The project file of the tree names it, and nothing above it in this
    /// list answered. The file is shown as the command line spells it.
    Project(String),
    /// No rule matched, nothing is pinned, and the configuration names a
    /// default.
    Default,
}

/// A profile together with the reason it was chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// The profile's name. Always one that the configuration defines.
    pub profile: String,
    /// Why this one.
    pub source: Source,
}

impl Resolved {
    /// The reason as a short clause for people, such as
    /// `remote git.example.com/team/repo matches git.example.com/*`.
    pub fn because(&self) -> String {
        self.because_with(&str::to_string)
    }

    /// [`Resolved::because`] with each path it names, the pinned directory
    /// or the project file, written by `shown`. A remote is cut down to a
    /// small alphabet before it gets here, and a rule is the user's own
    /// text. A path is neither: it is whatever a directory on disk is
    /// called, so who says the clause to an assistant decides how a path is
    /// written there.
    pub(crate) fn because_with(&self, shown: &dyn Fn(&str) -> String) -> String {
        match &self.source {
            Source::SessionPin => "pinned to this session".to_string(),
            Source::DirPin(dir) => format!("pinned to {}", shown(dir)),
            Source::Remote { pattern, remote } => format!("remote {remote} matches {pattern}"),
            Source::Path { pattern } => format!("directory matches {pattern}"),
            Source::Project(file) => format!("named by {}", shown(file)),
            Source::Default => "the default profile".to_string(),
        }
    }
}

/// One `paths` rule in the three spellings that matter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathRule {
    /// The rule as the configuration writes it, which is how it is named
    /// when it matches.
    pub pattern: String,
    /// What the rule says on its text alone: `~` expanded and the path in
    /// [`crate::paths::normalize`]d form.
    pub written: String,
    /// What a directory is matched against: `written` with its literal part
    /// in the spelling the directory arrives in.
    pub matched: String,
    /// Whether the volume the literal part lies on ignores letter case. The
    /// rule is then compared without regard to case, its wildcard part
    /// included: on such a volume `Up*` and `up*` name the same directories.
    pub ignore_case: bool,
}

impl PathRule {
    /// Whether the literal part of the rule is spelled otherwise on disk
    /// than in the configuration: it leads through a link, or is written in
    /// another letter case. `config check` and `doctor` say so.
    pub fn is_rerouted(&self, windows: bool) -> bool {
        !same_dir(&self.written, &self.matched, windows)
    }
}

/// The `paths` rules of every profile of one configuration, in its order,
/// ready to be matched.
///
/// A directory reaches the rules after [`crate::paths::resolve_dir`]: links
/// followed, the letter case as the disk has it. A rule is text a person
/// wrote, and `/home/…` may be a link to `/var/home/…` on that person's
/// machine. So the literal part of each rule, the components before the
/// first one with a wildcard, is resolved the same way, and the rest of the
/// pattern is put back behind it.
///
/// The wildcard part cannot be resolved: it names no one directory. What
/// can be known is whether letter case counts where the literal part lies,
/// and a rule on a volume that ignores case is compared without regard to
/// it; see [`PathRule::ignore_case`].
///
/// Who resolves, and who asks the volume, is the caller's business: nothing
/// in this module reads from disk.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PathRules {
    /// One list per profile, in the order of the configuration.
    profiles: Vec<Vec<PathRule>>,
}

impl PathRules {
    /// The rules of `config` with `~` read as `home` and each literal part
    /// passed through `resolve`. Only a literal part that is an absolute
    /// path on the platform is resolved; a relative one names another
    /// directory wherever a session works and stays the text it is.
    ///
    /// `ignores_case` says whether letter case is ignored at a directory. It
    /// is asked once for each rule, about the literal part as it resolved,
    /// and never about a relative one, which lies on no volume that could
    /// be asked.
    pub fn new(
        config: &Config,
        home: &Path,
        windows: bool,
        resolve: &dyn Fn(&Path) -> PathBuf,
        ignores_case: &dyn Fn(&Path) -> bool,
    ) -> Self {
        let of_profile = |profile: &Profile| {
            let rules = profile.paths.iter();
            rules
                .map(|pattern| path_rule(pattern, home, windows, resolve, ignores_case))
                .collect()
        };
        Self {
            profiles: config.profiles.iter().map(of_profile).collect(),
        }
    }

    /// The rules of the profile at `index` of the configuration; none for
    /// an index the configuration does not have.
    fn of(&self, index: usize) -> &[PathRule] {
        self.profiles.get(index).map_or(&[], Vec::as_slice)
    }

    /// Every rule whose literal part is spelled otherwise on disk, with the
    /// name of its profile; see [`PathRule::is_rerouted`].
    pub fn rerouted<'a>(
        &'a self,
        config: &'a Config,
        windows: bool,
    ) -> Vec<(&'a str, &'a PathRule)> {
        let named = config.profiles.iter().zip(&self.profiles);
        named
            .flat_map(|(profile, rules)| rules.iter().map(|rule| (profile.name.as_str(), rule)))
            .filter(|(_, rule)| rule.is_rerouted(windows))
            .collect()
    }
}

/// One rule of the configuration as [`PathRules`] holds it; see
/// [`PathRules::new`] for what `resolve` and `ignores_case` are asked.
fn path_rule(
    pattern: &str,
    home: &Path,
    windows: bool,
    resolve: &dyn Fn(&Path) -> PathBuf,
    ignores_case: &dyn Fn(&Path) -> bool,
) -> PathRule {
    let written = normalize_on(&expand_tilde_on(pattern, home, windows), windows);
    let (literal, rest) = split_literal(&written);
    let resolved = is_absolute(literal, windows).then(|| resolve(Path::new(literal)));
    let matched = match &resolved {
        Some(dir) => join_pattern(&normalize_on(dir, windows), rest),
        None => written.clone(),
    };
    PathRule {
        pattern: pattern.to_string(),
        written,
        matched,
        ignore_case: resolved.is_some_and(|dir| ignores_case(&dir)),
    }
}

/// A normalized pattern in two parts: the directory its components before
/// the first wildcard name, with the slash that ends it, and the pattern
/// from that component on. `/home/example-user/work/*` is
/// `/home/example-user/work/` and `*`; a pattern without a wildcard is all
/// literal, and one that starts with a wildcard has no literal part.
fn split_literal(pattern: &str) -> (&str, &str) {
    let Some(wildcard) = pattern.find(['*', '?']) else {
        return (pattern, "");
    };
    let literal = pattern.get(..wildcard).unwrap_or_default();
    // The component that holds the wildcard starts after the last slash
    // before it.
    let end = literal.rfind('/').map_or(0, |slash| slash + 1);
    pattern.split_at_checked(end).unwrap_or(("", pattern))
}

/// A normalized directory with the rest of a pattern behind it, one slash
/// between the two whether or not the directory is a root.
fn join_pattern(dir: &str, rest: &str) -> String {
    if rest.is_empty() {
        return dir.to_string();
    }
    format!("{}/{rest}", dir.trim_end_matches('/'))
}

/// Decide the profile for a session in `cwd`.
///
/// Tried in this order, first answer wins:
/// 1. the rules, as [`by_rule`] reads them;
/// 2. the session's own pin;
/// 3. the directory pin on `cwd` or its nearest pinned ancestor, the project
///    file of the tree counting as a pin on its own directory;
/// 4. `settings.default_profile`.
///
/// A pin that names a profile the configuration no longer has is skipped.
///
/// The caller passes a `cwd` that already went through
/// [`crate::paths::resolve_dir`], as `remotes` what [`crate::git::remotes`]
/// returned for it, and as `paths` the [`PathRules`] of `config`, so that
/// this function reads nothing from disk. `cwd` is compared in
/// [`crate::paths::normalize`]d form, which is the form pins are stored in.
pub fn resolve(
    config: &Config,
    pins: &Pins,
    session: Option<&Session>,
    cwd: &Path,
    remotes: &[String],
    paths: &PathRules,
) -> Option<Resolved> {
    by_rule(config, cwd, remotes, paths)
        .or_else(|| session_pin(config, session))
        .or_else(|| dir_pin(config, pins, &normalize(cwd), cfg!(windows)))
        .or_else(|| default_profile(config))
}

/// The profile the rules of the configuration give a session in `cwd`, with
/// no pin and no default looked at.
///
/// The profiles are tried in configuration order, and for each one first its
/// `remotes` rules against every entry of `remotes`, then its `paths` rules
/// against `cwd` and each of its ancestors. Remote rules compare without
/// regard to case. Path rules are matched as [`PathRules`] holds them, and
/// ignore case on Windows and on a volume that was found to ignore it.
///
/// It stands on its own because the pin commands need exactly this answer: a
/// pin that contradicts a rule would never be looked at, so it is refused
/// when it is set. `cwd`, `remotes` and `paths` are as for [`resolve`].
pub fn by_rule(
    config: &Config,
    cwd: &Path,
    remotes: &[String],
    paths: &PathRules,
) -> Option<Resolved> {
    rule(config, &normalize(cwd), remotes, paths, cfg!(windows))
}

/// The profile pinned to this session, if the configuration still has it.
fn session_pin(config: &Config, session: Option<&Session>) -> Option<Resolved> {
    let pinned = session?.pinned_profile.as_ref()?;
    config.has_profile(pinned).then(|| Resolved {
        profile: pinned.clone(),
        source: Source::SessionPin,
    })
}

/// The pin on `cwd` or on the nearest directory above it. A pin whose profile
/// is gone counts as no pin, so a pin farther up can still answer. The project
/// file of the tree counts as a pin on its own directory: the nearest answer
/// wins, and where a pin and the file are on one directory, the pin does.
fn dir_pin(config: &Config, pins: &Pins, cwd: &str, windows: bool) -> Option<Resolved> {
    ancestors(cwd).find_map(|dir| {
        let pinned = pins
            .dirs
            .iter()
            .find(|(pinned, profile)| same_dir(pinned, dir, windows) && config.has_profile(profile))
            .map(|(pinned, profile)| Resolved {
                profile: profile.clone(),
                source: Source::DirPin(pinned.clone()),
            });
        pinned.or_else(|| project_pin(config, dir, windows))
    })
}

/// The profile the project file names, when it lies in `dir`.
fn project_pin(config: &Config, dir: &str, windows: bool) -> Option<Resolved> {
    let scope = config.project.as_ref()?;
    let name = scope.profile.as_ref()?;
    let here = same_dir(&scope.dir, dir, windows);
    (here && config.has_profile(name)).then(|| Resolved {
        profile: name.clone(),
        source: Source::Project(scope.file.clone()),
    })
}

/// The first profile, in configuration order, with a rule that matches the
/// normalized directory `cwd` or one of `remotes`. This is [`by_rule`] with
/// the platform passed in, so that a test on any system can check both.
fn rule(
    config: &Config,
    cwd: &str,
    remotes: &[String],
    paths: &PathRules,
    windows: bool,
) -> Option<Resolved> {
    let mut profiles = config.profiles.iter().enumerate();
    profiles.find_map(|(index, profile)| {
        let source = remote_rule(profile, remotes)
            .or_else(|| matching_path(paths.of(index), cwd, windows))?;
        Some(Resolved {
            profile: profile.name.clone(),
            source,
        })
    })
}

/// The first `remotes` rule of `profile` that matches one of the repository's
/// remotes. Host names do not care about case, so neither does the match.
fn remote_rule(profile: &Profile, remotes: &[String]) -> Option<Source> {
    profile.remotes.iter().find_map(|pattern| {
        let remote = remotes
            .iter()
            .find(|remote| glob::matches(pattern, remote, true))?;
        Some(Source::Remote {
            pattern: pattern.clone(),
            remote: remote.clone(),
        })
    })
}

/// The first of the `paths` rules of one profile that matches `cwd` or a
/// directory above it, named as the configuration writes it.
fn matching_path(rules: &[PathRule], cwd: &str, windows: bool) -> Option<Source> {
    let rule = rules.iter().find(|rule| path_matches(rule, cwd, windows))?;
    Some(Source::Path {
        pattern: rule.pattern.clone(),
    })
}

/// Whether a path rule covers the normalized directory `cwd`: what the rule
/// is matched as matches `cwd` or one of its ancestors in full. Matching
/// whole directories is what keeps `~/work/*` from covering `~/workshop`.
///
/// Case is ignored when `windows` is set, because there the file system is
/// known to ignore it, and for a rule whose volume was found to ignore it.
/// Elsewhere case counts: the letter case of the literal part was settled
/// when it was resolved, and the wildcard part is taken as written.
fn path_matches(rule: &PathRule, cwd: &str, windows: bool) -> bool {
    let ignore_case = windows || rule.ignore_case;
    ancestors(cwd).any(|dir| glob::matches(&rule.matched, dir, ignore_case))
}

/// The normalized directory `dir` followed by every directory above it,
/// nearest first. Working on the normalized text rather than on a `Path`
/// gives the same answer for a Windows path on every system.
fn ancestors(dir: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(dir), |current| parent(current))
}

/// The directory above a normalized directory, or `None` at the top.
fn parent(dir: &str) -> Option<&str> {
    let (above, _) = dir.rsplit_once('/')?;
    match above {
        // Nothing before the last slash: `dir` is the root or right below it.
        "" if dir == "/" => None,
        "" => Some("/"),
        _ => Some(above),
    }
}

/// The configured default, which answers when nothing else did.
fn default_profile(config: &Config) -> Option<Resolved> {
    let name = config.settings.default_profile.as_ref()?;
    config.has_profile(name).then(|| Resolved {
        profile: name.clone(),
        source: Source::Default,
    })
}

#[cfg(test)]
mod tests;
