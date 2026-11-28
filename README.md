# tokendealer

**Knows what each coding-assistant subscription has left, keeps work and
private apart, and hands a task to another client's official command-line
program.**

Three subscriptions are three quotas, each on a clock of its own. Claude Code
counts a five-hour and a seven-day window, Kiro counts credits per month, and
GitHub Copilot counts credits or premium requests per month. What a flat-rate
plan has left at its reset is paid for and gone. Some of the subscriptions
belong to an employer and the others do not, and a session that draws from the
wrong one mixes the two.

tokendealer calls each quota a pot. It reads what a pot has left from files
the clients keep on this machine, puts the pots in the order to use them so
that nothing paid for expires unused, tells every session which profile it is
in and whether its pot belongs to that profile, and can pass a bounded task to
the client of another pot.

It uses the clients as they are, through their documented hooks, their
documented flags and the files they write. It opens no network connection,
touches no credential and keeps nothing of a prompt. It does not make one
client run on another vendor's subscription;
[ADR 0001](docs/adr/0001-official-surfaces-only.md) says why that idea was
dropped.

## Install

| System | Command |
| --- | --- |
| macOS, Linux | `brew install sapn95/tap/tokendealer` |
| macOS, Linux | `curl -fsSL https://github.com/sapn95/tokendealer/releases/latest/download/install.sh \| sh` |
| Windows | `winget install sapn95.tokendealer` |
| Windows | `scoop bucket add sapn95 https://github.com/sapn95/scoop-bucket; scoop install sapn95/tokendealer` |
| Windows | `choco install tokendealer` |
| Arch Linux | `yay -S tokendealer-bin` |
| Debian, Ubuntu | `sudo apt install ./tokendealer_<version>-1_amd64.deb`, from the release |
| Fedora, RHEL | `sudo dnf install ./tokendealer-<version>-1.x86_64.rpm`, from the release |
| any, with Rust | `cargo binstall tokendealer`, or `cargo install --locked tokendealer` to compile |

The script puts the program into `~/.local/bin` and refuses an archive whose
checksum does not match the release's `SHA256SUMS`. `TOKENDEALER_BIN_DIR`
picks another directory, `TOKENDEALER_VERSION=v0.1.1` another release.

