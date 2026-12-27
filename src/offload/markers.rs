//! Collecting the words an offloaded task must not hold from the
//! repositories of a profile, and writing them into the `[offload]` table.
//!
//! What is collected is never printed: the command says how many of each it
//! found and where it wrote them. The names stay in the configuration file
//! on this machine.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::config::{Config, MAX_MARKERS, Offload, valid_marker, valid_prefix};

/// Path components of a remote that name no project: hosting conventions.
const GENERIC_PARTS: [&str; 12] = [
    "scm", "git", "projects", "repos", "repo", "users", "user", "org", "orgs", "group", "groups",
    "_git",
];

/// Public code forges. A remote on one of them names no work host: a work
/// repository mirrored there would otherwise put the forge into `hosts`, and
/// the scan would then refuse every task that names it. The `url` rule
/// catches their addresses anyway.
pub(crate) const PUBLIC_FORGES: [&str; 10] = [
    "github.com",
    "github.io",
    "githubusercontent.com",
    "gitlab.com",
    "gitlab.io",
    "bitbucket.org",
    "codeberg.org",
    "sr.ht",
    "gitea.com",
    "sourceforge.net",
];

/// Whether `host`, in lower case, is a public forge or one of its hosts.
pub(crate) fn public_forge(host: &str) -> bool {
    let host = host.to_lowercase();
    PUBLIC_FORGES.iter().any(|forge| {
        host == *forge
            || host
                .strip_suffix(forge)
                .is_some_and(|rest| rest.ends_with('.'))
    })
}

/// First labels of a forge host that name the forge's own service, not a
/// tenant.
const FORGE_SERVICES: [&str; 8] = [
    "www", "api", "raw", "gist", "pages", "ssh", "git", "codeload",
];

/// The tenant a host below a public forge names, such as the first label
/// of a `github.io` page: a name of its own, kept as a marker.
fn forge_tenant(host: &str) -> Option<&str> {
    let first = host.split('.').next()?;
    let tenant = host != first
        && PUBLIC_FORGES.iter().all(|forge| host != *forge)
        && !FORGE_SERVICES.contains(&first);
    tenant.then_some(first)
}

/// Words that stand before a dash and a number in branch names without
/// being a ticket prefix.
const NOT_PREFIXES: [&str; 16] = [
    "FEATURE",
    "FEAT",
    "BUGFIX",
    "FIX",
    "HOTFIX",
    "RELEASE",
    "CHORE",
    "RENOVATE",
    "DEPENDABOT",
    "PR",
    "MR",
    "ISSUE",
    "TEST",
    "UPDATE",
    "BUMP",
    "DOCS",
];

/// The least number of branches a prefix must head before it counts.
const MIN_PREFIX_BRANCHES: usize = 2;

/// What was collected.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Collected {
    /// Host names and their domains.
    pub(crate) hosts: BTreeSet<String>,
    /// Ticket prefixes from branch names.
    pub(crate) prefixes: BTreeSet<String>,
    /// Project and repository names.
    pub(crate) names: BTreeSet<String>,
}

/// Add what one repository's `remotes` and branch names say.
pub(crate) fn add_repository(collected: &mut Collected, remotes: &[String], branches: &[String]) {
    for remote in remotes {
        let mut parts = remote.split('/');
        let host = parts.next().unwrap_or_default().to_lowercase();
        if public_forge(&host) {
            if let Some(tenant) = forge_tenant(&host).filter(|tenant| valid_marker(tenant)) {
                collected.names.insert(tenant.to_string());
            }
        } else if host.contains('.') {
            collected.hosts.insert(host.clone());
            let labels: Vec<&str> = host.split('.').collect();
            if let [.., second, top] = labels.as_slice() {
                collected.hosts.insert(format!("{second}.{top}"));
            }
        }
        for part in parts {
            let part = part.trim_end_matches(".git").trim_start_matches('~');
            let lower = part.to_lowercase();
            let generic = GENERIC_PARTS.contains(&lower.as_str());
            let numeric = part.chars().all(|c| c.is_ascii_digit());
            if part.chars().count() >= 3 && !generic && !numeric && valid_marker(part) {
                collected.names.insert(part.to_string());
            }
        }
    }
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for branch in branches {
        for prefix in ticket_prefixes(branch) {
            *counts.entry(prefix).or_default() += 1;
        }
    }
    collected.prefixes.extend(
        counts
            .into_iter()
            .filter(|(_, count)| *count >= MIN_PREFIX_BRANCHES)
            .map(|(prefix, _)| prefix),
    );
}

/// The ticket prefixes in a branch name: two to ten letters and digits,
/// starting with a letter, then a dash and a digit, upper-cased.
pub(crate) fn ticket_prefixes(branch: &str) -> Vec<String> {
    let mut found = Vec::new();
    for word in branch.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        let pieces: Vec<&str> = word.split('-').collect();
        for pair in pieces.windows(2) {
            let [prefix, number] = pair else { continue };
            let upper = prefix.to_ascii_uppercase();
            let starts_number = number.chars().next().is_some_and(|c| c.is_ascii_digit());
            if (2..=10).contains(&prefix.len())
                && valid_prefix(prefix)
                && starts_number
                && !NOT_PREFIXES.contains(&upper.as_str())
            {
                found.push(upper);
            }
        }
    }
    found
}

