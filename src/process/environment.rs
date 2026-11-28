//! Which variables of this process's environment a plan takes away.

use std::borrow::Cow;

use crate::clients::ExecPlan;

/// Whether an entry of an `env_remove`, `env_keep`, `env_clear` or `env_pass`
/// list covers a variable: an entry is a name, or a prefix ending in `*`.
/// Names compare without regard to case on Windows only. An entry that is
/// only `*`, and an empty one, cover nothing.
pub fn covers(entry: &str, variable: &str) -> bool {
    covers_on(entry, variable, cfg!(windows))
}

/// The rule behind [`covers`], with the platform passed in so that a test on
/// any system can check both.
pub(super) fn covers_on(entry: &str, variable: &str, windows: bool) -> bool {
    let (entry, variable) = (folded(entry, windows), folded(variable, windows));
    match entry.strip_suffix('*') {
        // The configuration refuses a lone `*`. Should one get here anyway,
        // it must not mean "every variable there is".
        Some("") => false,
        Some(prefix) => variable.starts_with(prefix),
        None => !entry.is_empty() && entry == variable,
    }
}

/// `name` in the spelling names are compared in: upper case on Windows, where
/// `Path` and `PATH` are one variable, and untouched everywhere else.
fn folded(name: &str, windows: bool) -> Cow<'_, str> {
    if windows {
        Cow::Owned(name.to_uppercase())
    } else {
        Cow::Borrowed(name)
    }
}

/// The names of the variables in this process's environment that a plan
/// takes away, sorted: those its `env_remove` covers, without those its
/// `env_keep` covers. A plan can only say `AWS_*`; which variables that means
/// is known here, where the real environment can be listed, and so this is
/// also the one place where keeping `AWS_PROFILE` can spare that variable
/// from the prefix. A variable whose name is not Unicode is skipped: no entry
/// could name it.
pub fn removed_variables(plan: &ExecPlan) -> Vec<String> {
    let names = std::env::vars_os().filter_map(|(name, _)| name.into_string().ok());
    removed_names(names, &plan.env_remove, &plan.env_keep, cfg!(windows))
}

/// Those of `names` that one of `remove` covers and none of `keep` does,
/// sorted and each once. Keeping wins wherever both apply, whether the two
/// entries are names or prefixes. Kept apart from the look at the real
/// environment so that a test can state the rule without changing its own
/// environment.
pub(super) fn removed_names(
    names: impl Iterator<Item = String>,
    remove: &[String],
    keep: &[String],
    windows: bool,
) -> Vec<String> {
    let covered = |entries: &[String], name: &str| {
        entries.iter().any(|entry| covers_on(entry, name, windows))
    };
    let mut removed: Vec<String> = names
        .filter(|name| covered(remove, name) && !covered(keep, name))
        .collect();
    removed.sort();
    removed.dedup();
    removed
}
