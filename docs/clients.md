# Clients

tokendealer works with three coding assistants: Claude Code (`claude-code`),
Kiro (`kiro`) and GitHub Copilot CLI (`copilot`). It uses them as they are,
through their documented hooks, their documented flags and the files they
write. It does not make one client run on another vendor's subscription;
[ADR 0001](adr/0001-official-surfaces-only.md) says why that idea was dropped.
This page covers how to wire a client up and what each one supports.

## Wiring a client up

Without `--apply` nothing is written. The command shows each file it would
change as a line diff, with three lines around each change.

```sh
tokendealer install claude-code           # show the change
tokendealer install claude-code --apply   # write it
```

The clients are `claude-code`, `kiro` and `copilot`. Kiro and Copilot each get
a file of their own, `hooks/tokendealer.json`, in the directory of each pot of
that client: its `home`, or the client's default directory (`~/.kiro`,
`~/.copilot`) for a pot without one and when there is no pot.
Claude Code gets three hook entries and a status line in its `settings.json`.
Every client also gets the chat command `/td` in `skills/td/SKILL.md`; see
[profiles.md](profiles.md). Only `settings.json` is backed up, next to itself,
before it is changed. The files that are tokendealer's alone,
`hooks/tokendealer.json` and `skills/td/SKILL.md`, are written whole and get no
backup. Entries that are not tokendealer's stay as they were, and a status line
command that was there before keeps running in front of tokendealer's while it
answers within about a second. A `settings.json` that is JSON with comments or
a trailing comma is refused, because writing it again would lose them. With
`--apply` the plan is made again from the files as they are. A file that
changes after that and before the write is not touched. A change after an
earlier preview is not noticed, so read what `--apply` prints.

The diff prints lines as they are, so a value that stands next to a change is
shown with it. Three kinds of value are left out, because that is where tokens
are kept: every text inside an `env` object, the value of `apiKeyHelper` and
the `command` of `statusLine` are printed as `"…"`. The last one covers
tokendealer's own status line command too, because it carries the command it
replaced. That holds for the preview and for what `--apply` prints. The file
is written with every value as it was.

From then on a session that has a profile opens with a short overview, which
a Copilot session gets with its first prompt. Without a profile the session
start says nothing, and what the first prompt then brings is described in
[profiles.md](profiles.md). You can ask at any time:

```sh
tokendealer status      # the pots of the current profile, best first
tokendealer doctor      # configuration, clients and hook files, one line each
```

A chat that was open before the install needs nothing in Claude Code and in
`kiro-cli`: the hooks run from its next prompt, and the overview comes with
that prompt. Copilot reads its hook files only when it starts. Leave the chat
with `/exit` and take it up again with `copilot --continue`, which keeps the
conversation. For the Kiro IDE this has not been measured.

## What each client supports

| Client | Measured on | Hooks | Usage comes from | Hand-over |
| --- | --- | --- | --- | --- |
| Claude Code, in a terminal | 2.1.332, for the hand-over | `settings.json`: session start, prompt and tool call. A prompt can be refused. | Its status line JSON, for subscription accounts: the client's own count of the 5h and 7d windows | `claude -p`. Read mode was run and had no shell tool and no tool that writes files. |
| Claude Code, in the desktop app's code sessions | not recorded | not verified | not verified | `claude -p`, the same program |
| Kiro IDE | not recorded for the IDE | `hooks/tokendealer.json`: session start, prompt and tool call. A prompt cannot be refused, a tool call can. | The session logs it shares with `kiro-cli` | goes through `kiro-cli` |
| `kiro-cli` | 3.6.2 | The same file. Hooks fire on the v3 engine only. A hand-over runs on v2, which runs no hooks. | The session logs, as an estimate. `refresh` runs `kiro-cli chat --v2 --no-interactive /usage`, which is the client's own count. | `kiro-cli chat --agent-engine v2 --no-interactive` |
| GitHub Copilot CLI | 1.0.117 | `hooks/tokendealer.json`, written for `bash` and `powershell`: prompt and tool call. A prompt cannot be refused, a tool call can. Copilot denies a tool call whose hook fails, so the tool hook ends with `\|\| true` (bash) or `; exit 0` (PowerShell) and a missing program stops no tool. | The event logs of its sessions, always an estimate | `copilot`. This command line has not yet been run against the real client. |

