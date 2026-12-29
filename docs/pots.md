# Pots and their order

A pot is one quota: a subscription, a seat, a budget. tokendealer reads what a
pot has left from files the clients keep on this machine, and it puts the pots
of a profile in the order to use them, so that nothing paid for expires
unused. A profile is a context that must not mix with another, such as `work`
and `private`; see [profiles.md](profiles.md).

## Defining pots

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
cannot know whether it does. A variable made up to get past it leaves both
pots on the same sign-in, and `run` sets it for every task of that pot
besides.

## The budget

A Kiro or Copilot pot has a budget for the tasks `run` hands to it. It holds
without any configuration. `[pot.budget]`, written below its `[[pot]]`,
changes it:

```toml
[[pot]]
id = "copilot-work"
client = "copilot"
profiles = ["work"]
limit = { amount = 1000 }

[pot.budget]
default_model = "example-small-model"
max_per_run = 40
```

Amounts are in the unit of the pot's `limit`, and in credits without one.

| Key | Meaning | Default |
| --- | --- | --- |
| `default_model` | The model of a task that names none | the client's own choice |
| `models` | The models a task may use, as globs | any |
| `expensive` | The models that need `--allow-expensive`, as globs | `["*opus*", "*fable*"]` |
| `max_per_run` | The most one run may use; a run above it is ended | a twentieth of the limit, at least 30 credits or 1 request; 100 where the limit is not known |
| `max_per_hour` | The most for the runs that ended within sixty minutes and those under way | a quarter of the day, at least `max_per_run` |
| `max_per_day` | The most the pot may lose in one day (UTC), your own sessions included | what the month had left this morning, divided by the working days it still has |
| `max_expensive_per_day` | The most for runs on expensive models in one day | a tenth of the limit |
| `max_parallel` | Runs that may be under way at once | 1 on Copilot, 4 on Kiro |

Set `default_model` on a Copilot pot. Without it the client picks the model.
On a Kiro pot your own
sessions count only where the log scan reads them, which leaves out those of
the v2 engine. A working day is Monday to Friday; public holidays are not known. A pot whose
limit is not known has no limit for the hour, the day and the month until
`limit` is set or `refresh` has read it. A `claude-code` pot cannot have the
table, because Claude Code reports percentages and not amounts.

`status` shows the spending in the note, and warns when more than 50 and more
than 80 percent of the month are used:

```text
WARNING: over 50% of the period used; today 12 of 40 credits; 31.5 a day so far; 12 in the last hour; 1 run under way
```

`status --json` has the same as `spend`: `unit`, `today`, `day_limit`,
`last_hour`, `per_day`, `running` and `warning`. It is null for a pot that
counts no amounts. How `run` applies the budget is in
[handover.md](handover.md#the-budget-of-a-pot).

## The order

The order compares, in turn: usable before not usable, higher `priority`, flat
before metered, higher pressure, a pot with a reading before one without, and
last the position in the file.

```mermaid
flowchart TD
    all["Pots of the profile"] --> usable{"Usable?"}
    usable -->|"yes: quota above the reserve, or nothing known yet"| prio["Higher priority first"]
    usable -->|"no: only the reserve is left, or nothing"| last["After all usable pots, soonest reset first"]
    prio --> cost["Flat before metered"]
    cost --> pressure["Higher pressure first, unknown counts as 1.0"]
    pressure --> reading["A pot with a reading before one without"]
    reading --> pos["Position in the file"]
```

Pressure is the share of the quota that is left divided by the share of the
window's time that is left. Above 1.0 quota will expire unused at the current
pace, below 1.0 it runs out before the reset. A pot nothing is known about
counts as 1.0.

A Claude Code pot has two windows. When one of them is below 1.0, the lowest
pressure counts. Otherwise the pressure of the longest window counts, which is
the quota that expires. A window whose reset has passed has no pressure until
the client reports the new one
([ADR 0005](adr/0005-the-order-of-pots-follows-pressure.md)).

## An example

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

## Reading the order

```sh
tokendealer status --all        # every pot of every profile
tokendealer status --json       # the same facts for a script
tokendealer next                # the id of the first usable pot in that order
tokendealer refresh kiro-work   # ask the client itself, and store the answer
```

`next` names the subscription to turn to when the one in use runs low. A task
does not always go there, because `run` asks more of a pot. `run --dry-run`
shows where a task would go; see [handover.md](handover.md).

`refresh` has something to ask on Kiro only. Claude Code and Copilot have no
command that prints usage, and a pot of theirs that is named gets a line that
says so, with the pot and the client.

## When there is no reading yet

Readings arrive as the clients are used. Until one has, a pot says `nothing
known yet` and is assumed usable. `doctor` notes it on a line that starts with
`--`. A note fails nothing, so right after a correct install `doctor` exits 0.

A pot that has a reading and no known limit gets a note too. For a Kiro pot
the note names `tokendealer refresh`, which reads the limit from the client.
Copilot has no command that prints it, so there the note says to set `limit`
for the pot.

## Which pot a session draws from

The client's directory (`home`) and the pot's `when_env` tell which pot a
session draws from. For Kiro `when_env` alone does. `doctor` also looks at the
variables that choose an account. `COPILOT_HOME` and `CLAUDE_CONFIG_DIR` are
expected when they name the directory of one of that client's pots, because
that is how a pot with a `home` is used. When one of them names another
directory the check fails, and the line lists the directories the pots have.
Any other account variable, such as a token, fails the check unless a pot
expects it through `when_env` or `env_pass`. A line names the variable and
never prints what it holds.

## The status line

Claude Code also shows a status line such as
`private | claude-private 5h 66% 7d 39% left | next kiro-private 98%`. It
holds the profile, the pot the session draws from with what its windows have
left, and up to two usable pots other than that one, best first, as in
`next kiro-work 98%, copilot-work`. When the session's own pot is the best,
the last part is left out. A pot whose limit is not known is named without a
share, and the second pot is left out before the line would be cut at 80
characters. The line starts with `!!` when the session draws from a pot its
profile may not use.

## See also

- [handover.md](handover.md) for how a task is sent to a pot.
- [clients.md](clients.md) for where each client's usage comes from.
- [ADR 0005](adr/0005-the-order-of-pots-follows-pressure.md) for why pressure
  decides.
