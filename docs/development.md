# Development

How to build, check and release tokendealer. For how the code is laid out, see
[architecture.md](architecture.md).

## The gate

```sh
make check        # cargo fmt --check, clippy, shellcheck, the leak lint, markdownlint, cargo test
make format       # rewrites; never in CI
```

`rust-toolchain.toml` pins the compiler CI builds with. A Homebrew or
distribution cargo ignores that file, so keep the local one on the same
release. `make install` builds the program into `~/.local/bin`.

## CI

CI runs the same commands as `make check`, one job each, so that a red check
names itself instead of being a log to go and read. It adds what a laptop does
not need every time.

| Job | What it runs |
| --- | --- |
| `format` | `cargo fmt` |
| `lint` | clippy, clippy for the Windows target, shellcheck, the leak lint |
| `workflows` | actionlint, yamllint, markdownlint |
| `secrets` | gitleaks, a secret scan |
| `dependencies` | `cargo deny` against `deny.toml` |
| `test` | `cargo test --locked --no-fail-fast` on Linux, macOS and Windows, and a `cargo check` for the other architecture of each |

## Invented names

The names in fixtures, tests, examples and documents are invented:
`example.com`, `example-user`. No real host, company or account belongs there.
`scripts/leak-lint.sh` fails on any IPv4 address that is not from a
documentation range or loopback. Names it cannot check, so that half of the
rule is kept by reading.

## Writing documents

`markdownlint-cli2` runs over every `*.md` file with the config in
`.markdownlint-cli2.jsonc`. The README ships on crates.io, so its links into
`docs/` are absolute. Links between the files in `docs/` are relative.

## Releases

Release notes are on the
[Releases](https://github.com/sapn95/tokendealer/releases) page. A tag `v*`
that matches the version in `Cargo.toml` builds and publishes a release
(`.github/workflows/release.yml`). How a release reaches each package manager
is in [install.md](install.md).

## Decision records

The decisions a reviewer would question are in [docs/adr](adr):

| | |
| --- | --- |
| [0001](adr/0001-official-surfaces-only.md) | Official surfaces only |
| [0002](adr/0002-no-daemon-no-port-no-network.md) | No daemon, no port, no network |
| [0003](adr/0003-hooks-fail-open-the-hand-over-fails-closed.md) | Hooks fail open, the hand-over fails closed |
| [0004](adr/0004-a-rule-beats-a-pin.md) | A rule beats a pin |
| [0005](adr/0005-the-order-of-pots-follows-pressure.md) | The order of pots follows pressure |
| [0006](adr/0006-the-text-of-a-prompt-is-never-stored.md) | The text of a prompt is never stored |
| [0007](adr/0007-rules-and-wording-are-configuration.md) | Rules and wording are configuration |

## Security

Security issues go through the channel in
[SECURITY.md](https://github.com/sapn95/tokendealer/blob/main/SECURITY.md),
not through a public issue.