The code treats Claude Code in a terminal and inside the desktop app as one
client, `claude-code`. It records no measurement of its own for the desktop
app, so that row is open. The source gives no client version for Claude
Code's hooks and status line either, only for the hand-over.

Copilot hands a hook's context to the assistant with a prompt only. Its hook
file therefore has no session-start entry, and the overview and a warning
about the wrong pot arrive with the first prompt. The file also holds a
`preToolUse` hook, which is what refuses a tool call.

Every client gets its tool hook from `install` whatever the global settings
say. A project file may tighten a setting to a refusal, and the hook decides
at run time from the settings that hold for the session's directory. Where
nothing is to be refused it answers nothing and writes nothing. The price is
one process start before every tool call.

Kiro's log count, summed over a calendar month, matched the client's own
figure to within a percent. Copilot's logs only know the sessions of this
machine. A Copilot session that ends in the middle of a turn is counted
through the usage records of its calls, and one that goes on in a later month
adds to that month only what it used there.

## Shell tools

The hand-over lets a session outside its profile run `tokendealer` only
through the shell tool of its own client. A tool call counts as a shell call
when its tool name is in this table and its input has a `command`. Names are
compared exactly.

| Client | Shell tool names | How they were confirmed |
| --- | --- | --- |
| Claude Code | `Bash`, `PowerShell` | `Bash` is the `tool_name` of every shell call in the session transcripts on this machine. `claude --help` names "Bash, PowerShell" as the tools that run commands. No `PowerShell` call was seen here. |
| Kiro | `execute_bash`, `shell` | `kiro-cli` 3.7.0: the session logs in `~/.kiro/sessions` hold `execute_bash` calls and `shell` calls with a `command` input, and a local `PreToolUse` hook is written for `execute_bash`. That a hook payload carries `shell` was not captured, so that name is an assumption. |
| Copilot CLI | `bash`, `powershell` | Copilot 1.0.117: `copilot help hooks` shows the `preToolUse` matcher `bash\|powershell`, and its session state holds `bash` calls. `shell` is the name of a permission rule, not of a tool, so it is not listed. |

A `command` on any other tool, such as a file tool with an extra `command`
member, never gets the allowance. The names are the `shell_tools` method of
the `Client` trait.

## Session variables

A session names itself to the commands it runs through one variable per
client: `CLAUDE_CODE_SESSION_ID`, `KIRO_SESSION_ID` and
`COPILOT_AGENT_SESSION_ID`. For Copilot this is the variable its help
documents.

## Adding a client

A client is an adapter that implements the `Client` trait in
`src/clients/mod.rs`. `tokendealer setup` finds it through that trait alone, so
its code needs no change. Beyond the methods every adapter has, these have
defaults and are the ones `setup` asks:

| Method | What `setup` uses it for | Default |
| --- | --- | --- |
| `program_names` | The names the program may have on `PATH`; the first one found counts | `[program()]` |
| `version_args` | The arguments that make it print its version | `--version` |
| `default_home` | Where the client keeps its files when nothing names another place | the default of `client_dirs` |
| `home_siblings` | A name prefix and marker files for other directories the adapter can read, such as `.copilot-` | none |
| `discover_homes` | Every directory that exists: the default one, the one `dir_env` names, the siblings | built from the three above |
| `hook_files` | Where `install` writes entries of ours, to tell whether the hooks are in place | `hooks/tokendealer.json` |
| `accounts` | Logins the client's files already show, never secrets | none |
| `account_file` | The file `accounts` reads, for a pot's `require` entry | none |
| `limit_units` | The units a pot's `limit` may be in; none means `setup` asks no limit | none |

List only directories the adapter can really read. A new client also names its shell tools in `shell_tools`, which has no
default, so that a hand-over never allows a command on a tool it does not
know. It also needs a
`ClientKind` variant, which is the one place its name is added.

## Taking a client out again

See [uninstall.md](uninstall.md).
