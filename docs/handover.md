# Handing a task over

`tokendealer run` passes a bounded task to the official command-line program
of another subscription, and prints the answer. It works on pots and profiles:
a pot is one quota (a subscription, a seat, a budget) and a profile is a
context that must not mix with another, such as `work` and `private`. See
[pots.md](pots.md) and [profiles.md](profiles.md).

## Running a task

`run` passes a task to the best pot of the current profile that can take one
and prints the client's answer. The task follows `--`, or comes on standard
input when there is none. A task on standard input may be up to 16 MiB long.
A longer one is refused as a usage error.

```sh
tokendealer run -- summarise the open TODOs in this repository
tokendealer run --dry-run -- list the public functions in src/rank.rs
tokendealer run --mode write --pot kiro-work --timeout 300 -- add a test for the empty case
```

The options are `--profile`, `--pot`, `--mode`, `--timeout`, `--dry-run`,
`--model` and `--allow-expensive`.

## The flow

Where the hooks fail open, `run` fails closed. When it is not certain, it
refuses and starts nothing.

```mermaid
sequenceDiagram
    participant S as Calling session
    participant R as tokendealer run
    participant C as Config and state
    participant X as Client program of the pot

    S->>R: run -- task
    R->>C: read configuration, resolve profile, read pins
    alt no profile, wrong profile, no allowed pot or pins unreadable
        R-->>S: exit 3, "tokendealer:" and what to do
    else a pot is chosen
        R->>R: skip pots whose client is not on PATH, with executor = false, or metered
        R->>R: check --model against the stored list
        R->>R: check the budget of the pot, wait for a place
        R->>X: start by absolute path, no shell, mode flags, cleaned environment, task on stdin
        R->>X: end it when it uses more than it may
        X-->>R: answer
        R-->>S: answer and the client's exit code
    end
    Note over R,X: after run_timeout_secs: kill -TERM, then kill five seconds later, exit 124
```

## When the session is on the wrong subscription

A session can run on a pot its profile may not use, such as a work session on
a private subscription. With `on_mismatch = "warn"` the assistant hears about
it once and soon forgets. With `block` it cannot even run `tokendealer run` to
hand the work over. `handover` sits between the two:

- Every prompt of such a session gets the text `texts.mismatch` (or
  `texts.unknown_pot`) as context, not once. The prompt is not refused.
- Every tool call is refused with `texts.handover_block`, which names the pots
  the work may go to and the command to use, unless the call is allowed.
- A call is allowed when its tool is in `settings.handover_tools`, or when it
  is a shell call whose command line does nothing but run this program: its
  first word is the path this program runs from, the word the hooks name the
  program by when it leads to this program, or the bare `tokendealer`, the line
  passes the grammar below, and the command is on the list of commands further
  down. The bare word counts only when looking `tokendealer` up on the `PATH`
  of the session finds this same file, compared by canonical path. Another
  file of that name on `PATH` is another build, and then only the spelled-out
  forms count.

