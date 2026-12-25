//! What `install` would do, for a person to read before anything is written.

use crate::clients::FilePlan;

use super::diff::{Edit, Mark, edits, lines, render};
use super::mask::masked;

/// What is printed for a line whose masked form is missing; see
/// [`shown_edits`].
pub(super) const HIDDEN_LINE: &str = "…\n";

/// What `apply` would do, for the user to read: the path, the purpose, and a
/// line diff between the content the plan was made from and the planned one.
/// The first line says `(new file)` when there was none, `(removed)` when the
/// file goes, and `(unchanged)`, with no diff after it, when nothing would
/// happen. The text always ends with a newline.
///
/// Nothing is read here: the plan carries what the file held, and `apply`
/// refuses when that is no longer true.
///
/// Of a file that stays, only the lines that change and three lines around
/// each change are shown; see [`diff`](super::diff::diff). A settings file holds more than
/// hooks, and what stands at its head or its tail is nobody's business.
///
/// A value that may be a secret is not shown even where it stands next to a
/// change or on a changed line: every line is printed as `masked` has it.
/// A preview ends up in a terminal's scrollback and in the transcript of an
/// assistant that ran `install`. Only the printed text is changed; the plan,
/// and so the file, keep every value.
pub fn preview(plan: &FilePlan) -> String {
    preview_with(plan, masked, masked)
}

/// [`preview`] of a file that is not a client's settings file, whose secrets
/// stand elsewhere: `old_shown` gives the text to print for what the file
/// holds now and `new_shown` the one for what it is to hold. Each has to keep
/// every line break, so that its text has the lines of the original, one for
/// one; a line that is missing all the same is printed as `…` and never as
/// the file has it.
pub(crate) fn preview_with(plan: &FilePlan, old_shown: Shown, new_shown: Shown) -> String {
    let (path, what) = (plan.path.display(), &plan.what);
    let new = plan.content.as_str();
    let shown_diff = |old: &str, new: &str| masked_diff(old, new, (old_shown, new_shown));
    match plan.before.as_deref() {
        Some(old) if is_removal(plan) => {
            format!("{path}: {what} (removed)\n{}", shown_diff(old, ""))
        }
        Some(old) if old != new => format!("{path}: {what}\n{}", shown_diff(old, new)),
        None if !is_removal(plan) => {
            format!("{path}: {what} (new file)\n{}", shown_diff("", new))
        }
        // The content is already in place, or there is nothing to remove.
        _ => format!("{path}: {what} (unchanged)\n"),
    }
}

/// How a text is printed in a preview: the text with what may be a secret
/// taken out and every line break kept.
pub(crate) type Shown = fn(&str) -> String;

/// Whether a plan asks for its file to be deleted. An adapter says so with
/// empty content and no backup: only a file that is ours alone goes without a
/// backup, and such a file is never meant to stay behind empty.
pub(super) fn is_removal(plan: &FilePlan) -> bool {
    plan.content.is_empty() && !plan.backup
}

/// The [`diff`](super::diff::diff) of two texts with every line printed as its text's
/// [`Shown`] has it. The texts are compared as they are, so a line is kept,
/// removed or added by what it really holds, and only then is each line
/// replaced by its masked form. Compared the other way round, two lines that
/// differ in a hidden value alone would show as unchanged.
fn masked_diff(old: &str, new: &str, (old_shown, new_shown): (Shown, Shown)) -> String {
    let (old_shown, new_shown) = (old_shown(old), new_shown(new));
    let edits = edits(&lines(old), &lines(new));
    render(&shown_edits(&edits, &lines(&old_shown), &lines(&new_shown)))
}

/// The edits of a diff with each line replaced by the line that stands at
/// its place in the masked texts: a removed line is the next one of `old`,
/// an added line the next one of `new`, and a kept line is the next one of
/// both. [`masked`] keeps every line break, so the masked texts have a line
/// for every edit; should one be missing all the same, [`HIDDEN_LINE`]
/// stands in for it and never the line as the file has it.
pub(super) fn shown_edits<'a>(edits: &[Edit], old: &[&'a str], new: &[&'a str]) -> Vec<Edit<'a>> {
    let (mut old, mut new) = (old.iter().copied(), new.iter().copied());
    let shown = |(mark, line): &Edit| {
        let masked = match mark {
            Mark::Keep => kept_line(line, old.next(), new.next()),
            Mark::Remove => old.next(),
            Mark::Add => new.next(),
        };
        (*mark, masked.unwrap_or(HIDDEN_LINE))
    };
    edits.iter().map(shown).collect()
}

/// The masked form of a line both texts hold. The same line can stand inside
/// an `env` object in one text and outside it in the other; the form that
/// hides something is then the one to print. When both forms hide something
/// and they differ, each may hide a value the other shows, so the line is not
/// shown at all. `None` when either form is missing or the line is not shown.
fn kept_line<'a>(line: &str, old: Option<&'a str>, new: Option<&'a str>) -> Option<&'a str> {
    let (old, new) = (old?, new?);
    if old == line {
        Some(new)
    } else if new == line || old == new {
        Some(old)
    } else {
        None
    }
}
