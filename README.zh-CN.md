<div align="center">

# Release Kit

审计 Git 仓库，准备发布文件，将它们发布到本地目录或 GitHub，再验证发布结果。

[English](README.md) · [Русский](README.ru.md) · **简体中文**

[![Release](https://img.shields.io/github/v/release/Muratovnik/release-kit?style=flat-square)](https://github.com/Muratovnik/release-kit/releases)
[![License](https://img.shields.io/github/license/Muratovnik/release-kit?style=flat-square)](LICENSE)
[![Downloads](https://img.shields.io/github/downloads/Muratovnik/release-kit/total?label=downloads&style=flat-square)](https://github.com/Muratovnik/release-kit/releases)

[安装](#安装) · [首次检查](#在既有项目中的第一次检查) · [准备发布](#准备发布) · [文档](#文档)

</div>

## 安装

运行 `relkit` 需要 Git 位于 `PATH` 中。Linux x64 和 arm64 需要 glibc 2.35 或更新版本。macOS 支持 Intel 和 Apple 芯片。Windows 使用 x64 版本，在 arm64 上通过模拟运行。Linux 版本不支持 Alpine 等基于 musl 的发行版。

<details>
<summary><strong>Linux、macOS 或 Windows 下的 Git Bash</strong></summary>

Git Bash 需要 `unzip`。

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.sh | sh
```

</details>

<details>
<summary><strong>Windows PowerShell 或命令提示符</strong></summary>

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.ps1 | iex"
```

</details>

<details>
<summary><strong>下载可执行文件归档</strong></summary>

| 系统 | 归档 |
| --- | --- |
| Linux x64 | [`relkit-x86_64-unknown-linux-gnu.tar.gz`](https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-x86_64-unknown-linux-gnu.tar.gz) |
| Linux arm64 | [`relkit-aarch64-unknown-linux-gnu.tar.gz`](https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-aarch64-unknown-linux-gnu.tar.gz) |
| macOS Intel | [`relkit-x86_64-apple-darwin.tar.gz`](https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-x86_64-apple-darwin.tar.gz) |
| macOS Apple silicon | [`relkit-aarch64-apple-darwin.tar.gz`](https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-aarch64-apple-darwin.tar.gz) |
| Windows x64 / Arm | [`relkit-x86_64-pc-windows-msvc.zip`](https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-x86_64-pc-windows-msvc.zip) |

下载适合你系统的归档，在解压之前[核对校验和与证明](docs/distribution.md#integrity-and-trust)。将 tar 归档顶层目录中的 `relkit`，或 ZIP 根目录中的 `relkit.exe`，放到 `PATH` 中的某个目录。

sh 安装程序仅在有 `sha256sum` 时校验归档。PowerShell 安装程序依赖 HTTPS 和不可变的发布。

</details>

打开新的终端，运行 `relkit --version`。

如果仓库固定了 relkit 版本，已安装的命令通常会运行固定的版本。在不信任的仓库中运行前，请设置 `RELKIT_DELEGATE=0`。

## 在既有项目中的第一次检查

在要检查的 Git 仓库根目录创建 `relkit.toml`，或将此设置合并到已有文件。

```toml
[exposure]
required_ignores = [".cache"]
```

将 `.cache/` 加入 `.gitignore`。如果 `.cache` 目录不存在，先创建该目录，然后运行以下命令。

```text
relkit audit
```

发布前你移动了部署指南。如果 README 仍指向旧路径，审计会给出以下结果。

```text
$ relkit audit
[README.md]:
[ERROR] .../docs/deploy.md (at 3:9) | File not found. Check if file exists and path is correct
```

修正链接，再运行 `relkit audit`。退出码 `0` 表示已配置的检查全部通过。

首次审计可能会下载并验证 Betterleaks 和 Lychee。审计范围包括 Git 已跟踪的文件，以及尚未跟踪且未被忽略的文件。

<details>
<summary><strong>退出码与审计范围</strong></summary>

退出码 `1` 表示发现问题，例如失效链接。退出码 `2` 表示配置或执行错误。[无法启动固定版本](docs/zh-CN/updates.md#固定文件与包装脚本)时，会显示 `relkit wrapper:` 并返回退出码 `3`。[发布步骤尚未完成](docs/cli-json.md#summary-line-and-stage-lines)时也会返回 `3`。

提交前，使用 `relkit audit --staged` 检查即将提交的内容。先将 `relkit.toml` 和扫描器配置加入暂存区。公开仓库前，使用 `relkit audit --history` 检查本地已有的历史，包括早期提交。请使用完整克隆，并确保已跟踪的文件没有改动。

</details>

<details>
<summary>扫描器配置</summary>

没有配置文件时，Betterleaks 使用默认规则。如需自定义，可参考 [.betterleaks.toml 示例](examples/audit/.betterleaks.toml)。

```toml
title = "project secret scanning"
betterleaksMinVersion = "1.8.1"

[extend]
useDefault = true
```

</details>

## 准备发布

在 `relkit.toml` 的 `[release]` 中配置构建、检查和预期发布文件。运行 `relkit release prepare <version>`，将 `<version>` 替换为待发布的版本号。该命令会运行检查，并记录准备好的文件及其摘要。然后[审核计划、发布并验证文件](docs/local-releases.md#commands)。默认发布到本地目录，也可选择[发布到 GitHub](docs/local-releases.md#optional-github-delivery)。

## 文档

[审计策略与范围](docs/zh-CN/audit.md) · [固定版本、钩子与 Python 版迁移](docs/zh-CN/updates.md) · [文档索引](docs/zh-CN/README.md)

英文文档：[JSON 结果与退出码](docs/cli-json.md) · [发行说明](docs/notes.md) · [本地与 GitHub 发布](docs/local-releases.md) · [GitHub Actions 适配器](docs/release-coordinator.md)

[参与贡献](CONTRIBUTING.md) · [报告漏洞](SECURITY.md)

[MIT 许可证](LICENSE) · [第三方许可声明](THIRD-PARTY-LICENSES.md)
