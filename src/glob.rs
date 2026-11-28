//! Wildcard matching for profile rules.
//!
//! Two wildcards and nothing else: `*` is any run of characters, a slash
//! included, and `?` is exactly one character. A rule such as
//! `git.example.com/team/*` therefore covers every repository below `team`.

/// Whether `text` matches `pattern` in full. With `ignore_case` the comparison
/// folds ASCII case, which is what host names and Windows paths need.
///
/// Runs in time proportional to `pattern.len() * text.len()` at worst and never
/// recurses, so a rule with many stars cannot stall a hook.
pub fn matches(pattern: &str, text: &str, ignore_case: bool) -> bool {
    let pattern = fold(pattern, ignore_case);
    let text = fold(text, ignore_case);
    let (mut p, mut t) = (0, 0);
    // Where to pick up again after the last star, once a later character fails.
    let mut star: Option<(usize, usize)> = None;
    while let Some(&actual) = text.get(t) {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(&wanted) if wanted == '?' || wanted == actual => {
                p += 1;
                t += 1;
            }
            _ => match star {
                // Let the star take one more character and try again from there.
                Some((star_p, star_t)) => {
                    star = Some((star_p, star_t + 1));
                    p = star_p + 1;
                    t = star_t + 1;
                }
                None => return false,
            },
        }
    }
    // The text is used up; only stars may be left in the pattern.
    pattern.iter().skip(p).all(|&c| c == '*')
}

/// The characters of `text`, in lower case if case does not matter.
fn fold(text: &str, ignore_case: bool) -> Vec<char> {
    text.chars()
        .map(|c| {
            if ignore_case {
                c.to_ascii_lowercase()
            } else {
                c
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
