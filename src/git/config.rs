//! Reading the parts of a git config file that this module uses.

/// Whether a git config file has an `[include]` or an `[includeIf "…"]`
/// section, in whatever case git accepts.
pub(super) fn includes(config: &str) -> bool {
    let config = config.strip_prefix('\u{feff}').unwrap_or(config);
    let headers = config
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix('['));
    headers.map(str::trim_start).any(|header| {
        let name_end = header
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(header.len());
        header.get(..name_end).is_some_and(|name| {
            name.eq_ignore_ascii_case("include") || name.eq_ignore_ascii_case("includeif")
        })
    })
}

/// The value of every `url` key in a `[remote "…"]` section of a git config
/// file, in file order. The file is read the way git reads it, as far as that
/// decides where a section starts and what a value is; a line git would
/// reject is skipped.
pub(super) fn remote_urls(config: &str) -> Vec<String> {
    // Editors on Windows put a byte order mark in front, and git skips it.
    let config = config.strip_prefix('\u{feff}').unwrap_or(config);
    let mut urls = Vec::new();
    let mut in_remote = false;
    let mut lines = config.lines();
    while let Some(line) = lines.next() {
        let mut line = line.trim_start();
        if let Some(header) = line.strip_prefix('[') {
            // A header that cannot be read starts a section of no interest.
            let (is_remote, rest) = section_header(header).unwrap_or((false, ""));
            in_remote = is_remote;
            // A key may follow its header on the same line.
            line = rest.trim_start();
        }
        let Some((name, raw)) = key_and_raw_value(line) else {
            continue;
        };
        // The value is read even when it is not wanted, because it may run on
        // into the next lines. One that git rejects is skipped, and all its
        // lines are used up with it.
        let value = value(raw, &mut lines);
        if let Some(value) = value.filter(|_| in_remote && name.eq_ignore_ascii_case("url")) {
            urls.push(value);
        }
    }
    urls
}

/// Read a section header from the text after its `[`: whether it names a
/// remote, and the text after its `]`. Git accepts `[remote "origin"]`, any
/// case of `remote`, any blanks before the quote, and the old `[remote.origin]`.
/// A bare `[remote]` has no remote to name and does not count.
pub(super) fn section_header(text: &str) -> Option<(bool, &str)> {
    let name_end = text.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '.'))?;
    let (name, rest) = text.split_at_checked(name_end)?;
    if let Some(rest) = rest.strip_prefix(']') {
        let is_remote = name
            .split_once('.')
            .is_some_and(|(section, _)| section.eq_ignore_ascii_case("remote"));
        return Some((is_remote, rest));
    }
    let rest = after_subsection(rest.trim_start().strip_prefix('"')?)?;
    Some((name.eq_ignore_ascii_case("remote"), rest.strip_prefix(']')?))
}

/// The text after the quote that closes a subsection name; `text` starts
/// right after the opening quote. A backslash makes the next character part
/// of the name, so `\"` does not close it and a `]` inside it ends nothing.
pub(super) fn after_subsection(text: &str) -> Option<&str> {
    let mut chars = text.chars();
    loop {
        match chars.next()? {
            '\\' => {
                chars.next()?;
            }
            '"' => return Some(chars.as_str()),
            _ => {}
        }
    }
}

/// Split a `name = value` line into the name and the text after the `=`.
/// `None` for a blank line, a comment, a key without a value, and anything
/// that is not a key.
pub(super) fn key_and_raw_value(line: &str) -> Option<(&str, &str)> {
    let name_end = line
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or(line.len());
    let (name, rest) = line.split_at_checked(name_end)?;
    let raw = rest.trim_start().strip_prefix('=')?;
    (!name.is_empty()).then_some((name, raw))
}

/// Read a value the way git does: blanks around it are dropped, a `#` or `;`
/// outside double quotes starts a comment, the quotes themselves are not part
/// of the value, and a backslash escapes the next character. A backslash at
/// the end of a line continues the value on the next one, which is why the
/// remaining `lines` are passed in.
///
/// `None` for a value that git rejects: a backslash before a character that
/// is no escape, a double quote that is not closed by the end of the value,
/// and a continuation that finds no next line, as when the file was cut. The
/// whole value is read in every case, so that the lines of a rejected value
/// are not taken for keys.
pub(super) fn value<'a>(raw: &'a str, lines: &mut impl Iterator<Item = &'a str>) -> Option<String> {
    let mut value = String::new();
    // The length up to the last character that is not a trailing blank.
    let mut kept = 0;
    let mut quoted = false;
    let mut valid = true;
    let mut chars = raw.trim_start().chars();
    loop {
        match chars.next() {
            Some('"') => {
                quoted = !quoted;
                kept = value.len();
            }
            Some('\\') => match chars.next() {
                Some(escaped) => {
                    match unescaped(escaped) {
                        Some(c) => value.push(c),
                        None => valid = false,
                    }
                    kept = value.len();
                }
                // A backslash at the end of a line continues the value.
                None => {
                    let Some(next) = lines.next() else {
                        valid = false;
                        break;
                    };
                    chars = next.chars();
                }
            },
            Some('#' | ';') if !quoted => break,
            Some(c) => {
                value.push(c);
                if quoted || !c.is_whitespace() {
                    kept = value.len();
                }
            }
            None => break,
        }
    }
    value.truncate(kept);
    (valid && !quoted).then_some(value)
}

/// The character an escape stands for: `\n`, `\t` and `\b`, `\"` and `\\`, the
/// five that git defines. `None` for any other, which git rejects.
pub(super) fn unescaped(escaped: char) -> Option<char> {
    match escaped {
        'n' => Some('\n'),
        't' => Some('\t'),
        'b' => Some('\u{8}'),
        '"' | '\\' => Some(escaped),
        _ => None,
    }
}