A call is a shell call only when two things hold: its tool is a shell tool of
the client that made the call, and its input has a `command` that is text. A
`command` member on any other tool does not count, so a file tool with an
extra `command` beside its own input is refused like any other tool. The
shell tools of each client are in [clients.md](clients.md#shell-tools). A tool
name that is not on that list never gets the allowance, whatever its input
says, and names are compared exactly, with case. The command line is read by a
strict grammar (`src/commandline.rs`), not by a lexer that imitates a shell. The
client may run a POSIX shell or PowerShell, and the two read the same
characters differently, so only a form that both read the same way is
accepted. Nothing is executed or expanded.

A command is words separated by spaces or tabs. Each word is one of two
things:

- **Unquoted**, made only of `A-Z a-z 0-9 _ . / : = + -`. Every other
  character is refused, so is any non-ASCII character, and so is `--%`.
- **Single-quoted**, as a whole word: `'...'`. Inside, there is no `'`, none
  of the typographic single quotes U+2018 to U+201B, and no control
  character except a line feed and a tab, so a task of several lines works.
  The closing quote must be followed by a space, a tab or the end of the
  command. A quoted word that is exactly `--%` is refused too, because
  PowerShell acts on it even in quotes.

Double quotes are not accepted at all. The first word is the program and may
not be quoted: in PowerShell a quoted first word is a string, not a command.
It is the path this program runs from or the word the hooks name the program
by, when that holds plain characters only, or the bare `tokendealer` when
`PATH` leads to this program.

## Which commands a session may run

Running this program is not enough of a limit. `statusline --chain-b64` runs
a shell command, and `install`, `config init` and `profile set` write files. So
after the grammar, the words are read with the real command line definition
(the same parser `tokendealer` itself uses), and the subcommand it finds has
to be on this list:

| Command | Why it is allowed |
| --- | --- |
| `run` | It is the hand-over. It takes the options clap defines for it and the task after `--`. `settings.max_mode` still limits the task. |
| `status` | Shows where the tasks of the profile can go. |
| `next` | Shows the pot to turn to. |
| `models` | Lists the models `run --model` accepts. |
| `doctor` | Shows what is wrong with the setup. |
| `--version`, `--help`, `-h`, `help` | They print text and change nothing. |

Everything else is refused, and so is a command line the parser does not
accept, such as an unknown option or an option that conflicts with another.
In particular:

- `statusline` and `hook` run what a client or a caller gives them.
- `install`, `setup` and `config` in every form write files.
- `refresh` writes readings.
- `profile` in every form is refused: a session must not pin itself out of the
  refusal. A rule beats a pin, but a tree that is held by a pin alone could
  otherwise be left.

The program has no global option, so none can redirect the configuration or
the state. The list is the constant `HANDOVER_COMMANDS` in `src/cli/allow.rs`.

No other part of the program allows commands of itself. A session without a
profile under `unknown_profile = "block"` has every tool call refused, so the
user records the answer with `profile set` in their own terminal.

## Overriding the guard for one session

Sometimes the work has to happen in the session on the wrong subscription
anyway: a token that runs out in ten minutes, a client that cannot reach what
the task needs. For that, `settings.override_words` names words that lift the
guard of one session:

```toml
[settings]
on_mismatch = "handover"
override_words = ["override"]
```

When the user writes one of the words in a prompt of a session that is
outside its profile, that session is let alone until it ends:

- Its tool calls go through, and its prompts no longer get the mismatch text.
  It hears `texts.override_notice` once instead.
- The override holds in `block` mode as well, and the prompt that carries the
  word is not refused. With `on_mismatch = "ignore"`, or on a pot the profile
  may use, there is nothing to lift and nothing is logged.
- Every override is one line in `overrides.log` in the state directory, and
  so is every tool call that goes through because of it: the time, the
  client, the session id, the profile, the pot and, for a call, the tool's
  name. Nothing of the prompt or of the tool input is in it. A log above
  1 MiB is moved to `overrides.log.1`.
- An override that cannot be logged is not given. Neither is one in a session
  without an id: there would be no record to hold it.
- It ends with the session record, which goes seven days after the last
  prompt. `profile unset` does not end it; a new session starts guarded.

Only the prompt counts. The hook looks for the word in the `prompt` member of
a prompt event and nowhere else, so a file the assistant reads or the output
of a tool cannot lift the guard. A word counts as a word of its own, without
regard to case: `override` is found in `Override!`, not in `overrides`. A
vowel with a combining diaeresis counts as the same vowel written as one
character. What the user pastes into a prompt is part of it, and so is text
another program types into the terminal of the session. The words are letters
only, 3 to 32 of them, and the list is empty by default. A project file cannot
set it.

### Asking instead of a word

With `settings.override_by_asking = true` the user does not have to know a
word. A tool call the guard would refuse is put to the user instead, in the
permission prompt of the client, with `texts.override_ask` as the question:

```toml
[settings]
on_mismatch = "handover"
override_by_asking = true
```

- Yes runs the call and lifts the guard of the session, as a word does. The
  log line says `by=dialog`, where a word gives `by=word`.
- No refuses the call. The next call that the guard would refuse is put to
  the user again.
- Only Claude Code can ask. Kiro and Copilot refuse the call as before, and
  a word still works there.
- Claude Code 2.1.332 shows the question also under
  `--dangerously-skip-permissions`. Under `claude -p` nobody can answer, so
  the call is refused.
- The assistant cannot answer the question. tokendealer learns the yes from
  the client: Claude Code reports the end of a tool call (`PostToolUse`,
  `PostToolUseFailure`) only when the call ran, and the id of the call ties
  it to the question. Run `tokendealer install claude-code --apply` after
  turning the setting on, because those two hooks are only installed then.
- The record keeps the ids of the last eight calls asked about and drops the
  oldest, so refused questions never stop the next one. The call that was
  let through is logged like every call after it.
- A call without an id or a tool name, a session without an id, or a session
  record that cannot be written is refused and not asked about. So is
  `SubagentHandback`, which Claude Code decides itself in auto mode.
- In `block` mode a prompt is still refused, so the setting only reaches
  tool calls there. A project file cannot set it.

## How a session writes a hand-over command

Write the task in single quotes and leave out apostrophes. Put no backslash,
backtick, dollar sign, quote or shell operator outside the quotes. Name the
program as `tokendealer`.

Allowed:

```sh
tokendealer run -- 'summarise the open TODOs'
tokendealer run --pot kiro-work --mode write -- 'Fix the build.
Then run the tests.'
tokendealer run -- 'fix the test; then stop'
```

The `;` in the last command is inside the quotes, so it is text.

Refused:

```sh
tokendealer run -- "fix the test"
tokendealer run -- fix the test; rm -rf build
tokendealer run -- 'it's broken'
tokendealer run -- $(cat task.txt)
```

In order, they are refused for double quotes, a second command after `;`, an
apostrophe in the task and a command substitution. Do not add a `# comment` to
a command: the grammar refuses a `#` outside quotes.

An apostrophe in the task has to be written another way, such as "does not"
for "doesn't".

On Windows the program has to be on `PATH` as `tokendealer`. The path of the
executable holds backslashes, which the grammar refuses, so a command that
names the program by its path is not allowed there. Whenever no plain word
names this program, which also happens when another build of `tokendealer`
stands first on `PATH`, the refusal text and the last line of the brief end
with a note that `tokendealer` has to be put on `PATH`, or linked there. They
do not present a command that cannot start.

The default `texts.handover_block` and `texts.handover` show their example in
this form. A text you write yourself should too.

A client that cannot refuse a tool call gets the context only. The command is
looked at in memory and is never stored or printed
([ADR 0006](adr/0006-the-text-of-a-prompt-is-never-stored.md)).

`install` always writes the tool hook: a `PreToolUse` entry for Claude Code
and Kiro, a `preToolUse` one for Copilot. The hook reads the settings that
hold for the session's directory, so a project file that sets
`on_mismatch = "handover"` is enough, and no new `install` is needed. Where
nothing is refused the hook answers nothing and writes nothing. A hook before
every tool call starts one process per call, which is the price.

## Modes

The mode says how much the task may do, and the default is `read`:

| Mode | Allows | Claude Code | Kiro | Copilot |
| --- | --- | --- | --- | --- |
| `read` | read and search files | `--permission-mode manual --tools Read,Grep,Glob` | `--trust-tools=fs_read,grep,glob` | `--deny-tool=shell --deny-tool=write` |
| `write` | also create and edit files | `--permission-mode acceptEdits --tools Read,Grep,Glob,Edit,Write` | `--trust-tools=fs_read,fs_write,grep,glob` | `--allow-tool=write --deny-tool=shell` |
| `full` | commands included | nothing added, the client's own settings apply | `--trust-all-tools` | `--allow-all-tools` |

`settings.max_mode` is `read` unless you raise it, and `run` refuses a higher
`--mode`, so a `run --mode write` command needs `max_mode = "write"`. A
[project file](configuration.md#a-project-file) can lower `max_mode` for its
tree and never raise it. The limit of the session that hands a task over
counts as well: when a session works in a tree whose project file lowers
`max_mode`, it cannot hand a task to another directory with a higher mode, so
the task gets the lower of the two limits. `run` reads the file of the task's
directory, and a
file that may be read and is not valid stops the task, and so does one of
yours that cannot be opened, for example with mode 0200. The same holds for
the directory the calling session works in, when that is another one, and for
a directory on the way up that cannot be searched, because then it is not
known whether a file is there.

A Kiro task runs on the client's v2 engine. On `kiro-cli` 3.6.2 the v3 engine,
started without a terminal, built its list of tools before the MCP servers
that run as local programs had answered, so a task saw none of them. v2 waits
for them. On v2 a `read` task read a file and was refused both writing one and
running a command. `fs_write` creates and edits files. Deleting one needs a
command, which only `full` allows. That a `write` task cannot delete was not
tried. The sentence a writing task is told about its access
(`texts.access_write`) still says, for every client, not to delete files and
not to run commands. On Kiro and Copilot `full` trusts every tool, whatever
the client's own settings say.

## Extra arguments and tools of a pot

A pot's `args` may only carry a few flags, each with its value, so they cannot
switch off the mode's own flags. A settings file or an agent file that a pot
names can still grant tools. It is the pot owner's, and tokendealer does not
read it.

- Claude Code: `--model`, `--fallback-model` and `--settings` with the
  absolute path of a settings file, or one that starts with `~/`. A relative
  path, which the task's directory would decide, and inline JSON are
  refused, and so is `--settings=~/...` in one word: `~` is expanded only in
  an argument of its own, so write `--settings` and the path as two entries.
- Kiro: `--agent` and `--model`.
- Copilot: `--model` and `--agent`.

A flag may be written as `--flag value` or as `--flag=value`, and a value
must not start with `-`. `config check` refuses every other entry: another
flag, a short flag, a flag without its value, and a word that is not the
value of the flag before it.

A Kiro pot can name MCP tools that a task may use without asking in `read` and
`write` mode, one tool per entry, written `@server/tool`:

```toml
read_tools = ["@example-tracker/get_issue", "@example-tracker/search"]
```

tokendealer cannot tell what a tool does, so list only tools that read. An
entry without a tool name, with a wildcard or with a comma is refused, and so
is `read_tools` on a pot of another client.

A Kiro pot may name an agent file in its `args`, as in
`args = ["--agent", "~/agents/example.json"]`. An agent file can grant tools
of its own, and tokendealer does not read it. What it grants is the
responsibility of whoever writes the pot.

## How the client is started

The client is found on `PATH` and started by its absolute path, without a
shell, with the prompt on standard input. The task is wrapped in
`settings.template`, which tells the client that nobody will answer questions,
where it works and what its access is.

Before the client starts, its environment loses every variable that chooses an
account, of all three clients, and the variables through which a client's
session names itself to the commands it runs (`CLAUDE_CODE_SESSION_ID` and
seven more of Claude Code, `KIRO_SESSION_ID`, `COPILOT_AGENT_SESSION_ID`).
`COPILOT_ALLOW_ALL` goes too, because it would lift the limits of the mode. So
does what `settings.env_clear` lists, by default `AWS_*`, `ANTHROPIC_*`,
`CLAUDE_CODE_USE_*`, `GOOGLE_*`, `GCLOUD_PROJECT`, `CLOUDSDK_*`, `AZURE_*`,
`GH_*` and `GITHUB_ENTERPRISE_TOKEN`. A token of one profile cannot ride along
into the other that way. A pot gets a variable back by naming it in
`env_pass`, or sets one with `env`. A Copilot pot that relies on
`GH_CONFIG_DIR` has to say so. Two kinds of variable cannot come back:
`COPILOT_ALLOW_ALL`, and the variables through which a session names itself.
`config check` refuses them in a pot's `when_env`, `env` and `env_pass`, and
an `env_pass` prefix such as `COPILOT_*` that covers one of them as well.
An `env_pass` prefix that covers tokendealer's own variables, such as
`TOKEN*`, is refused too, so a task cannot inherit `TOKENDEALER_CONFIG`. A
pot's `home` has to be an absolute path or start with `~/`.
[ADR 0001](adr/0001-official-surfaces-only.md) has the command line of
each client and the reason for each list.

## Time limit

A task may run for `settings.run_timeout_secs`, 900 by default. `--timeout`
can shorten that and not extend it, and `--timeout 0` is refused as a usage
error. A task that runs out of time is asked to end with `kill -TERM` and
killed five seconds later if it is still running. Where neither `/bin/kill`
nor `/usr/bin/kill` exists, `/bin/sh` is asked for the `kill` it has built
in, and without a shell as well the task is killed at once. On Windows
`taskkill /T /F` ends it. `run` then exits with 124. Otherwise it exits with
the client's own code.

The limit is kept by `run` itself, for as long as `run` is alive. A `run`
that is ended from outside, by a signal or by a tool timeout that ends this
one process, ends at once and leaves the client running with nobody to stop
it. On Unix the client stays in the process group `run` is in, and `run`
makes no group of its own: that group is the one of whatever started it. So
whoever wants to be able to end a hand-over starts `run` in a group of its
own and ends that group. On Windows it is the process tree that has to be
ended, as `taskkill /T` does.

On Unix the time limit ends the client that `run` started and nothing else.
Processes the client started itself may keep running. The client stays in
the terminal's process group, so that Ctrl-C reaches it. The same holds for
the usage command of `refresh` and the model list of `models`. Only the
chained status line command runs in a process group of its own. When it runs
out of time the whole group is ended, first with `kill -TERM` and then with
`kill -KILL`, except what moved to another group itself. A chained command
that touches the terminal, such as `stty`, is stopped by the system as a
background job would be, and shows nothing until its time is up.

## The budget of a pot

A quota for a month can be gone in minutes when several tasks run on a large
model. So a Kiro or Copilot pot has a budget for the tasks handed to it, also
when the configuration does not mention one. The keys of `[pot.budget]` and
their defaults are in [pots.md](pots.md#the-budget).

Before a task starts, `run` says on standard error what the pot has left and
what the task is likely to use, and afterwards what it did use:

```text
budget: copilot-work has 980 of 1000 credits left, 60 of 80 for today; a run on example-small uses about 10 credits by the last 3 runs on it, and this one is ended at 40
budget: the run on copilot-work used 8.4 credits
```

The estimate is the average of the last five measured runs on that model
within a week. Before there is one, it is a guess by the size of the model.
`run` refuses with exit code 3 when the estimate is above the limit for one
run, or above what is left of the hour, the day, the month or the allowance
for expensive models. The refusal has the numbers and names a cheaper model or
another pot.

A model that counts as expensive needs `--allow-expensive`:

```sh
tokendealer run --pot copilot-work --model claude-opus-5.5 --allow-expensive -- 'the task'
```

**Several runs at once.** Only one task at a time runs on a Copilot pot, and
four on a Kiro pot, unless `max_parallel` says otherwise. A further `run`
waits for a place, says so once, and gives up with exit code 3 when its own
time limit has passed. The time limit of the task starts when the task does.
When several calls start together and no run on the model has been measured
within the last hour, one goes ahead and the others wait until it has
finished. Its real cost then decides how many of them the budget still holds.

**A run that costs too much.** `run` looks at the usage the client logs once
a second and ends the client when it has used more than it may. That is exit
code 3, and what was printed so far is not a finished answer. Copilot also
gets the limit as `--max-ai-credits` and stops itself. The call that is under
way is still paid for, so a run can end a little above its limit.

A run whose cost cannot be read counts with its estimate. A client that fails
before it opens a session, for example without a sign-in, counts nothing.

## When run refuses

`run` refuses whenever it is not certain, with exit code 3 and a sentence on
what to do about it: no profile applies, the task's directory belongs to
another profile than the session that asks, the pot is not for the profile or
its `require` entry does not hold, the task was started from inside a
handed-over task, the budget of the pot does not hold the task, or the pins
cannot be read
([ADR 0003](adr/0003-hooks-fail-open-the-hand-over-fails-closed.md) has
the whole list). `--profile` decides only where the directory has no profile
and no session is calling. A calling session is known by the variable its
client sets, for Copilot the `COPILOT_AGENT_SESSION_ID` its help documents.

Without `--pot`, a pot is passed over when its client is not on `PATH`, when
it has `executor = false`, and when it is metered while `settings.run_metered`
is off. If that leaves no usable pot, the refusal says when the next one
resets and why each was left out.

## Dry run

`--dry-run` starts nothing and prints four lines: the pot and profile, the
program with its arguments, and the names of the variables it would get and
lose. A fifth, `keeps:`, follows when the pot passes a variable on. It never
prints the prompt or the value of a variable. The line about the budget goes
to standard error, and a task the budget refuses is refused here too. The
session id and the limit a real Copilot run gets are not among the arguments
shown.

## Choosing the model

The session that hands a task over decides which model the task needs. A task
without `--model` runs on the `default_model` of the pot's budget. Where that
is not set either, the client chooses, and tokendealer cannot tell whether its
choice is an expensive one.
`tokendealer models` lists, pot by pot, what each client offers:

```sh
tokendealer models                  # every pot
tokendealer models kiro-work --json
tokendealer run --pot kiro-work --model claude-sonnet-5.5 -- review src/rank.rs
```

```text
kiro-work (kiro): auto (default, 1x credits), claude-sonnet-5.5 (1.3x credits), claude-haiku-4.5 (0.4x credits)
claude-private (claude-code): fable (alias), opus (alias), sonnet (alias)
copilot-work (copilot): claude-sonnet-5.5, gpt-6.2-sol, …
```

The lists come from the clients themselves and ask no model anything. Kiro
prints its models with their credit multiplier
(`kiro-cli chat --list-models --format json`). Copilot names the models it
knows in `copilot help config`. That list is the client's, and a seat may not
offer all of them. Claude Code lists nothing, so its aliases from
`claude --help` are shown. It also takes a model's full name. Kiro's and
Copilot's lists are stored, and `run --model` then refuses a name the stored
list does not have, so a typo fails before anything starts. A stored list
only changes when `tokendealer models` runs again, so a model the client
added since is refused until then. Before `models` has run for a pot, a name
is passed on without that check. `--model` needs `--pot`, because a model
name means something to one client only, and it is refused for a pot whose
`args` already pick a model and for a name that starts with `-`. The default
brief points at `tokendealer models` when a task can go elsewhere.

## Exit codes

`run` passes the client's exit code through, so 1 to 5 and 124 can come from
the client as well as from tokendealer. Only a line on standard error that
starts with `tokendealer:` marks tokendealer's own refusal or failure. See
[commands.md](commands.md) for the full list.

## See also

- [offload.md](offload.md) for `run --offload`, which hands a task without
  work data to a pot of another profile, isolated.
- [clients.md](clients.md) for what each client supports.
- [guarantees-and-limits.md](guarantees-and-limits.md) for what the hand-over
  does not promise.
- [ADR 0003](adr/0003-hooks-fail-open-the-hand-over-fails-closed.md).
