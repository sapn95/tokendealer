# 0008: Project files may tighten and never widen

**Status:** accepted, 2026-11-28.

## The problem

One configuration file for a whole machine cannot say that this one directory
tree is different. A person wants to give a repository its profile, or to
refuse hand-overs above `read` there, without a rule for it in the global
file. The natural place for that is a file in the repository.

A repository is also input from somebody else. `git clone` puts whatever the
author wrote on the disk, and the next session starts there. Texts reach the
model's context, so a project file that could set one could write
instructions for the assistant. Pots, rules and environment variables would
let a clone point a task at an account the user never named.

## The decision

A file called `.tokendealer.toml` in a directory applies to every session that
works at or below it. The nearest file above the session's directory wins, and
files are not merged with each other. The search stops before the home
directory and before the root of the file system, so neither is ever read, and
it looks at most 64 directories up.

The file may hold these keys and no others:

- `profile`, which names a profile of the global configuration;
- under `[settings]`: `on_mismatch`, `unknown_profile`, `brief`, `warn_at`,
  `handover_tools`, `max_mode` and `offload`, which may only be `false`
  ([ADR 0009](0009-isolated-offload-to-a-private-pot.md)).

Any other key is an error that names the file and the line, as in the global
file. The file cannot define pots, profiles, rules, homes, arguments,
environment variables or `require` entries, and it cannot set a text: texts
land in the model's context. It cannot set `default_profile`, the template,
the timeout or `run_metered` either.

`profile` acts like a pin on the directory of the file. A rule of the global
configuration beats it, as it beats every pin
([ADR 0004](0004-a-rule-beats-a-pin.md)). The pin on a session and a pin on
that directory or a deeper one beat it too. It beats the default profile.
The name has to exist in the global configuration.

`max_mode` can only be lowered: a value above the global one makes the file
invalid. A project may tighten what `run` allows and may never widen it.

The file is read only when it belongs to the owner of the home directory and
neither group nor others can write to it (on Unix; elsewhere every file
passes, as for repositories in `git`). A file that does not pass is ignored,
and `doctor` and `config check` say why.

What happens to a file that may be read and is not valid depends on who asks.
A hook goes on without it, because hooks fail open
([ADR 0003](0003-hooks-fail-open-the-hand-over-fails-closed.md)). `run` stops
with the error, because it fails closed: a project that asked for a lower
`max_mode` and cannot be read must not be treated as one that did not.
`doctor` fails and `config check` exits with 4.

The same holds for a file of the user's own that cannot be opened, for example
with mode 0200: the hooks ignore it, and `run` stops with exit code 4. A file
that belongs to somebody else stays ignored everywhere, because it is not the
user's to ask for anything, and `doctor` says why.

A directory on the way up that cannot be searched, for example for lack of
the search permission, is treated the same way: whether a file is there is not
known, so the hooks go on and `run` stops with exit code 4.

One function, `project::effective`, turns the global configuration and a
directory into the configuration that holds there. The hook, `status`, the
status line, `profile` and `run` all go through it.

## What was rejected

Letting a project file set texts, to reword the hook for one repository. A
clone could then tell the assistant anything, in the voice of tokendealer.

Letting a project file add profile rules. A rule in a repository is a rule
written by whoever controls the repository, and rules are what keep work and
private apart.

Merging every file from the directory up to the home directory. Which file set
which value would be hard to say, and a file far above could change a tree it
knows nothing about.

Ignoring an invalid file in `run` as the hooks do. A broken `max_mode` would
turn into the global one, which is the wider setting.

## What it costs

A project cannot switch a guard off for its own tree through a setting. `on_mismatch` may only
move up the order `ignore`, `warn`, `handover`, `block`, `unknown_profile` up
`ignore`, `ask`, `block`, and `handover_tools` may only leave tools out, so a
clone cannot silence the hooks or let a session on the wrong pot use more
tools. Nor can it move a directory out of a profile a rule gives it, widen a
hand-over or say anything to the assistant in its own words. A person who
wants a guard off for a tree sets that in the global configuration, which no
clone can write.

The `profile` key is the one thing in the file that can work the other way.
It beats the default profile and a pin on a directory above the file, so where
one of those gave the tree its profile, a file that arrives with a clone
names another one, and the mismatch guard then measures every session there
against the profile of the file. A session that was refused before the clone
may go through after it. That is what letting the file beat the default
costs. A rule beats the file, so a tree that has to stay in a profile needs a
rule, and a project file that came with a `git clone` is worth reading, as a
`Makefile` is.

The check on the owner uses the owner of the home directory, as the
repository check does, and not the user id of the process. Where the home
directory belongs to somebody else, as in some containers, no project file is
read. The file is opened without waiting, so that a FIFO of that name cannot hold a
hook for ever, and then judged as a regular file. On a Unix target where the
flag for that is not known, no project file is read at all: the hooks ignore
it, `run` refuses where one exists, and `doctor` says project files are not
supported on this system. Linux, macOS and Windows are not such targets. It is opened once. Its type, owner and mode are taken from that
open handle and the text is read from it, so a link swapped in after the check
cannot lead the read somewhere that was not checked.

`install` reads the global configuration only, and it writes the tool hook
for every client that has one, whatever that configuration says. A project
that switches to `on_mismatch = "handover"` gets the context on every prompt
and the refusal of tool calls, because the hook decides at run time from the
settings of the session's directory.
