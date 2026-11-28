# Install

tokendealer is a single program, `tokendealer`. This page lists every way to
get it and how a new release reaches each one. To wire it into a coding
assistant afterwards, see [clients.md](clients.md).

## Commands

| System | Command |
| --- | --- |
| macOS, Linux | `brew install sapn95/tap/tokendealer` |
| macOS, Linux | `curl -fsSL https://github.com/sapn95/tokendealer/releases/latest/download/install.sh \| sh` |
| Windows | `winget install sapn95.tokendealer` |
| Windows | `scoop bucket add sapn95 https://github.com/sapn95/scoop-bucket; scoop install sapn95/tokendealer` |
| Windows | `choco install tokendealer` |
| Arch Linux | `yay -S tokendealer-bin` |
| Debian, Ubuntu | `sudo apt install ./tokendealer_<version>-1_amd64.deb`, from the release |
| Fedora, RHEL | `sudo dnf install ./tokendealer-<version>-1.x86_64.rpm`, from the release |
| any, with Rust | `cargo binstall tokendealer`, or `cargo install --locked tokendealer` to compile |

The script puts the program into `~/.local/bin` and refuses an archive whose
checksum does not match the release's `SHA256SUMS`. `TOKENDEALER_BIN_DIR`
picks another directory, `TOKENDEALER_VERSION=v0.1.1` another release.

## Archives and attestation

Each [release](https://github.com/sapn95/tokendealer/releases) also has the
plain archives for Linux, macOS and Windows on x86-64 and ARM64. The Linux
binary is linked statically against musl and runs on any distribution, the
Windows one carries its C runtime. GitHub attests where every file was built:

```sh
gh attestation verify tokendealer-v0.1.1-aarch64-apple-darwin.tar.gz -R sapn95/tokendealer
```

The binaries are not signed. macOS keeps a program that a browser downloaded
from starting until you allow it. One fetched by a package manager, `curl` or
`gh release download` starts as it is.

## From a checkout

With Rust 1.100, `make install` builds the program into `~/.local/bin`.

## How a release reaches each package manager

A tag `v*` runs `.github/workflows/release.yml`. The tag must match the
version in `Cargo.toml`. The workflow builds the archives for six targets,
attests them, and publishes the GitHub release with the archives, the .deb and
.rpm packages, the install script and the checksums. Then it hands the release
on.

```mermaid
flowchart LR
    tag["tag v*"] --> check["version matches Cargo.toml"]
    check --> build["build and attest, six targets"]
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
| AUR | secret `AUR_SSH_KEY` | an AUR account with the public half of that key |
| Chocolatey | secret `CHOCOLATEY_API_KEY` | a community.chocolatey.org account; a new package waits for moderation |

`Formula/tokendealer.rb` is the formula the tap copies, `packaging/` holds the
.deb, .rpm and Chocolatey definitions, `scripts/aur.sh` writes the AUR
`PKGBUILD`.

Started by hand, the workflow builds and attests the same archives and
publishes nothing. That is how to try it before a tag.

## Next

Write a configuration and wire up a client: see
[configuration.md](configuration.md) and [clients.md](clients.md). To remove
the program again, see [uninstall.md](uninstall.md).
