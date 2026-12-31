# tokendealer

Knows what each coding-assistant subscription has left, keeps work and private
apart, and hands a task to another client's official command-line program.

Three subscriptions are three quotas, each on a clock of its own. What a
flat-rate plan has left at its reset is paid for and gone. Some of the
subscriptions belong to an employer and the others do not, and a session that
draws from the wrong one mixes the two.

tokendealer calls each quota a pot. It reads what a pot has left from files
the clients keep on this machine and puts the pots in the order to use them,
so that nothing paid for expires unused. It tells every session which profile
it is in and whether its pot belongs to that profile. It can also pass a
bounded task to the client of another pot.

It uses Claude Code, Kiro and GitHub Copilot CLI as they are, through their
documented hooks, flags and files. It opens no network connection, touches no
credential and keeps nothing of a prompt. It does not make one client run on
another vendor's subscription;
[ADR 0001](docs/adr/0001-official-surfaces-only.md) says why that idea was
dropped.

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
    clients -->|"hooks, status line"| td
    cfg --> td
    td <--> state
    td -.->|"run: a task to another client"| clients
```

## Install

| System | Command |
| --- | --- |
| macOS, Linux | `brew install sapn95/tap/tokendealer` |
| macOS, Linux | `curl -fsSL https://github.com/sapn95/tokendealer/releases/latest/download/install.sh \| sh` |
| Windows | `winget install sapn95.tokendealer` |
| Windows | `scoop bucket add sapn95 https://github.com/sapn95/scoop-bucket; scoop install sapn95/tokendealer` |
| Windows | `choco install tokendealer` |
| Debian, Ubuntu | `sudo apt install ./tokendealer_<version>-1_amd64.deb`, from the release |
| Fedora, RHEL | `sudo dnf install ./tokendealer-<version>-1.x86_64.rpm`, from the release |
| any, with Rust | `cargo binstall tokendealer`, or `cargo install --locked tokendealer` to compile |

Archives, checksums and attestation are described in the
[install guide](https://github.com/sapn95/tokendealer/blob/main/docs/install.md).

## Quick start

```sh
tokendealer setup                        # find the clients, ask a few questions, write the configuration
tokendealer status                       # the pots of the current profile, best first
tokendealer doctor                       # configuration, clients and hook files
tokendealer run -- summarise the open TODOs in this repository
```

`setup` offers to install the hooks as its last step. To do it by hand, or to
start from the commented example instead, use `tokendealer config init`,
`tokendealer config check` and `tokendealer install <client> --apply`.

Readings arrive as the clients are used. Until then a pot says `nothing known
yet` and is assumed usable.

## Documentation

- [Install](https://github.com/sapn95/tokendealer/blob/main/docs/install.md): every way to get it, and how a release reaches each package manager.
- [Configuration](https://github.com/sapn95/tokendealer/blob/main/docs/configuration.md): where the file lives, its settings and `config check`.
- [Profiles](https://github.com/sapn95/tokendealer/blob/main/docs/profiles.md): rules, pins and the `/td` chat command.
- [Pots](https://github.com/sapn95/tokendealer/blob/main/docs/pots.md): what a pot is and how pressure orders them.
- [Handing a task over](https://github.com/sapn95/tokendealer/blob/main/docs/handover.md): `run`, modes, environment, time limit and choosing the model.
- [Offloading a task](https://github.com/sapn95/tokendealer/blob/main/docs/offload.md): `run --offload`, an isolated run of a task without work data on a pot of another profile.
- [Clients](https://github.com/sapn95/tokendealer/blob/main/docs/clients.md): wiring each client up and what it supports.
- [Guarantees and limits](https://github.com/sapn95/tokendealer/blob/main/docs/guarantees-and-limits.md): what it promises and where it falls short.
- [Commands](https://github.com/sapn95/tokendealer/blob/main/docs/commands.md): the command table and exit codes.
- [Privacy policy](https://github.com/sapn95/tokendealer/blob/main/PRIVACY.md): what it reads and stores, for how long, and how to delete it.
- [Uninstall](https://github.com/sapn95/tokendealer/blob/main/docs/uninstall.md): taking it out of a client and off the machine.
- [Code signing policy](https://github.com/sapn95/tokendealer/blob/main/docs/code-signing.md): how the Windows executables are signed. Free code signing provided by SignPath.io, certificate by SignPath Foundation.
- [Architecture](https://github.com/sapn95/tokendealer/blob/main/docs/architecture.md): modules and data flow, for contributors.
- [Development](https://github.com/sapn95/tokendealer/blob/main/docs/development.md): the gate, CI, releases and the decision records.

## Development

```sh
make check        # cargo fmt --check, clippy, shellcheck, the leak lint, markdownlint, cargo test
make format       # rewrites; never in CI
```

The [development guide](https://github.com/sapn95/tokendealer/blob/main/docs/development.md)
has CI, releases and the list of decision records.

## Licence

MIT, see [LICENSE](LICENSE). Security issues go through the channel in
[SECURITY.md](SECURITY.md), not through a public issue.
