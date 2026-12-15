<div align="center">

# Release Kit

Audit a Git repository, then prepare, publish, and verify release files in a local directory or on GitHub.

**English** · [Русский](README.ru.md) · [简体中文](README.zh-CN.md)

[![Release](https://img.shields.io/github/v/release/Muratovnik/release-kit?style=flat-square)](https://github.com/Muratovnik/release-kit/releases)
[![License](https://img.shields.io/github/license/Muratovnik/release-kit?style=flat-square)](LICENSE)
[![Downloads](https://img.shields.io/github/downloads/Muratovnik/release-kit/total?label=downloads&style=flat-square)](https://github.com/Muratovnik/release-kit/releases)

[Install](#install) · [Run your first audit](#first-check-in-an-existing-project) · [Documentation](#documentation)

</div>

You moved the deployment guide, but your README still points to `docs/deploy.md`. Run `relkit audit` before tagging to find the broken link and check for secrets and violations of your publication rules. Fix the link and rerun the audit. Exit `0` means the configured checks passed.

## Install

The executable needs Git on `PATH`. Linux builds require glibc 2.35 or later (x64 or arm64). macOS supports Intel and Apple silicon. Windows uses the x64 build, including under emulation on arm64. Git Bash needs `unzip`. The Linux builds do not support musl-based distributions such as Alpine.

Linux, macOS, or Git Bash on Windows

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.sh | sh
```

Windows PowerShell or Command Prompt

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.ps1 | iex"
```

Open a new terminal and run `relkit --version`. To verify the download, follow the [archive and attestation instructions](docs/distribution.md#integrity-and-trust).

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

The first audit may download and verify Betterleaks and Lychee. It checks tracked files and untracked files that Git does not ignore. Exit `1` reports findings such as the broken link above. Exit `2` means a configuration or execution error. If the [pinned build cannot start](docs/updates.md#the-pin-and-its-wrappers), you’ll see `relkit wrapper:` and exit `3`. A [pending release step](docs/cli-json.md#summary-line-and-stage-lines) also returns `3`. Use `relkit audit --history` for committed history from a clean, non-shallow clone. Only locally available refs can be checked.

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

## Documentation

[Audit policy and scope](docs/audit.md) · [Repository pins, hooks, and migration from Python](docs/updates.md) · [JSON results and exit codes](docs/cli-json.md)

[Release notes](docs/notes.md) · [Local and GitHub releases](docs/local-releases.md) · [GitHub Actions adapter](docs/release-coordinator.md)

[Русская документация](docs/ru/README.md) · [简体中文文档](docs/zh-CN/README.md)

[Contributing](CONTRIBUTING.md) · [Report a vulnerability](SECURITY.md)

[MIT license](LICENSE) · [Third-party notices](THIRD-PARTY-LICENSES.md)
