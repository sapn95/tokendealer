# 0010: A pot has a budget for handed-over tasks

**Status:** proposed, 2026-12-29.

## The problem

`run` asked whether a pot had anything left, and nothing else. A session
started eight tasks on one Copilot pot, four of them at a time and all on the
largest model. Within a quarter of an hour almost the whole quota of the month
was gone. Each single run was allowed, and the reading was right each time.
What was missing was a limit on how fast a pot may be used up, and a look at
what the first run had cost before the next ones started.

## The decision

Every Kiro and Copilot pot has a budget, also without a line of configuration.
`[pot.budget]` changes it. A run passes these checks before a client starts:

1. The model. `models` lists what is allowed. A model that `expensive` covers
   (`*opus*` and `*fable*` unless set) needs `--allow-expensive` on each run
   and counts against an allowance of its own.
2. The estimate. It is the average of the last five measured runs on that
   model within a week. Without one it is twenty calls times the multiplier of
   the model, which the client states or the name suggests. It has to fit the
   limit per run and what is left of the hour, the day and the month.
3. The slots. One run at a time on Copilot, four on Kiro. The others wait, up
   to their own time limit.
4. The probe. While a run is under way and no run on the model has been
   measured within the last hour, the next one waits. The real cost of the
   first is then the estimate for the rest.

The limits follow from the quota unless they are set. A run may use a
twentieth. The day gets what the month had left in the morning, divided by the
working days it still has. An hour gets a quarter of the day, and at least one
run.

A run that goes over its limit is ended. Copilot is started with
`--session-id` and `--max-ai-credits`, so the client stops itself. In addition
`run` reads the usage log of the session once a second and ends the client
when the amount is above the limit. Kiro has no such flag and states the cost
of a turn only at its end, so there the answers in the message log are counted
until then.

What each run used is kept in `spend/<pot>.json` in the state directory:
times, amounts, the model and the session id, never a word of the task
([ADR 0006](0006-the-text-of-a-prompt-is-never-stored.md)). The decision and
the entry are one step under the lock of the store. A run holds a lock on a
file of its own while it lives, so the place of a run that was killed becomes
free. A run whose cost cannot be read counts with its estimate. Where the
ledger cannot be read or written, `run` refuses
([ADR 0003](0003-hooks-fail-open-the-hand-over-fails-closed.md)).

## What was rejected

Limits that hold only when they are configured. The pot that was emptied had
no such line, and the next one will not have it either.

A daemon that queues the runs. The lock and the ledger do the same without
one ([ADR 0002](0002-no-daemon-no-port-no-network.md)).

Only the client's own limit. Kiro has none. Copilot's has a minimum of 30
credits and holds for one session, not for a day or for several runs.

Switching to a cheaper model by itself. The caller chose the model for a
reason. The refusal names the cheaper way, and the caller decides.

A budget for Claude Code pots. The client reports percentages of a window and
not amounts. The offload has limits of its own
([ADR 0009](0009-isolated-offload-to-a-private-pot.md)).

## What it costs

A run can be refused although the month has plenty left. With the default
limits a task on the largest model may not fit at all until `max_per_run` is
raised.

The limit of a run is not exact. A call that is under way finishes and is
paid for, so a run ends a little above its limit.

The budget holds for tasks handed over with `run`. A session a person starts
counts towards the day and is never stopped. A process that starts the client
itself is not held at all.

A run on Copilot without a model gets the client's own choice, which
tokendealer cannot see. It is estimated as an ordinary model and still ended
at its limit. `default_model` closes that gap.
