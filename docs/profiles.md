# Profiles

A profile is a context that must not mix with the others, such as `work` and
`private`. tokendealer decides which profile a session is in, tells the
session, and checks that the pot the session draws from belongs to that
profile. This page covers the rules that select a profile, pins, what happens
when nothing answers, and the `/td` chat command. The pots a profile may use
are in [pots.md](pots.md).

## Rules

Rules in the configuration select a profile:

```toml
[[profile]]
name = "work"
remotes = ["git.example.com/*"]
paths = ["~/work/*"]

[[profile]]
name = "private"
remotes = ["code.example.com/example-user/*"]
paths = ["~/src/*"]
```

`remotes` are globs on the `host/path` of a repository's remotes, whatever the
case. The remotes of every repository around the directory count, so a nested
clone or a submodule keeps those of the repository it lies in. They are read
straight from `.git`, so no `git` is started. A remote whose host and path,
with any user and password taken away, hold a blank, a character other than
letters, digits, `._~:/@%+-` and the brackets of an IPv6 address, or more
than 200 characters is dropped and matches no rule.

`paths` are globs on the directory a session runs in or on any directory
above it. A rule written through a symbolic link matches the directory behind
it, and `config check` says what it is matched as. `*` is any text, slashes
included, and `?` is one character. On Unix a backslash in a configured path,
or in the directory of a session, is part of a name: the directory
`~/work\evil` does not lie below `~/work`.

Some repositories are not asked at all, because another user of the machine
could have put them there. For a directory inside your home directory, a
repository whose top lies above the home directory does not count. A `.git`
in `/` or in the root of a drive, such as `C:\.git`, never counts. On Unix a
repository counts only when its `.git`, the git directory it points to, the
common directory and the config file belong to the owner of the home
directory.

Whether letter case counts in a `paths` rule follows the disk. On Windows it
never does. Elsewhere tokendealer asks the disk, for the directory in front of
the first wildcard, whether its spelling in upper and in lower case is the
same directory. Where it is, the whole rule is compared without regard to
case, so `~/src/Up*` covers `~/src/upper`. Where that cannot be told, case
counts: the directory is not there, or the system does not report a path in
the disk's spelling, as Linux does not for a directory that folds case.

## Which answer wins

The first answer wins, in this order:

1. A rule. Profiles are tried in the order written, each with its `remotes`
   and then its `paths`, so the stricter one goes first.