Each [release](https://github.com/sapn95/tokendealer/releases) also has the
plain archives for Linux, macOS and Windows on x86-64 and ARM64. The Linux
binary is linked statically against musl and runs on any distribution, the
Windows one carries its C runtime. GitHub attests where every file was built:

```sh
gh attestation verify tokendealer-v0.1.1-aarch64-apple-darwin.tar.gz -R sapn95/tokendealer
```

The binaries are not signed. macOS keeps a program that a browser downloaded
from starting until you allow it; one fetched by a package manager, `curl` or
`gh release download` starts as it is.

From a checkout, with Rust 1.100, `make install` builds the program into
`~/.local/bin`.

### How a release reaches each package manager

A tag `v*` runs `.github/workflows/release.yml`. It publishes the GitHub
release and then hands it on. Homebrew and Scoop come without a step:
[sapn95/homebrew-tap](https://github.com/sapn95/homebrew-tap) and
[sapn95/scoop-bucket](https://github.com/sapn95/scoop-bucket) look for new
releases on a schedule. The others each need an account and do nothing until
it is set up in the repository:

| Package manager | Repository setting | Set up once |
| --- | --- | --- |
| crates.io | variable `PUBLISH_CRATE=true` | publish the first version by hand, then add this workflow as a trusted publisher |
| winget | secret `WINGET_TOKEN` | a classic token with `public_repo`; the first version goes in by hand with `komac new` |
| AUR | secret `AUR_SSH_KEY` | an AUR account with the public half of that key |
| Chocolatey | secret `CHOCOLATEY_API_KEY` | a community.chocolatey.org account; a new package waits for moderation |

`Formula/tokendealer.rb` is the formula the tap copies, `packaging/` holds the
.deb, .rpm and Chocolatey definitions, `scripts/aur.sh` writes the AUR
`PKGBUILD`.

## Quick start

Write the commented example to where tokendealer looks for its configuration:

```sh
tokendealer config init
```

It creates the directory and the file and prints the path it wrote to,
followed by `written; edit it, then run: tokendealer config check`. On Unix
the file is readable by you alone, and so is a directory it had to create. A
file that is already there is not written over. The place is
`~/.config/tokendealer/config.toml`, on Windows
`%APPDATA%\tokendealer\config.toml`, and it moves with `XDG_CONFIG_HOME` or
with `TOKENDEALER_CONFIG`; `tokendealer config path` prints it.

Edit the file: name your profiles and the remotes and directories that select
them, and keep one `[[pot]]` per subscription you have. Then let tokendealer
read it back:

```sh
tokendealer config check
```

It reads the file at `tokendealer config path`, not standard input, and prints
the profiles and pots it understood. The file is read strictly, so a
key it does not know is an error and a misspelt rule cannot go unnoticed.

Wire up a client. Without `--apply` nothing is written: the command shows each
file it would change as a line diff, with three lines around each change.

```sh
tokendealer install claude-code           # show the change
tokendealer install claude-code --apply   # write it
```

The clients are `claude-code`, `kiro` and `copilot`. Kiro and Copilot each get
a file of their own, `hooks/tokendealer.json`, in the directory of each pot of
that client: its `home`, or the client's default directory (`~/.kiro`,
`~/.copilot`) for a pot without one and when there is no pot.
Claude Code gets two hook entries and a status line in its `settings.json`.
Every client also gets the chat command `/td` in `skills/td/SKILL.md`; see
[In a chat: /td](#in-a-chat-td). A
file that is there is backed up next to itself first. Entries that are not
tokendealer's stay as they were, and a status line command that was there
before keeps running in front of tokendealer's while it answers within about a
second. A `settings.json` that is JSON with comments or a trailing comma is
refused, because writing it again would lose them, and a file that changed
between the preview and the write is not touched.

The diff prints lines as they are, so a value that stands next to a change is
shown with it. Three kinds of value are left out, because that is where tokens
are kept: every text inside an `env` object, the value of `apiKeyHelper` and
the `command` of `statusLine` are printed as `"…"`. The last one covers
tokendealer's own status line command too, because it carries the command it
replaced. That holds for the preview and for what `--apply` prints. The file
is written with every value as it was.

From then on a session that has a profile opens with a short overview, which
a Copilot session gets with its first prompt. Without a profile the session
start says nothing, and what the first prompt then brings is described under
[Profiles](#profiles). You can ask at any time:

```sh
tokendealer status      # the pots of the current profile, best first
tokendealer doctor      # configuration, clients and hook files, one line each
```

Claude Code also shows a status line such as
`private | claude-private 5h 66% 7d 39% left | next kiro-private 98%`: the
profile, the pot the session draws from with what its windows have left,
and up to two usable pots other than that one, best first, as in
`next kiro-work 98%, copilot-work`. When the
session's own pot is the best, the last part is left out. A pot whose limit is
not known is named without a share, and the second pot is left out before the
line would be cut at 80 characters. The line starts with `!!` when the
session draws from a pot its profile may not use.

A chat that was open before the install needs nothing in Claude Code and in
`kiro-cli`: the hooks run from its next prompt, and the overview comes with
that prompt. Copilot reads its hook files only when it starts. Leave the chat
with `/exit` and take it up again with `copilot --continue`, which keeps the
conversation. For the Kiro IDE this has not been measured.

Readings arrive as the clients are used. Until one has, a pot says `nothing
known yet` and is assumed usable. `doctor` notes it on a line that starts with
`--`. A note fails nothing, so right after a correct install `doctor` exits 0.

A pot that has a reading and no known limit gets a note too. For a Kiro pot
the note names `tokendealer refresh`, which reads the limit from the client.
Copilot has no command that prints it, so there the note says to set `limit`
for the pot.

`doctor` also looks at the variables that choose an account. `COPILOT_HOME`
and `CLAUDE_CONFIG_DIR` are expected when they name the directory of one of
that client's pots, because that is how a pot with a `home` is used. When one
of them names another directory the check fails, and the line lists the
directories the pots have. Any other account variable, such as a token, fails
the check unless a pot expects it through `when_env` or `env_pass`. A line
names the variable and never prints what it holds.

## Profiles

A profile is a context that must not mix with the others, such as `work` and
`private`. Rules in the configuration select it:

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

The first answer wins, in this order:

1. A rule. Profiles are tried in the order written, each with its `remotes`
   and then its `paths`, so the stricter one goes first.
2. A pin on the session.
3. A pin on the directory, or on the nearest pinned directory above it.
4. `settings.default_profile`, when it is set.

A rule beats a pin, and a pin that contradicts a rule is refused when it is
set. A pin is set with a command, and whoever can run a command can set one,
the assistant included ([ADR 0004](docs/adr/0004-a-rule-beats-a-pin.md)).

The two kinds of rule do not rest on the same thing. A `paths` rule rests on
the configuration file alone. A `remotes` rule is evaluated on what stands in
`.git/config` of a repository you own, and a program that can run commands
as you can rewrite that file. What has to stay apart needs a `paths` rule, in
the profile that is written first.

```sh
tokendealer profile show                   # which profile applies here, and why
tokendealer profile set private            # pin the current directory
tokendealer profile set private --dir ~/scratch
tokendealer profile unset --dir ~/scratch
tokendealer profile set private --client claude-code --session "$CLAUDE_CODE_SESSION_ID"
tokendealer profile unset --client claude-code --session <id>
```

The last two lines are about one session. Inside a Claude Code chat
`$CLAUDE_CODE_SESSION_ID` holds the id of that chat, so the first of them,
typed after `!`, pins the chat it is typed in. An empty id is refused. The
second takes back the pin of a session, which is the pin the assistant sets
after it has asked. Only the pin goes; what else tokendealer remembers about
the session stays. In a chat, `--this-session` can take the place of
`--session <id>`: it reads the id from the session variable of the client
named with `--client`, or without `--client` of the first client whose
variable holds one. That is what `/td` runs, below.

When nothing answers, `settings.unknown_profile` decides what a hook does:

- `ask`, the default. On every prompt until a profile is pinned, the
  assistant is told to ask you which profile applies and to record the
  answer with the command that pins it to the session. A run without a chat,
  such as `claude -p` or `copilot -p`, has nobody to ask: the assistant is
  told to choose no profile, do the task and say so at the end. For scripted
  runs, give the directory a `paths` rule or pin it with
  `tokendealer profile set <name> --dir <dir>`, or use `block` if such a run
  must not start at all.
- `block`. The prompt is refused until you pin a profile. Kiro and Copilot
  cannot refuse a prompt. There it goes through with a notice that every tool
  call is refused until you pin a profile in a terminal, and the tool calls
  are refused. That needs a tool hook, which `install` writes only while a
  setting says `block`: run `install <client> --apply` again after switching,
  and `doctor` says so if you forget.
- `ignore`. Nothing.

`settings.on_mismatch` (`warn`, `block` or `ignore`) is the same choice for a
session that has a profile and draws from a pot that profile may not use.
Which pot a session draws from is told by the client's directory (`home`) and
by the pot's `when_env`, and for Kiro by `when_env` alone.

### In a chat: /td

`install` writes a chat command for every client, `skills/td/SKILL.md` in the
client's directory. Claude Code, Kiro and Copilot offer such a file as the
slash command `/td`:

- `/td` shows the pots of the chat's profile, best first.
- `/td <profile>` pins the profile to the open chat.
- `/td unset` takes the pin back.

Only you can start it; the assistant is told not to. The command runs
`tokendealer profile set <profile> --client <client> --this-session`, which
reads the id of the chat from the client's session variable
(`CLAUDE_CODE_SESSION_ID`, `KIRO_SESSION_ID`, `COPILOT_AGENT_SESSION_ID`), so
nobody has to look it up. Outside a chat, or where the variable holds no
usable id, `--this-session` is refused and nothing is pinned. Claude Code runs
the command without asking; Kiro and Copilot ask once, as for any command.

The file carries a line that marks it as tokendealer's. A `td` command of
another author is not written over: `install` stops and says so, and
`--remove` leaves that file alone. The command was tried on Claude Code
2.1.332, `kiro-cli` 3.6.2 and Copilot CLI 1.0.117 on macOS. On Windows it is
written for PowerShell in Kiro and Copilot and has not been run there.

With `unknown_profile = "block"`, `/td` cannot pin a profile while none is
set, because the command it runs is refused like any other. Pin the directory
in a terminal instead, with the command the refusal names. The file names the
profiles as they were at install time: run `install <client> --apply` again
after you add or rename one, and `doctor` says when a `/td` file is out of
date.

## Pots and their order

A pot is one quota: a subscription, a seat, a budget.

```toml
[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]
label = "Kiro (Example team)"
limit = { amount = 1000, unit = "credits" }

[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]
reserve_percent = 10
when_env = { CLAUDE_CODE_USE_BEDROCK = "" }
```

`profiles` lists who may use it. `label` is a longer name, which
`status --json` and `config check` show. `reserve_percent` is a share of each
window that is never dealt out. `cost = "metered"` marks a pot that is paid
per use. `examples/config.toml` shows every key there is, each below a
comment.

One sign-in of `kiro-cli` is one pot. Kiro cannot be pointed at a directory of
its own, so `home` cannot tell two Kiro pots apart, and a configuration with
two of them is refused unless their `when_env` differs. A second Kiro pot only
makes sense behind a variable that really selects another account. The check
cannot know whether it does: a variable made up to get past it leaves both
pots on the same sign-in, and `run` sets it for every task of that pot
besides.

The order compares, in turn: usable before not usable, higher `priority`, flat
before metered, higher pressure, a pot with a reading before one without, and
last the position in the file. Pressure is the share of the quota that is left
divided by the share of the window's time that is left. Above 1.0 quota will
expire unused at the current pace, below 1.0 it runs out before the reset. A
pot nothing is known about counts as 1.0.

A Claude Code pot has two windows. When one of them is below 1.0, the lowest
pressure counts. Otherwise the pressure of the longest window counts, which is
the quota that expires. A window whose reset has passed has no pressure until
the client reports the new one
([ADR 0005](docs/adr/0005-the-order-of-pots-follows-pressure.md)).

Take the three `work` pots of the example on day 24 of a 30-day month, with
both monthly pots resetting in 6 days, so 0.20 of the time is left.
`copilot-work` has used 120 of 300 requests: 0.60 left over 0.20 is a pressure
of 3.0, and most of what is left would expire. `kiro-work` has used 880 of
1000 credits: 0.12 over 0.20 is 0.6, so it runs out before the reset and is
spared. `claude-work` is metered and goes last whatever its numbers. For these
readings `status` prints:

```text
profile: work (remote git.example.com/team/repo matches git.example.com/*)
#  pot           client       left  resets  note
1  copilot-work  copilot      ~60%  in 6d   60% left, resets in 6d; 120.0 of 300 requests
2  kiro-work     kiro         ~12%  in 6d   12% left, resets in 6d; 880.0 of 1000 credits
3  claude-work   claude-code  -     -       metered, nothing known yet
```

`~` marks an estimate. Copilot's figure always is one, and Kiro's is one until
`refresh` has taken the client's own count. A `*` after a name is the pot the
calling session draws from, and `*!` says its profile may not use it.

```sh
tokendealer status --all        # every pot of every profile
tokendealer status --json       # the same facts for a script
tokendealer next                # the id of the first usable pot in that order
tokendealer refresh kiro-work   # ask the client itself, and store the answer
```

`next` names the subscription to turn to when the one in use runs low. A task
does not always go there, because `run` asks more of a pot. `run --dry-run`
shows where a task would go.

`refresh` has something to ask on Kiro only. Claude Code and Copilot have no
command that prints usage, and a pot of theirs that is named gets a line that
says so, with the pot and the client.

## Handing a task over

`run` passes a task to the best pot of the current profile that can take one
and prints the client's answer. The task follows `--`, or comes on standard
input when there is none. A task on standard input may be up to 16 MiB long;
a longer one is refused as a usage error.

```sh
tokendealer run -- summarise the open TODOs in this repository
tokendealer run --dry-run -- list the public functions in src/rank.rs
tokendealer run --mode write --pot kiro-work --timeout 300 -- add a test for the empty case
```

The mode says how much the task may do, and the default is `read`:

| Mode | Allows | Claude Code | Kiro | Copilot |
| --- | --- | --- | --- | --- |
| `read` | read and search files | `--permission-mode manual --tools Read,Grep,Glob` | `--trust-tools=fs_read,grep,glob` | `--deny-tool=shell --deny-tool=write` |
| `write` | also create and edit files | `--permission-mode acceptEdits --tools Read,Grep,Glob,Edit,Write` | `--trust-tools=fs_read,fs_write,grep,glob` | `--allow-tool=write --deny-tool=shell` |
| `full` | commands included | nothing added, the client's own settings apply | `--trust-all-tools` | `--allow-all-tools` |

`settings.max_mode` is `read` unless you raise it, and `run` refuses a higher
`--mode`, so the third command above needs `max_mode = "write"`.

A pot's `args` may only carry a few flags, each with its value, so they cannot
switch off the mode's own flags. A settings file or an agent file that a pot
names can still grant tools; it is the pot owner's, and tokendealer does not
read it:

- Claude Code: `--model`, `--fallback-model` and `--settings` with the
  absolute path of a settings file, or one that starts with `~/`. A relative
  path, which the task's directory would decide, and inline JSON are
  refused.
- Kiro: `--agent` and `--model`.
- Copilot: `--model` and `--agent`.

A flag may be written as `--flag value` or as `--flag=value`, and a value
must not start with `-`. `config check` refuses every other entry: another
flag, a short flag, a flag without its value, and a word that is not the
value of the flag before it.

A Kiro task runs on the client's v2 engine. On `kiro-cli` 3.6.2 the v3 engine,
started without a terminal, built its list of tools before the MCP servers
that run as local programs had answered, so a task saw none of them; v2 waits
for them. On v2 a `read` task read a file and was refused both writing one and
running a command. `fs_write` creates and edits files; deleting one needs a
command, which only `full` allows. That a `write` task cannot delete was not
tried. The sentence a writing task is told about
its access (`texts.access_write`) still says, for every client, not to delete
files and not to run commands. On Kiro and Copilot `full` trusts every tool,
whatever the client's own settings say.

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
`env_pass`, or sets one with `env`; a Copilot pot that relies on
`GH_CONFIG_DIR` has to say so. Two kinds of variable cannot come back:
`COPILOT_ALLOW_ALL`, and the variables through which a session names itself.
`config check` refuses them in a pot's `when_env`, `env` and `env_pass`, and
an `env_pass` prefix such as `COPILOT_*` that covers one of them as well. A
pot's `home` has to be an absolute path or start with `~/`.
[ADR 0001](docs/adr/0001-official-surfaces-only.md) has the command line of
each client and the reason for each list.

A task may run for `settings.run_timeout_secs`, 900 by default. `--timeout`
can shorten that and not extend it, and `--timeout 0` is refused as a usage
error. A task that runs out of time is asked to end with `kill -TERM` and
killed five seconds later if it is still running. Where neither `/bin/kill`
nor `/usr/bin/kill` exists it is killed at once. On Windows
`taskkill /T /F` ends it. `run` then exits with 124. Otherwise it exits with
the client's own code.

On Unix the time limit ends the client that `run` started and nothing else.
Processes the client started itself may keep running. The client stays in
the terminal's process group, so that Ctrl-C reaches it. The same holds for
the usage command of `refresh` and the model list of `models`. Only the
chained status line command runs in a process group of its own. When it runs
out of time the whole group is ended, first with `kill -TERM` and then with
`kill -KILL`, except what moved to another group itself. A chained command
that touches the terminal, such as `stty`, is stopped by the system as a
background job would be, and shows nothing until its time is up.

`run` refuses whenever it is not certain, with exit code 3 and a sentence on
what to do about it: no profile applies, the task's directory belongs to
another profile than the session that asks, the pot is not for the profile or
its `require` entry does not hold, the task was started from inside a
handed-over task, or the pins cannot be read
([ADR 0003](docs/adr/0003-hooks-fail-open-the-hand-over-fails-closed.md) has
the whole list). `--profile` decides only where the directory has no profile
and no session is calling. A calling session is known by the variable its
client sets, for Copilot the `COPILOT_AGENT_SESSION_ID` its help documents.

Without `--pot`, a pot is passed over when its client is not on `PATH`, when
it has `executor = false`, and when it is metered while `settings.run_metered`
is off. If that leaves no usable pot, the refusal says when the next one
resets and why each was left out.

`--dry-run` starts nothing and prints four lines: the pot and profile, the
program with its arguments, and the names of the variables it would get and
lose. A fifth, `keeps:`, follows when the pot passes a variable on. It never
prints the prompt or the value of a variable.

### Choosing the model

The session that hands a task over decides which model the task needs.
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
knows in `copilot help config`; that list is the client's, and a seat may not
offer all of them. Claude Code lists nothing, so its aliases from
`claude --help` are shown; it also takes a model's full name. Kiro's and
Copilot's lists are stored, and `run --model` then refuses a name the stored
list does not have, so a typo fails before anything starts. A stored list
only changes when `tokendealer models` runs again, so a model the client
added since is refused until then. Before `models` has run for a pot, a name
is passed on without that check. `--model` needs `--pot`, because a model
name means something to one client only, and it is refused for a pot whose
`args` already pick a model and for a name that starts with `-`. The default
brief points at `tokendealer models` when a task can go elsewhere.

## What each client supports

| Client | Measured on | Hooks | Usage comes from | Hand-over |
| --- | --- | --- | --- | --- |
| Claude Code, in a terminal | 2.1.332, for the hand-over | `settings.json`: session start and prompt. A prompt can be refused. | Its status line JSON, for subscription accounts: the client's own count of the 5h and 7d windows | `claude -p`. Read mode was run and had no shell tool and no tool that writes files. |
| Claude Code, in the desktop app's code sessions | not recorded | not verified | not verified | `claude -p`, the same program |
| Kiro IDE | not recorded for the IDE | `hooks/tokendealer.json`: session start and prompt. A prompt cannot be refused, a tool call can. | The session logs it shares with `kiro-cli` | goes through `kiro-cli` |
| `kiro-cli` | 3.6.2 | The same file. Hooks fire on the v3 engine only; a hand-over runs on v2, which runs no hooks. | The session logs, as an estimate. `refresh` runs `kiro-cli chat --v2 --no-interactive /usage`, which is the client's own count. | `kiro-cli chat --agent-engine v2 --no-interactive` |
| GitHub Copilot CLI | 1.0.117 | `hooks/tokendealer.json`, written for `bash` and `powershell`: prompt only. A prompt cannot be refused, a tool call can. | The event logs of its sessions, always an estimate | `copilot`. This command line has not yet been run against the real client. |

The code treats Claude Code in a terminal and inside the desktop app as one
client, `claude-code`. It records no measurement of its own for the desktop
app, so that row is open. The source gives no client version for Claude
Code's hooks and status line either, only for the hand-over.

Copilot hands a hook's context to the assistant with a prompt only. Its hook
file therefore has no session-start entry, and the overview and a warning
about the wrong pot arrive with the first prompt.

Kiro's log count, summed over a calendar month, matched the client's own
figure to within a percent. Copilot's logs only know the sessions of this
machine. A Copilot session that ends in the middle of a turn is counted
through the usage records of its calls, and one that goes on in a later month
adds to that month only what it used there.

## What it guarantees, and what it does not

- **No network.** Nothing in tokendealer opens a connection, and there is no
  daemon and no port
  ([ADR 0002](docs/adr/0002-no-daemon-no-port-no-network.md)). The clients it
  starts talk to their own services as they always do.
- **Nothing of a prompt is stored.** A hook reads the session id, the
  directory and the event name from its payload and skips the prompt unread
  ([ADR 0006](docs/adr/0006-the-text-of-a-prompt-is-never-stored.md)).
- **Hooks never stand in the way.** Any error and any panic end in exit code
  0, and a watchdog ends the hook after 1.5 seconds. A hook only refuses when
  you configured `block` and the rule applies. It decides without the state
  directory: where that cannot be read or made, a rule still gives the
  profile, and without a rule `unknown_profile` applies, never the default
  profile. The status line shows the same: the profile of the rule, and `?`
  where no rule answers.
- **A hand-over without a profile goes nowhere.** Where the hooks fail open,
  `run` fails closed
  ([ADR 0003](docs/adr/0003-hooks-fail-open-the-hand-over-fails-closed.md)).

It is a guard rail against mistakes and not a sandbox: a process that can run
commands can start a client itself. Profiles keep honest sessions apart. They
do not hold against an assistant that runs commands to get around them. Such
an assistant can run `env -u CLAUDE_CODE_SESSION_ID tokendealer run --profile
private` from a directory that has no profile. The `allowed-tools` entry of
the `/td` command lets Claude Code run `profile set` with any arguments
without asking, so the assistant can pin a profile wherever no rule answers.

## Known limits

- **Copilot answers from another sign-in.** A `COPILOT_HOME` without a sign-in
  of its own does not stop the client: it answered with another GitHub sign-in
  found on the machine. A pot proves its account with a `require` entry on the
  `config.json` of its directory, which names the login; the `copilot-work`
  pot of the example has one. With more than one profile the configuration is
  refused until every Copilot pot has one.
- **A Kiro hand-over is missing from the estimate.** It runs on the v2
  engine, which keeps its sessions in `sessions/cli/` with a layout the log
  scan does not read. Its credits show up with the next `tokendealer
  refresh`, which takes the client's own count.
- **An estimate is not the client's count.** Copilot's numbers are always an
  estimate. Kiro's are one until `tokendealer refresh` has taken the client's
  own figure, and again once the period of that figure has ended. Claude
  Code's are its own count, but they only arrive through the status line, and
  not before the first answer of a session. A window that counts one model
  only, such as `seven_day_opus`, is shown as a remark and does not enter the
  order.
- **Copilot is the least measured.** Its hand-over has not been run against
  the real client: that it takes the prompt on standard input is taken from
  its own message. That `COPILOT_AGENT_SESSION_ID` holds the id its hooks get
  is taken from its help. What the totals of a session do when it is resumed
  is not known ([ADR 0001](docs/adr/0001-official-surfaces-only.md)).
- **A hook can miss a refusal.** A payload above 16 MiB is answered with
  nothing, so a refusal that was due is lost for that one event.
- **Only the literal remotes of `.git/config` count.** `[include]`,
  `[includeIf]` and `insteadOf` are not followed, so a remote that only stands
  in an included file, or the URL that `insteadOf` makes of one, is not what
  a `remotes` rule sees. `doctor` adds a line that starts with `--` when the
  repository of the current directory has an include section.
- **A repository of another user gives no remotes.** On Unix a repository
  counts only when its files belong to the owner of the home directory. Where
  the home directory belongs to another user, as in some containers, no
  `remotes` rule matches, and neither does one where that owner cannot be
  read. `doctor` adds a line that starts with `--` and names the reason when
  the repository of the current directory is passed over for it.
- **No status line outside Claude Code.** A Kiro or Copilot session hears from
  tokendealer through its hooks only: the overview, and a notice when its own
  pot has used 80 or 95 percent of a window (`settings.warn_at`). A Copilot
  session is also not told when the configuration cannot be read, because that
  is said at the start of a session.
- **Windows has not been used yet.** CI lints the code behind `cfg(windows)`
  and runs the tests there. Which shell Claude Code and Kiro run a hook in on
  Windows is an assumption nobody has measured. A directory or program path
  with `$`, a backtick or `%` in it is written as `<path>` in a command that a
  hook shows, because no quoting is safe in `cmd.exe`, PowerShell and Git
  Bash at once.
- **A timed-out task may leave something behind.** On Unix the time limit of
  `run` ends the client it started. Processes the client started itself may
  keep running.

## Taking it out again

```sh
tokendealer install claude-code --remove           # show what would go
tokendealer install claude-code --remove --apply
```

For Claude Code this takes tokendealer's entries out of `settings.json` and
gives the status line back to the command that had it. For Kiro and Copilot it
deletes `hooks/tokendealer.json`. For every client it deletes the `/td`
command and its folder `skills/td`, unless the file there is not
tokendealer's. Every write that changes a `settings.json`
leaves a backup of the old file next to it, named
`settings.json.tokendealer-backup-<unix time>`, the removal included. A second
backup within the same second gets `.1` behind that name, the next `.2`, so
none is written over. The install that creates `settings.json` leaves no
backup, because there was no file to keep.

A changed `settings.json` keeps its indentation, its line ends and its final
newline, so a pretty-printed file comes back byte for byte. The backup covers
the exceptions. A number is written as the parser holds it: `1e2` comes back
as `100.0`, and an integer beyond 64 bits as a float. A `hooks` object or a
`statusLine` entry that was there and empty is gone, and so is the `type` of a
status line that had no command.

`install` does not touch the configuration file or the state directory
(`~/.local/state/tokendealer`, on Windows `%LOCALAPPDATA%\tokendealer`; it
moves with `XDG_STATE_HOME` or with `TOKENDEALER_STATE`). The
state directory holds readings, pins and session records. The first write
creates it. `doctor` creates it as well, because it tests whether the
directory takes a write, and a directory made for that test stays behind
empty. A session record that was not touched for seven days is removed by the
next session start of the same client, the pin of that session with it, and so
are temporary files older than an hour that a killed writer left in that
directory. Copilot has no session-start hook, so its records stay.

To take tokendealer out completely, first run
`tokendealer install <client> --remove --apply` for every client, while the
configuration is still in place: it says which client directories hold
tokendealer's files. Then delete the configuration file and the state
directory, and remove the program: `cargo uninstall tokendealer`, or delete
`~/.local/bin/tokendealer` after `make install`. The
`settings.json.tokendealer-backup-*` files stay next to `settings.json` until
you delete them.

## The commands

| | |
| --- | --- |
| `tokendealer status [--all\|--profile <name>] [--json]` | The pots, what is left, when it resets, and the order |
| `tokendealer next [--profile <name>]` | The first usable pot in that order: the subscription to turn to |
| `tokendealer profile [show\|set <name>\|unset]` | Which profile applies here and why, pin one, or take a pin back; `--this-session` pins the chat the command runs in |
| `tokendealer run [options] [-- <task>]` | Hand a task to the best pot that can take one and print its answer |
| `tokendealer refresh [<pot>...]` | Ask the clients themselves how much is used |
| `tokendealer models [<pot>...] [--json]` | The models each pot's client offers, for `run --model` |
| `tokendealer install <client> [--apply] [--remove]` | Show the hook files a client needs, write or remove them |
| `tokendealer doctor` | Check configuration, state, clients and hook files; exits 1 when a check fails. A line that starts with `--` is a note and fails nothing |
| `tokendealer config path\|example\|init\|check` | Work with the configuration file |
| `tokendealer hook <client> [<event>]` | Started by a client's hook |
| `tokendealer statusline` | Started by Claude Code for its status line |

Exit codes tell a refusal from a broken installation. `doctor` is the
exception: without a usable configuration it says so in its report and exits
with 1. Otherwise 1 means a file could not be read or written, 2 the command
line cannot be used as given, 3 a rule refused the request, 4 the
configuration is missing or invalid, 5 a client is missing or failed.

`run` passes the client's exit code through, so 1 to 5 and 124 can come from
the client as well as from tokendealer. Only a line on standard error that
starts with `tokendealer:` marks tokendealer's own refusal or failure. A
client ended by a signal gives 128 plus the signal's number. On Windows an
exit code above 255 becomes 1, so that it cannot read as success.
`run --dry-run --pot <pot>` fails with 5 like the real run when the pot's
client is not on `PATH`.

## Development

```sh
make check        # cargo fmt --check, clippy, shellcheck, the leak lint, markdownlint, cargo test
make format       # rewrites; never in CI
```

`rust-toolchain.toml` pins the compiler CI builds with. A Homebrew or
distribution cargo ignores that file, so keep the local one on the same
release. CI runs the same commands, one job each, and adds what a laptop does
not need every time: clippy for the Windows target, the tests on Linux, macOS
and Windows, `cargo deny` against `deny.toml`, and a secret scan.

The names in fixtures, tests, examples and documents are invented:
`example.com`, `example-user`. No real host, company or account belongs
there. `scripts/leak-lint.sh` fails on any IPv4 address that is not from a
documentation range or loopback. Names it cannot check, so that half of the
rule is kept by reading.

The decisions a reviewer would question are in [docs/adr](docs/adr):

| | |
| --- | --- |
| [0001](docs/adr/0001-official-surfaces-only.md) | Official surfaces only |
| [0002](docs/adr/0002-no-daemon-no-port-no-network.md) | No daemon, no port, no network |
| [0003](docs/adr/0003-hooks-fail-open-the-hand-over-fails-closed.md) | Hooks fail open, the hand-over fails closed |
| [0004](docs/adr/0004-a-rule-beats-a-pin.md) | A rule beats a pin |
| [0005](docs/adr/0005-the-order-of-pots-follows-pressure.md) | The order of pots follows pressure |
| [0006](docs/adr/0006-the-text-of-a-prompt-is-never-stored.md) | The text of a prompt is never stored |
| [0007](docs/adr/0007-rules-and-wording-are-configuration.md) | Rules and wording are configuration |

Release notes are on the
[Releases](https://github.com/sapn95/tokendealer/releases) page. A tag `v*`
that matches the version in `Cargo.toml` builds and publishes a release
(`.github/workflows/release.yml`).

## Licence

MIT, see [LICENSE](LICENSE). Security issues go through the channel in
[SECURITY.md](SECURITY.md), not through a public issue.
