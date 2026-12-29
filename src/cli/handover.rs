//! `tokendealer run`: take a task and hand it to the best pot's client.

use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;

use super::args::RunArgs;
use super::guard::MAX_PAYLOAD_BYTES;
use super::output::Output;
use crate::clients::RunMode;
use crate::dealer::World;
use crate::error::{Error, Result};
use crate::exec::{self, RunRequest};
use crate::offload::OffloadRequest;
use crate::render;

/// `tokendealer run`: make the request from what the command line gave and
/// hand it over from the directory `cwd`.
pub(super) fn run(world: &World, cwd: &Path, args: RunArgs) -> Result<Output> {
    if args.offload {
        let request = OffloadRequest {
            profile: args.profile,
            pot: args.pot,
            mode: args.mode.unwrap_or(RunMode::Write),
            task: task_text(&args.task, read_task)?,
            cwd: cwd.to_path_buf(),
            timeout_secs: args.timeout,
            model: args.model,
            data_free: args.data_free,
            keep: args.keep,
        };
        return super::offload::run(world, &request);
    }
    let request = RunRequest {
        profile: args.profile,
        pot: args.pot,
        mode: args.mode.unwrap_or(RunMode::Read),
        task: task_text(&args.task, read_task)?,
        cwd: cwd.to_path_buf(),
        timeout_secs: args.timeout,
        model: args.model,
        allow_expensive: args.allow_expensive,
    };
    hand_over(world, &request, args.dry_run)
}

/// The task of `run`: its arguments joined with spaces, or what `input`
/// reads when there are none. A task of nothing but white space is a usage
/// error: a client started on it would only burn quota.
pub(super) fn task_text(
    words: &[String],
    input: impl FnOnce() -> Result<String>,
) -> Result<String> {
    let task = if words.is_empty() {
        input()?
    } else {
        words.join(" ")
    };
    if task.trim().is_empty() {
        return Err(Error::Usage(
            "no task: give it after `--`, or on standard input".to_string(),
        ));
    }
    Ok(task)
}

/// Read the task of `run` from standard input, as far as
/// [`MAX_PAYLOAD_BYTES`]; see [`bounded_task`]. A terminal is not waited on:
/// somebody who typed `tokendealer run` and nothing else should hear what is
/// missing.
fn read_task() -> Result<String> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return Ok(String::new());
    }
    bounded_task(stdin.lock(), MAX_PAYLOAD_BYTES)
}

/// Read a task from `input`, at most `limit` bytes. A task that reaches the
/// bound is a usage error rather than a task cut short: the client would
/// work on half of what was asked.
pub(super) fn bounded_task(input: impl Read, limit: u64) -> Result<String> {
    let mut bytes = Vec::new();
    let could_not =
        |kind: io::ErrorKind| Error::Client(format!("the task could not be read: {kind}"));
    input
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| could_not(source.kind()))?;
    if !u64::try_from(bytes.len()).is_ok_and(|read| read <= limit) {
        return Err(Error::Usage(format!(
            "the task on standard input is longer than {}; give a shorter one",
            bound_text(limit)
        )));
    }
    String::from_utf8(bytes).map_err(|_| could_not(io::ErrorKind::InvalidData))
}

/// A byte bound as people read it: whole mebibytes as such, else bytes.
fn bound_text(limit: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if limit.is_multiple_of(MIB) {
        format!("{} MiB", limit / MIB)
    } else {
        format!("{limit} bytes")
    }
}

/// Hand the task of `tokendealer run` over and pass the client's exit code
/// on, or with `dry_run` say what would be started and start nothing. The
/// client writes its answer to the standard output it inherits.
pub(super) fn hand_over(world: &World, request: &RunRequest, dry_run: bool) -> Result<Output> {
    if dry_run {
        return describe(world, request);
    }
    Ok(Output {
        code: exec::run(world, request, &mut say)?,
        ..Output::default()
    })
}

/// Write a line about the budget to standard error at once: a run that waits
/// for its place has to say so before it waits. It does not start with
/// `tokendealer:`, which marks a refusal or a failure.
fn say(line: &str) {
    let _ = writeln!(io::stderr().lock(), "{}", render::printable(line));
}

/// What `run --dry-run` prints: the pot the task would go to and the command
/// that would be started, after every check a real run makes. The line about
/// the budget goes to standard error, as it does in a real run.
fn describe(world: &World, request: &RunRequest) -> Result<Output> {
    let preview = exec::preview(world, request)?;
    let mut output = Output::default();
    output.push_line(&exec::describe(&preview.chosen, &preview.plan));
    if let Some(budget) = preview.budget {
        output.stderr = format!("{}\n", render::printable(&budget));
    }
    Ok(output)
}
