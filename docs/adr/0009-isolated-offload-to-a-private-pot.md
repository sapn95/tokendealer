# 0009: Isolated offload to a private pot

**Status:** proposed, 2026-12-27.

## The problem

One subscription runs short while another one has tokens to spare. The scarce
one belongs to the work profile, the spare one to the private profile, and
the two are kept apart on purpose ([ADR 0005](0005-the-order-of-pots-follows-pressure.md)):
a private pot never gets a task of the work profile. Some coding tasks hold
no work data at all, for example a parser for a date format or a sorting
function written from a short description. A work session could hand such a
task to the private pot and use what would expire otherwise.

The danger is the task text. A work session that has read work files can copy
or paraphrase them into the text, and nothing in tokendealer can tell for
certain that a text holds no work data.

## The decision

`tokendealer run --offload --data-free -- 'the task'` is a separate, named
path. It is off until the global configuration has `[offload]` with
`enabled = true`. A project file cannot hold that table. It may only turn
the offload off for its tree with `[settings] offload = false`
([ADR 0008](0008-project-files-may-tighten-and-never-widen.md)).

A call is refused, with exit code 3, unless all of this holds:

- the calling session's profile is in `offload.from`, and the pot of the
  offload is not a pot of that profile;
- `--data-free` is given, so that each call states its claim and the log
  records it;
- the configuration and the state are in their usual place
  (`TOKENDEALER_CONFIG` and `TOKENDEALER_STATE` are not set), and the call
  is not itself a handed-over task;
- the mode is `read` or `write`, never `full`;
- the scan of the task finds nothing (see below);
- the pot's stored reading has `min_left_percent` left in every window, is
  not too old, and is newer than the last run (its start, when its end is
  missing);
- the runs and cost of the day are under their caps, and fewer than three
  offloads were refused within the last hour;
- the system is macOS or Linux.

The scan runs in memory. A task with a character outside ASCII and the Latin
letters is refused first, so look-alike letters, zero-width and direction
marks cannot hide a word. Then the text is decoded one level (percent,
entities, escapes, defanged hosts, base64 and hex runs), and rules look for
URLs, local paths, configured hosts and ticket prefixes, account ids, ARNs,
IP addresses, internal host names, secrets, personal data, more code than
`max_code_lines`, and the configured words. A refusal names the rules and
their counts, never what matched.

The client runs in a directory that tokendealer has just made: a random name,
mode 700, below a root of the user that nobody else may enter, by default in
the system's temporary directory outside the home directory. No rule, pin,
project file or remote may give that directory a profile. The client is the
`claude` program itself, resolved to its file. A script on `PATH`, such as a
launcher, is refused unless the configuration names it. Its flags are fixed:
`--safe-mode`, `--restricted`, `--strict-mcp-config`,
`--disable-slash-commands`, `--no-session-persistence`, a short system
prompt, `--tools ""` or the five file tools, the shell, web and agent tools
denied by name, and a settings file that blocks reads and writes outside the
directory. Auto memory and CLAUDE.md files are switched off by variables. The
pot's own `args` are not used. The help of the client must name every flag,
checked once per file and version.

The answer and the files the run made come back on standard output in a
frame with a random boundary, below a first line that marks them as
untrusted. tokendealer writes nothing into the caller's directory. The
caller reads every line and rewrites or tests it before any of it goes into
a repository.

`offload.log` in the state directory has one line per start, end and
refusal, with metadata only: never the task, the answer or a file name.

## What was rejected

Adding the work profile to the private pot's `profiles`. Ranking, the brief
and the mismatch guard would then treat the private pot as a pot of work,
and work sessions could run on it directly.

Letting the client work in the caller's repository. Code in a work repository
is work data, even when no line of it names the employer.

`--bare`. It loses the login of the subscription.

`full` mode, which adds no restriction flag at all.

A scratch directory below the home directory, where CLAUDE.md files of the
home would be ancestors of the working directory.

Windows in this version. Mode 700 means nothing there, and junctions,
alternate data streams and short names would need checks of their own.

A Unicode normalisation library for the scan. The character gate refuses
what such a library would have to know about.

Keeping the tasks for an audit. ([ADR 0006](0006-the-text-of-a-prompt-is-never-stored.md))

## What it costs

The scan is a guard rail, not a proof. A paraphrase, a translation, a short
snippet under the line limit or a name nobody put into `markers` passes. The
caller writes the task and stays responsible for it, and the person who turns
the offload on accepts that a text that passes the scan reaches the private
account's provider.

The isolation rests on the client honouring its flags. Managed settings of an
administrator still apply under `--safe-mode`. The first run on a machine,
and the first after each client upgrade, is to be tested: what the client
loads, which tools it has, and that it cannot read outside its directory.

A run uses the user's normal Claude Code directory for its login. The client
may keep its own state there despite `--no-session-persistence`.

One more text and one more log, and code that captures a client's output
instead of passing it through.
