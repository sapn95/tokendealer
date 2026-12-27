# 0007: Rules and wording are configuration

**Status:** accepted, 2026-11-28.

## The problem

The rules that make this useful are the ones that name things: the git host
that means work, the directories of each side, the login a Copilot directory
has to be signed in with, the variable that switches a client to another
backend. They are different for every person, and a repository that carried
one person's would describe that person's employer.

The sentences are the other half. What a hook says is read by an assistant,
and whether the assistant then asks the user or carries on depends on the
wording. Wording that can only change with a release does not get tuned.

## The decision

Everything a person may want to change lives in one file,
`~/.config/tokendealer/config.toml`, and none of it in code: the profiles with
their `remotes` and `paths`, the pots with what selects them and what a
handed-over task gets, the switches under `[settings]`, the wrapper around a
task (`settings.template`) and the fifteen sentences under `[settings.texts]`.
A project file may adjust a few switches for one directory tree and nothing
else; [ADR 0008](0008-project-files-may-tighten-and-never-widen.md) says why
it may not carry rules or wording.

The file is read strictly. An unknown key is an error, because a misspelt rule
that is silently ignored is a rule that does not protect anything. A text may
use the placeholders that are filled in where it is said and no others. The
values are put in in one pass, so a task or a directory name that itself holds
`{task}` is never expanded. `tokendealer config check` reads the file back and
says what it understood.

A value of the wrong kind is refused by its line and by the kind that was
expected. What stands there is not repeated, because a value in this file can
be a token. The checks after that name the entry they mean: a pot id, a
profile name, a variable name. A variable name with `=` in it is not shown
either, because a value may follow the `=`.

The check also refuses what could not work as written. Two pots of one client
need something that tells their sessions apart, a `home` or a `when_env`.
Kiro has one sign-in and no variable that moves it, so there `home` does not
count: one `kiro-cli` sign-in is one pot, and two Kiro pots are refused unless
their `when_env` differs. The check cannot know whether a variable really
selects another account, so the refusal does not advise adding one. It says
that a variable made up for the purpose leaves both pots on the same sign-in.
A pot whose `env` sets a variable that its `when_env` wants unset is refused
as well.

The repository knows the shape and no names. `examples/config.toml` is what
`tokendealer config example` prints, with `git.example.com` and `example-user`
in it. It shows every key there is, each below a comment, and the optional
ones commented out with their defaults. `tokendealer config init` writes it to
its place and leaves a file that is already there alone. There is no built-in
profile: without profiles in the file a hook answers nothing.

What stays in code is what is true of a client whoever uses it: its flags, its
file formats, the variables that choose its account. The variables that start
with `TOKENDEALER_` stay tokendealer's own as well. A pot may not set, pass or
select on one, or it could point a task at another configuration or let it
hand over again.

## What was rejected

Rules for well-known hosts in the code. A public git host is private for one
person and work for the next.

Reading the file leniently. A typo in `remotes` would then leave the profile
without its rule, and nothing would say so.

Leaving a placeholder nobody fills in as it stands. The braces would reach the
assistant as they are, the fact they stand for would be missing, and nobody
would see it in the file.

## What it costs

Nothing works without the file. A hook without a configuration is silent, and
a command says where the file is expected and names `tokendealer config init`,
which writes it.

One mistake takes the whole file down. Until it is repaired the hooks apply no
rules: a session start says that the configuration cannot be read, and the
status line shows `tokendealer: config error`. A Copilot session has no
session-start hook and hears nothing of it.

The file has to be UTF-8. One in UTF-16 is refused, and the message names the
usual cause: output redirected with `>` in Windows PowerShell.

The check knows which placeholders a text may use and not which ones it needs.
An `ask` text without `{command}` is accepted, and the assistant is then not
told how to record the answer.

This build reads `version = 1` and nothing else.
