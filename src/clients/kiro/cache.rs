//! What a scan remembers about each session log between two calls.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::lines::{Entry, LineRead, entry_of_line};
use crate::time::Unix;

/// The store key of a pot's scan cache.
pub(super) fn scan_key(pot_id: &str) -> String {
    format!("kiro/{}.scan.json", crate::store::safe_name(pot_id))
}

/// What is remembered about one log file between two scans.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct FileScan {
    /// The file's length when it was last looked at.
    pub(super) size: u64,
    /// Its modification time then.
    pub(super) modified: Unix,
    /// How many bytes from the start have been dealt with: always the start
    /// of a line, except inside a long one.
    pub(super) offset: u64,
    /// Whether `offset` stands inside a line longer than [`MAX_LINE_BYTES`](super::lines::MAX_LINE_BYTES)
    /// whose newline has not been written yet: what follows, up to that
    /// newline, belongs to it and is passed over.
    #[serde(default)]
    pub(super) in_long_line: bool,
    /// Whether the bytes from `offset` to `size` have been read and are a
    /// last line that still lacks its newline. While the file keeps its size
    /// and its modification time, that line is not read again.
    #[serde(default)]
    pub(super) waiting: bool,
    /// The usage found in the bytes before `offset`.
    #[serde(default)]
    pub(super) entries: Vec<Entry>,
    /// Whether the log is gone. Its usage still counts until it is too old
    /// to matter, and nothing else of the record does: should a log of that
    /// name turn up again, it is read from its start like a new one.
    #[serde(default)]
    pub(super) gone: bool,
}

impl FileScan {
    /// What is kept of the record of a log that is gone: its usage alone.
    fn of_gone_log(&self) -> FileScan {
        FileScan {
            entries: self.entries.clone(),
            gone: true,
            ..FileScan::default()
        }
    }

    /// Whether the log is exactly as the last scan left it, and that scan
    /// found nothing behind the offset but a last line without its newline.
    /// There is nothing new to read then. Without this a log whose writer
    /// died in the middle of a line would be read to its end, and charged to
    /// the byte limit, by every scan for good.
    pub(super) fn still_waits(&self, size: u64, modified: Unix) -> bool {
        self.waiting && size == self.size && modified == self.modified
    }

    /// Take in what [`read_line`](super::lines::read_line) read at the offset, with `line` as it left
    /// it. Returns whether the scan of the log goes on.
    ///
    /// A line that ends in a newline is counted and passed. A last line
    /// without one is left where it is and waits for a later scan, unless it
    /// is already too long to be read: such a line will be passed over
    /// whatever follows, so what is there of it is passed over now, and the
    /// record notes that its rest is still to come.
    pub(super) fn take_in(&mut self, read: &LineRead, line: &[u8]) -> bool {
        if !read.complete && !read.too_long {
            self.waiting = true;
            return false;
        }
        self.offset = self.offset.saturating_add(read.bytes);
        self.in_long_line = !read.complete;
        if read.complete {
            self.entries.extend(entry_of_line(line));
        }
        true
    }
}

/// The scan cache of a pot: one record per log file, by `<workspace>/<session>`.
/// The names are only ever compared with a fresh directory listing and never
/// turned into a path.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct ScanCache {
    /// The records, by log.
    #[serde(default)]
    pub(super) files: BTreeMap<String, FileScan>,
}

impl ScanCache {
    /// The records of the logs that still exist, and an empty record for
    /// each log that is new. A log that is gone keeps the usage it was found
    /// to hold, and only that ([`FileScan::of_gone_log`]): a session whose
    /// directory was deleted still used what it used. A record of a gone log
    /// whose name turns up again starts afresh, because the log is then read
    /// from its start and would count what it holds twice.
    pub(super) fn carried_over(&self, logs: &[(String, PathBuf)]) -> ScanCache {
        let record = |name: &String| match self.files.get(name) {
            Some(known) if !known.gone => known.clone(),
            _ => FileScan::default(),
        };
        let mut files: BTreeMap<String, FileScan> = logs
            .iter()
            .map(|(name, _)| (name.clone(), record(name)))
            .collect();
        for (name, known) in &self.files {
            if !files.contains_key(name) && !known.entries.is_empty() {
                files.insert(name.clone(), known.of_gone_log());
            }
        }
        ScanCache { files }
    }

    /// Whether any record holds an entry: usage that is kept although its
    /// log may be gone.
    pub(super) fn holds_usage(&self) -> bool {
        self.files.values().any(|record| !record.entries.is_empty())
    }

    /// Drop the entries written before `horizon`, so that the cache holds
    /// what the current period and the month before need however long the
    /// logs are kept, and the record of a gone log once it holds nothing.
    pub(super) fn forget_before(&mut self, horizon: Unix) {
        for record in self.files.values_mut() {
            record.entries.retain(|entry| entry.at >= horizon);
        }
        self.files
            .retain(|_, record| !record.gone || !record.entries.is_empty());
    }

    /// The credits of all entries written at `from` or later.
    ///
    /// An entry of a gone log that a log still there holds as well, the
    /// same time and the same credits, is counted once: the log was moved
    /// or renamed, and its new name is read from the start.
    pub(super) fn credits_since(&self, from: Unix) -> f64 {
        let live: Vec<&Entry> = self
            .files
            .values()
            .filter(|record| !record.gone)
            .flat_map(|record| &record.entries)
            .collect();
        let key = |entry: &Entry| (entry.at, entry.credits.to_bits());
        let held: HashSet<(Unix, u64)> = if self.files.values().any(|record| record.gone) {
            live.iter().map(|entry| key(entry)).collect()
        } else {
            HashSet::new()
        };
        let moved = |entry: &Entry| held.contains(&key(entry));
        let gone = self
            .files
            .values()
            .filter(|record| record.gone)
            .flat_map(|record| record.entries.iter().filter(|entry| !moved(entry)));
        live.iter()
            .copied()
            .chain(gone)
            .filter(|entry| entry.at >= from)
            .map(|entry| entry.credits)
            .sum()
    }
}
