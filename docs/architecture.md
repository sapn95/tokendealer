# Architecture

For contributors. tokendealer is a Rust library with a thin binary
(`src/main.rs` parses the command line, runs it and exits with its code).
It reads what each coding-assistant subscription has left, keeps work and
private apart, and hands tasks to the official command-line clients. A pot is
one quota, and a profile is a context that must not mix with another, such as
`work` and `private`.

## The overview

```mermaid
flowchart LR
    subgraph clients["Clients"]
        cc["Claude Code"]
        ki["Kiro"]
        co["Copilot CLI"]
    end
    cfg[("config.toml")]
    state[("state directory")]
    td["tokendealer"]
    cc -->|"hook, status line"| td
    ki -->|"hook"| td
    co -->|"hook"| td
    clients -.->|"usage files on this machine"| td
    cfg --> td
    td <--> state
    td -.->|"run: the client's own CLI"| clients
```

Everything is a short-lived process. There is no daemon, no port and no
network ([ADR 0002](adr/0002-no-daemon-no-port-no-network.md)). The state
directory holds small JSON files that are written whole: readings, pins and
session records.

## The modules

`src/lib.rs` splits the library along three seams. The first is what is true
on this machine: `config`, `paths`, `git`, `store` and `time`. The second is
what follows from it: `profile` decides which profile a directory or session
belongs to, `quota` and `rank` decide which pot to use next, and `dealer`
turns a hook event into a decision. The third is how each client is spoken to:
`clients` holds one adapter per client, `exec` decides what may be handed to a
client, `budget` how fast a pot may be used up by it, `process` starts it and
`install` writes its hook files. The rest is the command line (`cli`),
`doctor`, `setup`, `render`, `glob` and `error`.
`setup` holds the discovery, the questions and the text of a first
configuration. It asks each adapter what it needs through the `Client` trait
and names no client itself; the command in `cli/setup.rs` runs it in order.

The map shows the main dependencies, not every one.

```mermaid
flowchart TD
    main["main"] --> cli["cli"]
    cli --> doctor["doctor"]
    cli --> dealer["dealer"]
    cli --> exec["exec"]
    cli --> install["install"]
    cli --> render["render"]
    doctor --> dealer
    dealer --> profile["profile"]
    dealer --> rank["rank"]
    dealer --> exec
    dealer --> install
    dealer --> git["git"]
    exec --> clients["clients"]
    exec --> process["process"]
    exec --> budget["budget"]
    budget --> clients
    budget --> store
    exec --> profile
    exec --> rank
    install --> clients
    process --> clients
    profile --> glob["glob"]
    profile --> config["config"]
    profile --> store["store"]
    rank --> quota["quota"]
    rank --> config
    render --> rank
    clients --> store
    clients --> config
    quota --> time["time"]
    store --> paths["paths"]
    config --> paths
```

| Module | What it does |
| --- | --- |
| `cli` | The command line. Each subcommand is a thin layer: read the configuration, call into the library, print. `hook` and `statusline` are started by other programs and follow rules of their own. |
| `config` | The configuration file: profiles, pots and settings. Read strictly, so an unknown key is an error. |
| `paths` | Where tokendealer keeps its files, and how paths in rules are read. |
| `git` | Which repository a directory belongs to, read straight from `.git`, so no `git` is started. |
| `glob` | Wildcard matching for profile rules: `*` and `?` and nothing else. |
| `store` | The state directory: small JSON files, written whole, with one lock. Two kinds of state: readings and scan caches that can come back, and pins that cannot. |
| `time` | Seconds since the Unix epoch, in UTC, without a calendar library. A month is a UTC calendar month. |
| `profile` | Which profile a session or a directory belongs to. A rule beats a pin, and a pin beats the default. |
| `project` | The `.tokendealer.toml` of a directory tree: where it is found, whether it is trusted, and the configuration that holds in that directory ([ADR 0008](adr/0008-project-files-may-tighten-and-never-widen.md)). |
| `commandline` | A strict grammar that says whether a shell command is nothing but one program with arguments. `handover` mode uses it. |
| `quota` | What a pot has left, and how urgently the rest should be used. |
| `rank` | The order in which pots should be used. |
| `dealer` | What tokendealer decides when a client fires a hook. Nothing here returns an error. |
| `clients` | One adapter per client, behind one trait: how its hooks speak, where its usage can be read, how it is started without a terminal. Submodules `claude`, `kiro` and `copilot`. |
| `exec` | Handing a task to a client, and asking a client for its usage. This is where the profile rule is enforced for `run`. |
| `budget` | What handed-over tasks may use of a pot: the estimate, the limits, the places, and the ledger of what each run used ([ADR 0010](adr/0010-a-pot-has-a-budget-for-handed-over-tasks.md)). |
| `process` | Starting other programs: finding them, giving them a clean environment, making sure they end. It knows nothing of pots or profiles. |
| `install` | Writing the hook files of a client: shows the change first, writes only where the file is still what it showed, keeps a backup, leaves foreign entries alone. |
| `doctor` | `tokendealer doctor`: what works on this machine and what does not. |
| `render` | Text for people: the status table and the status line. Plain text, no colour or cursor control. |
| `error` | One error type for the whole crate. Its kinds map to the exit codes in [commands.md](commands.md). |

An adapter in `clients` only knows how its client speaks. Everything that
decides something lives in `dealer`, `exec` and `budget`.

## A prompt passes the hook

A hook has milliseconds and must never be the reason a prompt is lost. So the
decision about profile and pot comes first, from a handful of small files, and
usage is read afterwards and only as far as a notice needs it.

```mermaid
sequenceDiagram
    participant C as Client
    participant H as tokendealer hook
    participant F as Config and state

    C->>H: prompt event, JSON on stdin
    Note over H: reads session id, directory and event name, skips the prompt
    H->>F: read configuration, rules and pins
    H->>H: profile: rule, session pin, directory pin, default
    H->>F: read readings, record the session
    alt a refusal is configured and applies
        H-->>C: refuse the prompt
    else otherwise
        H-->>C: context: overview or notice, or nothing
    end
    Note over H,C: any error, panic or 1.5 s: exit 0, nothing said, the prompt goes through
```

The deadline of 1.5 seconds is enforced by a watchdog. A payload above 16 MiB
is answered with nothing.

## The order of pots

`rank` compares pots in turn on usable, `priority`, flat or metered, pressure,
having a reading, and position in the file. The diagram is in
[pots.md](pots.md).

## A task is handed over

`exec` chooses the pot, `process` starts the client. The diagram is in
[handover.md](handover.md). The profile rule is enforced in `exec`, and `run`
fails closed.

## Tests

Unit tests sit next to each module in a `tests.rs`. Integration tests are in
`tests/`: `handover.rs`, `hooks.rs`, `install.rs`, `project.rs`, `run.rs`,
`setup.rs` and `status.rs`, with helpers in `tests/common`. The names in fixtures are invented; see
[development.md](development.md).

## Decisions

The decisions a reviewer would question are in
[the ADRs](development.md#decision-records).
