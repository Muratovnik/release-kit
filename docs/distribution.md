# Building and qualifying a distribution

Users install the [published CLI](../README.md#install). This page is for maintainers:
how a release of the native `relkit` is built, what it contains, how its files can be
verified and how this repository releases itself.

From 1.0.0 a release is the Rust `relkit` alone.

## Identity and build

The version of a release is the `version` of the `relkit` package in
`crates/relkit/Cargo.toml`, the file `[release] version_file` in `relkit.toml` names;
`relkit --version` reports it. `version_pattern` matches only `X.Y.Z`, so a pre-release
version there cannot be planned. `Cargo.lock` carries the same version: after editing the
manifest, run `cargo check` without `--locked`, which rewrites the lock's `relkit` entry,
and commit both files. The release workflow fetches the dependencies with
`cargo fetch --locked` before it builds, so a lock that does not match fails there
instead of being rewritten on the runner. The READMEs install from
`releases/latest/download` and name no version, so a release changes no README.

[dist](https://github.com/axodotdev/cargo-dist) 0.34.0 builds the release files from
`dist-workspace.toml`, with the `dist` profile of the workspace's `Cargo.toml` (the
release profile with thin link-time optimisation). Each target is built natively on its
own GitHub-hosted runner:

| Target | Archive | Runner |
| --- | --- | --- |
| `x86_64-unknown-linux-gnu` | `relkit-x86_64-unknown-linux-gnu.tar.gz` | `ubuntu-22.04` |
| `aarch64-unknown-linux-gnu` | `relkit-aarch64-unknown-linux-gnu.tar.gz` | `ubuntu-22.04-arm` |
| `x86_64-apple-darwin` | `relkit-x86_64-apple-darwin.tar.gz` | `macos-15-intel` |
| `aarch64-apple-darwin` | `relkit-aarch64-apple-darwin.tar.gz` | `macos-15` |
| `x86_64-pc-windows-msvc` | `relkit-x86_64-pc-windows-msvc.zip` | `windows-2022` |

The Linux builds come from Ubuntu 22.04 and need glibc 2.35 or newer. No target builds
for musl, and none for Windows on Arm: there the x64 build runs under emulation.

dist's global step then reads every target's manifest and writes `sha256.sum` and two
installers, `relkit-installer.sh` and `relkit-installer.ps1`. These eight files are the
release set that `[release] assets` names. dist's source archive, its per-archive
`.sha256` files, its updater and its own CI are not used.

## Archives and `sha256.sum`

A `.tar.gz` archive holds one directory named after the archive,
`relkit-<target>/`, with the executable `relkit` and the documents the `include` list
of `dist-workspace.toml` names. The `.zip` archive holds `relkit.exe` and those documents
at its root. `relkit update`, the wrappers `.github/relkit` and `.github/relkit.ps1` and
the candidate smoke all take the executable from exactly these places.

`sha256.sum` has one line `<sha256> *<archive>` for each archive. It lists the archives
only, not the installers, so `relkit.toml` declares no
`checksum_file`: the coordinator checks every asset against the digest GitHub records
for it instead. `relkit update` and the candidate smoke read `sha256.sum`, and the
release workflow requires its `relkit-*` lines to name exactly the archives it built.

Each installer carries its release's version, archive names and download address
`https://github.com/Muratovnik/release-kit/releases/download/<tag>`, so it installs only
that release. It picks the archive for the machine and installs `relkit` into the `bin`
directory of `CARGO_HOME` (`~/.cargo/bin` by default), adding it to `PATH`;
`RELKIT_DOWNLOAD_URL` replaces the download address, as it does for `relkit update`.

## Integrity and trust

`sha256.sum` detects bytes that changed relative to it. Downloaded beside the files it
lists, it is not an independent identity check: it is a **hash inventory, not a digital
signature**. Review of the original release remains necessary; malicious code can carry
matching hashes.

The installers rely on TLS and the immutable release. `relkit-installer.sh` checks the
archive against its embedded SHA-256 only when `sha256sum` is available and otherwise
says that it skips the check; `relkit-installer.ps1` checks no digest.

The verified install path checks the archive before it is unpacked. Download the
archive for your platform, then check that it belongs to the signed release and that this
repository's release workflow built it:

```sh
gh release download vX.Y.Z --repo Muratovnik/release-kit --pattern relkit-x86_64-unknown-linux-gnu.tar.gz
gh release verify-asset vX.Y.Z relkit-x86_64-unknown-linux-gnu.tar.gz --repo Muratovnik/release-kit
gh attestation verify relkit-x86_64-unknown-linux-gnu.tar.gz --repo Muratovnik/release-kit
```

`vX.Y.Z` is the release's tag; replace the archive name with the one for your
platform. [`gh release verify-asset`](https://cli.github.com/manual/gh_release_verify-asset)
checks the file against the immutable release's signed attestation, and
[`gh release verify`](https://cli.github.com/manual/gh_release_verify) checks the
release itself. [`gh attestation verify`](https://cli.github.com/manual/gh_attestation_verify)
checks the build provenance the release workflow's tag run signs for every release file.
Then unpack the archive and put `relkit` on `PATH`. None of these checks, nor a clean
scan, proves code quality or the absence of private information.

## Scanner platform and cache behavior

`relkit` provisions its engines (Betterleaks, Lychee and git-cliff) for the platform it
was compiled for, not for the machine's native architecture: an x64 build running under
emulation takes x64 engines. All three engines have pins for Linux GNU x64 and arm64,
macOS x64 and arm64 and Windows x64. Betterleaks and git-cliff also have a Windows arm64
pin; Lychee has none. The released x64 Windows build therefore runs a full audit on
Windows on Arm, where the installer and the wrappers choose it. A `relkit` built natively
for Windows arm64 cannot provision Lychee: its link check needs an executable named by
`RELKIT_LYCHEE`. The GNU pins do not promise musl or Alpine compatibility.

Engine archives and executables default to the target's ignored `.cache/release-kit/`.
Managed-cache use verifies the archive digest, compares the executable with its own
pinned digest, then checks its version. `RELKIT_CACHE_DIR` can select a shared cache;
writing to a cache outside the project also requires that exact approved absolute path
in `RELKIT_APPROVED_EXTERNAL_CACHE`. `RELKIT_BETTERLEAKS`, `RELKIT_LYCHEE` and
`RELKIT_GIT_CLIFF` instead select operator-provisioned executables: only their version
is checked, so their independent verification belongs to the operator.
`RELKIT_GIT-CLIFF`, the name earlier releases read for git-cliff, still works when
`RELKIT_GIT_CLIFF` is not set.

`--no-download` refuses missing verified engine archives and a pinned `relkit` missing
from its cache. Release and update downloads are separate; the flag is not a general
offline promise. See [updates](updates.md) and
[local releases](local-releases.md).

Pinned `relkit` builds have a cache of their own, per user: `<cache>/<sha256>/relkit`,
named by the digest of the archive the build came from, under
`${XDG_CACHE_HOME:-~/.cache}/relkit/bin` on Linux, `~/Library/Caches/relkit/bin` on
macOS and `%LOCALAPPDATA%\relkit\bin` on Windows. An entry is never written over. The
archive is kept beside the build, for a run that names this cache in
`RELKIT_PINNED_CACHE` ([the pin and the wrappers](updates.md)).

## Command lifetime

The release coordinator runs every project command with separate arguments,
noninteractive standard input and a time limit: `command_timeout` in `[release]`, 600
seconds by default; this repository allows 7200 for its Rust gates and smoke. On Windows
a command starts suspended inside a job object whose processes end when its last handle
closes, so nothing it starts escapes. On Unix a command leads its own process group;
ending it sends the group SIGTERM, waits five seconds, sends SIGKILL and confirms the
group is gone.

Timeouts remain failures or unknown remote outcomes, not proof that a publication did
not happen. A command whose process tree cannot be confirmed gone is an unconfirmed
cleanup: `prepare`, `run` and `resume` return a structured `release_cleanup_unconfirmed`
error with no automatic retry, and keep the release lock, receipt, log and scratch.
Confirm that the owned commands and their descendants have stopped before removing that
exact lock by hand, and use the same version to reconcile the remote outcome. Forced
host kills, power loss and deliberate detachment cannot promise cooperative cleanup; no
global process search or termination of unrelated processes occurs.

## Releasing this repository

release-kit releases itself with `publisher = "github-actions"`
([the Actions adapter](release-coordinator.md)): GitHub Actions builds and tests the
release set in a tagless run, and the push of the release tag drafts the release in a
second run of `.github/workflows/release.yml`. The maintainer's local `relkit release
run` checks that draft against the prepared candidate and publishes it. Every `relkit`
step in the workflow runs a `relkit` built from the same commit, with
`RELKIT_DELEGATE=0` set for the whole workflow, so nothing hands the command to the
build the committed pin names.

### The tagless run

`gh workflow run release.yml --ref main -f version=vX.Y.Z` starts these jobs, each named
in `[release] candidate_jobs`:

- `build (<runner>, <target>)`, one per row of the table above: dist 0.34.0, which the
  workflow installs from its official release archive and refuses unless the archive's
  SHA-256 is the digest the workflow records; `cargo fetch --locked`;
  `dist build --artifacts=local` for the target; the candidate smoke
  `relkit-candidate-smoke`, built for the same target.
- `global`: dist installed the same way, then `dist build --artifacts=global` over
  every target's manifest, which writes `sha256.sum` and the installers; its artifact
  is the release set.
- `test (<runner>)` on `ubuntu-22.04`, `windows-2022` and `macos-15`:
  `cargo xtask check`, after `.github/actions/gates/action.yml` installs the toolchain
  and provisions the engines: every gate, with the conformance cases against the built
  `relkit`.
- `smoke (<runner>, <target>)` on six runners, the five build runners and
  `windows-11-arm` with the x64 Windows build under emulation: the candidate smoke on
  the release set, as a user of that platform receives it, with no Python reachable. It
  checks the eight files and `sha256.sum`, each archive's layout, the unpacked and the
  installed `relkit --version`, the wrapper of a repository pinned to the candidate and
  a real-engine audit that finds a synthetic credential.
- `candidate`, after all of them: every archive held to its line of `sha256.sum`, then
  `relkit release bundle "$VERSION" --assets .cache/candidate`, which writes
  `relkit-candidate.json` binding the commit, the workflow, the run and its attempt and
  each file's size and SHA-256. It uploads the artifact `release-candidate`.

The workflow keeps its artifacts for 14 days, so prepare and publish within that time.

When a job of this run failed for a reason outside the commit (GitHub found no runner
for it, or a download failed), rerun the failed jobs instead of starting another run.
Wait until the whole run has finished, then:

```sh
gh run rerun RUN_ID --failed
```

This repeats the failed and cancelled jobs and the jobs that need them, `candidate`
always among them, on the same commit. GitHub carries the results of the passed jobs
into the new attempt, and `candidate` records that attempt, so `release prepare
--ci-run` takes the same `RUN_ID`. Rerun as often as needed before `prepare`; an attempt
started after it invalidates the prepared candidate. A failure the commit caused needs a
new commit and a new run. The rerun is for the tagless run only: `release run` and
`resume` refuse a tag run whose attempt changed after they had observed it.

### The local path

Release coordination runs from the main checkout; it refuses a linked worktree. Use one
`relkit` built from the release commit for every step, with `RELKIT_DELEGATE=0` so that
it does not hand the command to the build the pin names, and do not rebuild it before
the publication ends: `resume` requires the tool version that planned the run.

1. Commit the release on `main`: the version in `crates/relkit/Cargo.toml` and
   `Cargo.lock`, and the dated `CHANGELOG.md` entry drafted with
   `relkit notes X.Y.Z --draft`, reviewed and curated. Push `main` and start the tagless
   run as above.
2. Build the coordinator and prepare the candidate the finished run built:

   ```sh
   cargo build --locked --release -p relkit
   RELKIT_DELEGATE=0 target/release/relkit release prepare vX.Y.Z --ci-run RUN_ID
   ```

   `prepare` requires the run to be the `workflow_dispatch` run of `release.yml` at
   `HEAD` with every candidate job passed, downloads `release-candidate` and checks it
   against its manifest. It then runs `[release] checks` (`cargo fmt --check`: the
   candidate's test jobs already ran `cargo xtask check` on that commit), the worktree
   and history audits with the maintainer's owner policy (`owner_audit`), the guard
   check (`require_guard`) and the smoke, which builds `relkit-candidate-smoke` in a
   Git-free snapshot of the commit and runs it on the downloaded files. It creates no
   tag.
3. Plan and review: `RELKIT_DELEGATE=0 target/release/relkit release plan vX.Y.Z`.
4. Publish with the reviewed plan hash:

   ```sh
   RELKIT_DELEGATE=0 target/release/relkit release run vX.Y.Z --publish --plan-hash PLAN_HASH
   ```

   `run` checks again, creates the annotated tag naming the candidate's run, attempt and
   fingerprint, and pushes `main` and the tag in one atomic push. The tag's run has one
   job, `publish`: it builds `relkit`, runs `relkit release promote` to download exactly
   the candidate the tag names, writes the committed notes with `relkit notes`, attests
   every file with `actions/attest` and verifies each attestation, creates the draft
   with `gh release create --draft` and checks it with `relkit release draft`. It does
   not publish. `run` waits for that job, checks the draft against the candidate (names,
   sizes, digests and notes), publishes it, then verifies the immutable release, its
   signed attestation and asset membership, the provenance from the tag's run, and the
   smoke on the published files.

An interrupted `run` continues with
`RELKIT_DELEGATE=0 target/release/relkit release resume vX.Y.Z --publish`, using the
same binary. GitHub delivery needs GitHub CLI 2.98.0 or newer.

The tree of tag `v1.0.0` still carries the pin of the pre-release pilot build, the build
the guard and the wrappers ran before 1.0.0 and that no release publishes. After the
publication, `target/release/relkit update --release v1.0.0 --dry-run`, then the same
with `--plan-hash PLAN_HASH`, pins 1.0.0, and the commit of that change on `main`
replaces the pilot pin. A declared runner matrix is not
execution evidence: record the actual runs, and complete the
[publication review](publication-review.md) separately.
