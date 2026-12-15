<div align="center">

# Release Kit

Audit a Git repository, then prepare, publish, and verify release files in a local directory or on GitHub.

**English** · [Русский](README.ru.md) · [简体中文](README.zh-CN.md)

[![Release](https://img.shields.io/github/v/release/Muratovnik/release-kit?style=flat-square)](https://github.com/Muratovnik/release-kit/releases)
[![License](https://img.shields.io/github/license/Muratovnik/release-kit?style=flat-square)](LICENSE)
[![Downloads](https://img.shields.io/github/downloads/Muratovnik/release-kit/total?label=downloads&style=flat-square)](https://github.com/Muratovnik/release-kit/releases)

[Install](#install) · [Run your first audit](#first-check-in-an-existing-project) · [Prepare a release](#prepare-a-release) · [Documentation](#documentation)

</div>

## Install

The executable needs Git on `PATH`. Linux builds require glibc 2.35 or later (x64 or arm64). macOS supports Intel and Apple silicon. Windows uses the x64 build, including under emulation on arm64. The Linux builds do not support musl-based distributions such as Alpine.

<details>
<summary><strong>Linux, macOS, or Git Bash on Windows</strong></summary>

Git Bash needs `unzip`.

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.sh | sh
```

</details>

<details>
<summary><strong>Windows PowerShell or Command Prompt</strong></summary>

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.ps1 | iex"
```

</details>

<details>
<summary><strong>Ready-to-run archives</strong></summary>

| System | Archive |
| --- | --- |
| Linux x64 | [`relkit-x86_64-unknown-linux-gnu.tar.gz`](https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-x86_64-unknown-linux-gnu.tar.gz) |
| Linux arm64 | [`relkit-aarch64-unknown-linux-gnu.tar.gz`](https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-aarch64-unknown-linux-gnu.tar.gz) |
| macOS Intel | [`relkit-x86_64-apple-darwin.tar.gz`](https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-x86_64-apple-darwin.tar.gz) |
| macOS Apple silicon | [`relkit-aarch64-apple-darwin.tar.gz`](https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-aarch64-apple-darwin.tar.gz) |
| Windows x64 / Arm | [`relkit-x86_64-pc-windows-msvc.zip`](https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-x86_64-pc-windows-msvc.zip) |

Download the archive for your system. [Check the checksum and attestations](docs/distribution.md#integrity-and-trust) before extracting it. Put `relkit` from the tarball’s top-level directory or `relkit.exe` from the ZIP root in a directory on `PATH`.

The sh installer checks the archive only when `sha256sum` is available. The PowerShell installer relies on HTTPS and the immutable release.

</details>

Open a new terminal and run `relkit --version`.

In a repository that pins relkit, the installed command normally runs the pinned build. Set `RELKIT_DELEGATE=0` before running in a checkout you do not trust.

## First check in an existing project

From the root of the Git repository you want to check, create `relkit.toml` or merge this setting into your existing file.

```toml
[exposure]
required_ignores = [".cache"]
```

Add `.cache/` to `.gitignore` and create the `.cache` directory if it is missing. Then run

```text
relkit audit
```

You moved the deployment guide before a release. Here’s what the audit reports if the README still links to the old path.

```text
$ relkit audit
[README.md]:
[ERROR] .../docs/deploy.md (at 3:9) | File not found. Check if file exists and path is correct
```

Fix the link and run `relkit audit` again. Exit `0` means the configured checks passed.

The first audit may download and verify Betterleaks and Lychee. It checks tracked files and untracked files that Git does not ignore.

<details>
<summary><strong>Exit codes and audit scope</strong></summary>

Exit `1` reports findings such as the broken link above. Exit `2` means a configuration or execution error. If the [pinned build cannot start](docs/updates.md#the-pin-and-its-wrappers), you’ll see `relkit wrapper:` and exit `3`. A [pending release step](docs/cli-json.md#summary-line-and-stage-lines) also returns `3`.

Review what you’re about to commit with `relkit audit --staged`. Stage `relkit.toml` and any scanner policy first. Before opening a repository to the public, run `relkit audit --history` to check older commits in locally available refs. Use a non-shallow clone with no changes to tracked files.

</details>

<details>
<summary>Optional scanner policy</summary>

Betterleaks uses its default rules without a configuration file. To customize them, see the [.betterleaks.toml example](examples/audit/.betterleaks.toml).

```toml
title = "project secret scanning"
betterleaksMinVersion = "1.8.1"

[extend]
useDefault = true
```

</details>

## Prepare a release

Configure your build, checks, and expected files in `[release]` in `relkit.toml`. Run `relkit release prepare <version>` with the version you want to ship. It runs your checks and records the prepared files and their digests. Then [review the plan, publish, and verify those files](docs/local-releases.md#commands). The default destination is a local directory. [GitHub delivery](docs/local-releases.md#optional-github-delivery) is optional.

## Documentation

[Audit policy and scope](docs/audit.md) · [Repository pins, hooks, and migration from Python](docs/updates.md) · [JSON results and exit codes](docs/cli-json.md)

[Release notes](docs/notes.md) · [Local and GitHub releases](docs/local-releases.md) · [GitHub Actions adapter](docs/release-coordinator.md)

[Русская документация](docs/ru/README.md) · [简体中文文档](docs/zh-CN/README.md)

[Contributing](CONTRIBUTING.md) · [Report a vulnerability](SECURITY.md)

[MIT license](LICENSE) · [Third-party notices](THIRD-PARTY-LICENSES.md)
