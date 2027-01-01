# Development

How to build, check and release tokendealer. For how the code is laid out, see
[architecture.md](architecture.md).

## The gate

```sh
make check        # formats, lints, tests and the coverage floor
make format       # rewrites; never in CI
make mutants      # slow: mutation testing, run weekly in CI
prek run -a       # the same checks as hooks, before `git add`
```

The gitleaks hook scans only what is staged, so before `git add` it checks
nothing. After staging, run `prek run gitleaks` once more.

`make check` needs a few tools beyond cargo. The top of the `Makefile` lists
how to install them:

| Tool | What it checks |
| --- | --- |
| `cargo fmt`, `taplo`, `shfmt` | Rust, TOML and shell formatting (`.taplo.toml`, `.editorconfig`) |
| `cargo clippy` | lints, with `-D warnings` |
| `cargo doc` | every doc link resolves, private items included |
| `cargo machete` | no unused dependency |
| `cargo llvm-cov` | at least 95% of the lines are covered |
| `shellcheck`, the leak lint | shell scripts, and no real address in the repository |
| `typos` | spelling in code and documents (`_typos.toml`) |
| `markdownlint-cli2`, `lychee` | Markdown style, and links inside the repository |
| `actionlint`, `zizmor` | the workflows, and their security |

`rust-toolchain.toml` pins the compiler CI builds with. A Homebrew or
distribution cargo ignores that file, so keep the local one on the same
release. `make install` builds the program into `~/.local/bin`.

## Where code goes

Each module is a short root file, `src/<module>.rs`, with its parts in
`src/<module>/`. Unit tests sit in `src/<module>/tests.rs`, or in
`src/<module>/tests/` split by topic. Tests that run the built binary are in
`tests/`. A production file stays under about 500 lines and a function under
about 80.

## CI

CI runs the same commands as `make check`, one job each, so that a red check
names itself instead of being a log to go and read. It adds what a laptop does
not need every time.

| Job | What it runs |
| --- | --- |
| `format` | `cargo fmt` |
| `lint` | clippy, clippy for the Windows target, rustdoc, shellcheck, the leak lint |
| `workflows` | actionlint, yamllint, markdownlint |
| `spelling, formats, links` | typos, taplo, shfmt, lychee, cargo-machete, zizmor, PSScriptAnalyzer |
| `secrets` | gitleaks, a secret scan |
| `dependencies` | `cargo deny` against `deny.toml` |
| `coverage` | `cargo llvm-cov`, failing below 95% of the lines |
| `test` | `cargo test --locked --no-fail-fast` on Linux, macOS and Windows, and a `cargo check` for the other architecture of each |

`mutants.yml` runs `cargo mutants` every Monday, split into shards. It blocks
nothing; a surviving mutant in the summary of the run points at a test that
checks less than it seems to. A red shard did not get through its mutants.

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
[Releases](https://github.com/sapn95/tokendealer/releases) page. To
release, merge a pull request that raises the version in `Cargo.toml`.
`.github/workflows/tag.yml` then creates the tag `v<version>` and starts
`.github/workflows/release.yml`, which builds and publishes the release. How a
release reaches each package manager is in [install.md](install.md).

If the tag is there and the release did not start, start it with
`gh workflow run release.yml --ref v<version> -f publish=true`.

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
| [0008](adr/0008-project-files-may-tighten-and-never-widen.md) | Project files may tighten and never widen |
| [0009](adr/0009-isolated-offload-to-a-private-pot.md) | Isolated offload to a private pot |
| [0010](adr/0010-a-pot-has-a-budget-for-handed-over-tasks.md) | A pot has a budget for handed-over tasks |

## Security

Security issues go through the channel in
[SECURITY.md](https://github.com/sapn95/tokendealer/blob/main/SECURITY.md),
not through a public issue.
