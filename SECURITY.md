# Security policy

## Reporting a vulnerability

Report it privately through
<https://github.com/sapn95/tokendealer/security/advisories/new>, not in a
public issue.

Say which commit or version you ran, the operating system, the client and its
version, and the steps. Leave out tokens and anything that names you: the
output of `tokendealer doctor` holds home directories.

The answer comes in the advisory. A fix ships with the advisory published
next to it.

## What counts

In scope: a hook or `run` that lets one profile's account, token or
environment reach another, a way around a rule or a pin that an honest
session could hit by accident, prompt text written to disk, any network
access, and a write that `install` did not show first.

Out of scope: the clients themselves (Claude Code, Kiro, Copilot CLI); report
those to their vendors. A session that runs commands can change its own
environment and pins, so profiles keep honest sessions apart and are not a
sandbox against one that sets out to cross them.
