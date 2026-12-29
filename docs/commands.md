# Commands

Every `tokendealer` command, and what its exit code means. tokendealer knows
what each coding-assistant subscription (a pot) has left, keeps work and
private apart (profiles), and hands a task to another client's official
command-line program.

## The commands

| | |
| --- | --- |
| `tokendealer status [--all\|--profile <name>] [--json]` | The pots, what is left, when it resets, and the order |
| `tokendealer next [--profile <name>]` | The first usable pot in that order: the subscription to turn to |
| `tokendealer profile [show\|set <name>\|unset]` | Which profile applies here and why, pin one, or take a pin back; `--this-session` pins the chat the command runs in |
| `tokendealer run [options] [-- <task>]` | Hand a task to the best pot that can take one and print its answer |
| `tokendealer run --offload --data-free [-- <task>]` | Offload a task without work data to the pot of `[offload]`, isolated; see [offload.md](offload.md) |
| `tokendealer offload clean [--all]` | Remove the directories of finished offloads |
| `tokendealer offload markers [--scan <dir>] [--profile <name>] [--apply]` | Collect the words an offloaded task must not hold, and write them into `[offload]`; prints counts only |
| `tokendealer refresh [<pot>...]` | Ask the clients themselves how much is used |
| `tokendealer models [<pot>...] [--json]` | The models each pot's client offers, for `run --model` |
| `tokendealer install <client> [--apply] [--remove]` | Show the hook files a client needs, write or remove them |
| `tokendealer setup [--yes] [--dry-run] [--force] [--scan <dir>]` | Find the clients on this machine, ask a few questions, write the configuration, offer the hook install and end with the `doctor` summary |
| `tokendealer doctor` | Check configuration, state, clients and hook files; exits 1 when a check fails. A line that starts with `--` is a note and fails nothing |
| `tokendealer config path\|example\|init\|check` | Work with the configuration file. `init --project` writes a commented `.tokendealer.toml` into the current directory, and `check` also says which project file applies there |
| `tokendealer hook <client> [<event>]` | Started by a client's hook |
| `tokendealer statusline` | Started by Claude Code for its status line |

The options of the subcommands:

| Command | Options |
| --- | --- |
| `status` | `--json`, `--profile <name>`, `--all` (not together with `--profile`) |
| `next` | `--profile <name>` |
| `profile show` | `--dir <dir>` |
| `profile set <name>` | `--dir <dir>`, or `--session <id>` with `--client`, or `--this-session` (with `--client`, or without it) |
| `profile unset` | the same as `set`, without a name |
| `run` | `--profile`, `--pot`, `--mode read\|write\|full`, `--timeout <seconds>`, `--dry-run`, `--model` (needs `--pot`), `--allow-expensive` (for a model the pot's budget counts as expensive), `--offload` with `--data-free` and `--keep`; with `--offload` the mode is `write` unless `--mode read` |
| `models`, `refresh` | pot ids; all pots when left out. `models` also takes `--json` |
| `install <client>` | `--apply`, `--remove` |
| `setup` | `--yes` (ask nothing, take every default), `--dry-run` (write nothing), `--force` (replace a configuration, keeping a backup), `--scan <dir>` (where to read git remotes from) |
| `statusline` | `--chain-b64 <command>`, which `install` writes |

The clients are `claude-code`, `kiro` and `copilot`. `hook` and `statusline`
read their input on standard input and are started by the client, not by a
person. For what each command does, see [profiles.md](profiles.md),
[pots.md](pots.md), [handover.md](handover.md), [clients.md](clients.md) and
[configuration.md](configuration.md) and [offload.md](offload.md).

## Exit codes

Exit codes tell a refusal from a broken installation. `doctor` is the
exception: without a usable configuration it says so in its report and exits
with 1. Otherwise:

| Code | Meaning |
| --- | --- |
| 1 | a file could not be read or written |
| 2 | the command line cannot be used as given |
| 3 | a rule refused the request |
| 4 | the configuration is missing or invalid |
| 5 | a client is missing or failed |
| 124 | `run`: the task ran out of time |

`run` also exits with 3 when the budget of the pot does not hold the task, and
when it ended the client because the task used more than it may. In the second
case the client may have printed a part of its answer.

`run --offload` exits with 5 when the client failed or called its answer an
error; nothing of the answer is printed then.

`setup` exits with 3 when a configuration is there and `--yes` was given
without `--force`, and with 2 when it is started without a terminal and
without `--yes`. When a hook install at its end failed, `setup` exits with
the exit code of that install, the first one where several failed: 4 for a
`settings.json` that cannot be read as JSON. When no install failed and a
`doctor` check at its end did, it exits with 1.

`run` passes the client's exit code through, so 1 to 5 and 124 can come from
the client as well as from tokendealer. Only a line on standard error that
starts with `tokendealer:` marks tokendealer's own refusal or failure. Lines
that start with `budget:` say what a run may use and has used. A
client ended by a signal gives 128 plus the signal's number. On Windows an
exit code above 255 becomes 1, so that it cannot read as success.
`run --dry-run --pot <pot>` fails with 5 like the real run when the pot's
client is not on `PATH`.

Hooks are different. Any error and any panic in `hook` and `statusline` end in
exit code 0; see [guarantees-and-limits.md](guarantees-and-limits.md).
