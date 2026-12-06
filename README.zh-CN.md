# release-kit

[![发布版本](https://img.shields.io/github/v/release/Muratovnik/release-kit?label=release&color=blue)](https://github.com/Muratovnik/release-kit/releases)
[![许可证](https://img.shields.io/github/license/Muratovnik/release-kit?color=blue)](LICENSE)
[![下载量](https://img.shields.io/github/downloads/Muratovnik/release-kit/total?label=downloads)](https://github.com/Muratovnik/release-kit/releases)

[English](README.md) · [Русский](README.ru.md) · **简体中文**

在发布 Git 仓库之前先检查它。一条命令即可运行密钥扫描、Markdown 链接检查，以及项目为
自身声明的文件与历史规则。它还能准备发布文件、将其投递到目录或 GitHub，并校验已发布的
内容。

## 实际效果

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

退出码 `0` 表示该范围内配置的检查全部通过。退出码 `1` 表示存在问题：请阅读给出的路径，
修复或复核它们。退出码 `2` 表示配置或执行失败，这并不是一个干净的安全结论。退出码 `3`
表示某个发布步骤仍在等待，或者仓库固定的 relkit 未能启动；参见[退出码 3](#退出码-3)。
用于自动化时请使用 `audit --json` 和[结果契约](docs/cli-json.md)（英文）。

每条命令都以一行 `relkit <command>: <status> (exit N, X.Xs)` 结束，状态为 `pass`、`fail`、
`refused`、`pending` 或 `error`，`N` 是进程实际返回的退出码。不带 `--json` 时它是标准输出的
最后一行，因此 `relkit audit | tail -n 1` 仍能看到结论与退出码；带 `--json` 时它写入标准错误，
标准输出始终恰好是一个 JSON 对象。耗时较长的步骤会向标准错误写入带时间戳的
`[time] stage NAME: start` 与 `done (X.Xs)` 行，并在运行期间输出心跳。

## 安装

`relkit` 是单个可执行文件。它需要 PATH 中有 Git，不需要 Python。安装脚本从最新发布版本
获取它。

在 Linux、macOS 或 Windows 的 Git Bash 中：

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.sh | sh
```

在 Windows 的 PowerShell 或命令提示符中：

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.ps1 | iex"
```

安装脚本会下载适合你系统的压缩包，把 `relkit` 放进 `$CARGO_HOME/bin`（默认为
`~/.cargo/bin`，Rust 的工具也放在这里），并把该目录加入 PATH：sh 安装脚本通过
shell 的启动文件，PowerShell 安装脚本则写入用户级的 `Path` 变量。它会把这次安装记录在
安装回执 `relkit-receipt.json` 中。打开一个新终端以读取新的 PATH，然后检查：

```text
relkit --version
```

每个发布版本的安装脚本只安装该版本。要安装某个特定版本，请把地址中的 `latest/download`
换成 `download/vX.Y.Z`。要更新已安装的命令，请再次运行安装脚本：`relkit update` 移动的是
仓库的固定版本，而不是已安装的命令。

安装脚本会读取下列变量；请把它们设置给安装脚本自身的进程，例如
`… | RELKIT_NO_MODIFY_PATH=1 sh`：

| 变量 | 作用 |
| --- | --- |
| `RELKIT_INSTALL_DIR=<dir>` | 安装到 `<dir>/bin`，而不是 `$CARGO_HOME/bin` |
| `RELKIT_NO_MODIFY_PATH=1` | 不修改 PATH |
| `RELKIT_UNMANAGED_INSTALL=<dir>` | 直接安装到 `<dir>`，不写安装回执、不修改 PATH，例如用于 CI |
| `RELKIT_DOWNLOAD_URL=<url>` | 从这个发布文件镜像下载压缩包 |

除了连接本身，安装脚本几乎不做校验。sh 安装脚本只有在 `sha256sum` 可用时才会用 SHA-256
摘要核对压缩包，PowerShell 安装脚本则什么都不核对。两者都依赖 HTTPS 以及已发布版本的不可
变性。若要自行校验文件，请使用[经过校验的安装](#经过校验的安装)。

### 平台

| 系统 | 目标 |
| --- | --- |
| x64 上的 Linux | `x86_64-unknown-linux-gnu` |
| arm64 上的 Linux | `aarch64-unknown-linux-gnu` |
| Intel 上的 macOS | `x86_64-apple-darwin` |
| Apple 芯片上的 macOS | `aarch64-apple-darwin` |
| x64 或 arm64 上的 Windows | `x86_64-pc-windows-msvc` |

发布版本为每个目标提供一个压缩包：`relkit-<target>.tar.gz`，Windows 则是
`relkit-x86_64-pc-windows-msvc.zip`。arm64 上的 Windows 没有自己的构建：它在 Windows 的
x64 仿真下运行 x64 构建，PowerShell 安装脚本在那里也会选择它，而该构建使用 x64 的扫描器。
Linux 构建需要 glibc 2.35 或更新版本。没有 musl 构建，因此不支持 Alpine 和其他基于 musl
的系统。

### 经过校验的安装

除压缩包外，发布版本还提供列出其 SHA-256 摘要的 `sha256.sum`，以及其中每个文件的 GitHub
证明（attestation）。使用 [GitHub CLI](https://cli.github.com/)，在一个空目录中，并把
`target` 设为上表中你系统的目标：

```sh
target=x86_64-unknown-linux-gnu
gh release download --repo Muratovnik/release-kit --pattern "relkit-$target.tar.gz" --pattern sha256.sum
grep " \*relkit-$target.tar.gz\$" sha256.sum | sha256sum --check
gh release verify-asset --repo Muratovnik/release-kit "relkit-$target.tar.gz"
gh attestation verify "relkit-$target.tar.gz" --repo Muratovnik/release-kit --signer-workflow Muratovnik/release-kit/.github/workflows/release.yml
tar -xzf "relkit-$target.tar.gz"
```

在 Windows 的 PowerShell 中：

```powershell
$zip = "relkit-x86_64-pc-windows-msvc.zip"
gh release download --repo Muratovnik/release-kit --pattern $zip --pattern sha256.sum
$line = (Get-Content sha256.sum) -match [regex]::Escape(" *$zip")
if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne ($line -split " ")[0]) { throw "checksum mismatch" }
gh release verify-asset --repo Muratovnik/release-kit $zip
gh attestation verify $zip --repo Muratovnik/release-kit --signer-workflow Muratovnik/release-kit/.github/workflows/release.yml
Expand-Archive $zip -DestinationPath relkit
```

摘要核对会输出 `OK`（在 macOS 上用 `shasum -a 256 --check` 代替 `sha256sum --check`）。
`gh release verify-asset` 用发布版本自身的证明核对该文件，`gh attestation verify` 则确认它
由本仓库的发布 workflow 构建。不带标签时，`gh release download` 与
`gh release verify-asset` 使用最新发布版本；若要校验其他版本，请给两者同一个标签，例如
`vX.Y.Z`。然后把 `relkit-<target>/relkit`（Windows 上为 `relkit\relkit.exe`）移到 PATH 中
的某个目录。

### 在固定了 relkit 的仓库中

仓库可以固定其钩子与 CI 所运行的 relkit。`.github/relkit.pin` 写明一个发布版本及其每个
压缩包的大小与 SHA-256 摘要，包装脚本 `.github/relkit`（sh）与 `.github/relkit.ps1`
（PowerShell）运行这个构建。在这样的仓库中，已安装的 `relkit` 会把除 `update` 之外的每条
命令交给固定的构建，因此终端得到的结论与钩子和 CI 相同。它把该构建下载一次到用户级缓存，
按固定文件核对其大小与摘要，再以相同参数运行它；不带 `--root` 时，像钩子那样从仓库的顶层
目录运行。`relkit update` 始终由已安装的构建执行；[更新指南](docs/zh-CN/updates.md)说明了
固定文件、包装脚本以及如何把仓库移到另一个发布版本。

既没有固定文件、也没有 Python 版本 zipapp 的仓库尚未为 release-kit 配置，`relkit update` 与
`relkit protect install` 在其中都会拒绝执行。要固定它，请在其根目录运行
`relkit update --init --dry-run` 复核计划，再运行 `relkit update --init`：它写入并暂存固定文件、
两个包装脚本及其在 `.gitattributes` 中的行，并安装防护，具体见
[固定一个新仓库](docs/zh-CN/updates.md#固定一个新仓库)。提交已暂存的文件；此后由
`relkit update` 移动固定。

被固定的构建是仓库自身的代码，运行前不经审查，就像 Gradle Wrapper 一样：在不信任的克隆中
运行 `relkit` 之前，请设置 `RELKIT_DELEGATE=0`，以保留已安装的构建。

### 从 Python 版 release-kit 迁移

1.0.0 之前的发布版本是一个 Python 包：用 `uv tool install` 或 `pipx` 安装的 wheel，或者
仓库以 `.github/relkit.pyz` 提交的 zipapp。从 1.0.0 起的发布版本两者都不再提供。

- 用 `uv tool uninstall release-kit` 移除旧命令；若它是用 pipx 安装的，则用
  `pipx uninstall release-kit`。在安装 relkit 之前或之后都可以。移除之前，PATH 中排在
  前面的那个 `relkit` 会响应。
- 已安装的 relkit 不会运行仓库中的 `.github/relkit.pyz`：它在那里自己运行，而
  `python .github/relkit.pyz` 仍然运行 zipapp。请用已安装的 relkit 把每个这样的仓库迁移
  一次：先用 `relkit update --dry-run` 复核计划，再运行 `relkit update`。它会写入固定文件与
  包装脚本，删除 `.github/relkit.pyz`，并把已安装的防护换成不启动 Python 的钩子。细节以及
  如何撤销迁移见[更新指南](docs/zh-CN/updates.md)。此后，原来运行
  `python .github/relkit.pyz` 的 CI 步骤改为以相同参数运行 `.github/relkit`，在 PowerShell
  中则运行 `.github/relkit.ps1`。
- 从 1.0.0 起的发布版本不再分发任何 Python 模块。从 zipapp 导入这些模块的代码，例如导入
  `releasekit.config` 的测试，会随迁移失效；受支持的接口是 `relkit` 命令及其
  [JSON 结果](docs/cli-json.md)（英文）。

## 在既有项目中的第一次检查

请在你要检查的 Git 仓库根目录下操作。这条路径不需要钩子、私有同级目录或任何
托管账号。

创建 `relkit.toml`；如果该文件已存在，请谨慎合并：

```toml
[exposure]
required_ignores = [".cache"]
```

这就是全部策略。没有 `.betterleaks.toml` 时，密钥扫描使用 Betterleaks 所维护的默认规则，
因此起步不需要任何扫描器配置。只有在要改变扫描行为时才添加该文件，例如固定
`betterleaksMinVersion` 或加入范围很窄的允许项：

```toml
title = "project secret scanning"
betterleaksMinVersion = "1.8.1"

[extend]
useDefault = true
```

可用 `betterleaks_config` 指定其他路径；所配置的文件不存在时，同样使用默认规则。

在**运行审计之前**把 `.cache/` 加入项目的 `.gitignore`，保留已有规则，并在该目录尚不存在
时创建它，这样第一次审计就会在任何扫描器向其写入之前先验证「仅目录」的忽略规则：

```text
mkdir .cache
```

起始文件在 [examples/minimal](examples/minimal/relkit.toml)：只有一个文件，同时声明了
`relkit notes --draft` 使用的更新日志生成器。上面的扫描器策略在
[examples/audit](examples/audit/README.md)（英文）中。两个示例都没有关闭任何扫描器。然后：

```text
relkit audit
```

第一次审计可能会下载已固定版本的扫描器压缩包。它检查被跟踪的文件，以及未被跟踪但也未被
忽略的待发布候选文件；它不会暂存、提交、安装钩子、打标签、推送或发布。下载内容与校验过的
扫描器应放在 `.cache`，绝不进入 Git。

提交配置之后，再检查完整的本地历史：

```text
relkit audit --history
```

历史检查需要非浅克隆和干净的被跟踪工作树，并且无法检查从未拉取过的引用。已有的历史问题
可能需要所有者单独决定如何处置；不要仅仅为了让检查变绿而改写历史。

## 要求与限制

| 用途 | 要求 |
| --- | --- |
| `relkit` | PATH 中有 Git；不需要 Python |
| sh 安装脚本 | `curl` 或 `wget`、`tar`、`mktemp` 与 `uname`；在会安装 Windows zip 的 Git Bash 中还需要 `unzip` |
| 经过校验的安装 | GitHub CLI（`gh`） |
| 完整审计 | 已固定版本的 Betterleaks 与 Lychee 可执行文件；首次审计会下载并校验它们 |
| 平台 | glibc 2.35 或更新版本的 Linux x64/arm64、macOS x64/arm64、Windows x64，以及通过 x64 仿真的 Windows arm64；参见[平台](#平台) |
| GitHub 投递 | `gh` 2.98.0+、已完成认证以及文档所述的仓库权限 |

relkit 按自身被构建的平台选择扫描器构建，因此在 Windows arm64 上以仿真运行的 x64 构建会
使用 x64 扫描器。对未知或未固定的扫描器平台，工具会拒绝执行，而不会选用未经校验的二进制
文件。参见[分发与平台细节](docs/distribution.md)（英文）。

审计不是一次全面的安全评估，也不能证明项目可以安全发布。私有名称必须由其所有者声明。内置
文本规则依据的是具体模式，而不是通用的语言理解。审计不会检查 GitHub issues、Actions 日志
或未拉取的历史。LFS 指针、子模块以及不受支持的压缩包会导致相应检查失败。链接工作树不受
发布协调器支持。在采用该门禁之前，请先阅读
[范围与排除项](docs/zh-CN/audit.md#范围)。

## 选择下一步能力

| 任务 | 指南 |
| --- | --- |
| 配置私有路径、基线或所有者规则 | [审计策略与范围](docs/zh-CN/audit.md) |
| 更新仓库固定的 relkit、刷新其防护或撤销一次更新 | [更新与恢复](docs/zh-CN/updates.md) |
| 校验并导出经过整理的发布说明 | [Release notes](docs/notes.md)（英文） |
| 本地构建并投递到目录或 GitHub | [Local releases](docs/local-releases.md)（英文） |
| 维护 GitHub Actions 发布流程 | [Actions adapter](docs/release-coordinator.md)（英文） |
| 消费机器可读的结果 | [CLI JSON contract](docs/cli-json.md)（英文） |

中文文档的完整索引见 [docs/zh-CN/README.md](docs/zh-CN/README.md)。

## 疑难排查

### 运行的是哪个 relkit

`relkit --version` 给出实际响应的版本。在固定了 relkit 的仓库中，那是固定的构建；
`RELKIT_DELEGATE=0 relkit --version` 显示已安装的构建（在 PowerShell 中请先设置
`$env:RELKIT_DELEGATE = "0"`）。

如果已安装的版本不是你预期的版本，说明 PATH 中更靠前的位置还有另一个 `relkit`，常见的是
Python 版 release-kit。可用 bash 或 zsh 的 `type -a relkit`、PowerShell 的
`Get-Command relkit -All` 或 Windows 上的 `where.exe relkit` 列出它们。删除旧的那个，或把
安装脚本的目录放到它前面。若另一个 `relkit` 排在它安装的那个之前，sh 安装脚本会在结束时
发出警告。修改后的 PATH 只对之后打开的终端生效。

安装脚本、包装脚本、下载固定构建的已安装 relkit 以及 `relkit update` 都把
`RELKIT_DOWNLOAD_URL` 当作发布文件的镜像来读取。若它留在环境中，下一次运行的安装脚本或
`relkit update` 会取用该镜像上恰好存放的那个发布版本。镜像相关的工作结束后请取消设置它。

### 退出码 3

两种原因可以从输出区分：

- 标准错误中有以 `relkit wrapper:` 开头的消息，标准输出为空，也没有汇总行：relkit 根本没有
  运行，因为仓库固定的构建未能准备好。消息会说明原因，例如固定文件无法读取、没有为本系统
  固定构建、下载连续三次失败，或大小、摘要与固定文件不符。包装脚本 `.github/relkit` 与
  `.github/relkit.ps1` 以同样的方式失败。请检查网络与 `RELKIT_DOWNLOAD_URL`；
  `RELKIT_DELEGATE=0` 会改为运行已安装的构建，但其结论可能与固定构建不同。
- 汇总行为 `pending (exit 3, …)`：某个 `relkit release` 步骤仍在等待，例如托管平台的调用
  超时，或 CI 运行尚未结束。它的输出会给出继续执行的命令；参见
  [local releases](docs/local-releases.md)（英文）。

### Windows Defender 与 SmartScreen

`relkit.exe` 没有代码签名。当你启动用浏览器下载的副本时，SmartScreen 可能发出警告
（“Windows 已保护你的电脑”）；Microsoft Defender 也可能延迟或阻止一个它从未见过的可执行
文件的首次运行，无论是已安装的那个还是缓存中的固定构建。在允许运行之前，请按
[经过校验的安装](#经过校验的安装)检查压缩包；`Unblock-File` 可以去掉已校验文件上的下载
标记。

### 其他现象

| 现象 | 下一步检查 |
| --- | --- |
| 扫描器下载或缓存错误 | 检查网络访问与 `.cache/` 忽略规则；`--no-download` 仅在缓存完整且已校验时可用 |
| 缺少 `relkit.toml` 或密钥策略 | 请在预期的项目根目录下运行；对照起始示例检查这两个文件 |
| 历史检查因本地改动而拒绝执行 | 编辑期间使用 `audit` 或 `audit --staged`；在 `--history` 之前提交已复核的改动 |
| push 因本地改动或其他分支而被拒绝（旧版所有者防护） | 运行 `relkit protect check`；`relkit protect install` 换用只检查被推送提交的防护 |
| 提交因私有值被拒绝 | 从输出指出的新增行、路径或提交信息中删除它；[提交防护](docs/zh-CN/audit.md#仓库防护)只检查该提交新增的内容 |
| 固定文件、包装脚本或防护出现漂移 | 使用[更新指南](docs/zh-CN/updates.md)，而不是覆盖或 `--no-verify` |

## 卸载 relkit

1. 删除可执行文件：`~/.cargo/bin/relkit`，Windows 上为
   `%USERPROFILE%\.cargo\bin\relkit.exe`（若安装时用了 `RELKIT_INSTALL_DIR`，则为
   `<dir>/bin`）。
2. 删除安装回执：`~/.config/relkit/relkit-receipt.json`（设置了 `$XDG_CONFIG_HOME` 时位于
   其下），Windows 上（包括 Git Bash）为 `%LOCALAPPDATA%\relkit\relkit-receipt.json`。
3. 除非 Rust 工具也使用该目录，否则把它从 PATH 中移除。sh 安装脚本在 `.profile` 以及它找到
   的 bash 与 zsh 启动文件中加了一行执行 `~/.cargo/env` 的语句，并写入了
   `~/.config/fish/conf.d/relkit.env.fish`；Rust 的安装程序 rustup 也会写入同样的
   `~/.cargo/env` 语句。PowerShell 安装脚本把该目录加入了你账户的 `Path`，可在 Windows 的
   「编辑账户的环境变量」中修改。
4. 也可以删除固定构建的缓存：Linux 上为 `~/.cache/relkit/bin`（设置了 `$XDG_CACHE_HOME` 时
   位于其下），macOS 上为 `~/Library/Caches/relkit/bin`，Windows 上为
   `%LOCALAPPDATA%\relkit\bin`。在 Windows 上，缓存与安装回执同在 `%LOCALAPPDATA%\relkit`
   中；删除其中一个不会影响另一个。

## 参与贡献与问题反馈

[CONTRIBUTING.md](CONTRIBUTING.md)（英文）说明了隔离的开发环境搭建、基础检查与完整的分发
检查。维护者在公开任何实质内容之前会使用
[distribution guide](docs/distribution.md) 与
[publication review](docs/publication-review.md)（英文）。安全漏洞请按
[SECURITY.md](SECURITY.md)（英文）私下报告。

采用 MIT 许可证，见 [LICENSE](LICENSE)。发布压缩包附带 `LICENSE` 与
[THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md)（英文），后者是 `relkit` 可执行文件所含
crate 的许可声明。所维护的引擎保留各自的许可证，并从其官方发布版本获取，而不是复制进 CLI。
