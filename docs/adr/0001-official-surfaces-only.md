# 0001: Official surfaces only

**Status:** accepted, 2026-11-28.

## The problem

Several coding-assistant subscriptions are paid for, and the one in use is
often not the one with quota to spare. The first question was whether one
client could be made to run on another vendor's subscription, through a
self-written proxy that translates between the two.

A proxy has to speak the protocol the vendor's client speaks to the vendor's
service. That protocol is not documented, and the vendor's terms do not allow
it to be reverse engineered. The idea ends there, whatever a proxy could have
done.

What was wanted stays the same without it: know what each pot has left, use
the pots in an order that lets nothing expire, keep work and private apart,
and give a task to another subscription when that one is the better choice.

## The decision

tokendealer uses the clients as they are. An adapter knows three things about
its client and nothing else: how its hooks speak, where its usage can be read,
and how it is started without a terminal. All three are official surfaces:
documented hooks, documented command-line flags, and files the client writes
on this machine. No adapter calls a service, and none touches a credential.

| Client | Hooks | Usage | Started as |
| --- | --- | --- | --- |
| Claude Code | entries in `settings.json` | the JSON it hands its status line command | `claude -p` |
| Kiro | a file in `hooks/` | its session logs, and what `kiro-cli chat --v2 --no-interactive /usage` prints | `kiro-cli chat --agent-engine v2 --no-interactive` |
| GitHub Copilot CLI | a file in `hooks/` | the event logs of its sessions | `copilot` |

Another subscription is reached by starting its own client with a task on
standard input. The client is found on `PATH` and started by its absolute
path, without a shell:

- `claude -p --output-format text`, and in the modes `read` and `write` also
  `--restricted --safe-mode --strict-mcp-config --permission-prompts none`.
  Restricted mode ignores the user's settings files, which matters where
  those switch permission prompts off.
- `kiro-cli chat --agent-engine v2 --no-interactive --wrap never`. Until
  28.11.2026 this was the v3 engine, which without a terminal did not wait
  for the MCP servers that run as local programs; v2 does.
- `copilot --no-ask-user -s`, with `COPILOT_HOME` set to the pot's directory.

The flags of the mode and the pot's own `args` follow. A pot's `args` may only
carry `--model`, `--fallback-model` and `--settings` with a file for Claude
Code, `--agent` and `--model` for Kiro, and `--model` and `--agent` for
Copilot, each with a value. `config check` refuses every other entry.

The client uses its own sign-in. tokendealer never holds a token: before it
starts a client it removes every variable that chooses an account from the
environment, so that a token of one profile cannot ride along into the other.

Three lists say what is removed. Each adapter names the variables that choose
an account for its client. Each also names the variables through which a
session of its client tells the programs it starts who is calling:
`CLAUDE_CODE_SESSION_ID` and seven more of Claude Code, among them the socket
and the token its sessions send each other messages through,
`KIRO_SESSION_ID`, and `COPILOT_AGENT_SESSION_ID`. `settings.env_clear` adds
what selects an account on a backend a client can be switched to, and the
sign-in of the GitHub command line, which Copilot falls back to: `AWS_*`,
`ANTHROPIC_*`, `CLAUDE_CODE_USE_*`, `GOOGLE_*`, `GCLOUD_PROJECT`,
`CLOUDSDK_*`, `AZURE_*`, `GH_*` and `GITHUB_ENTERPRISE_TOKEN`. The variables
of all three clients go whichever client is started, because a token of one
client's account is as much out of place in another client as in the wrong
pot.

A name stands where a prefix would take more than accounts. `GITHUB_*` would
also remove what GitHub Actions tells a job about itself, and `CLAUDE_CODE_*`
would remove settings the user chose on purpose. One variable goes although it
chooses no account. `COPILOT_ALLOW_ALL` lets every tool run without
confirmation, and read and write mode on Copilot rest on the client refusing
what no flag allows. `COPILOT_MODEL` and `COPILOT_OFFLINE` stay: they choose
no account. `COPILOT_PROVIDER_HEADERS`, `COPILOT_PROVIDER_MODEL_ID` and
`COPILOT_PROVIDER_WIRE_API` stay as well, because the list does not name them.
A pot cannot bring `COPILOT_ALLOW_ALL` or a session variable back: `config
check` refuses them in `when_env`, `env` and `env_pass`, and the hand-over
never keeps them.
Whoever sets one and does not want a task to inherit it adds it to
`settings.env_clear`.

## What was rejected

The proxy, for the reason above.

A list of flags a pot's `args` may not carry. Each client has more flags that
grant permissions, tools, directories, MCP servers, plugins or agents than
such a list keeps up with, and one flag it misses widens the mode.

Asking the vendor's service how much is used. Reaching it takes the client's
credential and an interface nobody documented, which is the proxy again at a
smaller scale.

Reading a client's stored sign-in to tell which account a pot is. A Copilot
directory without a sign-in of its own answers with another GitHub sign-in
found on the machine, and looking into the token store would catch that. The
pot proves its account with a `require` entry instead: a file of its directory
that names the login, compared as text.

## What it costs

A session cannot be moved to another subscription. The hand-over starts a
second client with a bounded task and without the conversation, and the
wrapper around the task says so: nobody will answer questions.

Usage is only as good as the files on this machine. Copilot's logs know the
sessions of this machine and nothing else, so its reading is always an
estimate. Claude Code reports its own count, but only to its status line, only
for subscription accounts, and not before the first answer of a session. Kiro
needs `tokendealer refresh` to replace the estimate from its logs with the
client's own figure, and again once the period of that figure has ended.

Copilot's count is put together from two kinds of log lines. The totals of a
session are written once a turn has ended, and until then each call of a model
has a usage record of its own. A session counts with the higher of the two,
its stated totals or the sum of its records, so one that is in the middle of a
turn, or was killed in one, is counted through its records. A count belongs to
the month in which it was reached: a session of October that is taken up again
in November adds to November what it uses there. Two things are open. No log
of a resumed session was at hand, so whether the totals start again at zero
then is not known; if they do, only the usage records carry the second run.
And the rule for premium requests, the cost of the records that a prompt
started, was checked against sessions of one prompt each.

Two clients allow less than was wanted. Copilot hands a hook's context to the
assistant with a prompt only, so a Copilot session learns nothing at its
start. Kiro's flag for trusted tools takes the names of its v2 engine, and a task
runs there, also because on v3, the client's help says, a name such as
`fs_write` trusts every tool of its permission class, deleting files
included. On v2 `fs_write` creates and edits files and deleting one needs
the shell tool; that write mode cannot delete was not tried.

That a client reads the backend variables on the `env_clear` list is taken
from the vendors' documentation of how their tools look for credentials. No
client was started with them.

Each fact was measured on one version of one client: the Claude Code hand-over
on 2.1.332, Kiro on kiro-cli 3.6.2, Copilot on 1.0.117. They say nothing about
the next version. The Copilot hand-over has not been run against the real
client at all, and that `COPILOT_AGENT_SESSION_ID` holds the id the hooks get
is from the client's help and not from a running session.
