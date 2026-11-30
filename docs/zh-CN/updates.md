# 项目更新与恢复

[英文版](../updates.md)是规范版本。每个接入项目各自跟踪自己的 `.github/relkit.pyz`。更新
源仓库、Python 包或某一个接入项目，都不会更新其他项目。首次安装请使用
[快速上手](../../README.zh-CN.md#在既有项目中的第一次检查)。

## 更新一个项目

在包含 0.6.0 或更新版本投影副本的项目中，一条命令就够了：

```text
python .github/relkit.pyz update
```

它会下载最新发布版本，打印计划（新旧版本、投影副本与既有自有防护的路径和 SHA-256，以及防护将
重新固定的策略输入），询问 `Apply these changes? [y/N]`，然后才执行。回答之前不会写入任何内容。
`--dry-run` 打印同一份计划后即停止。

如果已安装 Python 包，等价命令是 `relkit update`。两者都只更新本项目的投影副本，而不会更新
全局 Python 包、源码检出、其他项目、策略或 CI。过程中不会创建任何别名或全局安装。

默认来源是分发构建器记录下来的 GitHub 仓库。当没有记录来源，或需要显式选择另一个受信任的
发布者时，使用 `--repository OWNER/REPO`。`--release v0.6.0` 选择某个特定的稳定发布版本；
否则使用最新的非预发布版本。分支或标签不是更新来源：发布者必须把 `relkit.pyz` 作为构件附加
到已发布的版本上。更新程序会拒绝降级，也会拒绝声称是已安装版本但字节不同的构件。

GitHub 传输使用可选的 `gh` CLI 及其既有认证，包括对私有仓库的访问。认证与发布下载由原生
CLI 负责；release-kit 不保存令牌，也不引入新的认证流程。
[发布元数据](https://docs.github.com/en/rest/releases/releases#get-the-latest-release)、
[构件摘要](https://docs.github.com/en/rest/releases/assets)与
[下载结果](https://cli.github.com/manual/gh_release_download)在大小、摘要、内嵌仓库与版本
上必须一致。缺失摘要会被拒绝。这是针对受信任发布者的完整性校验，而不是独立的发布者签名。
发布协调器的签名发布校验是另一项独立操作。

对于离线或本地构建的候选构件，请提供一个独立复核过的摘要：

```text
python .github/relkit.pyz update --artifact /path/to/trusted/relkit.pyz --sha256 DIGEST --dry-run
python .github/relkit.pyz update --artifact /path/to/trusted/relkit.pyz --sha256 DIGEST
```

从本地文件更新不需要 `gh`。写入之前，命令会显示投影副本与既有自有防护的新旧版本、路径和
SHA-256 取值。常规更新要求干净的检出、被跟踪的投影副本与配置、普通的仓库内 Git 元数据，
以及在已安装的情况下有效的既有防护。它们不会自动 stash。链接工作树、走别名的更新路径、
通过环境变量覆盖 Git 目录或索引、任意钩子以及不兼容的外部调度器都会被拒绝。0.5.0 之前的
受保护安装需要先完成[防护所有者迁移](#迁移防护钩子的所有者)。

交互式使用会要求确认。非交互式使用会被拒绝且不做任何改动，除非在计划经过复核之后提供 `--yes`
（`--dry-run` 会打印该计划）。`--plan-hash HASH` 是可选的：它把 `--yes` 绑定到恰好被复核的计划，
若复核与执行之间发布版本、文件或防护发生变化则拒绝。项目自身规定所需的单独钩子许可依然是必需的。
该参数表示确认，它并不替代授权。

`--dry-run` 只做检查与下载，绝不执行候选构件、保存备份或改动投影副本与防护。一个仓库级的
临时锁会串行化多次运行。若需要结构化预览与漂移拒绝，请使用 `--json`，随后以
`--yes --plan-hash HASH` 提交同一个请求；参见
[reviewed plans](../cli-json.md#reviewed-update-plans)（英文）。

确认之后，更新程序会检查候选构件的运行时版本，把原始文件及其权限位保存到
`.git/relkit-update-<id>/`，记录 `.git/relkit-update.json`，并用新的投影副本运行一次工作树
审计。它只会刷新一份已经安装且完整的仓库防护，并加以校验。外部调度器只被检查、不被修改；
不会安装新的防护。`--no-download` 同时也会关闭审计引擎的下载。审计失败后，更新程序会先确认
其管理的命令已停止，再恢复旧的构件与防护。若并发改动使恢复变得不安全，这些改动会被保留，
并在报告中给出备份位置以便恢复。

如果无法确认命令已停止，更新程序会以退出码 `2` 返回 `update_cleanup_unconfirmed`，不会自动
回滚或释放更新锁。它会保留当前投影副本与防护、已经创建的未完成回执和备份，以及整个命令
临时目录。JSON 会报告 `data.process_cleanup: "unconfirmed"`；如果相应资源已经创建，还会报告
`data.lock` 和 `data.retained_scratch`。`next_action` 为 `null`。即使候选构件自身的进程已经退出，它仍可能
报告这种不确定状态。仅刷新防护时也遵循相同规则。

复核投影副本的 diff，运行项目测试，提交，然后运行基于干净历史的发布审计——在适用处加上
`--owner`。更新不会暂存、提交、推送、发布、改动引用、放宽策略、启用可选规则或修改 workflow。
它们的工作树检查不是所有者最终的发布结论。

## 已被修改的文件与防护漂移

防护所固定的策略文件（`relkit.toml` 及其所指的文件）会因你的编辑而变化。该编辑提交之后，下一次
`relkit update` 会在计划中以 `re-pinned in the guard` 列出它，同一次确认即涵盖它：没有单独的步骤。
只有当防护本身无效，或其固定的**投影副本**与检出中的文件不一致时，更新才会拒绝，因为信任另一个
可执行文件不能作为一次更新的副作用。

如果投影副本被手工改动过，`protect check` 会逐项列出发生变化的输入，并给出固定值与当前的
SHA-256。请先复核这些改动、取得所需的钩子许可，然后再执行：

```text
python .github/relkit.pyz update --refresh-guard --dry-run
python .github/relkit.pyz update --refresh-guard
python .github/relkit.pyz protect check
```

该模式允许工作树不干净，会检查当前的构件与策略，备份旧防护，并且只改动受支持防护的信任
固定项。它不会下载发布版本，也不会修改投影副本与配置。常规更新会因投影副本的固定值发生变化而拒绝执行，
而不会把一次无关的更新当作信任该变化的许可。自定义或被修改过的钩子模板需要所有者人工复核。

同一模式也用于接纳由更早版本 release-kit 写入的防护。一个固定了当前输入的旧模板不算漂移，
并且仍在持续生效：`protect check` 会如实报告，刷新操作会在备份、校验与可回滚的前提下重写
它。这不是需要绕过流程的紧急情况。push 范围出现之前的防护就是这样的模板：在
`relkit protect install` 换用当前模板之前，它会在每次 push 时检查全部历史与干净的被跟踪
树，并要求投影副本不早于新增 `audit --push` 的版本（0.33.0）。

防护会调用 `audit --push`，因此不会为更早的投影副本写入防护。`relkit protect install` 与
`relkit update` 都会在改动任何内容之前拒绝这种组合，并给出修复方法：先运行 `relkit update`，把
投影副本升到 0.33.0 或更新版本。由 0.33.0 或更新版本的投影副本执行的更新，会在同一事务中把已安装的
防护刷新为当前模板。从更早的投影副本进行的首次更新由该副本自己的更新器执行：它会重新固定防护，但保留
自己的模板。此后 `relkit protect check` 会报告防护已过时，用新投影副本运行 `relkit protect install`
即可采用当前模板。没有防护的项目不受此门槛限制。

更新不会触及[提交防护](audit.md#仓库防护)：无论更新把投影副本升到哪个版本，它都继续运行
安装时取得的投影副本拷贝。首次更新到 0.34.0 或更新版本之后，用新投影副本运行
`relkit protect install` 会加上提交防护；之后的更新，同一命令会刷新它的拷贝。

## 首次更新与回滚

更旧的内嵌版本没有 update 命令。请先构建或获取一份受信任的 0.6.0+ zipapp，用它来更新那份更
旧的、被跟踪的副本：

```text
python /path/to/trusted/relkit.pyz update --root . --artifact /path/to/trusted/relkit.pyz --sha256 DIGEST
```

当项目中更旧的 CLI 缺少修复能力时，外部 zipapp 同样可以运行 `update --root . --refresh-guard`。
此后的更新使用项目自己的命令；构建 release-kit 并不会迁移任何项目。

原生 relkit（目前尚无任何版本发布它）则会把采用这种布局的树一次性迁移到原生构建：在其中运行 `relkit update` 会写入并暂存
`.github/relkit.pin` 及其包装脚本，用 `git rm` 删除 `.github/relkit.pyz`，并写入原生防护。只要
zipapp 防护不接受这棵树，它就会拒绝执行；请先审查改动，再用
`python .github/relkit.pyz update --refresh-guard` 重新固定。当某个不由 release-kit 管理的钩子会调用
zipapp 时，它同样会拒绝执行，并逐一列出这些钩子，例如项目自己运行
`python "$root/.github/relkit.pyz" audit` 的 pre-commit 钩子：请让它改为运行 `.github/relkit`，或者删除它。
迁移会列出但不改动以下内容：此前 zipapp 更新留下的回执和备份及其总大小，以及仍提到 `relkit.pyz`
的被跟踪文件。`--rollback` 不会撤销迁移；参见
[恢复已迁移到原生构建的树](#恢复已迁移到原生构建的树)。

恢复最近一次事务（包括仅刷新防护的那种）：

```text
python .github/relkit.pyz update --rollback
```

如果被恢复的版本早于该命令出现的时间，请继续保留那份受信任的外部更新程序。回滚会校验备份，
并在受防护的输入或钩子此后被改动时拒绝执行。它不会重置 Git，也不会丢弃用户的改动。发生崩溃
或无法确认清理完成后，请检查 `.git/relkit-update.lock`、回执和报告中的临时目录。确认更新程序
及其所有子进程均已停止后，才能删除这个锁文件并请求回滚；仅确认父进程 PID 已停止是不够的。
存在未完成的回执时，必须先回滚才能再次更新。退出码 `0` 表示成功、无操作或 dry-run；退出码
`2` 表示拒绝或运行失败，但并不证明没有产生任何影响。

## 恢复已迁移到原生构建的树

迁移在做出任何改动之前，会在 Git 公共目录（`git rev-parse --git-common-dir`）中写入一份记录
`relkit-pyz-layout/record.json`，状态为 `pending`；原生防护写入后，记录的状态变为 `moved`。
对每棵已迁移的树，记录保存其 `head` 以及索引中当时的文件：路径、是否存在、模式、blob 和
SHA-256。对整个仓库，记录以绝对路径保存钩子目录 `hooks_path`：即 Git 公共目录下的
`hooks/`，迁移从这里读取此前的钩子，并把原生防护写到这里。`core_hooks_path` 是 Git 当时的
`core.hooksPath`，或为 `null`：它是一组调度器所在的目录，这些调度器把调用转交给 `hooks_path`
中的钩子，例如整台机器共用的钩子管理器；迁移不会改动它。记录还保存 `hooks_path` 中此前的
`pre-push`、`commit-msg` 和 `relkit-commit-guard.pyz` 及其 SHA-256。
它们的字节保存在记录旁的 `relkit-pyz-layout/hooks/` 中；但当记录以 `blob` 指明提交防护的副本时
除外：那就是树中 zipapp 的字节，由 Git 保存。之后对另一个工作树的迁移只会添加它自己的树。
候选未通过检查时，迁移会自行恢复这棵树并删除记录；在更晚阶段中断的迁移会让记录保持
`pending`，在树和钩子恢复之前，`relkit update` 会拒绝执行。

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
   `relkit-pyz-layout.restored-20261129T120000Z`。在此之前，如果迁移写入了防护，`relkit update` 会拒绝执行：记录写着
   `moved`，但钩子已不再是原生防护的钩子。重命名之后，`relkit update` 可以再次迁移这棵树，而重命名后的
   记录仍保留其中的内容；不再需要时删除它即可。

只有在第 3 步的检查通过之后才重命名记录：它是此前钩子的唯一副本。

## 备份保留

一份回执对应一份备份；更早的备份无法通过 `--rollback` 恢复。一次完成的更新会报告还剩多少
备份。`update --prune-backups` 恰好删除那些已被取代的备份，绝不会删除当前回执对应的备份，
也绝不会删除包含任何非更新程序自有文件的目录。批准之前请先用 `--dry-run` 预览。除此之外，
备份属于需要保留的恢复数据，而不是普通的一次性缓存。

## 迁移防护钩子的所有者

本节适用于跨越 0.5.0 归属边界迁移的 **0.3.x/0.4.x** 受保护安装，而不适用于当前 CLI 的首次
安装。更旧的安装程序可以创建或替换重定向调度器；0.5.0 及以后版本一律视其为外部所有。

请先保存既有的投影副本、公开策略、仓库防护与重定向调度器的字节内容。请外部钩子所有者安装一
个带 `# git-common-dir-hook-dispatcher: pre-push v1` 标记的可执行调度器，并确认它确实会调用
Git 公共目录下的钩子。把同一份已复核的 0.5.0 或更新版本的构件与策略投影到每一个受影响的接入
项目。在接受这次迁移之前，先运行 `protect install`、`protect check`，并在每个干净的接入项目
中运行 `audit --history --owner`。

迁移调度器之后，绝不要再用 0.5.0 之前的安装程序去刷新防护。回滚会把保存下来的构件、策略、
仓库防护与调度器作为一个整体一致地恢复；混用两套归属契约可能会选中错误的钩子。任何迁移步骤
都不授予 release-kit 修改由他人拥有的钩子的权限。
