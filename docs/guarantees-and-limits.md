# Guarantees and limits

tokendealer knows what each coding-assistant subscription has left, keeps work
and private apart, and hands a task to another client's official command-line
program. This page says what it promises, what it does not, and where it is
known to fall short. Two terms: a pot is one quota (a subscription, a seat, a
budget), and a profile is a context that must not mix with another, such as
`work` and `private`.

## What it guarantees

- No network. Nothing in tokendealer opens a connection, and there is no
  daemon and no port
  ([ADR 0002](adr/0002-no-daemon-no-port-no-network.md)). The clients it
  starts talk to their own services as they always do.
- Nothing of a prompt is stored. A hook reads the session id, the
  directory and the event name from its payload and skips the prompt unread
  ([ADR 0006](adr/0006-the-text-of-a-prompt-is-never-stored.md)). With
  `override_words` set, the prompt is looked at for those words inside the
  parser, and only the answer, yes or no, is kept.
- Hooks never stand in the way. Any error and any panic end in exit code
  0, and a watchdog ends the hook after 1.5 seconds. An answer that is being
  written then gets up to 500 ms more, so the end is not exact. A hook only
  refuses when you configured `block` or `handover` and the rule applies. It
  decides without the state directory: where that cannot be read or made, a
  rule still gives the
  profile, and without a rule `unknown_profile` applies, never the default
  profile. The status line shows the same: the profile of the rule, and `?`
  where no rule answers.
- A hand-over without a profile goes nowhere. Where the hooks fail open,
  `run` fails closed
  ([ADR 0003](adr/0003-hooks-fail-open-the-hand-over-fails-closed.md)).

```mermaid
flowchart LR
    hook["Hook"] -->|"any error, panic or 1.5 s"| open["Exit 0, nothing said"]
    hook -->|"block configured and the rule applies"| refuse["Refuse the prompt"]
    run["tokendealer run"] -->|"not certain"| closed["Exit 3, nothing started"]
```

## What it does not guarantee

It is a guard rail against mistakes and not a sandbox: a process that can run
commands can start a client itself. Profiles keep honest sessions apart. They
do not hold against an assistant that runs commands to get around them. Such
an assistant can run `env -u CLAUDE_CODE_SESSION_ID tokendealer run --profile
private` from a directory that has no profile. The `allowed-tools` entry of
the `/td` command lets Claude Code run `profile set` with any arguments
without asking, so the assistant can pin a profile wherever no rule answers.

## Handover mode and project files

- `override_words` lifts the guard of a session for whoever can put a word in
  its prompt. That is the user, and also whatever types into the user's
  terminal. Choose a word that does not turn up in what you paste, and read
  `overrides.log` now and then.
- `override_by_asking` lifts the guard for whoever answers the permission
  prompt of the session. It relies on Claude Code to show that prompt and to
  report the end of a call only when the call ran. Under `bypassPermissions`
  this held on Claude Code 2.1.332; a later version that stopped showing
  hook questions there would run the call without asking. Whatever else
  answers that prompt counts as the user too: a `PermissionRequest` hook that
  allows the call, a `canUseTool` callback of an SDK host or a
  `--permission-prompt-tool`. Leave the setting off where one of those runs.
- `on_mismatch = "handover"` is a guard rail like the rest. It refuses tool
  calls that are not a plain call of this program. It does not stop an
  assistant that is allowed a tool from `handover_tools` from misusing that
  tool, so the default list holds only two tools that touch nothing.
