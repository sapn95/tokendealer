# Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io/),
certificate by [SignPath Foundation](https://signpath.org/).

The Windows executables in the
[releases](https://github.com/sapn95/tokendealer/releases) are signed with
Authenticode once the repository variable `SIGNPATH_ORGANIZATION_ID` is set;
releases before that are unsigned. `Get-AuthenticodeSignature tokendealer.exe`
shows whether a copy is signed. The archives for macOS and Linux are not
signed this way. Every archive has a checksum in `SHA256SUMS` and a build
provenance attestation, which
`gh attestation verify <file> --repo sapn95/tokendealer` checks.

## Team roles

tokendealer has one maintainer, who holds all three roles:

- Committers and reviewers: [sapn95](https://github.com/sapn95). A change
  from anyone else comes as a pull request and is reviewed before it is merged.
- Approvers: [sapn95](https://github.com/sapn95). Every signing request is
  approved by hand.

The maintainer uses multi-factor authentication on GitHub and on SignPath.

## What gets signed

Only `tokendealer.exe`, built from this repository by
[`.github/workflows/release.yml`](../.github/workflows/release.yml) on
GitHub-hosted runners when a release tag `v*` is pushed:

1. The workflow builds the executable for `x86_64-pc-windows-msvc` and
   `aarch64-pc-windows-msvc`. [`build.rs`](../build.rs) gives it a version
   resource with the product name `tokendealer` and the version in `Cargo.toml`.
2. It hands the executable to SignPath, which checks that the file came from
   this workflow and that its product name and version match
   [the artifact configuration](../packaging/signpath/artifact-configuration.xml).
3. The approver approves the request, SignPath signs, and the workflow checks
   the signature before it packs the archive that winget, Scoop and Chocolatey
   install.

A build started by hand is never signed.

## Privacy

This program will not transfer any information to other networked systems
unless specifically requested by the user or the person installing or
operating it. tokendealer itself opens no network connection
([ADR 0002](adr/0002-no-daemon-no-port-no-network.md)). The assistant clients
it starts on request, such as Claude Code, Kiro or GitHub Copilot, talk to
their own services under their own privacy policies.

## Installing and removing

Installing tokendealer changes no client's settings. Only
`tokendealer install <client> --apply`, or saying yes to that step in
`tokendealer setup`, writes the hooks; without `--apply` the command only shows
what it would write, and every changed `settings.json` keeps a backup next to
it. [Uninstall](uninstall.md) says how to take it
out of each client and off the machine.