/// The branch names of the repository whose working tree starts at `root`:
/// local and remote-tracking refs, loose and packed. Nothing else of the
/// repository is read.
pub(crate) fn branches(root: &Path) -> Vec<String> {
    let git = root.join(".git");
    let mut names = Vec::new();
    for refs in ["refs/heads", "refs/remotes"] {
        walk_refs(&git.join(refs), "", 0, &mut names);
    }
    if let Ok(packed) = fs::read_to_string(git.join("packed-refs")) {
        names.extend(packed.lines().filter_map(|line| {
            let name = line.split_whitespace().nth(1)?;
            name.strip_prefix("refs/heads/")
                .or_else(|| name.strip_prefix("refs/remotes/"))
                .map(str::to_string)
        }));
    }
    names
}

/// The ref files below `dir`, at most five levels deep, links not followed.
fn walk_refs(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let shown = format!("{prefix}{name}");
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() && depth < 5 {
            walk_refs(&entry.path(), &format!("{shown}/"), depth + 1, out);
        } else if kind.is_file() {
            out.push(shown);
        }
    }
}

/// The configuration text with the collected words in its `[offload]`
/// table: `collected_markers` replaced, `hosts` and `ticket_prefixes` joined
/// with what they held. A file without the table gets one, switched off.
/// `None` when the text would not parse afterwards, or when one of the three
/// keys is written over several lines, which this does not edit.
pub(crate) fn apply(text: &str, config: &Config, collected: &Collected) -> Option<String> {
    let current = config.offload.clone().unwrap_or_default();
    let hosts = joined(&current.hosts, &collected.hosts);
    let prefixes = joined(&current.ticket_prefixes, &collected.prefixes);
    let room = MAX_MARKERS.saturating_sub(hosts.len() + prefixes.len() + current.markers.len());
    let names: Vec<String> = collected.names.iter().take(room).cloned().collect();
    let lines = [
        format!("hosts = {}", array(&hosts)),
        format!("ticket_prefixes = {}", array(&prefixes)),
        format!("collected_markers = {}", array(&names)),
    ];
    let edited = with_lines(text, &lines)?;
    Config::parse(&edited).ok().map(|_| edited)
}

/// The entries of `old`, then those of `new` that are not among them.
fn joined(old: &[String], new: &BTreeSet<String>) -> Vec<String> {
    let mut all = old.to_vec();
    all.extend(new.iter().filter(|entry| !old.contains(entry)).cloned());
    all
}

/// A TOML array of strings on one line.
fn array(entries: &[String]) -> String {
    let quoted: Vec<String> = entries
        .iter()
        .map(|entry| serde_json::to_string(entry).unwrap_or_default())
        .collect();
    format!("[{}]", quoted.join(", "))
}

/// The keys [`apply`] writes.
const KEYS: [&str; 3] = ["hosts", "ticket_prefixes", "collected_markers"];

/// Put `lines` right below the `[offload]` header of `text`, after taking
/// out the lines of the same keys from that table.
fn with_lines(text: &str, lines: &[String]) -> Option<String> {
    let all: Vec<&str> = text.lines().collect();
    let Some(header) = all.iter().position(|line| line.trim() == "[offload]") else {
        let mut out = text.trim_end().to_string();
        out.push_str("\n\n[offload]\nenabled = false\n");
        for line in lines {
            out.push_str(line);
            out.push('\n');
        }
        return Some(out);
    };
    let end = all
        .iter()
        .skip(header + 1)
        .position(|line| line.trim_start().starts_with('['))
        .map_or(all.len(), |offset| header + 1 + offset);
    let mut out: Vec<String> = Vec::with_capacity(all.len() + lines.len());
    out.extend(all.iter().take(header + 1).map(|line| (*line).to_string()));
    out.extend(lines.iter().cloned());
    for line in all.iter().take(end).skip(header + 1) {
        let key = line.split('=').next().unwrap_or_default().trim();
        if KEYS.contains(&key) {
            // A value over several lines is not taken apart here.
            if !line.contains(']') {
                return None;
            }
            continue;
        }
        out.push((*line).to_string());
    }
    out.extend(all.iter().skip(end).map(|line| (*line).to_string()));
    let mut joined = out.join("\n");
    joined.push('\n');
    Some(joined)
}

/// The counts the command prints, and nothing else of what was found.
pub(crate) fn summary(repos: usize, collected: &Collected, offload: &Offload) -> String {
    format!(
        "{repos} repositories matched; found {} host names, {} ticket prefixes and {} names \
         (offload.markers keeps {} of your own)",
        collected.hosts.len(),
        collected.prefixes.len(),
        collected.names.len(),
        offload.markers.len()
    )
}