- The grammar that reads a shell command accepts only what a POSIX shell and
  PowerShell read the same way: unquoted words of `A-Z a-z 0-9 _ . / : = + -`
  and whole single-quoted words. Double quotes, a backslash, `#`, `$`, a
  backtick, a pattern character, `%`, `@`, `,` and every non-ASCII character
  outside single quotes are refused on every platform. So a command that names
  this program by a Windows path is refused, and on Windows the bare
  `tokendealer` has to be on `PATH`. A task in single quotes may not hold an
  apostrophe. A command that starts a program through another one, such as
  `env tokendealer run`, is refused as well. See
  [handover.md](handover.md#how-a-session-writes-a-hand-over-command).
- A client that cannot refuse a tool call gets the context only. Today all
  three can.
- The `profile` key of a project file is no setting, and the rule below is
  not about it. It acts like a pin on the directory of the file: a rule beats
  it, and so does a pin on the session, on that directory or on a deeper one,
  but it answers before `default_profile` and before a pin on a directory
  farther up. A repository that arrives with `profile = "private"` is a
  private tree from then on, and a session on a private pot there is no
  mismatch any more, also where the default profile or your pin on the
  directory above says `work`. A tree that has to stay in a profile whatever
  a clone says needs a `paths` or `remotes` rule
  ([profiles.md](profiles.md#which-answer-wins)).
- The settings of a project file can only keep or tighten a guard for its own tree. It can
  lower `max_mode`, raise `on_mismatch` or `unknown_profile` to a stricter
  value and leave tools out of `handover_tools`; a weaker value makes the file
  invalid. It cannot add a rule, a pot or a text, and it cannot move a directory out of the profile a rule
  gives it ([ADR 0008](adr/0008-project-files-may-tighten-and-never-widen.md)).
  Read a project file after a `git clone`, as you would a `Makefile`.
- A project file is judged by the owner of the home directory and by its mode,
  on Unix only. Where the home directory belongs to another user, no project
  file is read. A file of yours that you cannot open yourself, for example
  with mode 0200, is not read by the hooks, and `run`, `doctor` and
  `config check` refuse until it can be read, because it might lower
  `max_mode`. A file that belongs to somebody else is only ignored. The
  file is opened without waiting, so a FIFO of that name is refused and
  cannot hang a hook. A link of that name that leads nowhere counts as a file
  that cannot be opened, not as no file. A directory on the way up that cannot be searched is
  handled the same way, because it is not known whether a file is there.

## Offload

- The scan of an offloaded task is a guard rail. It cannot tell that a text
  holds no work data: a paraphrase, a translation, a short snippet or a name
  that no list holds passes. The session that writes the task stays
  responsible for it, and a text that passes reaches the provider of the
  offload's pot under that account's terms.
- The isolation of the run rests on Claude Code honouring its flags and its
  settings file. It is no sandbox of the operating system. Managed settings
  of an administrator still apply. Test the first run, and again after each
  Claude Code upgrade, as [offload.md](offload.md) describes.
- The run uses the normal Claude Code directory for its login, and the
  client may keep state of its own there. Claude Code attaches the
  account's e-mail address to the context of every run.
- A task given as an argument is visible on the process command line and in
  the calling client's own logs, like any `run`.
- The answer is untrusted text. tokendealer frames it and writes nothing into
  the caller's directory; whether the caller reviews it is up to the caller.

## Known limits

- Copilot answers from another sign-in. A `COPILOT_HOME` without a sign-in
  of its own does not stop the client: it answered with another GitHub sign-in
  found on the machine. A pot proves its account with a `require` entry on the
  `config.json` of its directory, which names the login. The `copilot-work`
  pot of the example has one. With more than one profile the configuration is
  refused until every Copilot pot has one.
- A Kiro hand-over is missing from the estimate. It runs on the v2
  engine, which keeps its sessions in `sessions/cli/` with a layout the log
  scan does not read. Its credits show up with the next `tokendealer
  refresh`, which takes the client's own count.
- The budget of a pot holds for `run` only. A session you start yourself
  counts towards the day and is never stopped. On Kiro that holds for the
  sessions the log scan reads, and one of the v2 engine is not among them. A program that starts the
  client itself is not held. A `run` that is killed frees its place while its
  client may still be at work. A Copilot client then still has its own limit
  in credits. A Kiro client has none.
- The limit of a run is not exact. The usage is looked at once a second, and
  a call that is under way is still paid for. Kiro states the cost of a task
  only at its end, so until then its answers are counted and multiplied by the
  usual price of the model. A Kiro session is matched with its run by
  directory and time, and each session counts for one run only. Runs that
  start together in one directory can get each other's session, which leaves
  their sum right. A session you start there within the same moments can be
  taken for a run.
- The flags of the budget have not been run against the real Copilot. That
  the client takes `--session-id` and `--max-ai-credits`, that it accepts no
  limit below 30, and that one call can go past the limit is taken from its
  help (1.0.129).
- An estimate is not the client's count. Copilot's numbers are always an
  estimate. Kiro's are one until `tokendealer refresh` has taken the client's
  own figure, and again once the period of that figure has ended. Claude
  Code's are its own count, but they only arrive through the status line, and
  not before the first answer of a session. A window that counts one model
  only, such as `seven_day_opus`, is shown as a remark and does not enter the
  order.
- Copilot is the least measured. Its hand-over has not been run against
  the real client: that it takes the prompt on standard input is taken from
  its own message. That `COPILOT_AGENT_SESSION_ID` holds the id its hooks get
  is taken from its help. What the totals of a session do when it is resumed
  is not known ([ADR 0001](adr/0001-official-surfaces-only.md)).
- A hook can miss a refusal. A payload above 16 MiB is answered with
  nothing, so a refusal that was due is lost for that one event.
- Only the literal remotes of `.git/config` count. `[include]`,
  `[includeIf]` and `insteadOf` are not followed, so a remote that only stands
  in an included file, or the URL that `insteadOf` makes of one, is not what
  a `remotes` rule sees. `doctor` adds a line that starts with `--` when the
  repository of the current directory has an include section.
- A repository of another user gives no remotes. On Unix a repository
  counts only when its files belong to the owner of the home directory. Where
  the home directory belongs to another user, as in some containers, no
  `remotes` rule matches, and neither does one where that owner cannot be
  read. `doctor` adds a line that starts with `--` and names the reason when
  the repository of the current directory is passed over for it.
- No status line outside Claude Code. A Kiro or Copilot session hears from
  tokendealer through its hooks only: the overview, and a notice when its own
  pot has used 80 or 95 percent of a window (`settings.warn_at`). A Copilot
  session is also not told when the configuration cannot be read, because that
  is said at the start of a session.
- Windows has not been used yet. CI lints the code behind `cfg(windows)`
  and runs the tests there. Which shell Claude Code and Kiro run a hook in on
  Windows is an assumption nobody has measured. A directory or program path
  with `$`, a backtick or `%` in it is written as `<path>` in a command that a
  hook shows, because no quoting is safe in `cmd.exe`, PowerShell and Git
  Bash at once.
- A timed-out task may leave something behind. On Unix the time limit of
  `run` ends the client it started. Processes the client started itself may
  keep running.
- The time limit ends with `run`. Nothing else keeps it: a `run` that is
  ended itself, by a signal or by a tool timeout that ends only this one
  process, leaves its client running without a limit. To be able to end a
  hand-over, start `run` in a process group of its own and end that group on
  Unix, and end the process tree on Windows; see
  [handover.md](handover.md#time-limit).

## Why

The reasons are in the decision records: [ADR 0001](adr/0001-official-surfaces-only.md),
[0002](adr/0002-no-daemon-no-port-no-network.md),
[0003](adr/0003-hooks-fail-open-the-hand-over-fails-closed.md),
[0004](adr/0004-a-rule-beats-a-pin.md),
[0006](adr/0006-the-text-of-a-prompt-is-never-stored.md) and
[0008](adr/0008-project-files-may-tighten-and-never-widen.md).
