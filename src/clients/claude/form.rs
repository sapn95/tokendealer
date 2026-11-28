//! The layout of a settings file, kept when `install` writes it again.

use std::path::Path;

use serde::Serialize;
use serde_json::ser::{PrettyFormatter, Serializer};
use serde_json::{Map, Value};

use crate::error::{Error, Result};

/// One level of indentation in a settings file that `install` creates, and
/// in one that has no indented line to tell its own from.
const DEFAULT_INDENT: &str = "  ";

/// How a settings file is laid out, as far as `install` keeps it when it
/// has to write the file again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Form {
    /// The whitespace of one level of indentation: spaces, or a tab.
    indent: String,
    /// What ends a line: `\n`, or `\r\n` as editors on Windows write it.
    line_end: &'static str,
    /// Whether the last line is ended as well.
    final_newline: bool,
}

impl Form {
    /// The form of a file `install` creates: two spaces, `\n` between the
    /// lines and after the last one.
    pub(super) fn of_new_file() -> Self {
        Self {
            indent: DEFAULT_INDENT.to_string(),
            line_end: "\n",
            final_newline: true,
        }
    }

    /// The form of the file that holds `text`, detected from the text
    /// itself. One level of indentation is the whitespace in front of the
    /// first indented line, and two spaces for a file that has none, which
    /// is a file on one line. The line end is `\r\n` when the text has one
    /// and `\n` otherwise, and the last line is ended when the text ends
    /// with a line break.
    pub(super) fn of(text: &str) -> Self {
        Self {
            indent: indent_of(text).unwrap_or(DEFAULT_INDENT).to_string(),
            line_end: if text.contains("\r\n") { "\r\n" } else { "\n" },
            final_newline: text.ends_with('\n'),
        }
    }

    /// Write `settings` in this form: one member a line, as the pretty form
    /// of JSON has it, in the key order the map has. A file that was pretty
    /// JSON in this form comes out byte for byte where its settings are the
    /// same, which is what lets `install --remove` give a file back as it
    /// was. `path` is only named in the error.
    pub(super) fn write(&self, settings: &Map<String, Value>, path: &Path) -> Result<String> {
        let mut json = Vec::new();
        let formatter = PrettyFormatter::with_indent(self.indent.as_bytes());
        let mut serializer = Serializer::with_formatter(&mut json, formatter);
        // Writing a JSON value into memory has no way to fail; the error is
        // passed on all the same instead of being assumed away.
        let written = settings.serialize(&mut serializer).ok();
        let text = written.and_then(|()| String::from_utf8(json).ok());
        let Some(text) = text else {
            return Err(Error::Config(format!(
                "the settings for {} could not be written as JSON, so the file is left as it is",
                path.display()
            )));
        };
        // A line break inside a JSON text is always written as `\n` in two
        // characters, so every real one here stands between two lines.
        let mut text = text.replace('\n', self.line_end);
        if self.final_newline {
            text.push_str(self.line_end);
        }
        Ok(text)
    }
}

/// The whitespace in front of the first indented line of `text`, which in
/// pretty JSON is a member of the outermost object and so stands one level
/// deep. `None` when no line is indented.
fn indent_of(text: &str) -> Option<&str> {
    let is_indented = |line: &&str| line.starts_with([' ', '\t']) && !line.trim().is_empty();
    let line = text.lines().find(is_indented)?;
    line.strip_suffix(line.trim_start_matches([' ', '\t']))
}
