//! The forms of a task that the rules of the scan read.
//!
//! A host or a name can be written so that it does not look like itself:
//! percent-encoded, as HTML entities, with escaped code points, defanged
//! (`hxxp`, `example[.]com`), spaced out, or base64 or hex encoded. Each view
//! undoes one family of these, one level deep. More levels, ciphers,
//! translations and paraphrases are beyond the scan; the documents say so.

/// The least length of a base64 or hex run that is decoded for a view.
pub(super) const MIN_ENCODED_RUN: usize = 16;

/// The views of a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Views {
    /// The task in lower case.
    pub(super) lower: String,
    /// The task decoded one level (percent, entities, escapes, defanging),
    /// in lower case.
    pub(super) decoded: String,
    /// What the base64 and hex runs of the task decode to, where that is
    /// printable text, one run per line, in lower case.
    pub(super) unpacked: String,
    /// The decoded task with every character that is not a letter or a
    /// digit taken out.
    pub(super) squashed: String,
}

impl Views {
    /// Every view of `task`.
    pub(super) fn of(task: &str) -> Self {
        let lower = task.to_lowercase();
        let decoded = undefang(&unescape(&entities(&percent(task)))).to_lowercase();
        let unpacked = unpack(task).to_lowercase();
        let squashed = decoded.chars().filter(|c| c.is_alphanumeric()).collect();
        Self {
            lower,
            decoded,
            unpacked,
            squashed,
        }
    }

    /// The views that keep their separators, which most rules read.
    pub(super) fn plain(&self) -> [&str; 3] {
        [&self.lower, &self.decoded, &self.unpacked]
    }
}

/// `%41` as `A`. A sequence that does not decode to UTF-8 is left as it is.
fn percent(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        let pair = bytes.get(index + 1..index + 3);
        match pair.and_then(hex_byte) {
            Some(decoded) if byte == b'%' => {
                out.push(decoded);
                index += 3;
            }
            _ => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

/// Two hex digits as the byte they spell.
fn hex_byte(pair: &[u8]) -> Option<u8> {
    let text = std::str::from_utf8(pair).ok()?;
    u8::from_str_radix(text, 16).ok()
}

/// HTML entities: `&#46;`, `&#x2e;` and the few named ones that matter.
fn entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        let (before, from) = rest.split_at(start);
        out.push_str(before);
        let end = from.find(';').filter(|end| *end <= 10);
        let decoded = end.and_then(|end| from.get(1..end)).and_then(entity);
        match (decoded, end) {
            (Some(c), Some(end)) => {
                out.push(c);
                rest = from.get(end + 1..).unwrap_or_default();
            }
            _ => {
                out.push('&');
                rest = from.get(1..).unwrap_or_default();
            }
        }
    }
    out.push_str(rest);
    out
}

/// The character an entity's name stands for.
fn entity(name: &str) -> Option<char> {
    let code = if let Some(hex) = name.strip_prefix("#x").or(name.strip_prefix("#X")) {
        u32::from_str_radix(hex, 16).ok()?
    } else if let Some(decimal) = name.strip_prefix('#') {
        decimal.parse().ok()?
    } else {
        return match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "period" => Some('.'),
            "sol" => Some('/'),
            "colon" => Some(':'),
            "commat" => Some('@'),
            _ => None,
        };
    };
    char::from_u32(code)
}

/// `\u002e`, `\u{2e}` and `\x2e` as the characters they stand for.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('\\') {
        let (before, from) = rest.split_at(start);
        out.push_str(before);
        match escape(from) {
            Some((c, used)) => {
                out.push(c);
                rest = from.get(used..).unwrap_or_default();
            }
            None => {
                out.push('\\');
                rest = from.get(1..).unwrap_or_default();
            }
        }
    }
    out.push_str(rest);
    out
}

/// The escape at the start of `text`, which starts with a backslash, and how
/// many bytes it takes.
fn escape(text: &str) -> Option<(char, usize)> {
    let (digits, used) = if let Some(braced) = text.strip_prefix("\\u{") {
        let end = braced.find('}')?;
        (braced.get(..end)?, end + 4)
    } else if let Some(four) = text.strip_prefix("\\u") {
        (four.get(..4)?, 6)
    } else {
        (text.strip_prefix("\\x")?.get(..2)?, 4)
    };
    let code = u32::from_str_radix(digits, 16).ok()?;
    Some((char::from_u32(code)?, used))
}

/// Defanged spellings as what they stand for: `hxxp` as `http`, and `[.]`,
/// `(.)`, `{.}`, `[dot]`, `(dot)` as a dot.
fn undefang(text: &str) -> String {
    let mut out = text.to_string();
    for (from, to) in [
        ("hxxp", "http"),
        ("HXXP", "http"),
        ("[.]", "."),
        ("(.)", "."),
        ("{.}", "."),
        ("[dot]", "."),
        ("(dot)", "."),
        ("[DOT]", "."),
        ("(DOT)", "."),
        ("[:]", ":"),
        ("[@]", "@"),
        ("[at]", "@"),
    ] {
        out = out.replace(from, to);
    }
    out
}

/// What the base64 and hex runs of `text` decode to, where the result is
/// printable ASCII, one per line.
fn unpack(text: &str) -> String {
    // `=` is padding at the end of a run and a separator inside one, as in
    // `key=<base64>`: the parts on each side are tried as well.
    let runs = text.split(|c: char| !is_base64_char(c)).flat_map(|run| {
        let inner = run.trim_end_matches('=').contains('=');
        std::iter::once(run).chain(run.split_inclusive('=').filter(move |_| inner))
    });
    let long = runs.filter(|run| run.len() >= MIN_ENCODED_RUN);
    let decoded = long.filter_map(|run| hex(run).or_else(|| base64(run)));
    decoded.collect::<Vec<String>>().join("\n")
}

/// Whether `c` may stand in a base64 run, either alphabet.
pub(super) fn is_base64_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '-' | '_')
}

/// A run of hex digits as the text it spells, if that is printable.
fn hex(run: &str) -> Option<String> {
    if !run.len().is_multiple_of(2) || !run.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let bytes: Option<Vec<u8>> = run.as_bytes().chunks(2).map(hex_byte).collect();
    printable(bytes?)
}

/// A base64 run, standard or URL alphabet, padded or not, as the text it
/// spells, if that is printable.
fn base64(run: &str) -> Option<String> {
    let mut bits: u32 = 0;
    let mut count = 0;
    let mut bytes = Vec::with_capacity(run.len() * 3 / 4);
    for c in run.trim_end_matches('=').chars() {
        let value = match c {
            'A'..='Z' => u32::from(c) - u32::from('A'),
            'a'..='z' => u32::from(c) - u32::from('a') + 26,
            '0'..='9' => u32::from(c) - u32::from('0') + 52,
            '+' | '-' => 62,
            '/' | '_' => 63,
            _ => return None,
        };
        bits = (bits << 6) | value;
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push(u8::try_from((bits >> count) & 0xFF).ok()?);
        }
    }
    printable(bytes)
}

/// The bytes as text, when every one is printable ASCII or a blank.
fn printable(bytes: Vec<u8>) -> Option<String> {
    let all = bytes
        .iter()
        .all(|byte| matches!(byte, b' '..=b'~' | b'\n' | b'\t'));
    (all && !bytes.is_empty())
        .then(|| String::from_utf8(bytes).ok())
        .flatten()
}
