# release-kit

[![Release](https://img.shields.io/github/v/release/Muratovnik/release-kit?label=release&color=blue)](https://github.com/Muratovnik/release-kit/releases)
[![License](https://img.shields.io/github/license/Muratovnik/release-kit?color=blue)](LICENSE)
[![Downloads](https://img.shields.io/github/downloads/Muratovnik/release-kit/total?label=downloads)](https://github.com/Muratovnik/release-kit/releases)

**English** · [Русский](README.ru.md) · [简体中文](README.zh-CN.md)

Check a Git repository before you publish it. One command runs secret scanning,
Markdown link checks and the file and history rules a project declares for itself.
It can also prepare release files, deliver them to a directory or GitHub, and verify
what was published.

## What it looks like

```text
$ relkit audit
relkit audit: passed
relkit audit: pass (exit 0, 4.1s)
```

```text
$ relkit audit
[README.md]:
[ERROR] .../docs/deploy.md (at 3:9) | File not found. Check if file exists and path is correct

🔍 1 Total (in 0s) 🔗 1 Unique ✅ 0 OK 🚫 1 Error

relkit audit: failed
  Lychee failed
relkit audit: fail (exit 1, 5.8s)
```

Exit `0` means the configured checks passed for that scope. Exit `1` means findings:
read the paths and fix or review them. Exit `2` means configuration or execution
failed, which is not a clean security result. Exit `3` means a release step is still
pending, or that the relkit a repository pins could not be started; see
[exit code 3](#exit-code-3). For automation use `audit --json` and the
[result contract](docs/cli-json.md).

Every command ends with one line, `relkit <command>: <status> (exit N, X.Xs)`, where
the status is `pass`, `fail`, `refused`, `pending` or `error` and `N` is the exit code
the process returns. Without `--json` it is the last line of standard output, so
`relkit audit | tail -n 1` still shows the verdict and its exit code; with `--json` it
goes to standard error and standard output stays exactly one JSON object. Long steps
write timestamped `[time] stage NAME: start` and `done (X.Xs)` lines, with a heartbeat
while they run, to standard error.

## Install

`relkit` is a single executable. It needs Git on PATH and does not need Python. The
installers take it from the latest release.

On Linux, macOS, or in Git Bash on Windows:

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.sh | sh
```

On Windows, from PowerShell or Command Prompt:

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.ps1 | iex"
```

The installer downloads the archive for your system, puts `relkit` in `$CARGO_HOME/bin`
(by default `~/.cargo/bin`, where Rust's tools also live) and adds that directory to
PATH: the sh installer through your shell's startup files, the
PowerShell installer in your user `Path`. It records the installation in a receipt,
`relkit-receipt.json`. Open a new terminal so it reads the new PATH, then check:

```text
relkit --version
```

Each release's installer installs that release. To install a particular release,
replace `latest/download` with `download/vX.Y.Z` in the address. To update the
installed command, run the installer again: `relkit update` moves a repository's pin,
not the installed command.

The installers read these variables, set for the installer's own process, as in
`… | RELKIT_NO_MODIFY_PATH=1 sh`:

| Variable | Effect |
| --- | --- |
| `RELKIT_INSTALL_DIR=<dir>` | Install into `<dir>/bin` instead of `$CARGO_HOME/bin` |
| `RELKIT_NO_MODIFY_PATH=1` | Leave PATH unchanged |
| `RELKIT_UNMANAGED_INSTALL=<dir>` | Install into `<dir>` itself, without a receipt or a PATH change, for example in CI |
| `RELKIT_DOWNLOAD_URL=<url>` | Download the archives from this mirror of the release's files |

The installers check little beyond the connection. The sh installer compares the
archive with its SHA-256 digest only when `sha256sum` is available, and the PowerShell
installer compares nothing. Both rely on HTTPS and on the published release being
immutable. To check the files yourself, use the [verified install](#verified-install).

### Platforms

| System | Target |
| --- | --- |
| Linux on x64 | `x86_64-unknown-linux-gnu` |
| Linux on arm64 | `aarch64-unknown-linux-gnu` |
| macOS on Intel | `x86_64-apple-darwin` |
| macOS on Apple silicon | `aarch64-apple-darwin` |
| Windows on x64 or arm64 | `x86_64-pc-windows-msvc` |

The release carries one archive per target: `relkit-<target>.tar.gz`, or
`relkit-x86_64-pc-windows-msvc.zip` for Windows. Windows on arm64 has no build of its
own: it runs the x64 build under Windows' x64 emulation, which the PowerShell installer
chooses there, and that build uses the x64 scanners. The Linux builds need glibc 2.35 or
newer. There is no musl build, so Alpine and other musl-based systems are not
supported.

### Verified install

Beside the archives, the release publishes `sha256.sum`, which lists their SHA-256
digests, and a GitHub attestation for each of its files. With the
[GitHub CLI](https://cli.github.com/), in an empty directory, and with `target` set to
your system's target from the table above:

```sh
target=x86_64-unknown-linux-gnu
gh release download --repo Muratovnik/release-kit --pattern "relkit-$target.tar.gz" --pattern sha256.sum
grep " \*relkit-$target.tar.gz\$" sha256.sum | sha256sum --check
gh release verify-asset --repo Muratovnik/release-kit "relkit-$target.tar.gz"
gh attestation verify "relkit-$target.tar.gz" --repo Muratovnik/release-kit --signer-workflow Muratovnik/release-kit/.github/workflows/release.yml
tar -xzf "relkit-$target.tar.gz"
```

On Windows, in PowerShell:

```powershell
$zip = "relkit-x86_64-pc-windows-msvc.zip"
gh release download --repo Muratovnik/release-kit --pattern $zip --pattern sha256.sum
$line = (Get-Content sha256.sum) -match [regex]::Escape(" *$zip")
if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne ($line -split " ")[0]) { throw "checksum mismatch" }
gh release verify-asset --repo Muratovnik/release-kit $zip
gh attestation verify $zip --repo Muratovnik/release-kit --signer-workflow Muratovnik/release-kit/.github/workflows/release.yml
Expand-Archive $zip -DestinationPath relkit
```

The digest check prints `OK` (on macOS, use `shasum -a 256 --check` in place of
`sha256sum --check`). `gh release verify-asset` checks the file against the release's
own attestation, and `gh attestation verify` checks that this repository's release
workflow built it. Without a tag, `gh release download` and `gh release verify-asset`
use the latest release; give both the same tag, such as `vX.Y.Z`, to verify another.
Then move `relkit-<target>/relkit`, or `relkit\relkit.exe` on Windows, into a directory
on your PATH.

### In a repository that pins relkit

A repository can pin the relkit its hooks and CI run. `.github/relkit.pin` names a
release and the size and SHA-256 digest of each of its archives, and the wrappers
`.github/relkit` (sh) and `.github/relkit.ps1` (PowerShell) run that build. Inside such
a repository the installed `relkit` hands every command except `update` to the pinned
build, so the terminal gets the verdict the hooks and CI get. It downloads that build
once into a per-user cache, checks its size and digest against the pin, and runs it
with the same arguments; without `--root`, from the repository's top directory, as the
hooks run it. `relkit update` always runs the installed build; the
[update guide](docs/updates.md) describes the pin, the wrappers and moving a repository
to another release.

A repository with neither a pin nor the Python release's zipapp is not set up for
release-kit, and `relkit update` and `relkit protect install` refuse in it. To pin it,
run `relkit update --init --dry-run` from its root to review the plan, then
`relkit update --init`: it writes and stages the pin, both wrappers and their
`.gitattributes` lines and installs the guard, as
[pinning a new repository](docs/updates.md#pinning-a-new-repository) describes. Commit
the staged files; from then on, `relkit update` moves the pin.

The pinned build is the repository's code, and it runs unreviewed, the way a Gradle
wrapper does: before running `relkit` in a checkout you do not trust, set
`RELKIT_DELEGATE=0` to keep the installed build.

### Moving from the Python release-kit

Releases before 1.0.0 were a Python package: a wheel installed with
`uv tool install` or `pipx`, or a zipapp a repository committed as
`.github/relkit.pyz`. Releases from 1.0.0 on publish neither.

- Remove the old command with `uv tool uninstall release-kit`, or
  `pipx uninstall release-kit` if pipx installed it, before or after installing
  relkit. Until then, whichever `relkit` comes first on PATH answers.
- The installed relkit does not run a repository's `.github/relkit.pyz`: it runs itself
  there, and `python .github/relkit.pyz` still runs the zipapp. Move each such
  repository once, with the installed relkit: review the plan with
  `relkit update --dry-run`, then run `relkit update`. It writes the pin and the
  wrappers, removes `.github/relkit.pyz` and replaces an installed guard with hooks that
  start no Python. The [update guide](docs/updates.md) gives the details and how to undo
  the move. CI steps that ran `python .github/relkit.pyz` then run `.github/relkit`, or
  `.github/relkit.ps1` in PowerShell, with the same arguments.
- Releases from 1.0.0 on distribute no Python modules. Code that imports them from the
  zipapp, such as a test that imports `releasekit.config`, stops working with the move;
  the supported surface is the `relkit` command and its
  [JSON result](docs/cli-json.md).

## First check in an existing project

Work from the root of the Git repository you want to check. No hook, private sibling
or hosting account is needed for this path.

Create `relkit.toml`, merging deliberately if the file already exists:

```toml
[exposure]
required_ignores = [".cache"]
```

That is the whole policy. Without a `.betterleaks.toml`, the secret scan uses
Betterleaks' maintained default rules, so no scanner configuration is needed to start.
Add the file only to change the scan, for example to pin `betterleaksMinVersion` or to
add a narrow allowlist:

```toml
title = "project secret scanning"
betterleaksMinVersion = "1.8.1"

[extend]
useDefault = true
```

Name another path with `betterleaks_config`; a configured file that does not exist
means the same default.

Add `.cache/` to the project's `.gitignore` **before running the audit**, keeping any
existing rules, and create the directory, unless it exists, so the first audit
validates the directory-only ignore before any scanner writes to it:

```text
mkdir .cache
```

The starter lives in [examples/minimal](examples/minimal/relkit.toml): one file, which
also declares the changelog generator for `relkit notes --draft`. The scanner policy
above is in [examples/audit](examples/audit/README.md). No scanner is disabled in
either. Then:

```text
relkit audit
```

The first audit may download the pinned scanner archives. It checks tracked files and
untracked, unignored publication candidates, and does not stage, commit, install a
hook, tag, push or publish. Downloads and verified scanners belong in `.cache`, never
in Git.

After committing the configuration, check the complete local history:

```text
relkit audit --history
```

History needs a non-shallow clone and a clean tracked tree, and cannot inspect refs
that were never fetched. Existing historical findings may require a separate
owner-approved response; do not rewrite history just to obtain a pass.

## Requirements and limits

| Use | Requirements |
| --- | --- |
| `relkit` | Git on PATH; no Python |
| sh installer | `curl` or `wget`, `tar`, `mktemp` and `uname`; `unzip` in Git Bash, which installs the Windows zip |
| Verified install | GitHub CLI (`gh`) |
| Full audit | Pinned Betterleaks and Lychee executables; the first audit downloads and verifies them |
| Platforms | Linux x64/arm64 with glibc 2.35 or newer, macOS x64/arm64, Windows x64, and Windows arm64 through x64 emulation; see [platforms](#platforms) |
| GitHub delivery | `gh` 2.98.0+, authentication and the documented repository permissions |

relkit picks the scanner builds for the platform it was built for, so the x64 build
under emulation on Windows arm64 runs the x64 scanners. Unknown or unpinned scanner
platforms refuse rather than select an unverified binary. See
[distribution and platform details](docs/distribution.md).

The audit is not a general security assessment or proof that a project is safe to
publish. Private names must be declared by their owner. Built-in text rules use specific
patterns, not general language understanding. The audit does not inspect GitHub issues,
Actions logs or un-fetched history. LFS pointers, submodules and unsupported compressed
archives fail the relevant inspection. Linked worktrees are not supported by the release
coordinator. Read the [scope and exclusions](docs/audit.md#scopes) before adopting the
gate.

## Choose the next capability

| Task | Guide |
| --- | --- |
| Configure private paths, baselines or owner rules | [Audit policy and scopes](docs/audit.md) |
| Update a repository's pinned relkit, refresh its guard or undo an update | [Updates and recovery](docs/updates.md) |
| Validate and export curated release notes | [Release notes](docs/notes.md) |
| Build locally and deliver to a directory or GitHub | [Local releases](docs/local-releases.md) |
| Keep a GitHub Actions publisher | [Actions adapter](docs/release-coordinator.md) |
| Consume machine-readable results | [CLI JSON contract](docs/cli-json.md) |

## Documentation in other languages

English is canonical. A translation covers adopting the gate — install, first check,
audit policy, updates and recovery — and ships with the same release. Integration
surfaces and maintainer documents exist in English only, and command output, rule
names and configuration keys are never translated.

| Language | Guides |
| --- | --- |
| Русский | [Обзор](README.ru.md) · [Политика аудита](docs/ru/audit.md) · [Обновления](docs/ru/updates.md) · [Указатель](docs/ru/README.md) |
| 简体中文 | [概览](README.zh-CN.md) · [审计策略](docs/zh-CN/audit.md) · [更新](docs/zh-CN/updates.md) · [索引](docs/zh-CN/README.md) |

## Troubleshooting

### Which relkit runs

`relkit --version` names the version that answered. Inside a repository that pins
relkit, that is the pinned build; `RELKIT_DELEGATE=0 relkit --version` shows the
installed one (in PowerShell, set `$env:RELKIT_DELEGATE = "0"` first).

If the installed version is not the one you expect, another `relkit` comes earlier on
PATH, often the Python release-kit. List them with `type -a relkit` in bash or zsh,
`Get-Command relkit -All` in PowerShell, or `where.exe relkit` on Windows. Remove the
older one or put the installer's directory before it. The sh installer warns at its end
when another `relkit` comes before the one it installed. A changed PATH reaches only
terminals opened afterwards.

The installers, the wrappers, the installed relkit fetching a pinned build and
`relkit update` all read `RELKIT_DOWNLOAD_URL` as a mirror of a release's files. Left
set, it makes the next installer or `relkit update` take whatever release that mirror
holds. Unset it when the mirrored work is done.

### Exit code 3

The output tells the two causes apart:

- A message starting `relkit wrapper:` on standard error, nothing on standard output
  and no summary line: relkit did not run, because the build the repository pins could
  not be prepared. The message says why, such as an unreadable pin, no build pinned for
  this system, a download that failed three times, or a size or digest that does not
  match the pin. The wrappers `.github/relkit` and `.github/relkit.ps1` fail the same
  way. Check the network and `RELKIT_DOWNLOAD_URL`; `RELKIT_DELEGATE=0` runs the
  installed build instead, whose verdict may differ from the pinned one.
- A summary line with `pending (exit 3, …)`: a `relkit release` step is still waiting,
  for example on a hosting call that timed out or a CI run that has not finished. Its
  output names the command that continues it; see [local releases](docs/local-releases.md).

### Windows Defender and SmartScreen

`relkit.exe` is not code-signed. SmartScreen can warn ("Windows protected your PC")
when you start a copy downloaded with a browser, and Microsoft Defender can delay or
block the first run of an executable it has not seen before, the installed one or a
pinned build in the cache. Check the archive as under [verified install](#verified-install)
before you allow it; `Unblock-File` removes the download mark from a file you have
checked.

### Other symptoms

| Symptom | Next check |
| --- | --- |
| Scanner download or cache error | Check network access and the `.cache/` ignore; `--no-download` only works with complete verified caches |
| Missing `relkit.toml` or secret policy | Run from the intended project root; check both files from the starter example |
| History refuses local changes | Use `audit` or `audit --staged` while editing; commit reviewed changes before `--history` |
| A push is refused over local changes or another branch (older owner guard) | Run `relkit protect check`; `relkit protect install` adopts the guard that checks only the pushed commits |
| A commit is refused over a private value | Remove it from the staged lines, path or message the output names; the [commit guard](docs/audit.md#repository-guard) judges only what the commit adds |
| The pin, a wrapper or the guard drifted | Use the [update guide](docs/updates.md), not an overwrite or `--no-verify` |

## Remove relkit

1. Delete the executable: `~/.cargo/bin/relkit`, or `%USERPROFILE%\.cargo\bin\relkit.exe`
   on Windows (`<dir>/bin` when you installed with `RELKIT_INSTALL_DIR`).
2. Delete the receipt: `~/.config/relkit/relkit-receipt.json` (below `$XDG_CONFIG_HOME`
   when it is set), or `%LOCALAPPDATA%\relkit\relkit-receipt.json` on Windows, Git Bash
   included.
3. Take the directory off PATH unless Rust's tools use it too. The sh installer added a
   line that runs `~/.cargo/env` to `.profile` and to the bash and zsh startup files it
   found, and wrote `~/.config/fish/conf.d/relkit.env.fish`; rustup, Rust's installer,
   writes the same `~/.cargo/env` line. The PowerShell installer added the directory to
   the `Path` of your user account; remove it there with "Edit environment variables for
   your account" in Windows.
4. Optionally delete the cache of pinned builds: `~/.cache/relkit/bin` on Linux (below
   `$XDG_CACHE_HOME` when it is set), `~/Library/Caches/relkit/bin` on macOS, or
   `%LOCALAPPDATA%\relkit\bin` on Windows. On Windows the cache and the receipt share
   `%LOCALAPPDATA%\relkit`; deleting one leaves the other.

## Contributing and reporting problems

[CONTRIBUTING.md](CONTRIBUTING.md) describes isolated development setup, the base check
and the full distribution check. Maintainers use the
[distribution guide](docs/distribution.md) and the
[publication review](docs/publication-review.md) before making material public. Report
vulnerabilities privately using [SECURITY.md](SECURITY.md).

MIT licensed; see [LICENSE](LICENSE). The release archives carry `LICENSE` and
[THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md), the notices of the crates the
`relkit` executable contains. The maintained engines retain their own licenses and are
obtained from their official releases, not copied into the CLI.
