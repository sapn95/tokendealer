# 0004: A rule beats a pin

**Status:** accepted, 2026-11-28.

## The problem

Two things can say which profile a directory belongs to. A rule in the
configuration matches the remotes of the repository or the path. A pin is set
with `tokendealer profile set`, on a directory or on one session, and taken
back with `profile unset`.

They can disagree, and the common answer is that the more specific and more
recent one wins, which is the pin. Here that answer has a hole. With
`unknown_profile = "ask"` the assistant is told to ask the user and is handed
the command that records the answer, so the assistant runs `profile set`. A
pin can be set by whoever can run a command.

## The decision

The answer comes from the source that is hardest to get wrong. The first one
that answers wins:

1. the rules of the configuration, profiles in the order written, for each
   one first its `remotes` and then its `paths`;
2. the pin on the session;
3. the pin on the directory, or on the nearest pinned directory above it;
4. `settings.default_profile`.

A pin only answers where no rule does, and it can never move a directory out
of the profile a rule gives it.

A pin that contradicts a rule is refused when it is set, with exit code 3 and
a message that names the rule. For a pin on a session the directory in the
session's record is checked the same way. A pin that names a profile the
configuration no longer has is skipped.

`run --profile` is weaker still: it may confirm the profile that was found,
and it decides only when no session is calling and the directory has no
profile.

The two kinds of rule do not rest on the same thing. A `paths` rule rests on
the configuration file alone, the file the user wrote. The pattern stands
there, and it is compared with the directory the session runs in. That
directory arrives with its symbolic links followed, so the literal part of a
pattern, the components before the first wildcard, is resolved the same way
before the two are compared. A rule written as `~/work/*` holds when `~/work`
is a link to another volume. `config check` and `doctor` say what such a rule
is matched as.

What follows the first wildcard names no one directory and cannot be resolved.
For that part the question is whether letter case counts. On Windows it never
does. Elsewhere the directory the literal part resolved to is asked once: when
its spelling in upper case and its spelling in lower case are the same
directory, the volume ignores case, and the rule is compared without regard to
it. When that cannot be told, case counts, as the rule is written.

A `remotes` rule is evaluated on what stands in `.git/config`. The remotes of
every repository around the directory count, up to 64 levels, so a `git init`
in a subdirectory, a nested clone or a submodule adds remotes and cannot shed
those of the repository around it. A `.git` entry counts when it leads to a
git directory with a `HEAD` and a config file; an empty directory of that name
hides nothing. But `.git/config` lies in the repository the assistant works
in, and a program that can run commands can rewrite it. The rule then sees
another remote or none.

A `.git` that another user of the machine put there must not decide the
profile of the directories below it. So for a directory inside the home
directory, a repository whose top lies above the home directory is not
asked. A `.git` in `/` or in the root of a drive, such as `C:\.git`, is
never asked. On Unix a repository is asked only when its `.git`, the git
directory and the common directory it leads to, and its config file belong
to the owner of the home directory; where that owner cannot be read, no
repository is asked. Only the literal `url` keys of the config file count.
`[include]`, `[includeIf]` and `insteadOf` are not followed, and `doctor`
notes a repository that has an include section. A remote with a blank, with a
character outside `A-Z a-z 0-9 . _ ~ : / @ % + -` and the brackets of an IPv6
address, or longer than 200 characters is dropped, because a remote is shown
to the assistant. That is judged on the host and path, after any user and
password are gone. `doctor` notes a repository that is passed over for its
owner, with the reason.

## What was rejected

The pin wins. One command would then move a repository of the employer into
the private profile, and the assistant can run that command.

Accepting the pin and not looking at it. Such a pin would never be read, and
whoever set it would believe it had moved the directory.

Asking only the nearest repository for its remotes. An empty `.git` directory
in a subdirectory was then enough to cut that subdirectory off from the remote
of the repository git itself still puts it in, and a pin to the other profile
was accepted there.

Comparing a `paths` pattern as the text it is written in. A rule through a
symbolic link never matched then, `config check` called it fine, and the
directory fell through to a pin or to the default profile.

## What it costs

An exception to a rule is an edit of the configuration file. The refusal says
so: change the rule if the directory belongs elsewhere.

Where no rule answers, a pin decides, and it may be one the assistant set
after asking.

A `remotes` rule is as good as the `.git/config` it reads. It sorts
repositories by where they come from and does not hold against a program that
rewrites the remote. What has to stay apart needs a `paths` rule.

A repository that is shared between users of one machine, or one that a
directory inside the home directory only reaches through a checkout above
the home directory, gives no remotes. Nor does any repository where the home
directory belongs to another user, as in some containers. Its directories fall through to a
`paths` rule, a pin or the default.

The order of the profiles in the file carries weight. The first profile with a
matching rule wins, so a repository with a remote on each side belongs to the
profile written first, and the stricter one has to stand there. That holds for
the `paths` rule as well: it is only reached when no `remotes` rule of an
earlier profile has matched.

A nested repository carries the remotes of the one around it. A private clone
inside a work checkout has a remote on each side, and the profile written
first takes it.

Whether a volume ignores case is not always seen. Linux gives a path back as
it was asked for, so a directory there that folds case is taken for one that
tells case apart. And a literal part that is itself the mount point of a
volume is answered by the volume it is mounted on.

The owner of a repository is checked before its config is read, not on the
same open file. Another user who can write a directory between the home
directory and the repository could swap the repository in between. Inside
the home directory that needs a directory its owner made writable for
others, so this is accepted.
