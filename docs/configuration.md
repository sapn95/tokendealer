# Configuration

tokendealer keeps track of what each coding-assistant subscription has left,
and it keeps work and private apart. Both rest on one file. This page covers
where it lives, how to write it and what it checks. The two main parts of the
file have pages of their own: [profiles.md](profiles.md) and
[pots.md](pots.md).

## Where the file is

The quickest way to a first file is `tokendealer setup`, which finds the
clients on this machine, asks a few questions and writes it; see
[install.md](install.md#setting-up). To start from the commented example
instead, write it to where tokendealer looks for its configuration:

```sh
tokendealer config init
```

It creates the directory and the file and prints the path it wrote to,
followed by `written; edit it, then run: tokendealer config check`. On Unix
the file is readable by you alone, and so is a directory it had to create. A
file that is already there is not written over.

| What | Unix, macOS | Windows | Moved by |
| --- | --- | --- | --- |
| Configuration file | `~/.config/tokendealer/config.toml` | `%APPDATA%\tokendealer\config.toml` | `XDG_CONFIG_HOME` or `TOKENDEALER_CONFIG` |
| State directory | `~/.local/state/tokendealer` | `%LOCALAPPDATA%\tokendealer` | `XDG_STATE_HOME` or `TOKENDEALER_STATE` |

`tokendealer config path` prints the place on this machine. A value that is
not an absolute path is ignored, and Windows does not read the XDG variables.

## Check it

Edit the file: name your profiles and the remotes and directories that select
them, and keep one `[[pot]]` per subscription you have. Then let tokendealer
read it back:

```sh
tokendealer config check
```

It reads the file at `tokendealer config path`, not standard input, and prints
the profiles and pots it understood. The file is read strictly, so a key it
does not know is an error and a misspelt rule cannot go unnoticed.
`tokendealer config example` prints the commented example without writing it.

## The shape of the file

`examples/config.toml` in the repository shows every key there is, each below
a comment. The file starts with `version = 1` and has six kinds of table.

| Table | What it holds |
| --- | --- |
| `[settings]` | What hooks and `run` do |
| `[settings.texts]` | The sentences tokendealer says, which can be reworded |
| `[[profile]]` | A context that must not mix with the others; see [profiles.md](profiles.md) |
| `[[pot]]` | One quota; see [pots.md](pots.md) |
| `[pot.budget]` | How fast handed-over tasks may use the pot above it up, and on which models; see [pots.md](pots.md#the-budget) |
| `[offload]` | Offloading a task without work data to a pot of another profile; off by default, see [offload.md](offload.md) |

The keys of `[settings]`, with their defaults:

| Key | Meaning | Default |
| --- | --- | --- |
| `unknown_profile` | What a hook does when no rule and no pin names a profile: `ask`, `block` or `ignore` | `ask` |
| `default_profile` | A profile to assume in that case. It wins over `unknown_profile`. | not set |
| `on_mismatch` | What a hook does when a session runs on a pot its profile may not use: `warn`, `block`, `handover` or `ignore` | `warn` |
| `handover_tools` | The tools a session on the wrong pot may still use when `on_mismatch` is `handover`, by the names its client gives them | `["AskUserQuestion", "TodoWrite"]` |
| `override_words` | Words that lift the guard of one session when the user writes one in a prompt there; see [handover.md](handover.md#overriding-the-guard-for-one-session) | `[]` |
| `override_by_asking` | Put a tool call the guard would refuse to the user in the client's permission prompt; yes lifts the guard of the session. Claude Code only; see [handover.md](handover.md#asking-instead-of-a-word) | `false` |
| `brief` | Open each session with a short overview of the pots | `true` |
| `warn_at` | Say so once when the session's own pot has used this many percent of a window. Each value is 1 to 99. | `[80, 95]` |
| `run_timeout_secs` | Seconds a handed-over task may run, at least 1 | `900` |
| `max_mode` | The most a handed-over task may do: `read`, `write` or `full` | `read` |
| `run_metered` | Whether a pot that is paid per use may get a task without being named | `false` |
| `env_clear` | Variables taken away from every handed-over task | `AWS_*`, `ANTHROPIC_*`, `CLAUDE_CODE_USE_*`, `GOOGLE_*`, `GCLOUD_PROJECT`, `CLOUDSDK_*`, `AZURE_*`, `GH_*`, `GITHUB_ENTERPRISE_TOKEN` |
| `template` | The wrapper around a handed-over task. It must contain `{task}`. | see `examples/config.toml` |
| `offload` | Whether `run --offload` may be used at all; `[offload]` decides the rest. A project file may set it to `false` only. | `true` |

[handover.md](handover.md) explains `max_mode`, `run_metered`, `env_clear`,
`template`, and the `handover` value of `on_mismatch` with `handover_tools`.
[profiles.md](profiles.md) explains `unknown_profile`, `default_profile` and
`on_mismatch`.

An entry of `handover_tools` is one word of 1 to 128 characters. The default
holds two tools that do nothing outside the conversation: `AskUserQuestion`
puts a question to you, and `TodoWrite` keeps the assistant's own to-do list.
Neither reads or writes a file, starts a process or reaches a network. Kiro
and Copilot name their tools otherwise, so a session of theirs lists its own.

## Wording is configuration

The sentences tokendealer says live in `[settings.texts]`. Each has
placeholders of its own, and one it does not have is an error that
`tokendealer config check` names. The keys are `ask`, `block`, `block_notice`,
`mismatch`, `unknown_pot`, `threshold`, `handover`, `handover_block`,
`override_notice`, `override_ask`, `access_read`, `access_write` and `access_full`. The defaults are in `examples/config.toml`.
[ADR 0007](adr/0007-rules-and-wording-are-configuration.md) says why rules and
wording are not in the code.

## A project file

A file named `.tokendealer.toml` changes a few settings for the sessions of
one directory tree. Write a commented one into the current directory with:

```sh
tokendealer config init --project
```

The nearest file at or above a session's directory applies. The search stops
before your home directory and before the root, so a file in either is never
read. These are the only keys:

| Key | Meaning |
| --- | --- |
| `profile` | The tree belongs to this profile. It acts like a pin on the directory of the file, and a rule of the global configuration still beats it ([profiles.md](profiles.md)). The profile must exist in the global configuration. |
| `[settings]` `brief`, `warn_at` | Replace the global value for this tree. |
| `[settings]` `on_mismatch` | Only as strict as the global value or stricter, in the order `ignore`, `warn`, `handover`, `block`. |
| `[settings]` `unknown_profile` | Only as strict as the global value or stricter, in the order `ignore`, `ask`, `block`. |
| `[settings]` `handover_tools` | Only tools the global list names; a project may leave tools out. |
| `[settings]` `max_mode` | Only equal to or lower than the global value. |
| `[settings]` `offload` | Only `false`. |

With its settings a project may tighten a guard and never loosen one.
`profile` is not a setting of that kind. Where no rule of yours answers for
the tree, and no pin on the session, on the directory of the file or on a
deeper one, the file names the profile, also against `default_profile` and
against a pin on a directory farther up, and the mismatch guard then holds a
session to the profile the file names. A tree that has to stay in a profile
whatever a clone says needs a `paths` or `remotes` rule.

Anything else is an error that names the file and the line: pots, profiles,
rules, homes, `args`, `env`, `require`, `texts` and the rest of the settings.
A cloned repository is not to be trusted, and texts reach the model's
context ([ADR 0008](adr/0008-project-files-may-tighten-and-never-widen.md)).
`examples/project.toml` shows every allowed key.

On Unix the file is only read when it belongs to the owner of your home
directory and neither group nor others can write to it. Otherwise it is
ignored, and `tokendealer doctor` and `tokendealer config check` say why. A
file that may be read and is not valid is ignored by the hooks and refused by
`run` and `doctor`. So is one of yours that you cannot open, for example with
mode 0200: the hooks go on without it, and `run` stops, because the file may
lower `max_mode`. A file of another user is ignored everywhere. The file is
opened without waiting, so a FIFO of that name is refused. `tokendealer config check` and `tokendealer doctor` also
name the file that applies in the current directory and the keys it sets.

`install` reads the global configuration only, and it writes the tool hook
whatever that says. If a project file sets `on_mismatch = "handover"` and the
global one does not, the assistant is told on every prompt and tool calls are
refused, because the hook decides from the settings of the session's
directory.

## Names

A profile name or a pot id uses `a-z`, `0-9` and `-`, at most 32 characters. It
starts with a letter or a digit.

## See also

- [profiles.md](profiles.md) for how a directory or a session gets its profile.
- [pots.md](pots.md) for the pots and their order.
- [commands.md](commands.md) for every command.
- [offload.md](offload.md) for the `[offload]` table.
