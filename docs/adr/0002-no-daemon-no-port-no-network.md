# 0002: No daemon, no port, no network

**Status:** accepted, 2026-11-28.

## The problem

Hooks of several sessions run at the same time, in different clients, and all
of them need the same facts: which directory is pinned to which profile, what
a session was already told, what each pot has left. A hook has milliseconds
and must never be the reason a prompt is lost. Reading usage is the slow part:
the session logs of Kiro and Copilot hold whole conversations, and in Kiro's a
line can be megabytes long.

The usual answer is a background service that watches the logs, keeps the
numbers in memory and answers the hooks over a local port.

## The decision

Every start of tokendealer is a short process that reads a handful of small
files, answers and exits. Nothing keeps running between two of them.

State is small JSON files in one directory, written whole. Every write goes to
a temporary file in the same directory and is renamed into place. A change to
the pins or to a session record reads the file, alters it and writes it back
under the one lock of the store. A hook and the status line wait for it at
most 250 ms, a command a person started five seconds. Scan caches are written
without the lock. A scan cache is read, extended and written back, and when
two hooks do that at the same moment the later one stands. It only remembers
how far the logs were read and what was found, so what was lost is read
again. A reading that tokendealer works out from a pot's logs, or that
`refresh` takes from the client, is written without the lock as well and
replaces the stored one whole.

A reading from Claude Code's status line is merged with the stored one under
the lock. Each session of a pot draws its own status line, and one that has
been idle shows what its last answer said. For a window with the same reset,
the larger share stays. A window with a later reset is taken as it is, and
one with an earlier reset leaves the stored window in place. A stored window
that the status line does not name at all is carried over for as long as its
reset lies ahead, because a client may report one window without the other;
its numbers are then older than the time the reading is dated by. A reset
that lies further ahead than twice the length of its window is not believed:
a status line that brings one is read without it, and a stored window that
has one neither stays nor is carried.

Opening the state directory touches nothing, and the first write creates it.
`status` and `next` create it only to keep a reading or a scan cache. A
hook that has nothing to remember leaves none behind,
and a hook can decide in a home directory that takes no write. `doctor` is the
one command that makes the directory without storing anything: it tests
whether the directory takes a write, removes the test file again and leaves
the directory empty.

Usage is read in pieces. An adapter remembers per log how far it has read and
what it found, so the next look reads only what was appended. A hook reads at
most 8 MiB of new log; a scan that reaches the limit stores how far it came
and reports nothing, so the caller keeps the reading it has and the next hook
carries on. A prompt hook uses a stored reading that is younger than 60
seconds without looking at the logs at all.

A scan leaves out what it cannot use and keeps the rest. A log that cannot be
opened is skipped and tried again the next time. A last line without its
newline is left for a later scan, and it is not read again while the log keeps
its size and its modification time. When an adapter fails altogether, the
stored reading stays in force whatever its age: no reading at all counts as
usable, and the stored one may say that the pot is empty.

What a hook can avoid starting, it does not start. The remotes of a repository
are read straight from `.git`, not asked from `git`. Time is seconds since
1970 and a calendar of its own, because a date library would be one more
dependency in a binary that every hook starts.

Nothing opens a socket. `deny.toml` refuses the crates that exist to open
connections (`curl`, `hyper`, `mio`, `native-tls`, `openssl`, `reqwest`,
`rustls`, `socket2`, `tokio`, `ureq`), however they get into the tree, and
`clippy.toml` refuses `TcpStream`, `TcpListener` and `UdpSocket` where they
would first appear. Reaching for one is a design change and not a line of
code.

## What was rejected

A daemon. It has to be started, kept alive and reached, and reaching it means
a socket or a port. A hook would then depend on a second program being up.

A database for the state. The pins and the session records are a few kilobytes
each; a rename and one lock are enough to keep two writers from losing each
other's change.

Asking the vendor's service for usage. That is the network and a credential,
and [ADR 0001](0001-official-surfaces-only.md) rules both out.

Asking `git` for the remotes. That is a process start in every hook, and `git`
is not on every hook's `PATH`.

## What it costs

Every hook is a process start and a few file reads, on every prompt. That is
also why the tool hook is the costly one: it runs before every tool call. It
is installed always, because a project file may tighten a setting to a
refusal, and it answers nothing and writes nothing where none applies.

A reading is as old as the last look. After a long break the first hooks may
report nothing new, because each one reads 8 MiB and stops. A Claude Code pot
only has what its status line last delivered, since nothing of ours is there
to ask in between; `status` marks a reading that is more than an hour old
with `as of 3d 2h ago`.

Nothing tidies up in the background, because nothing runs there. A session
record that nobody touched for seven days is removed by the next session start
of the same client, and the pin of that session goes with it. A prompt renews
its record under the lock, so the sweep removes a record under the lock as
well, and only after it has looked at the record's age again there. A writer that is
killed between writing and renaming leaves a `.tmp` file behind, which nothing
reads. In the directory of a client's session records such a file is removed
by the same session start once it is an hour old. Next to a reading, a scan
cache or the pins it stays until somebody deletes it. Copilot has no
session-start hook
([ADR 0003](0003-hooks-fail-open-the-hand-over-fails-closed.md)), so nothing
removes its session records.

An update that cannot get the lock in time fails. In a hook, after 250 ms,
that never changes the decision; a notice may then be given a second time.
`profile set`, `run` and the other commands a person starts wait five
seconds, so that a pin does not fail because a hook was writing in that
moment.
