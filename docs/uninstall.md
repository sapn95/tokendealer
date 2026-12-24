# Uninstall

How to take tokendealer out of a coding assistant, and then off the machine.
tokendealer wires itself into Claude Code, Kiro and GitHub Copilot CLI with
hook files, a status line and a `/td` chat command. `install --remove` undoes
exactly that.

## Take a client out

```sh
tokendealer install claude-code --remove           # show what would go
tokendealer install claude-code --remove --apply
```

For Claude Code this takes tokendealer's entries out of `settings.json` and
gives the status line back to the command that had it. For Kiro and Copilot it
deletes `hooks/tokendealer.json`. For every client it deletes the `/td`
command and its folder `skills/td`, unless the file there is not
tokendealer's. Every write that changes a `settings.json` leaves a backup of
the old file next to it, named `settings.json.tokendealer-backup-<unix time>`,
the removal included. A second backup within the same second gets `.1` behind
that name, the next `.2`, so none is written over. The install that creates
`settings.json` leaves no backup, because there was no file to keep.

A changed `settings.json` keeps its indentation, its line ends and its final
newline, so a pretty-printed file comes back byte for byte. The backup covers
the exceptions. A number is written as the parser holds it: `1e2` comes back
as `100.0`, and an integer beyond 64 bits as a float. A text is written with
the escapes JSON needs and no others: `\u00e9` comes back as `é` and `\/` as
`/`. Of a key that stood twice in one object only the last stays. A file in
another layout, with a list on one line or the whole file on one, is laid out
anew with one member to a line. A `hooks` object or a
`statusLine` entry that was there and empty is gone, and so is the `type` of a
status line that had no command.

A `settings.json` that is empty or starts with a byte order mark does not
hold a JSON object for `install`. It is refused and left as it is, as a file
with comments is.

## What install leaves alone

`install` does not touch the configuration file or the state directory
(`~/.local/state/tokendealer`, on Windows `%LOCALAPPDATA%\tokendealer`; it
moves with `XDG_STATE_HOME` or with `TOKENDEALER_STATE`). The state directory
holds readings, pins and session records. The first write creates it.
`doctor` creates it as well, because it tests whether the directory takes a
write, and a directory made for that test stays behind empty. A session record
that was not touched for seven days is removed by the next session start of
the same client, the pin of that session with it, and so are temporary files
older than an hour that a killed writer left in that directory. Copilot has no
session-start hook, so its records stay.

## Take it off the machine

To take tokendealer out completely:

1. Run `tokendealer install <client> --remove --apply` for every client, while
   the configuration is still in place. It says which client directories hold
   tokendealer's files.
2. Delete the configuration file and the state directory. `tokendealer config
   path` prints the first. See [configuration.md](configuration.md) for both
   places.
3. Remove the program: `cargo uninstall tokendealer`, or delete
   `~/.local/bin/tokendealer` after `make install`. If a package manager
   installed it, use that package manager's own remove command. The ways to
   install are in [install.md](install.md).

The `settings.json.tokendealer-backup-*` files stay next to `settings.json`
until you delete them.
