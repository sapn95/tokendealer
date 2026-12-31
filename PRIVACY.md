# Privacy policy

This policy covers the tokendealer command-line program. It took effect on
31 December 2026 and describes the code on the `main` branch. Where a release
differs, the text says so.

## Summary

- tokendealer runs on your machine only. It has no server, no account, no
  telemetry and no crash reports, and it opens no network connection.
- The maintainer receives nothing from it.
- It reads files that your coding assistants (Claude Code, Kiro, GitHub
  Copilot CLI) keep on your machine, to work out how much of each
  subscription is used.
- It keeps small files of its own: quota readings, session ids, directories
  and the profiles you pinned to them, scan caches, records of handed-over
  runs, and two logs. You can read and delete all of them.
- It does not store the text of a prompt, a handed-over task or an answer. In
  an offload run, files that the assistant creates stay in a temporary
  directory for a limited time.
- It does not use or send your sign-in credentials. A token that stands in a
  client's `settings.json` can end up in the backup of that file; see
  [Outside the state directory](#outside-the-state-directory).

The assistants that tokendealer works with do talk to their own services. The
section [Your coding assistants](#your-coding-assistants) says what reaches
them because of tokendealer.

## What it reads

| Source | What is used | Purpose |
| --- | --- | --- |
| The hook payload a client passes on each event | Session id, working directory and event name. On a tool call also the tool's name, the call's id and the `command` in its input. | To find the profile of the session and apply your rules. The command is held in memory for one decision. |
| The prompt inside that payload | Skipped. Only if you set `override_words` is it searched in memory for those words, and only yes or no is kept. | To let you lift the guard for one session. |
| The status line data of Claude Code | Session id, working directory, share used and reset time of each usage window | Quota of a Claude Code subscription |
| Kiro session logs, `sessions/<workspace>/<session>/messages.jsonl` | Time and credits of each usage entry | Quota of a Kiro subscription |
| Kiro session state, `sessions/cli/<id>.json` and `.jsonl` (from 0.5.0) | Session id, directory, creation time, metered credits and the number of answers | Cost of a task you handed over |
| Copilot event logs, `session-state/<session>/events.jsonl` | Time, credits and premium requests of each usage entry | Quota of a Copilot subscription |
| Copilot `config.json` | During `setup`, the login names in `loggedInUsers` | To offer a check that a pot is signed in to the right account |
| Files you name in a `require` entry | Whether the file is there and holds the text you gave | The same check, before a task is handed over |
| The client's `settings.json`, its `hooks/tokendealer.json` and its `/td` command file | The whole file | To add or remove tokendealer's entries, and to check them in `doctor` |
| `.git/config` of the repository you work in, and of those below the directory you let `setup` or `offload markers` scan | Remote addresses, with any credentials in them removed. `offload markers` also reads branch names. | To match your profile rules and to collect words an offloaded task must not hold |
| Environment variables | The client's session id, the variables named in your configuration, and those that locate programs and directories | To tell which session and which subscription is in use |
| Its own configuration and any `.tokendealer.toml` above the working directory | The settings | To do what you configured |

The session logs of Kiro and Copilot also hold your conversations. tokendealer
has to read through them to find the usage entries. It parses only lines that
name a usage event, passes over every other line, and keeps only the numbers.

`tokendealer refresh`, `models`, `setup` and `run --offload` also start the
client's own program, for example to ask Kiro for its usage page, and read what
it prints.

## What it stores

Everything below lies in the state directory: `~/.local/state/tokendealer`, on
Windows `%LOCALAPPDATA%\tokendealer`. `XDG_STATE_HOME` or `TOKENDEALER_STATE`
moves it. A `<pot>` is the name you gave a subscription.

| File | Content | Kept until |
| --- | --- | --- |
| `pots/<pot>.json` | Last quota reading: time, source, share used, reset time, amounts | Replaced by the next reading |
| `sessions/<client>/<session id>.json` | Pinned profile, pot, working directory, time last seen, notices already given, the time you lifted the guard, and up to eight ids of tool calls you were asked about | Seven days after the last use, removed at the next session start of the same client. Copilot has no such event, so its records stay until you delete them. |
| `pins.json` | Directories and the profile you pinned to each | You unpin the directory or delete the file |
| `kiro/<pot>.scan.json` | For each session log: workspace and session name, size, time, read position, and the time and credits of each usage entry | Usage entries go once they are older than the previous calendar month and the current billing period. The record of a log goes when the log is deleted and its entries have aged out. |
| `kiro/<pot>.calibration.json` | Credits used, plan limit and reset time as Kiro printed them | Replaced by the next `refresh` |
| `copilot/<pot>.scan.json` | The log directory, and for each session its id, size, time, read position and usage totals | The log is deleted and the month it last counted in is over |
| `models/<pot>.json` | Model names the client offers | Replaced by the next `models` |
| `spend/<pot>.json` (from 0.5.0) | For each handed-over run: a random id, start and end, model, expected, allowed and used amount, and the client's session id | 35 days after the run ended, and at most about 1,000 runs. Old entries go when the next run starts. |
| `runs/<run id>.lock` (from 0.5.0) | Empty | The run ends. One left by a killed run is removed when a later run finds it. |
| `overrides.log` | Each time you lift the guard, and each tool call made after that: time, client, session id, profile, pot, how it was lifted, tool name | See below |
| `offload.log` | Each start, end and refusal of an offload: time, run id, client, session id, profile, pots, mode, length of the task, the rule that refused it, quota left, client version, exit code, duration, file counts, sizes and cost estimate | See below |
| `offload-flags.json` | Path, size, date and version of the `claude` program | Replaced when the program changes |
| `.lock` | Empty | You delete it |

The two logs have no time limit. A log that has grown past 1 MiB is renamed to
`<name>.1`, which replaces the older one, so at most two files of each exist.

A file ending in `.tmp` exists for the moment of a write. If the program is
killed in that moment it can stay behind. Next to session records such a file
is removed after an hour; elsewhere it stays until you delete it.

### Outside the state directory

| Place | Content | Kept until |
| --- | --- | --- |
| `~/.config/tokendealer/config.toml`, on Windows `%APPDATA%\tokendealer\config.toml` | Your settings: profile names, directories, git remote patterns, subscriptions, limits and any variables you set for a client. If you accept the check in `setup`, also a Copilot login name. If you run `offload markers --apply`, also host, project and repository names and ticket prefixes. | You delete it |
| `settings.json`, `hooks/tokendealer.json` and `skills/td/SKILL.md` in the client's directory, written by `install --apply` | tokendealer's entries. The `/td` file names your profiles. | `install <client> --remove --apply` |
| `<file>.tokendealer-backup-<time>`, next to a `settings.json` or a configuration that was changed | The whole earlier file. If you keep a token in `settings.json`, the backup holds it too. | You delete it |
| `tokendealer-offload-<user id>` in the temporary directory, macOS and Linux only | One directory per offload run with the client settings tokendealer wrote and the files the assistant made | 24 hours by default (`offload.keep_hours`), seven days with `--keep`. Old ones are removed at the next offload or by `tokendealer offload clean`. |

## Your coding assistants

tokendealer sends nothing itself, but three of its functions pass data to a
client, and the client may send it to its provider:

- Hooks add short notices to a session. They can hold profile names, pot names,
  the share of quota used, reset times, the session id, the working directory,
  and the directory or git remote that decided the profile. The assistant reads them as
  part of the conversation. `brief = false` turns the opening overview off.
- `tokendealer run` gives your task to the client you or your rules chose, in
  the current directory. The client handles it like any prompt.
- `tokendealer run --offload` does the same with an isolated client. It is off
  until you turn it on.

If you had a status line command in Claude Code before the install, tokendealer
keeps running it and passes it the same status line data it received.

What a client or its provider does with this data is covered by the provider's
own privacy policy and by your agreement with it. The clients keep their own
session logs. tokendealer does not change or delete them.

Package managers and the install script download tokendealer from their own
servers. Those downloads happen before the program runs, and their operators'
policies apply.

## Your choices

- See what is stored: every file is plain JSON or text.
  `tokendealer config path` prints where the configuration is.
- Preview hook changes: `tokendealer install <client>` writes nothing without
  `--apply`.
- Take back a pin: `tokendealer profile unset`.
- Stop the collection for one client:
  `tokendealer install <client> --remove --apply`. Without its hooks and status
  line, that client passes tokendealer nothing. Commands you run yourself, such
  as `status`, and the hooks of your other clients still read its logs while
  the configuration names a pot for it.
- Delete stored data: delete a single file, or the whole state directory. The
  readings and scan caches come back at the next use while the hooks are
  installed. Pins, logs and run records do not.
- Delete everything: follow
  [Uninstall](https://github.com/sapn95/tokendealer/blob/main/docs/uninstall.md).
  Removing the program or its package leaves the configuration, the state
  directory and the backups in place until you delete them.

The maintainer holds no data about you, so there is nothing to request from or
delete at the project.

## Security

- On macOS and Linux, the state files, the configuration that `config init` or
  `setup` writes, and the backups are readable by your user account only (mode
  600), and so is a state directory tokendealer creates (mode 700). A directory
  that already existed keeps its permissions.
- On Windows the files take the access rules of the directory they are in,
  which by default is inside your user profile.
- The files are not encrypted. Anyone who can read your account's files can
  read them.
- `tokendealer doctor` prints directories, which can hold your user name. Read
  its output before you post it.

Report a security or privacy problem as described in
[SECURITY.md](https://github.com/sapn95/tokendealer/blob/main/SECURITY.md).

## Changes and contact

This page stays at
<https://github.com/sapn95/tokendealer/blob/main/PRIVACY.md>. A change to what
tokendealer reads or stores comes with a change to this page, and the
[history of the file](https://github.com/sapn95/tokendealer/commits/main/PRIVACY.md)
shows every earlier version. Questions go to the
[issue tracker](https://github.com/sapn95/tokendealer/issues), which is public.
