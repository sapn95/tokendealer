# 0003: Hooks fail open, the hand-over fails closed

**Status:** accepted, 2026-11-28.

## The problem

tokendealer is started in two ways that fail in opposite directions.

A client starts `tokendealer hook` on every prompt, and Claude Code starts
`tokendealer statusline` besides. If either breaks and the client takes that
for a refusal, a bug in a helper stands between a person and their assistant,
in every session at once.

`tokendealer run` starts a client on an account. If it guesses the profile
wrong, a task from one side is worked on with the other side's subscription,
and that cannot be taken back afterwards.

One rule for both would be wrong for one of them.

## The decision

**The hooks fail open.** When the first argument is `hook` or `statusline`:

- a command line that does not parse, any error and any panic end in exit code
  0 with at most one line on standard error. A panic hook that prints nothing
  is installed first.
- input is read on a thread of its own, up to 16 MiB. If it has not ended
  after 1000 ms, or standard input is a terminal, the answer is nothing. A
  payload above 16 MiB is cut at the bound, what is left is not JSON, and the
  answer is nothing as well.
- a watchdog ends the process with exit code 0 after 1500 ms, whatever it is
  doing. An answer that is being written at that moment is let finish, for at
  most another 500 ms, and once it is out the process exits with the answer's
  own code.
- without a configuration file both are silent. With one that cannot be read,
  a session start gets one line of context that says so and names `config
  check`, and the status line shows `tokendealer: config error`.
- a state directory that cannot be read or made stops no answer. Opening it
  creates nothing, and what a hook decides without it is said below.

The only non-zero exit a hook ever makes is the one that carries a decision:
on Kiro a refused tool call is exit code 2. Inside the hook the order follows
from the same rule. What can refuse comes first and reads no usage, and usage
is read afterwards, only as far as a notice needs it.

The crate's lints back this up: `unwrap`, `expect`, `panic!` and indexing are
warnings, and CI treats warnings as errors.

**The hand-over fails closed.** `run` refuses, with exit code 3 and a sentence
on what to do, whenever it is not certain:

- no profile applies, or the session that asks has none. The session is
  found through a variable of its client: `CLAUDE_CODE_SESSION_ID`,
  `KIRO_SESSION_ID`, and for Copilot `COPILOT_AGENT_SESSION_ID`, the one the
  client's help documents;
- the task's directory belongs to another profile than the session that asks;
- the pot is not for the profile, takes no tasks, or its `require` entry does
  not hold;
- the mode is above `settings.max_mode`;
- the process is itself a handed-over task (`TOKENDEALER_DEPTH` is set);
- the pins file or a session record cannot be read.

A project file that may be read and is not valid, one of the user's own that
cannot be opened, and a directory on the way to one that cannot be searched
stop `run` too, but as a configuration error with exit code 4
([ADR 0008](0008-project-files-may-tighten-and-never-widen.md)).

**State that cannot be read is never a default.** That holds on both sides.
The state cannot be read when the pins or the session record do not parse, and
when a file or a link that leads nowhere stands where the directory should be.
A directory that is not there at all is empty state and no fault.

A hook then still decides. A rule needs no state and would beat any pin, so a
rule gives the profile as always, and a session on a pot its profile may not
use is refused or warned as configured. Without a rule the session counts as
one without a profile and `unknown_profile` applies. It does not fall through
to `default_profile`, because the damaged file may hold the pin that says
`work`. Such a session is answered as one that cannot remember: nothing is
looked up, nothing is written, and the overview and a warning are given on
session start only. The status line goes by the same rule and shows the
profile a rule gives, and `?` where no rule answers.

**`block` is as strong as the client allows.** Claude Code can refuse a
prompt. Kiro and Copilot cannot, so with `unknown_profile = "block"` a prompt
without a profile goes through there with a notice instead
(`texts.block_notice`): every tool call is refused until the user pins a
profile in a terminal, and the assistant is to say so and stop. The tool calls
after it are then refused with `texts.block`. Saying "this is refused" on a
prompt that goes through would be wrong, and the assistant's own attempt to
run the command would be a tool call and refused again.

## What was rejected

Hooks that fail closed. Every bug, and every payload a new client version
sends, would then stop prompts.

A hand-over that takes its best guess: the default profile when the state is
unreadable, or the profile named with `--profile` when the directory says
otherwise. `--profile` is an argument anyone who can run the command can
write, so it decides only where the directory has no profile and no session is
calling.

Letting a handed-over task hand over again. It was checked when it was
started and its hooks stay silent after that, so a second hand-over would
start from a session nothing looks at.

## What it costs

A broken installation is quiet. A hook that fails says at most one line on
standard error, and a missing configuration says nothing, so the sessions run
unchecked until somebody looks. `tokendealer doctor` is there for that.

A hook that the watchdog ends has answered nothing. A notice is remembered
only after its text is made, so it is given the next time.

A refusal can be lost. A payload above 16 MiB is answered with nothing: a
prompt or a tool input of that size is not read in part to save a refusal
that was due. On Copilot a tool hook that times out lets the call run.

Copilot hears less than the other two. It hands a hook's context to the
assistant with a prompt only, so it has no session-start hook, and what the
others are told there reaches it with the first prompt. Two things are said on
session start alone and never reach a Copilot session: that the configuration
cannot be read, and the overview and a warning while the state cannot be used.
The refusals do not depend on either.

That `COPILOT_AGENT_SESSION_ID` holds the same id the hooks get, under which a
session is pinned, is what the client's help says. It has not been compared in
a running session. If the two differ, `run` finds no pin under the id it is
given and refuses the task, unless the directory has a profile of its own. The
mistake would cost a hand-over and not send one to the wrong side.

The closed side refuses real work. One damaged pins file stops every hand-over
until it is repaired or removed. `doctor` reads the pins for that reason and
reports a file it cannot read as a failed check.

Neither side is a sandbox. A process that can run commands can start a client
itself.

Profiles keep honest sessions apart, and nothing here holds against an
assistant that runs commands to get around them. It can drop the variable
that names its session and name the profile itself, as in
`env -u CLAUDE_CODE_SESSION_ID tokendealer run --profile private` from a
directory that has no profile, and `run` then has nothing to check the
argument against. The `/td` command lets Claude Code run
`tokendealer profile set` with any arguments without asking, so the
assistant can pin a profile wherever no rule answers.