2. A pin on the session.
3. A pin on the directory, or on the nearest pinned directory above it. The
   `profile` of a [project file](configuration.md#a-project-file) counts as a
   pin on its own directory. The nearest answer wins, and where a pin and the
   file are on one directory, the pin does.
4. `settings.default_profile`, when it is set.

```mermaid
flowchart TD
    start["Directory and session"] --> rule{"A profile rule matches?"}
    rule -->|"yes"| done["That profile"]
    rule -->|"no"| sess{"Pin on the session?"}
    sess -->|"yes"| done
    sess -->|"no"| dir{"Pin on the directory or one above it?"}
    dir -->|"yes"| done
    dir -->|"no"| def{"default_profile set?"}
    def -->|"yes"| done
    def -->|"no"| none["No profile: unknown_profile decides"]
```

A rule beats a pin, and a pin that contradicts a rule is refused when it is
set. A pin is set with a command, and whoever can run a command can set one,
the assistant included ([ADR 0004](adr/0004-a-rule-beats-a-pin.md)).

The two kinds of rule do not rest on the same thing. A `paths` rule rests on
the configuration file alone. A `remotes` rule is evaluated on what stands in
`.git/config` of a repository you own, and a program that can run commands
as you can rewrite that file. What has to stay apart needs a `paths` rule, in
the profile that is written first.

## Pins

```sh
tokendealer profile show                   # which profile applies here, and why
tokendealer profile set private            # pin the current directory
tokendealer profile set private --dir ~/scratch
tokendealer profile unset --dir ~/scratch
tokendealer profile set private --client claude-code --session "$CLAUDE_CODE_SESSION_ID"
tokendealer profile unset --client claude-code --session "$CLAUDE_CODE_SESSION_ID"
```

The last two lines are about one session. Inside a Claude Code chat
`$CLAUDE_CODE_SESSION_ID` holds the id of that chat, so the first of them,
typed after `!`, pins the chat it is typed in. An empty id is refused. The
second takes back the pin of a session, which is the pin the assistant sets
after it has asked. Only the pin goes. What else tokendealer remembers about
the session stays. In a chat, `--this-session` can take the place of
`--session <id>`: it reads the id from the session variable of the client
named with `--client`, or without `--client` of the first client whose
variable holds one. That is what `/td` runs, below.

## When nothing answers

When no rule, no pin and no default answers, `settings.unknown_profile`
decides what a hook does:

- `ask` is the default. On every prompt until a profile is pinned, the
  assistant is told to ask you which profile applies and to record the
  answer with the command that pins it to the session. A run without a chat,
  such as `claude -p` or `copilot -p`, has nobody to ask. The assistant is
  told to choose no profile, do the task and say so at the end. For scripted
  runs, give the directory a `paths` rule or pin it with
  `tokendealer profile set <name> --dir <dir>`, or use `block` if such a run
  must not start at all.
- `block` refuses the prompt until you pin a profile. Kiro and Copilot
  cannot refuse a prompt. There it goes through with a notice that every tool
  call is refused until you pin a profile in a terminal, and the tool calls
  are refused. That needs a tool hook, which `install` writes only while a
  setting says `block` (or `on_mismatch` says `handover`). Run `install
  <client> --apply` again after switching, and `doctor` says so if you forget.
- `ignore` does nothing.

`settings.on_mismatch` (`warn`, `block`, `handover` or `ignore`) is the same
choice for a session that has a profile and draws from a pot that profile may
not use. `handover` tells the session on every prompt and refuses every tool
call that does not hand the task over; see [handover.md](handover.md).
Which pot a session draws from is told by the client's directory (`home`) and
by the pot's `when_env`, and for Kiro by `when_env` alone.

## In a chat: /td

`install` writes a chat command for every client, `skills/td/SKILL.md` in the
client's directory. Claude Code, Kiro and Copilot offer such a file as the
slash command `/td`:

- `/td` shows the pots of the chat's profile, best first.
- `/td <profile>` pins the profile to the open chat.
- `/td unset` takes the pin back.

Only you can start it. The assistant is told not to. The command runs
`tokendealer profile set <profile> --client <client> --this-session`, which
reads the id of the chat from the client's session variable
(`CLAUDE_CODE_SESSION_ID`, `KIRO_SESSION_ID`, `COPILOT_AGENT_SESSION_ID`), so
nobody has to look it up. Outside a chat, or where the variable holds no
usable id, `--this-session` is refused and nothing is pinned. Claude Code runs
the command without asking. Kiro and Copilot ask once, as for any command.

The file carries a line that marks it as tokendealer's. A `td` command of
another author is not written over: `install` stops and says so, and
`--remove` leaves that file alone. The command was tried on Claude Code
2.1.332, `kiro-cli` 3.6.2 and Copilot CLI 1.0.117 on macOS. On Windows it is
written for PowerShell in Kiro and Copilot and has not been run there.

With `unknown_profile = "block"`, `/td` cannot pin a profile while none is
set, because the command it runs is refused like any other. Pin the directory
in a terminal instead, with the command the refusal names. The file names the
profiles as they were at install time. Run `install <client> --apply` again
after you add or rename one, and `doctor` says when a `/td` file is out of
date.

## See also

- [configuration.md](configuration.md) for the file and its settings.
- [guarantees-and-limits.md](guarantees-and-limits.md) for what profiles do
  not hold against.
- [ADR 0004](adr/0004-a-rule-beats-a-pin.md) for why a rule beats a pin.
