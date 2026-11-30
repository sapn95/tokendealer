# 0006: The text of a prompt is never stored

**Status:** accepted, 2026-11-28.

## The problem

A client hands its hook the whole event as JSON: the prompt, and on a tool
call the tool's name and input. Copilot's session start carries the first
prompt as well. The logs tokendealer reads for usage are the clients'
conversation logs, where almost every line is conversation.

So the text of both profiles passes through one program. If that program kept
any of it, its state directory would be the one place where work and private
lie side by side.

## The decision

An adapter reads the payload, keeps four fields and drops the rest. The event
it returns holds the client, the kind of event, the session id and the working
directory. The prompt is deliberately not part of it.

A tool call adds one more part: the tool's name and, when the tool's input
has a `command` that is text, that command. `on_mismatch = "handover"` needs
it to tell a call that hands the task over from one that does the work. The
command is held in memory for the length of one decision. It is not written to
a record, a block or a context, and the `Debug` form of an event shows only
whether there was one. The other members of a tool input are skipped like the
prompt.

The payload is read into a struct that declares only those fields. Every other
member, the prompt first of all, is skipped by the parser without ever
becoming a value, and a field of the wrong type counts as absent. A member
that can have more than one shape, such as the arguments of a Copilot tool call,
is read by a visitor that keeps the text it needs and skips the rest. A derived
`untagged` enum is not used for it, because that reads the whole value into
memory before it picks a variant. A payload
that is not a JSON object is an error that says so and no more: the parser's
own message is not passed on, because it can quote the payload.

`settings.override_words` needs one fact about a prompt: whether the user
wrote one of those words in it. When the list is not empty, the hook reads
the payload a second time with a visitor that looks into the `prompt` member
alone, checks the text the parser hands it, and keeps a yes or a no. The
prompt never becomes a value of its own, and the answer is all that reaches
the event. A session whose guard was lifted that way has the time of it in
its record, and the override log names the session, never the prompt.
`settings.override_by_asking` keeps the client's ids of the tool calls it put
to the user, up to eight, until one of them ends. An id is kept as
`safe_name` writes it: ASCII letters, digits, `.`, `_` and `-`, at most 80 of
them. Claude Code's ids are `toolu_` and a random part, which says nothing
about the call.

A session record holds the pinned profile, the pot, the directory, when the
session was last seen and the keys of the notices it was given. Nothing about
its prompts is kept, not even how many there were. No record, block or context
contains text from a prompt.

The usage scans follow the same rule. A log line is parsed only when it
contains the name of a usage event; every other line is read past, and a line
longer than 1 MiB is not held in memory.

A handed-over task goes to the client on standard input, and tokendealer
writes it to no file. `run --dry-run` prints the program, its arguments and
the names of the variables, and never looks at what the plan holds for
standard input.

## What was rejected

A log of payloads for debugging hooks. It is the first thing one wants when a
hook misbehaves, and it would be a second copy of every conversation.

A count of prompts per session or per pot. It looks harmless, and it is
already a record of how somebody works.

Reading the payload into a generic JSON value and picking the fields out of
it. The prompt would then be a value in memory, one line away from an error
message or a state file.

## What it costs

A hook that goes wrong cannot be replayed. There is no payload to look at, and
the error only says that it was not a JSON object.

There are no statistics of our own. What a pot has used is what its client
says or what its logs add up to.

The promise covers tokendealer's own files. The clients keep their
conversation logs as before, and a handed-over task becomes a prompt of the
client it goes to. A task given as arguments is also on tokendealer's own
command line, where the shell and the process list see it; one that comes on
standard input is not.
