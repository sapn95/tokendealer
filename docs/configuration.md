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
a comment. The file starts with `version = 1` and has four kinds of table.

| Table | What it holds |
| --- | --- |
| `[settings]` | What hooks and `run` do |
| `[settings.texts]` | The sentences tokendealer says, which can be reworded |
| `[[profile]]` | A context that must not mix with the others; see [profiles.md](profiles.md) |
| `[[pot]]` | One quota; see [pots.md](pots.md) |

The keys of `[settings]`, with their defaults:

| Key | Meaning | Default |
| --- | --- | --- |
| `unknown_profile` | What a hook does when no rule and no pin names a profile: `ask`, `block` or `ignore` | `ask` |
| `default_profile` | A profile to assume in that case. It wins over `unknown_profile`. | not set |
| `on_mismatch` | What a hook does when a session runs on a pot its profile may not use: `warn`, `block` or `ignore` | `warn` |
| `brief` | Open each session with a short overview of the pots | `true` |
| `warn_at` | Say so once when the session's own pot has used this many percent of a window. Each value is 1 to 99. | `[80, 95]` |
| `run_timeout_secs` | Seconds a handed-over task may run, at least 1 | `900` |
| `max_mode` | The most a handed-over task may do: `read`, `write` or `full` | `read` |
| `run_metered` | Whether a pot that is paid per use may get a task without being named | `false` |
| `env_clear` | Variables taken away from every handed-over task | `AWS_*`, `ANTHROPIC_*`, `CLAUDE_CODE_USE_*`, `GOOGLE_*`, `GCLOUD_PROJECT`, `CLOUDSDK_*`, `AZURE_*`, `GH_*`, `GITHUB_ENTERPRISE_TOKEN` |
| `template` | The wrapper around a handed-over task. It must contain `{task}`. | see `examples/config.toml` |

[handover.md](handover.md) explains `max_mode`, `run_metered`, `env_clear` and
`template`. [profiles.md](profiles.md) explains `unknown_profile`,
`default_profile` and `on_mismatch`.

## Wording is configuration

The sentences tokendealer says live in `[settings.texts]`. Each has
placeholders of its own, and one it does not have is an error that
`tokendealer config check` names. The keys are `ask`, `block`, `block_notice`,
`mismatch`, `unknown_pot`, `threshold`, `handover`, `access_read`,
`access_write` and `access_full`. The defaults are in `examples/config.toml`.
[ADR 0007](adr/0007-rules-and-wording-are-configuration.md) says why rules and
wording are not in the code.

## Names

A profile name or a pot id uses `a-z`, `0-9` and `-`, at most 32 characters. It
starts with a letter or a digit.

## See also

- [profiles.md](profiles.md) for how a directory or a session gets its profile.
- [pots.md](pots.md) for the pots and their order.
- [commands.md](commands.md) for every command.
