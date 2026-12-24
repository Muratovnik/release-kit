# 项目更新与恢复

[英文版](../updates.md)是规范版本。每个接入项目都在自己的 `.github/relkit.pin` 中固定它所运行的
relkit。`relkit update` 会在你复核其计划之后，把这份固定移到另一个发布版本，或重新固定仓库的防护。
它只改动本仓库的工作树和钩子：更新一个仓库不会更新其他仓库，也不会更新你机器上安装的 relkit；
后者通过再次运行[安装程序](../../README.zh-CN.md#安装)来更新。首次检查请使用
[快速上手](../../README.zh-CN.md#在既有项目中的第一次检查)。仍在使用 Python 版本的仓库
需要一次性迁移到固定文件；参见[从 Python 版本迁移](#从-python-版本迁移)。

## 固定文件与包装脚本

采用固定文件布局的仓库跟踪三个文件：

- `.github/relkit.pin` 指定发布版本：它的版本号、下载地址，以及每个目标平台的压缩包及其字节
  大小和 SHA-256 摘要。
- `.github/relkit`（POSIX sh）与 `.github/relkit.ps1`（Windows PowerShell 5.1 与 PowerShell 7）
  读取旁边的固定文件，并运行其中为本系统指定的构建。在 ARM 上的 Windows 中，若固定文件没有
  指定 ARM 构建，它们会运行 x64 构建，由 Windows 以模拟方式执行。

包装脚本从按用户划分的缓存中运行构建，缓存条目以压缩包的摘要命名：Linux 上是
`${XDG_CACHE_HOME:-~/.cache}/relkit/bin`，macOS 上是 `~/Library/Caches/relkit/bin`，Windows 上是
`%LOCALAPPDATA%\relkit\bin`。缓存未命中时，它会下载固定的压缩包，最多尝试三次，先按固定文件
校验大小、再校验摘要，然后把构建加入缓存，绝不覆盖已有条目。包装脚本自身失败时以退出码 `3`
结束，消息以 `relkit wrapper:` 开头，标准输出为空：relkit 本身并未运行。

使用 `--no-download` 时，包装脚本同样不会下载任何内容：缓存中没有该构建时，它会在发出任何请求之前
拒绝。在独立配置文件中的运行（例如重定向 `LOCALAPPDATA` 的测试）从空缓存开始。请用
`RELKIT_PINNED_CACHE` 把启动它的配置文件的缓存告诉它：

```text
RELKIT_PINNED_CACHE="$HOME/.cache/relkit/bin" .github/relkit audit --no-download
```

缓存在构建旁边保留压缩包。运行时会取用该压缩包，像对待下载内容一样按固定文件校验，再把构建加入自己的
缓存；所指定的缓存只会被读取。若那里的压缩包不是固定的那一个，则会拒绝，而不会改为下载。由早期版本的
release-kit 放入缓存的构建旁边没有压缩包：删除它的 `<sha256>` 目录并运行一次包装脚本，即可同时得到两者。

`relkit update` 会写入这三个文件，在 `.gitattributes` 中加入让它们在任何检出中都保持 LF 的行，
并以 100755 模式把 `.github/relkit` 加入索引。请像审查代码一样审查对它们的改动：
[仓库防护](audit.md#仓库防护)固定了它们。

在带有固定文件的仓库中，已安装的 `relkit` 会把除 `relkit update` 之外的所有命令交给固定的构建，
因此 `relkit audit`、`.github/relkit audit` 与 `.github/relkit.ps1 audit` 运行的是同一个构建。
`RELKIT_DELEGATE=0` 会保留已安装的 relkit，例如用来审计一个你尚不信任其固定文件的检出。

## 固定一个新仓库

既没有固定文件、也没有 Python 版本 zipapp 的仓库尚未为 release-kit 配置：`relkit update` 与
`relkit protect install` 在其中会拒绝执行，并指出用来固定它的 `relkit update --init`。仓库需要
先有自己的 `relkit.toml`，可按[快速开始](../../README.zh-CN.md#在既有项目中的第一次检查)创建。
在其工作树的根目录中，先预览计划，再应用它：

```text
relkit update --init --dry-run
relkit update --init
```

与任何更新一样，`--release vX.Y.Z` 选择某个发布版本而不是最新版本，`--yes`、`--plan-hash` 与
`--json` 的作用见[更新一个项目](#更新一个项目)。计划的模式为 `init`：它创建
`.github/relkit.pin`、模式为 100755 的 `.github/relkit`、`.github/relkit.ps1`，以及让它们保持
LF 的 `.gitattributes` 行，并规划[仓库防护](audit.md#仓库防护)。你确认后，它只暂存这些文件，
运行新构建的 `--version` 与一次工作树审计，然后像 `relkit protect install` 一样安装防护，
无论之前是否已安装。候选构建未通过时，它删除自己创建的文件，并把 `.gitattributes` 恢复为
`HEAD` 中的样子。请用 `git diff --cached` 复核已暂存的改动并提交。

在下载发布版本之前，`--init` 会在以下情况拒绝执行：

- 工作树已有固定文件或 zipapp：它会指出适用于那里的更新；
- 工作树没有 `relkit.toml`；
- 仓库中安装的是 Python 版本 zipapp 的防护：只有[从 Python 版本迁移](#从-python-版本迁移)
  会记录恢复该防护所需的内容，因此请先迁移一个 zipapp 布局的工作树；如果已没有使用
  zipapp 布局的工作树，也可以把该防护的 pre-push 钩子移到别处，但在 `--init` 安装原生
  防护之前，仓库将没有防护；
- 防护所在的位置上有无法重写的钩子，即使尚未安装防护也是如此：release-kit 未写入的
  pre-push 钩子，或不把调用转交给防护的 `core.hooksPath` 调度器。

在一个已使用原生防护的仓库的链接工作树中，`--init` 与版本更新一样只重新固定它自己写入的文件：
防护尚未接受的 `relkit.toml` 会使其拒绝执行（参见[防护漂移](#已被修改的文件与防护漂移)）。
复核该文件后，在同一命令中加上 `--refresh-guard`。

此后，`relkit update` 会按下文所述把固定移到另一个发布版本。

## 更新一个项目

在仓库工作树的根目录中，先预览计划，再应用它：

```text
relkit update --dry-run
relkit update
```

不带 `--release` 时，更新采用构建所指定仓库的最新已发布版本；`--release v1.2.3` 选择某个特定
版本。它会下载该版本的 `sha256.sum` 以及其中列出的每个 `relkit-<target>` 压缩包，按
`sha256.sum` 校验每个压缩包，并规划新的固定文件。代理取自 `HTTPS_PROXY` 及相关变量。
`relkit update` 运行的是已安装的 relkit，而不是固定的构建；`.github/relkit update` 则运行固定
构建自己的更新。

计划会给出其模式（`version`、`refresh`、`current`、`move` 或 `init`）、新旧版本、它要创建、写入或删除的
每个文件及其摘要与模式、防护将新接受的每个受防护输入，以及它写入防护的内容。随后它询问
`Apply these changes? [y/N]`。`--dry-run` 打印同一份计划及其哈希后即停止：它不运行候选构建，
也不向工作树或钩子写入任何内容。

没有终端时，更新会拒绝执行且不做任何改动，除非在你复核计划之后提供 `--yes`。
`--plan-hash HASH`（`--dry-run` 打印的哈希）把这次运行绑定到恰好那份计划；若此后发布版本、
文件或防护发生变化则拒绝。`--json` 从不询问，需要 `--yes` 或 `--dry-run`；计划位于 `data.plan`，
其哈希位于 `data.plan_sha256`，参见 [reviewed plans](../cli-json.md#reviewed-update-plans)（英文）。
项目自身规定所需的钩子许可依然是必需的：该参数记录确认，并不授予许可。

在下载发布版本之前，更新会在以下情况拒绝执行：

- `--root` 不是其工作树的顶层；
- 工作树尚未为 release-kit 配置：它既没有固定文件，也没有 Python 版本的 zipapp，
  且未提供 `--init`（[先固定它](#固定一个新仓库)）；
- 某个被跟踪的文件有改动（未跟踪的文件不算，也不会 stash 任何内容）；
- 之前的某次更新或迁移没有完成；
- 已安装防护或给出了 `--init`，而钩子位置上有无法重写的内容：release-kit 未写入的
  pre-push 钩子，或不把调用转交给防护的 `core.hooksPath` 调度器。

它同样可以在链接工作树中运行，并且不会改动其他工作树的固定文件。

确认之后，它写入固定文件、包装脚本和 `.gitattributes` 行，只把这些文件加入索引，并运行新构建
两次：`--version` 必须给出该发布版本，对工作树的审计必须通过（`--no-download` 会传给这次审计，
禁止下载引擎）。如果已安装防护，它随后像 `relkit protect install` 那样重写防护，使两个钩子都运行
新构建，并在首次 push 之前把该构建放入缓存。候选构建未通过时，工作树会恢复为 `HEAD` 中的状态。
更新不会提交任何内容：请用 `git diff --cached` 复核已暂存的改动，运行项目的检查，然后提交。

退出码 `0` 表示更新已应用、该版本已被固定，或这是一次 dry-run。`2` 表示拒绝：没有任何改动。
`1` 表示更新已尝试但随后撤销，或无法完成；消息会说明是哪一种以及该运行什么。

### 从镜像下载

`RELKIT_DOWNLOAD_URL` 指定一个以相同文件名提供发布文件的镜像：`<RELKIT_DOWNLOAD_URL>/sha256.sum`
以及每个 `relkit-<target>` 压缩包。镜像没有“最新版本”，因此请指定版本：

```text
RELKIT_DOWNLOAD_URL=https://mirror.example.invalid/relkit/v1.2.3 relkit update --release v1.2.3 --dry-run
```

在 PowerShell 中请先设置 `$env:RELKIT_DOWNLOAD_URL`。镜像可以使用普通 HTTP，因为每个压缩包都会按
`sha256.sum` 校验；但这个文件同样来自镜像，所以在应用之前，请把计划中的摘要与该发布版本自身的
`sha256.sum` 对比。固定文件仍然记录发布版本自己的地址，消息只指明这个变量而不显示它的值，因为
其中可能带有用户名和密码。

包装脚本、下载固定构建时的已安装 relkit，以及发布版本的安装程序都读取同一个变量。包装脚本
仍会按固定文件校验每次下载。然而 `relkit update` 会采用镜像上现有的文件，不论 `--release`
指定的是哪个版本。因此只为需要它的命令设置这个变量：留在环境中、存放着另一个版本的镜像会让
计划针对错误的文件，随后候选构建的 `--version` 检查会使更新失败。

## 已被修改的文件与防护漂移

[仓库防护](audit.md#仓库防护)固定 `relkit.toml`、其中指定的 Betterleaks 配置（可以不存在）、
`[release]` 指定的发布 workflow（如有）、固定文件以及两个包装脚本。对每一项，它接受防护上次
写入时每个存活工作树所带的摘要。

更新到另一个发布版本时，只会重新固定它写入的文件。若此后另一个受防护输入发生了变化，例如
已提交的 `relkit.toml` 修改，更新会拒绝执行，并逐项给出该输入的摘要以及包含它的工作树。复核
这些改动后，在同一次更新中加上 `--refresh-guard`，它会把这些改动一并重新固定：

```text
relkit update --release v1.2.3 --refresh-guard --dry-run
```

不指定其他版本时，`--refresh-guard` 保留已固定的版本，并重新固定存活工作树中的每个受防护输入；
每一项都会在计划中显示为 `re-pinned in the guard`。它和任何更新一样需要干净的被跟踪工作树；
在未安装防护的地方它会拒绝执行，并指明 `relkit protect install`。执行以下命令之前，请先取得
项目所需的钩子许可：

```text
relkit protect check
relkit update --refresh-guard --dry-run
relkit update --refresh-guard --plan-hash HASH
```

`relkit protect check` 会逐项列出发生变化的输入，并给出已接受与当前的摘要。改动受防护输入的
那次提交发生时，提交防护就会发出警告（`guarded_input_changed`），说明 push 将需要这次刷新。
当版本已被固定而防护不接受当前工作树时，`relkit update` 会以 `guard_not_current` 警告说明这一点。

每次更新都会重写防护，因此更新之后无需再单独运行 `relkit protect install`。当防护的某个部分缺失
或损坏（它的钩子、记录或它运行的拷贝）时，`relkit protect check` 会指明，`relkit protect install`
会重新写入所有部分。

## 从 Python 版本迁移

1.0.0 之前的发布版本是 Python zipapp，即 `.github/relkit.pyz`，每个仓库都跟踪它并用 Python 运行。
从 1.0.0 起，发布版本提供原生构建。每个仓库只需迁移到固定文件一次：

1. 用[安装程序](../../README.zh-CN.md#安装)在机器上安装 relkit 1.0.0。
2. 在每个仓库工作树的根目录中，运行已安装的 relkit：

   ```text
   relkit update --release v1.0.0 --dry-run
   relkit update --release v1.0.0 --plan-hash HASH
   ```

   工作树自己的 `python .github/relkit.pyz update` 无法完成这次迁移：它更新的是 zipapp，而 1.0.0
   不再提供 zipapp。
3. 复核已暂存的改动并提交。

计划的模式是 `move`。它写入并暂存固定文件、包装脚本和 `.gitattributes` 行，用 `git rm` 删除
`.github/relkit.pyz`；如果已安装防护，它会用原生防护替换 zipapp 防护，原生防护的钩子不启动
Python。在做出第一处改动之前，它会写下一份关于所替换内容的记录，
[恢复](#恢复已迁移到原生构建的树)时需要它。计划会列出但不改动以下内容：

- Git 目录中此前 zipapp 更新留下的回执与 `relkit-update-*` 备份及其总大小：当任何恢复都不再
  需要它们时删除；
- 仍提到 `relkit.pyz` 的被跟踪文件，例如运行 `python .github/relkit.pyz audit` 的 CI workflow：
  请让它们改为运行 `.github/relkit audit`。随后，对防护所固定的发布 workflow 的改动需要
  `relkit update --refresh-guard`。其中从 zipapp 导入 Python 模块的代码，例如导入
  `releasekit.config` 或 `releasekit.exposure.rules`，会随迁移失效：1.0.0 不再分发任何 Python
  模块，受支持的接口是 `relkit` 命令及其 [JSON 结果](../cli-json.md)（英文）。

迁移在做出任何改动之前，会在以下情况拒绝执行：

- zipapp 防护不接受这棵树时：复核改动，然后用 `python .github/relkit.pyz update --refresh-guard`
  重新固定；
- 某个不由 release-kit 管理的钩子会调用 zipapp 时，例如项目自己运行
  `python "$root/.github/relkit.pyz" audit` 的 pre-commit 钩子：迁移会逐一列出这些钩子，请让它们
  改为运行 `.github/relkit`，或者删除它们；
- 由 zipapp 发起的某次更新没有完成时：在消息指明的工作树中用
  `python .github/relkit.pyz update --rollback` 恢复它。

在采用 zipapp 布局的树中，`relkit update --refresh-guard` 会拒绝执行，并指明那里适用的命令。原生
relkit 也会拒绝在这种树中执行写入状态的发布操作，因此请在迁移之前完成或放弃由 zipapp 发起的
发布。

迁移之后：

- 位于迁移之前所建分支上的链接工作树仍保留 `.github/relkit.pyz`。原生防护按被它替换的那份防护
  所接受的 zipapp 来检查它，因此该分支仍可推送。在那个工作树中运行 `relkit update` 也会迁移它，
  记录随之加入它的树。
- 拉取了这次迁移的另一个克隆仍带着 zipapp 防护，`relkit protect check` 会把它报告为漂移并指明
  `.github/relkit protect install`：请在那个克隆中运行该命令。
- 没有防护的仓库不会得到任何钩子；需要时，`relkit protect install` 会安装原生防护。

Python 版本自身 `update` 的指南，包括它的 `--rollback`、`--prune-backups` 以及从 0.3.x 和 0.4.x
迁移防护钩子所有者的流程，保留在其中最后一个版本
[0.37.1](https://github.com/Muratovnik/release-kit/blob/v0.37.1/docs/updates.md)（英文）中。

### 恢复已迁移到原生构建的树

迁移在做出任何改动之前，会在 Git 公共目录（`git rev-parse --git-common-dir`）中写入一份记录
`relkit-pyz-layout/record.json`，状态为 `pending`；原生防护写入后，记录的状态变为 `moved`。
对每棵已迁移的树，记录保存其 `head` 以及索引中当时的文件：路径、是否存在、模式、blob 和
SHA-256。对整个仓库，记录以绝对路径保存钩子目录 `hooks_path`：即 Git 公共目录下的
`hooks/`，迁移从这里读取此前的钩子，并把原生防护写到这里。`core_hooks_path` 是 Git 当时的
`core.hooksPath`，或为 `null`：它是一组调度器所在的目录，这些调度器把调用转交给 `hooks_path`
中的钩子，例如整台机器共用的钩子管理器；迁移不会改动它。记录还保存 `hooks_path` 中此前的
`pre-push`、`commit-msg` 和 `relkit-commit-guard.pyz` 及其 SHA-256。它们的字节保存在记录旁的
`relkit-pyz-layout/hooks/` 中；但当记录以 `blob` 指明提交防护的副本时除外：那就是树中 zipapp
的字节，由 Git 保存。之后对另一个工作树的迁移只会添加它自己的树。候选未通过检查时，迁移会自行
恢复这棵树并删除记录；在更晚阶段中断的迁移会让记录保持 `pending`，在树和钩子恢复之前，
`relkit update` 会拒绝执行。

恢复是一组按顺序执行的步骤，而不是一条命令。它先恢复记录中列出的每一棵树，再恢复钩子：

1. 恢复每一棵树。如果它的迁移已经提交，就撤销该提交但不提交撤销：
   `git revert --no-commit <commit>`。否则，对该树条目中标为存在的每个文件，用
   `git restore --source=<head> --staged --worktree -- <path>` 从条目的 `head` 恢复；对标为不存在
   的每个文件，用 `git rm --force --quiet --ignore-unmatch -- <path>` 删除。
2. 在记录的 `hooks_path` 中恢复钩子。不要改动 `core_hooks_path`：其中的调度器会像转交给原生防护
   那样，把调用转交给恢复后的钩子。把 `relkit-pyz-layout/hooks/pre-push` 和
   `relkit-pyz-layout/hooks/commit-msg` 复制回去；如果记录给出了模式，就让它们可执行
   （`chmod 755`）。当记录以 `blob` 指明提交防护的副本时，从恢复后的 `.github/relkit.pyz`
   复制它（`git cat-file blob <blob>` 给出相同的字节）；否则从其 `saved` 指明的文件复制。
   删除记录中标为不存在的钩子。然后删除原生防护 `relkit-guard/`。
3. 检查结果。每个恢复后文件的 SHA-256 都与记录中保存的一致，并且
   `python .github/relkit.pyz protect check` 通过。提交恢复后的树：这次提交和下一次 push
   都会经过恢复后的 zipapp 钩子，它们需要 Python。
4. 把 Git 公共目录中的 `relkit-pyz-layout/` 重命名为 `relkit-pyz-layout.restored-<UTC 时间>`，例如
   `relkit-pyz-layout.restored-20261129T120000Z`。在此之前，如果迁移写入了防护，`relkit update`
   会拒绝执行：记录写着 `moved`，但钩子已不再是原生防护的钩子。重命名之后，`relkit update` 可以
   再次迁移这棵树，而重命名后的记录仍保留其中的内容；不再需要时删除它即可。

只有在第 3 步的检查通过之后才重命名记录：它是此前钩子的唯一副本。

## 已移除的更新参数

Python 版本的 `update` 有一些 `relkit update` 不再接受的参数。每个参数都会以退出码 `2` 和一条
指明替代方式的 `invalid_arguments` 错误被拒绝：

| 参数 | 现在由什么完成它的工作 |
| --- | --- |
| `--rollback` | 之前的文件由 Git 保存。更新提交之前，`git restore --source=HEAD --staged --worktree -- .github/relkit.pin .github/relkit .github/relkit.ps1 .gitattributes` 会把它们恢复；提交之后用 `git revert`。然后 `relkit protect check` 会说明防护是否接受恢复后的文件；若不接受，`relkit update --refresh-guard` 会重新固定它们。迁移还替换了钩子：请按[恢复已迁移到原生构建的树](#恢复已迁移到原生构建的树)中的说明撤销它。 |
| `--prune-backups` | `relkit update` 不保留备份。更早的 release-kit 在 Git 目录中留下的 `relkit-update-*` 目录由你自行删除；迁移会列出它们及其大小。 |
| `--repository` | 发布版本来自构建所指定的仓库，或来自[镜像](#从镜像下载)：设置 `RELKIT_DOWNLOAD_URL` 并传入 `--release vX.Y.Z`。 |
| `--artifact`、`--sha256` | 从[镜像](#从镜像下载)提供发布版本的压缩包与 `sha256.sum`，设置 `RELKIT_DOWNLOAD_URL` 并传入 `--release vX.Y.Z`。每个压缩包都会按 `sha256.sum` 校验。 |
