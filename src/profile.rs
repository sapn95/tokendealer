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
        match &self.source {
            Source::SessionPin => "pinned to this session".to_string(),
            Source::DirPin(dir) => format!("pinned to {dir}"),
            Source::Remote { pattern, remote } => format!("remote {remote} matches {pattern}"),
            Source::Path { pattern } => format!("directory matches {pattern}"),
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
/// 3. the directory pin on `cwd` or its nearest pinned ancestor;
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
        .or_else(|| default(config))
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
/// is gone counts as no pin, so a pin farther up can still answer.
fn dir_pin(config: &Config, pins: &Pins, cwd: &str, windows: bool) -> Option<Resolved> {
    ancestors(cwd).find_map(|dir| {
        pins.dirs
            .iter()
            .find(|(pinned, profile)| same_dir(pinned, dir, windows) && config.has_profile(profile))
            .map(|(pinned, profile)| Resolved {
                profile: profile.clone(),
                source: Source::DirPin(pinned.clone()),
            })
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
fn default(config: &Config) -> Option<Resolved> {
    let name = config.settings.default_profile.as_ref()?;
    config.has_profile(name).then(|| Resolved {
        profile: name.clone(),
        source: Source::Default,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two profiles as a user would write them, the stricter one first.
    const RULES: &str = r#"
version = 1

[[profile]]
name = "work"
remotes = ["git.example.com/*"]
paths = ["~/work/*"]

[[profile]]
name = "private"
remotes = ["code.example.com/example-user/*"]
paths = ["~/src/*"]
"#;

    /// The home directory of the invented user.
    const HOME: &str = "/home/example-user";

    /// A remote that the `work` profile's rule covers.
    const WORK_REMOTE: &str = "git.example.com/team/repo";

    /// A remote that the `private` profile's rule covers.
    const PRIVATE_REMOTE: &str = "code.example.com/example-user/notes";

    /// The configuration in [`RULES`].
    fn rules() -> Config {
        Config::parse(RULES).unwrap()
    }

    /// [`RULES`] with a default profile.
    fn rules_with_default(name: &str) -> Config {
        let settings = format!("[settings]\ndefault_profile = \"{name}\"\n");
        Config::parse(&format!("{RULES}\n{settings}")).unwrap()
    }

    /// A configuration with one profile `work` that has one path rule.
    fn one_path_rule(pattern: &str) -> Config {
        let text = format!("version = 1\n[[profile]]\nname = \"work\"\npaths = [\"{pattern}\"]\n");
        Config::parse(&text).unwrap()
    }

    /// Directory pins, given as (directory, profile) pairs.
    fn pins(entries: &[(&str, &str)]) -> Pins {
        let pair = |(dir, profile): &(&str, &str)| (dir.to_string(), profile.to_string());
        Pins {
            dirs: entries.iter().map(pair).collect(),
        }
    }

    /// A session the user pinned to `profile`.
    fn pinned_session(profile: &str) -> Session {
        Session {
            pinned_profile: Some(profile.to_string()),
            ..Session::default()
        }
    }

    /// What a volume that tells letter case apart answers when it is asked.
    fn case_counts(_: &Path) -> bool {
        false
    }

    /// What a volume that ignores letter case answers when it is asked.
    fn case_ignored(_: &Path) -> bool {
        true
    }

    /// The rules of `config` for the invented user, read on their text alone.
    fn rules_as_written(config: &Config) -> PathRules {
        let home = Path::new(HOME);
        PathRules::new(config, home, false, &Path::to_path_buf, &case_counts)
    }

    /// One rule of the invented user on `windows` or off it, whose literal
    /// part `resolve` spells, on a volume that tells letter case apart.
    fn one_rule(pattern: &str, windows: bool, resolve: &dyn Fn(&Path) -> PathBuf) -> PathRule {
        path_rule(pattern, Path::new(HOME), windows, resolve, &case_counts)
    }

    /// The rule `~/Src/Up*` of the invented user, whose literal part the
    /// disk spells `src`, on a volume that answers `ignores_case`.
    fn rule_in_another_case(ignores_case: &dyn Fn(&Path) -> bool) -> PathRule {
        let lower = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
        path_rule("~/Src/Up*", Path::new(HOME), false, &lower, ignores_case)
    }

    /// Everything [`resolve`] is told about one moment, so that a test spells
    /// out only what its rule is about.
    struct Case {
        config: Config,
        pins: Pins,
        session: Option<Session>,
        cwd: &'static str,
        remotes: Vec<String>,
    }

    impl Case {
        /// A session in `cwd` with the [`RULES`], no pins and no remotes.
        fn in_dir(cwd: &'static str) -> Self {
            Self {
                config: rules(),
                pins: Pins::default(),
                session: None,
                cwd,
                remotes: Vec::new(),
            }
        }

        /// The same case in a repository with these remotes.
        fn remotes(mut self, remotes: &[&str]) -> Self {
            self.remotes = remotes.iter().map(|remote| remote.to_string()).collect();
            self
        }

        /// What [`resolve`] answers.
        fn resolve(&self) -> Option<Resolved> {
            resolve(
                &self.config,
                &self.pins,
                self.session.as_ref(),
                Path::new(self.cwd),
                &self.remotes,
                &rules_as_written(&self.config),
            )
        }

        /// What [`by_rule`] answers.
        fn by_rule(&self) -> Option<Resolved> {
            let paths = rules_as_written(&self.config);
            by_rule(&self.config, Path::new(self.cwd), &self.remotes, &paths)
        }

        /// The profile and the reason, or fail when there is no answer.
        fn answer(&self) -> (String, Source) {
            let resolved = self.resolve().unwrap();
            (resolved.profile, resolved.source)
        }
    }

    /// The reason "a path rule matched", with its pattern.
    fn by_path(pattern: &str) -> Source {
        Source::Path {
            pattern: pattern.to_string(),
        }
    }

    /// The reason "a remote rule matched", with its pattern and remote.
    fn by_remote(pattern: &str, remote: &str) -> Source {
        Source::Remote {
            pattern: pattern.to_string(),
            remote: remote.to_string(),
        }
    }

    #[test]
    fn a_matching_path_rule_wins_over_a_session_pin() {
        let mut case = Case::in_dir("/home/example-user/work/repo");
        case.session = Some(pinned_session("private"));
        assert_eq!(case.answer(), ("work".to_string(), by_path("~/work/*")));
    }

    #[test]
    fn a_matching_remote_rule_wins_over_a_session_pin() {
        let mut case = Case::in_dir("/tmp/checkout").remotes(&[WORK_REMOTE]);
        case.session = Some(pinned_session("private"));
        let expected = by_remote("git.example.com/*", WORK_REMOTE);
        assert_eq!(case.answer(), ("work".to_string(), expected));
    }

    #[test]
    fn a_matching_path_rule_wins_over_a_directory_pin() {
        let dir = "/home/example-user/work/repo";
        let mut case = Case::in_dir(dir);
        case.pins = pins(&[(dir, "private")]);
        assert_eq!(case.answer(), ("work".to_string(), by_path("~/work/*")));
    }

    #[test]
    fn a_matching_remote_rule_wins_over_a_directory_pin() {
        let mut case = Case::in_dir("/tmp/checkout").remotes(&[WORK_REMOTE]);
        case.pins = pins(&[("/tmp/checkout", "private")]);
        let expected = by_remote("git.example.com/*", WORK_REMOTE);
        assert_eq!(case.answer(), ("work".to_string(), expected));
    }

    #[test]
    fn the_session_pin_wins_over_a_directory_pin() {
        let mut case = Case::in_dir("/tmp/checkout");
        case.session = Some(pinned_session("private"));
        case.pins = pins(&[("/tmp/checkout", "work")]);
        assert_eq!(case.answer(), ("private".to_string(), Source::SessionPin));
    }

    #[test]
    fn a_session_pin_wins_over_the_default_profile() {
        let mut case = Case::in_dir("/tmp/checkout");
        case.config = rules_with_default("work");
        case.session = Some(pinned_session("private"));
        assert_eq!(case.answer(), ("private".to_string(), Source::SessionPin));
    }

    #[test]
    fn a_directory_pin_wins_over_the_default_profile() {
        let mut case = Case::in_dir("/tmp/checkout");
        case.config = rules_with_default("work");
        case.pins = pins(&[("/tmp/checkout", "private")]);
        let expected = Source::DirPin("/tmp/checkout".to_string());
        assert_eq!(case.answer(), ("private".to_string(), expected));
    }

    #[test]
    fn the_rules_alone_answer_like_the_whole_decision_where_a_rule_matches() {
        let case = Case::in_dir("/home/example-user/work/repo").remotes(&[PRIVATE_REMOTE]);
        assert_eq!(case.by_rule(), case.resolve());
        assert_eq!(case.answer(), ("work".to_string(), by_path("~/work/*")));
    }

    #[test]
    fn the_rules_alone_do_not_fall_back_to_the_default_profile() {
        let mut case = Case::in_dir("/tmp/checkout");
        case.config = rules_with_default("private");
        assert_eq!(case.by_rule(), None);
    }

    #[test]
    fn the_rules_alone_read_a_working_directory_that_is_not_normalized() {
        let case = Case::in_dir("/home/example-user/./work/repo/");
        let source = case.by_rule().map(|resolved| resolved.source);
        assert_eq!(source, Some(by_path("~/work/*")));
    }

    #[test]
    fn a_remote_rule_is_tried_before_a_path_rule_of_the_same_profile() {
        let case = Case::in_dir("/home/example-user/work/repo").remotes(&[WORK_REMOTE]);
        let expected = by_remote("git.example.com/*", WORK_REMOTE);
        assert_eq!(case.answer(), ("work".to_string(), expected));
    }

    #[test]
    fn an_earlier_profiles_path_rule_wins_over_a_later_profiles_remote_rule() {
        let case = Case::in_dir("/home/example-user/work/repo").remotes(&[PRIVATE_REMOTE]);
        assert_eq!(case.answer(), ("work".to_string(), by_path("~/work/*")));
    }

    #[test]
    fn the_first_profile_in_the_file_wins_when_a_later_one_matches_too() {
        // The remotes are given with the later profile's first, so that the
        // order of the profiles decides and not the order of the remotes.
        let case = Case::in_dir("/tmp/checkout").remotes(&[PRIVATE_REMOTE, WORK_REMOTE]);
        let expected = by_remote("git.example.com/*", WORK_REMOTE);
        assert_eq!(case.answer(), ("work".to_string(), expected));
    }

    #[test]
    fn a_later_profile_answers_when_no_earlier_one_matches() {
        let case = Case::in_dir("/tmp/checkout").remotes(&[PRIVATE_REMOTE]);
        let expected = by_remote("code.example.com/example-user/*", PRIVATE_REMOTE);
        assert_eq!(case.answer(), ("private".to_string(), expected));
    }

    #[test]
    fn a_matching_rule_wins_over_the_default_profile() {
        let mut case = Case::in_dir("/home/example-user/work/repo");
        case.config = rules_with_default("private");
        assert_eq!(case.answer(), ("work".to_string(), by_path("~/work/*")));
    }

    #[test]
    fn the_default_profile_answers_when_nothing_else_does() {
        let mut case = Case::in_dir("/tmp/checkout");
        case.config = rules_with_default("private");
        assert_eq!(case.answer(), ("private".to_string(), Source::Default));
    }

    #[test]
    fn no_match_and_no_default_is_no_answer() {
        let case = Case::in_dir("/tmp/checkout").remotes(&["git.example.net/team/repo"]);
        assert_eq!(case.resolve(), None);
    }

    #[test]
    fn a_default_that_names_no_profile_is_no_answer() {
        // `parse` refuses such a file, but the fields are public.
        let mut case = Case::in_dir("/tmp/checkout");
        case.config.settings.default_profile = Some("hobby".to_string());
        assert_eq!(case.resolve(), None);
    }

    #[test]
    fn a_session_without_a_pin_leaves_the_answer_to_the_next_source() {
        let mut case = Case::in_dir("/tmp/checkout");
        case.session = Some(Session::default());
        case.pins = pins(&[("/tmp/checkout", "private")]);
        let expected = Source::DirPin("/tmp/checkout".to_string());
        assert_eq!(case.answer(), ("private".to_string(), expected));
    }

    #[test]
    fn a_session_pin_on_a_removed_profile_is_skipped() {
        let mut case = Case::in_dir("/tmp/checkout");
        case.session = Some(pinned_session("hobby"));
        case.pins = pins(&[("/tmp/checkout", "private")]);
        let expected = Source::DirPin("/tmp/checkout".to_string());
        assert_eq!(case.answer(), ("private".to_string(), expected));
    }

    #[test]
    fn a_directory_pin_on_a_removed_profile_is_skipped() {
        let mut case = Case::in_dir("/tmp/checkout");
        case.config = rules_with_default("work");
        case.pins = pins(&[("/tmp/checkout", "hobby")]);
        assert_eq!(case.answer(), ("work".to_string(), Source::Default));
    }

    #[test]
    fn a_directory_pin_covers_the_directories_below_it() {
        let mut case = Case::in_dir("/srv/example/repo/src/deep");
        case.pins = pins(&[("/srv/example/repo", "private")]);
        let expected = Source::DirPin("/srv/example/repo".to_string());
        assert_eq!(case.answer(), ("private".to_string(), expected));
    }

    #[test]
    fn the_nearest_pinned_ancestor_wins_over_a_farther_one() {
        let mut case = Case::in_dir("/srv/example/repo/src");
        case.pins = pins(&[("/srv/example", "work"), ("/srv/example/repo", "private")]);
        let expected = Source::DirPin("/srv/example/repo".to_string());
        assert_eq!(case.answer(), ("private".to_string(), expected));
    }

    #[test]
    fn a_farther_pin_answers_when_the_nearer_one_names_a_removed_profile() {
        let mut case = Case::in_dir("/srv/example/repo");
        case.pins = pins(&[("/srv/example", "private"), ("/srv/example/repo", "hobby")]);
        let expected = Source::DirPin("/srv/example".to_string());
        assert_eq!(case.answer(), ("private".to_string(), expected));
    }

    #[test]
    fn a_directory_pin_does_not_cover_a_sibling_whose_name_starts_the_same() {
        let mut case = Case::in_dir("/tmp/checkout-two");
        case.pins = pins(&[("/tmp/checkout", "private")]);
        assert_eq!(case.resolve(), None);
    }

    #[test]
    fn a_directory_pin_is_found_for_a_working_directory_that_is_not_normalized() {
        let mut case = Case::in_dir("/tmp/./checkout/");
        case.pins = pins(&[("/tmp/checkout", "private")]);
        let expected = Source::DirPin("/tmp/checkout".to_string());
        assert_eq!(case.answer(), ("private".to_string(), expected));
    }

    #[test]
    fn a_directory_pin_ignores_case_on_windows_only() {
        let config = rules();
        let pins = pins(&[("C:/Users/example-user/repo", "private")]);
        let cwd = "c:/users/example-user/repo";
        let on_windows = dir_pin(&config, &pins, cwd, true).map(|resolved| resolved.source);
        let expected = Source::DirPin("C:/Users/example-user/repo".to_string());
        assert_eq!(on_windows, Some(expected));
        assert_eq!(dir_pin(&config, &pins, cwd, false), None);
    }

    #[test]
    fn a_remote_rule_ignores_case() {
        let case = Case::in_dir("/tmp/checkout").remotes(&["GIT.Example.com/Team/Repo"]);
        let expected = by_remote("git.example.com/*", "GIT.Example.com/Team/Repo");
        assert_eq!(case.answer(), ("work".to_string(), expected));
    }

    #[test]
    fn a_remote_rule_must_match_the_whole_remote() {
        let case = Case::in_dir("/tmp/checkout").remotes(&["mirror.git.example.com/team/repo"]);
        assert_eq!(case.resolve(), None);
    }

    #[test]
    fn a_remote_rule_reports_the_remote_it_matched_among_several() {
        let other = "git.example.net/team/repo";
        let case = Case::in_dir("/tmp/checkout").remotes(&[other, WORK_REMOTE]);
        let expected = by_remote("git.example.com/*", WORK_REMOTE);
        assert_eq!(case.answer(), ("work".to_string(), expected));
    }

    #[test]
    fn a_path_rule_matches_the_directory_itself() {
        let mut case = Case::in_dir("/home/example-user/work");
        case.config = one_path_rule("~/work");
        assert_eq!(case.answer(), ("work".to_string(), by_path("~/work")));
    }

    #[test]
    fn a_path_rule_matches_when_a_directory_above_matches() {
        let mut case = Case::in_dir("/home/example-user/work/repo/src");
        case.config = one_path_rule("~/work");
        assert_eq!(case.answer(), ("work".to_string(), by_path("~/work")));
    }

    #[test]
    fn a_path_rule_does_not_match_a_sibling_whose_name_starts_the_same() {
        let case = Case::in_dir("/home/example-user/workshop");
        assert_eq!(case.resolve(), None);
    }

    #[test]
    fn a_path_rule_without_a_wildcard_does_not_match_a_longer_sibling_either() {
        let mut case = Case::in_dir("/home/example-user/workshop/repo");
        case.config = one_path_rule("~/work");
        assert_eq!(case.resolve(), None);
    }

    #[test]
    fn a_path_rule_for_what_is_below_a_directory_leaves_the_directory_out() {
        let case = Case::in_dir("/home/example-user/work");
        assert_eq!(case.resolve(), None);
    }

    #[test]
    fn a_tilde_in_a_path_rule_is_the_home_directory_and_no_other() {
        let inside = Case::in_dir("/home/example-user/src/notes");
        let elsewhere = Case::in_dir("/home/example-other/src/notes");
        assert_eq!(inside.answer(), ("private".to_string(), by_path("~/src/*")));
        assert_eq!(elsewhere.resolve(), None);
    }

    #[test]
    fn a_path_rule_may_be_an_absolute_path() {
        let mut case = Case::in_dir("/srv/example/repo");
        case.config = one_path_rule("/srv/example/*");
        assert_eq!(
            case.answer(),
            ("work".to_string(), by_path("/srv/example/*"))
        );
    }

    #[test]
    fn a_path_rule_is_compared_in_normalized_form() {
        let mut case = Case::in_dir("/srv/example/repo/");
        case.config = one_path_rule("/srv/./example/repo/");
        let expected = by_path("/srv/./example/repo/");
        assert_eq!(case.answer(), ("work".to_string(), expected));
    }

    #[test]
    fn a_path_rule_ignores_case_on_windows_only() {
        let home = Path::new("C:/Users/example-user");
        let cwd = "c:/users/example-user/work/repo";
        let as_written = &Path::to_path_buf;
        let rule = |windows| path_rule("~/Work/*", home, windows, as_written, &case_counts);
        assert!(path_matches(&rule(true), cwd, true));
        assert!(!path_matches(&rule(false), cwd, false));
    }

    #[test]
    fn the_wildcard_part_of_a_path_rule_ignores_case_on_a_volume_that_does() {
        let rule = rule_in_another_case(&case_ignored);
        assert!(path_matches(&rule, "/home/example-user/src/upper", false));
    }

    #[test]
    fn the_wildcard_part_of_a_path_rule_tells_case_apart_on_a_volume_that_does() {
        let rule = rule_in_another_case(&case_counts);
        assert!(!path_matches(&rule, "/home/example-user/src/upper", false));
        assert!(path_matches(&rule, "/home/example-user/src/Upper", false));
    }

    #[test]
    fn a_rule_on_a_volume_that_ignores_case_still_matches_whole_directories_only() {
        let rule = rule_in_another_case(&case_ignored);
        assert!(!path_matches(&rule, "/home/example-user/src", false));
        assert!(!path_matches(&rule, "/home/example-user/srcs/upper", false));
    }

    #[test]
    fn the_volume_is_asked_once_about_the_literal_part_as_it_resolved() {
        let asked = std::cell::RefCell::new(Vec::new());
        let ask = |dir: &Path| {
            asked.borrow_mut().push(dir.to_path_buf());
            false
        };
        rule_in_another_case(&ask);
        assert_eq!(*asked.borrow(), [PathBuf::from("/home/example-user/src/")]);
    }

    #[test]
    fn a_rule_with_a_relative_literal_part_asks_no_volume_and_tells_case_apart() {
        let never = |_: &Path| panic!("a relative path lies on no volume");
        let rule = path_rule("work/*", Path::new(HOME), false, &Path::to_path_buf, &never);
        assert!(!rule.ignore_case);
    }

    #[test]
    fn a_path_rule_written_with_backslashes_matches_a_windows_directory() {
        let home = Path::new("C:\\Users\\example-user");
        let cwd = normalize_on(Path::new("C:\\Users\\example-user\\work\\repo"), true);
        let rule = path_rule("~\\work\\*", home, true, &Path::to_path_buf, &case_counts);
        assert!(path_matches(&rule, &cwd, true));
    }

    #[test]
    fn off_windows_a_backslash_in_a_directory_name_does_not_reach_below_a_rule() {
        let rule = path_rule(
            "~/work/*",
            Path::new(HOME),
            false,
            &Path::to_path_buf,
            &case_counts,
        );
        let cwd = normalize_on(Path::new("/home/example-user/work\\evil"), false);
        assert!(!path_matches(&rule, &cwd, false));
        let below = normalize_on(Path::new("/home/example-user/work/repo"), false);
        assert!(path_matches(&rule, &below, false));
    }

    /// A resolver for a machine on which `/home` is a link to `/var/home`.
    /// It works on the text, so that the answer is a Unix path on every
    /// system the test runs on.
    fn home_is_linked(path: &Path) -> PathBuf {
        let text = path.to_string_lossy();
        let below = text.strip_prefix("/home");
        match below.filter(|below| below.is_empty() || below.starts_with('/')) {
            Some(below) => PathBuf::from(format!("/var/home{below}")),
            None => path.to_path_buf(),
        }
    }

    #[test]
    fn the_literal_part_of_a_path_rule_is_matched_as_it_resolves() {
        let rule = one_rule("~/work/*", false, &home_is_linked);
        assert_eq!(rule.matched, "/var/home/example-user/work/*");
    }

    #[test]
    fn a_path_rule_keeps_the_text_it_was_written_as() {
        let rule = one_rule("~/work/*", false, &home_is_linked);
        assert_eq!(
            (rule.pattern.as_str(), rule.written.as_str()),
            ("~/work/*", "/home/example-user/work/*")
        );
    }

    #[test]
    fn a_rule_whose_literal_part_resolves_elsewhere_matches_the_resolved_directory() {
        let config = one_path_rule("/home/example-user/work/*");
        let paths = PathRules::new(
            &config,
            Path::new(HOME),
            false,
            &home_is_linked,
            &case_counts,
        );
        let cwd = Path::new("/var/home/example-user/work/repo");
        let found = by_rule(&config, cwd, &[], &paths).map(|resolved| resolved.source);
        assert_eq!(found, Some(by_path("/home/example-user/work/*")));
    }

    #[test]
    fn only_the_components_before_the_first_wildcard_are_resolved() {
        // Only this directory is passed on, and it comes back under
        // another name; a wildcard in what is asked would not match it.
        let resolve = |path: &Path| match path.to_str() {
            Some("/home/example-user/") => PathBuf::from("/var/home/example-user"),
            _ => path.to_path_buf(),
        };
        let rule = one_rule("~/wo*/repo/?", false, &resolve);
        assert_eq!(rule.matched, "/var/home/example-user/wo*/repo/?");
    }

    #[test]
    fn a_path_rule_without_a_wildcard_is_resolved_whole() {
        let rule = one_rule("~/work", false, &home_is_linked);
        assert_eq!(rule.matched, "/var/home/example-user/work");
    }

    #[test]
    fn a_path_rule_that_starts_with_a_wildcard_is_not_resolved() {
        let never = |_: &Path| PathBuf::from("/resolved");
        assert_eq!(one_rule("*/work", false, &never).matched, "*/work");
    }

    #[test]
    fn a_path_rule_with_a_relative_literal_part_is_not_resolved() {
        let never = |_: &Path| PathBuf::from("/resolved");
        assert_eq!(one_rule("work/*", false, &never).matched, "work/*");
    }

    #[test]
    fn a_path_rule_right_below_the_root_keeps_one_slash() {
        assert_eq!(one_rule("/*", false, &Path::to_path_buf).matched, "/*");
    }

    #[test]
    fn a_drive_path_is_a_literal_part_on_windows_only() {
        let resolve = |_: &Path| PathBuf::from("D:/Volumes/work");
        let pattern = "C:/work/*";
        assert_eq!(
            one_rule(pattern, true, &resolve).matched,
            "D:/Volumes/work/*"
        );
        assert_eq!(one_rule(pattern, false, &resolve).matched, pattern);
    }

    #[test]
    fn a_rule_is_rerouted_when_its_literal_part_resolves_to_another_path() {
        assert!(one_rule("~/work/*", false, &home_is_linked).is_rerouted(false));
        assert!(!one_rule("/srv/work/*", false, &home_is_linked).is_rerouted(false));
    }

    #[test]
    fn another_letter_case_is_another_path_off_windows_only() {
        let upper = |path: &Path| PathBuf::from(path.to_string_lossy().to_uppercase());
        let rule = |windows| one_rule("C:/work/*", windows, &upper);
        assert!(!rule(true).is_rerouted(true));
        let rule = one_rule("/srv/work/*", false, &upper);
        assert!(rule.is_rerouted(false));
    }

    #[test]
    fn the_rerouted_rules_are_listed_with_the_name_of_their_profile() {
        let config = rules();
        let paths = PathRules::new(
            &config,
            Path::new(HOME),
            false,
            &home_is_linked,
            &case_counts,
        );
        let listed: Vec<(&str, &str)> = paths
            .rerouted(&config, false)
            .into_iter()
            .map(|(profile, rule)| (profile, rule.pattern.as_str()))
            .collect();
        assert_eq!(listed, [("work", "~/work/*"), ("private", "~/src/*")]);
    }

    #[test]
    fn the_ancestors_of_a_directory_run_from_itself_up_to_the_root() {
        let all: Vec<&str> = ancestors("/home/example-user/work").collect();
        let expected = [
            "/home/example-user/work",
            "/home/example-user",
            "/home",
            "/",
        ];
        assert_eq!(all, expected);
    }

    #[test]
    fn the_root_has_no_ancestor_but_itself() {
        let all: Vec<&str> = ancestors("/").collect();
        assert_eq!(all, ["/"]);
    }

    #[test]
    fn the_ancestors_of_a_windows_directory_end_at_the_drive() {
        let dir = normalize_on(Path::new("C:\\Users\\example-user"), true);
        let all: Vec<&str> = ancestors(&dir).collect();
        assert_eq!(all, ["C:/Users/example-user", "C:/Users", "C:"]);
    }

    #[test]
    fn every_reason_reads_as_a_short_clause() {
        let because = |source: Source| {
            let resolved = Resolved {
                profile: "work".to_string(),
                source,
            };
            resolved.because()
        };
        let clauses = [
            because(Source::SessionPin),
            because(Source::DirPin("/home/example-user/work".to_string())),
            because(by_remote("git.example.com/*", WORK_REMOTE)),
            because(by_path("~/work/*")),
            because(Source::Default),
        ];
        let expected = [
            "pinned to this session",
            "pinned to /home/example-user/work",
            "remote git.example.com/team/repo matches git.example.com/*",
            "directory matches ~/work/*",
            "the default profile",
        ];
        assert_eq!(clauses, expected);
    }
}
