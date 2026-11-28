//! A line diff of two texts, for the preview.

/// The most line pairs [`diff`] compares one by one. Above it the comparison
/// table would take too much memory and time for a preview.
pub(super) const MAX_DIFF_CELLS: usize = 4_000_000;

/// The unchanged lines a diff shows on each side of a change.
const CONTEXT: usize = 3;

/// What a diff does with one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    /// The line is in both texts.
    Keep,
    /// The line is in the old text only.
    Remove,
    /// The line is in the new text only.
    Add,
}

/// One line of a diff: what happens to it, and the line with its line ending.
pub(super) type Edit<'a> = (Mark, &'a str);

/// A line diff in the unified style without hunk headers: unchanged lines
/// start with two spaces, removed ones with `- `, added ones with `+ `.
///
/// Of the unchanged lines only the three before and the three after a change
/// are shown, and a `  ...` line stands wherever others were left out. The
/// head and the tail of a text are context of nothing, so they never show
/// unless a change is that near: these are settings files, and they hold
/// values that are nobody's business. Texts that do not differ show as the
/// one `  ...` line.
pub fn diff(old: &str, new: &str) -> String {
    render(&edits(&lines(old), &lines(new)))
}

/// The lines of a text, each with its line ending, so that a changed or
/// missing ending is a change.
pub(super) fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// What turns the lines `old` into the lines `new`: compared line by line
/// while the comparison table stays within [`MAX_DIFF_CELLS`], and all of
/// the old for all of the new above that.
pub(super) fn edits<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<Edit<'a>> {
    if old.len().saturating_mul(new.len()) > MAX_DIFF_CELLS {
        replace_all(old, new)
    } else {
        edit_script(old, new)
    }
}

/// The diff of last resort for texts too long to compare line by line: all of
/// the old text goes, all of the new text comes.
fn replace_all<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<Edit<'a>> {
    let removed = old.iter().map(|&line| (Mark::Remove, line));
    let added = new.iter().map(|&line| (Mark::Add, line));
    removed.chain(added).collect()
}

/// The shortest way from `old` to `new` in whole lines: everything on a
/// longest common subsequence is kept, and where the texts differ the old
/// lines are removed before the new ones are added.
fn edit_script<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<Edit<'a>> {
    let common = CommonLengths::of(old, new);
    let mut edits = Vec::with_capacity(old.len().max(new.len()));
    let (mut o, mut n) = (0, 0);
    loop {
        match (old.get(o), new.get(n)) {
            (Some(&line), Some(&other)) if line == other => {
                edits.push((Mark::Keep, line));
                o += 1;
                n += 1;
            }
            // Removing costs nothing here: what follows the old line has as
            // much in common with the new text as what follows the new line.
            (Some(&line), Some(_)) if common.at(o + 1, n) >= common.at(o, n + 1) => {
                edits.push((Mark::Remove, line));
                o += 1;
            }
            (Some(&line), None) => {
                edits.push((Mark::Remove, line));
                o += 1;
            }
            (_, Some(&line)) => {
                edits.push((Mark::Add, line));
                n += 1;
            }
            (None, None) => return edits,
        }
    }
}

/// For every position in two texts, how many lines the rest of the one has in
/// common with the rest of the other, in order: the table of the longest
/// common subsequence. Kept in one flat vector; a position past the end of
/// either text has nothing in common with anything.
struct CommonLengths {
    /// One row per old line and one more, each `width` cells long.
    cells: Vec<u32>,
    /// The number of new lines, plus one.
    width: usize,
}

/// Write a diff as text: every changed line, and of each run of unchanged
/// lines only what is context of a change; see [`push_context`].
pub(super) fn render(edits: &[Edit]) -> String {
    let runs: Vec<&[Edit]> = edits
        .chunk_by(|(mark, _), (next, _)| mark == next)
        .collect();
    let last = runs.len().saturating_sub(1);
    let mut text = String::new();
    for (index, run) in runs.iter().enumerate() {
        let unchanged = run.first().is_some_and(|(mark, _)| *mark == Mark::Keep);
        if unchanged {
            // Runs alternate, so every run but the first follows a change
            // and every run but the last comes before one.
            push_context(&mut text, run, index > 0, index < last);
        } else {
            run.iter().for_each(|edit| push_line(&mut text, *edit));
        }
    }
    text
}

/// Write what a run of unchanged lines contributes to a diff: its first
/// [`CONTEXT`] lines when a change stands right before it, its last
/// [`CONTEXT`] lines when a change follows, and one `  ...` line in place of
/// the lines between or beside them. A run short enough to be context all
/// through is written whole.
fn push_context(text: &mut String, run: &[Edit], after_change: bool, before_change: bool) {
    let head = if after_change { CONTEXT } else { 0 };
    let tail = if before_change { CONTEXT } else { 0 };
    if run.len() <= head + tail {
        run.iter().for_each(|edit| push_line(text, *edit));
        return;
    }
    let (first, last) = (run.iter().take(head), run.iter().skip(run.len() - tail));
    first.for_each(|edit| push_line(text, *edit));
    text.push_str("  ...\n");
    last.for_each(|edit| push_line(text, *edit));
}

/// Write one line of a diff. Control characters are spelled out (`\r`,
/// `\u{1b}`): the file's content is not ours, so it must not steer the
/// terminal, and a line that differs only in its ending should show why. A
/// line without an ending is followed by the note other diff tools use.
fn push_line(text: &mut String, (mark, line): Edit) {
    let (content, ended) = match line.strip_suffix('\n') {
        Some(content) => (content, true),
        None => (line, false),
    };
    text.push_str(mark.prefix());
    for c in content.chars() {
        if c.is_control() && c != '\t' {
            text.extend(c.escape_default());
        } else {
            text.push(c);
        }
    }
    text.push('\n');
    if !ended {
        text.push_str("\\ No newline at end of file\n");
    }
}

impl Mark {
    /// The two characters a line of this kind starts with.
    fn prefix(self) -> &'static str {
        match self {
            Self::Keep => "  ",
            Self::Remove => "- ",
            Self::Add => "+ ",
        }
    }
}

impl CommonLengths {
    /// Fill the table from the last lines backwards, each cell from the three
    /// after it.
    fn of(old: &[&str], new: &[&str]) -> Self {
        let width = new.len() + 1;
        let mut table = Self {
            cells: vec![0; (old.len() + 1) * width],
            width,
        };
        for (o, line) in old.iter().enumerate().rev() {
            for (n, other) in new.iter().enumerate().rev() {
                let length = if line == other {
                    table.at(o + 1, n + 1) + 1
                } else {
                    table.at(o + 1, n).max(table.at(o, n + 1))
                };
                table.set(o, n, length);
            }
        }
        table
    }

    /// The common length from old line `o` and new line `n` onwards.
    fn at(&self, o: usize, n: usize) -> u32 {
        self.cells.get(o * self.width + n).copied().unwrap_or(0)
    }

    /// Record the common length from old line `o` and new line `n` onwards.
    fn set(&mut self, o: usize, n: usize, length: u32) {
        if let Some(cell) = self.cells.get_mut(o * self.width + n) {
            *cell = length;
        }
    }
}
