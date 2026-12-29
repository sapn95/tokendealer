# Install

tokendealer is a single program, `tokendealer`. This page lists every way to
get it and how a new release reaches each one. To wire it into a coding
assistant afterwards, run `tokendealer setup` (see [Setting up](#setting-up))
or read [clients.md](clients.md).

## Commands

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

The script puts the program into `~/.local/bin` and refuses an archive whose
checksum does not match the release's `SHA256SUMS`. `TOKENDEALER_BIN_DIR`
picks another directory, `TOKENDEALER_VERSION=v0.5.0` another release.

## Archives and attestation

Each [release](https://github.com/sapn95/tokendealer/releases) also has the
plain archives for Linux, macOS and Windows on x86-64 and ARM64. The Linux
binary is linked statically against musl and runs on any distribution, the
Windows one carries its C runtime. GitHub attests where every file was built:

```sh
gh attestation verify tokendealer-v0.5.0-aarch64-apple-darwin.tar.gz -R sapn95/tokendealer
```

The Windows executables are signed through SignPath Foundation once its
`SIGNPATH_ORGANIZATION_ID` is set in the repository; the
[code signing policy](code-signing.md) says how. Until then, and on macOS and
Linux, the binaries are not signed. macOS keeps a program that a browser downloaded
from starting until you allow it. One fetched by a package manager, `curl` or
`gh release download` starts as it is.

## From a checkout

With Rust 1.100, `make install` builds the program into `~/.local/bin`.

## How a release reaches each package manager

A version bump that is merged gets its tag from `.github/workflows/tag.yml`,
which starts `.github/workflows/release.yml` on it. The tag must match the
version in `Cargo.toml`. The workflow builds the archives for six targets,
attests them, and publishes the GitHub release with the archives, the .deb and
.rpm packages, the install script and the checksums. Then it hands the release
on.

```mermaid
flowchart LR
    tag["tag v*"] --> check["version matches Cargo.toml"]
    check --> build["build and attest, six targets"]
    build -.->|"SIGNPATH_ORGANIZATION_ID"| sign["SignPath signs the Windows executables"]
    sign -.-> build
    build --> release["GitHub release"]
    release --> files["install.sh, archives, .deb, .rpm"]
    release -.->|"looks on a schedule"| brew["Homebrew tap"]
    release -.->|"looks on a schedule"| scoop["Scoop bucket"]
    release -->|"PUBLISH_CRATE"| crates["crates.io"]
    release -->|"WINGET_TOKEN"| winget["winget"]
    release -->|"AUR_SSH_KEY"| aur["AUR"]
    release -->|"CHOCOLATEY_API_KEY"| choco["Chocolatey"]
```

Homebrew and Scoop come without a step:
[sapn95/homebrew-tap](https://github.com/sapn95/homebrew-tap) and
[sapn95/scoop-bucket](https://github.com/sapn95/scoop-bucket) look for new
releases on a schedule. The others each need an account and do nothing until
it is set up in the repository:

| Package manager | Repository setting | Set up once |
| --- | --- | --- |
| crates.io | variable `PUBLISH_CRATE=true` | publish the first version by hand, then add this workflow as a trusted publisher |
| winget | secret `WINGET_TOKEN` | a classic token with `public_repo`; the first version goes in by hand with `komac new` |
| AUR | secret `AUR_SSH_KEY` | an AUR account with the public half of that key; not set up, so there is no `tokendealer-bin` package yet |
| Chocolatey | secret `CHOCOLATEY_API_KEY` | a community.chocolatey.org account; a new package waits for moderation |
| Windows signing | variable `SIGNPATH_ORGANIZATION_ID`, secret `SIGNPATH_API_TOKEN` | a SignPath Foundation project `tokendealer` with the signing policy `release-signing` and the artifact configuration `release` from `packaging/signpath/` |

`Formula/tokendealer.rb` is the formula the tap copies, `packaging/` holds the
.deb, .rpm and Chocolatey definitions, `scripts/aur.sh` writes the AUR
`PKGBUILD`.

Started by hand without `publish`, the workflow builds and attests the same
archives and publishes nothing. That is how to try it before a release.

## Setting up

After the install, run:

```sh
tokendealer setup
```

It looks at this machine first, without a network. For each client it knows
it checks whether the program is on `PATH`, asks the program for its version,
lists the directories the client keeps its files in (the default one, and
others it can read, such as `~/.copilot-work`), says whether tokendealer's
hooks are in them, and names the accounts the files already show as signed in.
It also reads the git remotes of the repositories in one directory you name,
by default the parent of the current directory, and groups them by host and
owner. Only repositories below that directory are read, and credentials in a
remote are dropped.

Then it asks, with the default in brackets. Enter takes the default.

1. The profiles, `work` and `private` unless you name others.
2. Which of the remote groups belong to which profile. Nothing is assigned
   unless you say so.
3. For each client directory: whether to set up a pot, its name, which
   profiles may use it, flat or metered, its priority, a monthly limit where
   the client needs one, and the account it must be signed in as.
4. What a hook does when no rule names a profile (`unknown_profile`) and when
   a session runs on the wrong pot (`on_mismatch`).

You see the file before anything is written. It is written with comments, in
the form of [`examples/config.toml`](https://github.com/sapn95/tokendealer/blob/main/examples/config.toml),
and read back with the same loader `config check` uses, so a file that does
not pass is never written. On Unix it is readable by you alone.

A configuration that is already there is not replaced silently. Setup shows
the difference and asks, and the old file is kept next to it as
`config.toml.tokendealer-backup-<unix time>`. Of the old file the difference
shows no value of a pot's `env` or `when_env` and no comment, because a token
may stand there. Of an old file that is not a valid configuration it shows no
line at all; `tokendealer config check` says what is wrong with such a file.

Afterwards it offers to install the hooks of each client that has a pot, the
same step as `tokendealer install <client> --apply`, and ends with the
summary of `tokendealer doctor`.

| Option | Effect |
| --- | --- |
| `--yes` | Take every default and ask nothing, so no terminal is needed. Refuses to replace a configuration unless `--force` is also given. |
| `--dry-run` | Print the file and what would change, and write nothing. |
| `--force` | Replace an existing configuration without asking. The backup is still made. |
| `--scan <dir>` | The directory to read git remotes from. |

A pot is left out, with the reason, when the configuration loader would refuse
it. The usual case is a Copilot directory with no sign-in while there is more
than one profile: sign in with the client and run `setup` again.

## Next

For every key the file can hold, see [configuration.md](configuration.md). For
what each client supports, see [clients.md](clients.md). To remove the program
again, see [uninstall.md](uninstall.md).
