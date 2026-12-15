<div align="center">

# Release Kit

审计 Git 仓库，准备发布文件，将它们发布到本地目录或 GitHub，再验证发布结果。

[English](README.md) · [Русский](README.ru.md) · **简体中文**

[![Release](https://img.shields.io/github/v/release/Muratovnik/release-kit?style=flat-square)](https://github.com/Muratovnik/release-kit/releases)
[![License](https://img.shields.io/github/license/Muratovnik/release-kit?style=flat-square)](LICENSE)
[![Downloads](https://img.shields.io/github/downloads/Muratovnik/release-kit/total?label=downloads&style=flat-square)](https://github.com/Muratovnik/release-kit/releases)

[安装](#安装) · [首次检查](#在既有项目中的第一次检查) · [文档](#文档)

</div>

你移动了部署指南，但 README 仍指向 `docs/deploy.md`。打标签前运行 `relkit audit`，找出失效链接、扫描密钥，并检查项目的发布规则。修正链接后重新运行。退出码 `0` 表示已配置的检查全部通过。

## 安装

运行 `relkit` 需要 Git 位于 `PATH` 中。Linux x64 和 arm64 需要 glibc 2.35 或更新版本。macOS 支持 Intel 和 Apple 芯片。Windows 使用 x64 版本，在 arm64 上通过模拟运行。Git Bash 需要 `unzip`。Linux 版本不支持 Alpine 等基于 musl 的发行版。

Linux、macOS 或 Windows 下的 Git Bash

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.sh | sh
```

Windows PowerShell 或命令提示符

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.ps1 | iex"
```

打开新的终端，运行 `relkit --version`。如需验证下载文件，请参阅[归档与证明验证说明](docs/distribution.md#integrity-and-trust)（英文）。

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

首次审计可能会下载并验证 Betterleaks 和 Lychee。审计范围包括 Git 已跟踪的文件，以及尚未跟踪且未被忽略的文件。退出码 `1` 表示发现问题，例如失效链接。退出码 `2` 表示配置或执行错误。[无法启动固定版本](docs/zh-CN/updates.md#固定文件与包装脚本)时，会显示 `relkit wrapper:` 并返回退出码 `3`。[发布步骤尚未完成](docs/cli-json.md#summary-line-and-stage-lines)时也会返回 `3`。要检查提交历史，请在完整克隆中运行 `relkit audit --history`，确保已跟踪的文件没有改动。检查范围仅限本地已有的 Git 引用。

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

## 文档

[审计策略与范围](docs/zh-CN/audit.md) · [固定版本、钩子与 Python 版迁移](docs/zh-CN/updates.md) · [文档索引](docs/zh-CN/README.md)

英文文档：[JSON 结果与退出码](docs/cli-json.md) · [发行说明](docs/notes.md) · [本地与 GitHub 发布](docs/local-releases.md) · [GitHub Actions 适配器](docs/release-coordinator.md)

[参与贡献](CONTRIBUTING.md) · [报告漏洞](SECURITY.md)

[MIT 许可证](LICENSE) · [第三方许可声明](THIRD-PARTY-LICENSES.md)
