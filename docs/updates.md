# Project updates and recovery

Each adopting repository pins the relkit it runs in its own `.github/relkit.pin`.
`relkit update` moves that pin to another release, or re-pins the repository's guard,
after you review its plan. It changes only this repository's tree and hooks: updating
one repository does not update the others, and it does not update the relkit installed
on your machine, which you update by running the [installer](../README.md#install)
again. For a first check, use the
[quick start](../README.md#first-check-in-an-existing-project). A repository still on
the Python release moves to the pin once; see
[Moving from the Python release](#moving-from-the-python-release).

## The pin and its wrappers

A repository on the pin layout tracks three files:

- `.github/relkit.pin` names the release: its version, the address of its downloads
  and, for each target, the archive with its size in bytes and its SHA-256 digest.
- `.github/relkit` (POSIX sh) and `.github/relkit.ps1` (Windows PowerShell 5.1 and
  PowerShell 7) read the pin beside them and run the build it names for this system.
  On Windows on ARM, when the pin names no ARM build, they run the x64 build, which
  Windows runs under emulation.

A wrapper runs the build from a per-user cache, named by the archive's digest:
`${XDG_CACHE_HOME:-~/.cache}/relkit/bin` on Linux, `~/Library/Caches/relkit/bin` on
macOS and `%LOCALAPPDATA%\relkit\bin` on Windows. On a miss it downloads the pinned
archive, in up to three attempts, checks its size and then its digest against the pin,
and adds the build to the cache without writing over an entry. A failure of the
wrapper itself exits `3` with a message starting `relkit wrapper:` and nothing on
standard output: relkit has not run.

With `--no-download` a wrapper downloads nothing either: a build missing from the cache
is refused before any request. A run in a profile of its own, such as a test gate that
redirects `LOCALAPPDATA`, starts with an empty cache. Give it the cache of the profile
that started it in `RELKIT_PINNED_CACHE`:

```text
RELKIT_PINNED_CACHE="$HOME/.cache/relkit/bin" .github/relkit audit --no-download
```

The cache keeps each archive beside the build. The run takes the archive, checks it
against the pin as it would a download and publishes the build in its own cache; the
named cache is only read. An archive there that is not the pinned one is refused, never
replaced by a download. A build that an earlier release-kit put in the cache has no
archive beside it: remove its `<sha256>` directory and run the wrapper once to get both.

`relkit update` writes all three files, adds lines to `.gitattributes` that keep them
LF in every checkout, and indexes `.github/relkit` with mode 100755. Review a change to
them like code: the [repository guard](audit.md#repository-guard) pins them.

In a repository with a pin, the installed `relkit` hands every command except
`relkit update` to the pinned build, so `relkit audit`, `.github/relkit audit` and
`.github/relkit.ps1 audit` run the same build. `RELKIT_DELEGATE=0` keeps the installed
relkit, for example to audit a checkout whose pin you do not trust yet.

## Pinning a new repository

A repository that has neither the pin nor the Python release's zipapp is not set up for
release-kit: `relkit update` and `relkit protect install` refuse in it and name
`relkit update --init`, which pins it. The repository needs its `relkit.toml` first, as
the [quick start](../README.md#first-check-in-an-existing-project) creates it. From the
root of its working tree, preview the plan, then apply it:

```text
relkit update --init --dry-run
relkit update --init
```

As in any update, `--release vX.Y.Z` selects a release instead of the latest, and
`--yes`, `--plan-hash` and `--json` work as [Updating a project](#updating-a-project)
describes. The plan's mode is `init`: it creates `.github/relkit.pin`, `.github/relkit`
with mode 100755, `.github/relkit.ps1` and the `.gitattributes` lines that keep them LF,
and plans the [repository guard](audit.md#repository-guard). After you confirm, it
stages exactly those files, runs the new build's `--version` and an audit of the tree,
and installs the guard as `relkit protect install` would, whether or not one was
installed. A candidate that fails removes the files it created and puts `.gitattributes`
back as `HEAD` has it. Review the staged change with `git diff --cached` and commit it.

`--init` refuses, before it downloads the release:

- a tree that has the pin or the zipapp, naming the update that applies there;
- a tree without `relkit.toml`;
- a repository whose installed guard is the Python release's zipapp guard: only the
  [move from the Python release](#moving-from-the-python-release) records what that
  guard's restore needs, so move a worktree on the zipapp layout first, or, when no
  worktree is on the zipapp layout any more, move that guard's pre-push hook aside,
  which leaves the repository unguarded until `--init` installs the native guard;
- a hook that stands where the guard goes and cannot be rewritten, even when no guard
  is installed: a pre-push hook release-kit did not write, or a `core.hooksPath`
  dispatcher that does not hand over to the guard.

In a linked worktree of a repository whose guard is the native one already, `--init`
re-pins only the files it writes, as an update of the version does: a `relkit.toml` the
guard has not accepted refuses it (see
[guard drift](#already-updated-files-and-guard-drift)). Review that file, then add
`--refresh-guard` to the same command.

From then on, `relkit update` moves the pin to another release as below.

## Updating a project

From the root of the repository's working tree, preview the plan, then apply it:

```text
relkit update --dry-run
relkit update
```

Without `--release`, the update takes the latest published release of the repository
the build names; `--release v1.2.3` selects one. It downloads that release's
`sha256.sum` and every `relkit-<target>` archive it lists, checks each archive against
`sha256.sum`, and plans the new pin. A proxy is taken from `HTTPS_PROXY` and its
relatives. `relkit update` runs the installed relkit, never the pinned build;
`.github/relkit update` runs the pinned build's own update instead.

The plan names its mode (`version`, `refresh`, `current`, `move` or `init`), the old
and new version, each file it creates, writes or removes with its digests and mode,
each guarded input the guard will newly accept, and what it writes to the guard. Then
it asks `Apply these changes? [y/N]`. `--dry-run` prints the same plan with its hash
and stops: it runs no candidate and writes nothing to the tree or the hooks.

Without a terminal the update refuses, changing nothing, unless `--yes` is given after
you reviewed the plan. `--plan-hash HASH`, the hash `--dry-run` printed, binds the run
to exactly that plan and refuses if the release, the files or the guard changed since.
`--json` never prompts and needs `--yes` or `--dry-run`; the plan is `data.plan` and its
hash `data.plan_sha256`, see [reviewed plans](cli-json.md#reviewed-update-plans).
A hook permission your project's instructions require is still required: the flag
records approval, it does not grant it.

The update refuses, before it downloads the release, when:

- `--root` is not the top of its working tree;
- the tree is not set up for release-kit: it has neither the pin nor the Python
  release's zipapp, and `--init` is not given
  ([pin it first](#pinning-a-new-repository));
- a tracked file has changes (untracked files do not count, and nothing is stashed);
- an earlier update or move did not finish;
- a guard is installed, or `--init` is given, and a hook stands where it cannot be
  rewritten: a pre-push hook release-kit did not write, or a `core.hooksPath` dispatcher
  that does not hand over to the guard.

It runs in a linked worktree as well, and leaves the pin of every other worktree alone.

After you confirm, it writes the pin, the wrappers and the `.gitattributes` lines,
stages exactly those files and runs the new build twice: `--version` must name the
release, and an audit of the tree must pass (`--no-download` passes on to that audit and
forbids engine downloads). If a guard is installed, it then rewrites the guard as
`relkit protect install` would, so both hooks run the new build, and puts that build in
the cache before the first push. A candidate that fails puts the tree back as `HEAD`
has it. The update commits nothing: review the staged change with `git diff --cached`,
run your project's checks and commit it.

Exit `0` means the update was applied, the release was already pinned, or a dry run.
`2` means a refusal: nothing was changed. `1` means the update was tried and then undone,
or could not finish; the message says which and what to run.

### Downloading from a mirror

`RELKIT_DOWNLOAD_URL` names a mirror that serves the release's files by the same names:
`<RELKIT_DOWNLOAD_URL>/sha256.sum` and each `relkit-<target>` archive. A mirror has no
latest release, so name one:

```text
RELKIT_DOWNLOAD_URL=https://mirror.example.invalid/relkit/v1.2.3 relkit update --release v1.2.3 --dry-run
```

In PowerShell, set `$env:RELKIT_DOWNLOAD_URL` first. A mirror may be plain HTTP, since
every archive is checked against `sha256.sum`; that file comes from the mirror too, so
compare the digests in the plan with the release's own `sha256.sum` before you apply
it. The pin still names the release's own address, and messages name the variable,
never its value, which may carry a user name and password.

The wrappers, the installed relkit when it fetches a pinned build and the release's
installers read the same variable. The wrappers still check every download against the
pin. `relkit update`, however, takes whatever files the mirror holds, whatever
`--release` names. So set the variable only for the commands that need it: a mirror
left in the environment that holds another release makes a plan for the wrong files,
and the candidate's `--version` check then fails the update.

## Already-updated files and guard drift

The [repository guard](audit.md#repository-guard) pins `relkit.toml`, the Betterleaks
configuration it names (which may be absent), the release workflow when `[release]`
names one, the pin and both wrappers. For each, it accepts the digests every live
worktree carried when it was last written.

An update to another release re-pins only the files it writes. When another guarded
input changed since then, such as a committed edit of `relkit.toml`, the update refuses
and names each input with its digest and the worktrees that carry it. Review those
changes, then add `--refresh-guard` to the same update, which re-pins them too:

```text
relkit update --release v1.2.3 --refresh-guard --dry-run
```

Without another release, `--refresh-guard` keeps the pinned release and re-pins every
guarded input the live worktrees carry; each one appears in the plan as
`re-pinned in the guard`. It needs a clean tracked tree like any update, and refuses
where no guard is installed, naming `relkit protect install`.
Obtain any hook permission your project requires before:

```text
relkit protect check
relkit update --refresh-guard --dry-run
relkit update --refresh-guard --plan-hash HASH
```

`relkit protect check` names each changed input with the accepted and current
digests. The commit guard already warns at the commit that changes a guarded input
(`guarded_input_changed`) that the push will need this refresh. When the release is
already pinned and the guard does not accept the tree, `relkit update` says so with the
warning `guard_not_current`.

Every update rewrites the guard, so no separate `relkit protect install` is needed
after it. When a piece of the guard is missing or damaged (its hook, its record or the
copy it runs), `relkit protect check` names it, and `relkit protect install` writes
every piece again.

## Moving from the Python release

Releases before 1.0.0 were a Python zipapp, `.github/relkit.pyz`, which each repository
tracked and ran with Python. From 1.0.0 on, releases ship the native build. Each
repository moves to the pin once:

1. Install relkit 1.0.0 on the machine with its [installer](../README.md#install).
2. In each repository, from the root of its working tree, run the installed relkit:

   ```text
   relkit update --release v1.0.0 --dry-run
   relkit update --release v1.0.0 --plan-hash HASH
   ```

   The tree's own `python .github/relkit.pyz update` cannot make this move: it updates
   the zipapp, and 1.0.0 ships none.
3. Review the staged change and commit it.

The plan's mode is `move`. It writes and stages the pin, the wrappers and the
`.gitattributes` lines, removes `.github/relkit.pyz` with `git rm` and, when a guard
is installed, replaces the zipapp guard with the native guard, whose hooks start no
Python. Before the first change it writes a record of what it replaces, which the
[restore](#restoring-a-tree-moved-to-the-native-build) needs. The plan lists, and leaves
as they are:

- the receipt and the `relkit-update-*` backups of earlier zipapp updates in the Git
  directory, with their total size: remove them once no restore needs them;
- the tracked files that still mention `relkit.pyz`, such as a CI workflow that runs
  `python .github/relkit.pyz audit`: make them run `.github/relkit audit` instead. A
  change to the release workflow the guard pins then needs
  `relkit update --refresh-guard`. Code among them that imports the Python modules from
  the zipapp, such as `releasekit.config` or `releasekit.exposure.rules`, stops working
  with the move: 1.0.0 distributes no Python modules, and the supported surface is the
  `relkit` command and its [JSON result](cli-json.md).

The move refuses, before it changes anything:

- while the zipapp guard does not accept the tree: review the change, then re-pin it
  with `python .github/relkit.pyz update --refresh-guard`;
- while a hook release-kit does not manage calls the zipapp, such as the project's own
  pre-commit hook that runs `python "$root/.github/relkit.pyz" audit`: it names each
  one, and you make it run `.github/relkit` instead, or remove it;
- while an update by the zipapp did not finish: recover it with
  `python .github/relkit.pyz update --rollback` in the tree the message names.

`relkit update --refresh-guard` refuses in a tree on the zipapp layout and names the
commands that apply there. The native relkit also refuses the release actions
that write in such a tree, so finish or abandon a release the zipapp started before you
move.

After the move:

- A linked worktree on a branch from before the move keeps `.github/relkit.pyz`. The
  native guard judges it against the zipapp that the guard it replaced accepted, so the
  branch can still be pushed. `relkit update` in that worktree moves it too, and the
  record adds its tree.
- Another clone that pulls the move still has the zipapp guard, which
  `relkit protect check` reports as drift naming `.github/relkit protect install`: run
  it in that clone.
- A repository without a guard gets no hook; `relkit protect install` installs the
  native guard when you want one.

The guide for the Python releases' own `update`, including its `--rollback`,
`--prune-backups` and the migration of the guard owner from 0.3.x and 0.4.x, stays with
the last of them, [0.37.1](https://github.com/Muratovnik/release-kit/blob/v0.37.1/docs/updates.md).

### Restoring a tree moved to the native build

Before a move changes anything, it writes a record, `relkit-pyz-layout/record.json` in
the Git common directory (`git rev-parse --git-common-dir`), in the state `pending`; the
record says `moved` once the native guard is written. For each tree moved, it holds the
tree's `head` and its files as the index had them: path, presence, mode, blob and
SHA-256. For the repository it holds the hooks directory `hooks_path`, by absolute path:
the Git common directory's `hooks/`, where the move read the earlier hooks and wrote the
native guard. `core_hooks_path` is the `core.hooksPath` Git had, or `null`: the directory
of dispatchers that hand over to the hooks of `hooks_path`, such as a machine-wide hook
manager's, which the move does not change. The record holds the earlier `pre-push`,
`commit-msg` and `relkit-commit-guard.pyz` of `hooks_path` with their SHA-256. Their
bytes are kept beside the record in `relkit-pyz-layout/hooks/`, apart from the commit
guard's copy when the record names it by a `blob`: those are the bytes of the tree's
zipapp, which Git holds. A later move, of another worktree, adds only its tree. A failed
candidate restores the tree itself and removes the record; a move that stopped later
leaves the record `pending`, and `relkit update` refuses until the tree and the hooks are
restored.

The restore is an order of steps, not a command. It puts back every tree the record
lists, then the hooks:

1. Restore each tree. When its move is committed, revert that commit without
   committing it: `git revert --no-commit <commit>`. Otherwise restore each file the
   tree's entry lists as present from the entry's `head` with
   `git restore --source=<head> --staged --worktree -- <path>`, and remove each file it
   lists as absent with `git rm --force --quiet --ignore-unmatch -- <path>`.
2. Restore the hooks in the record's `hooks_path`. Leave `core_hooks_path` alone: its
   dispatchers hand over to the restored hooks as they did to the native guard. Copy
   `relkit-pyz-layout/hooks/pre-push` and `relkit-pyz-layout/hooks/commit-msg` back, and
   make them executable (`chmod 755`) where the record gives a mode. Copy the commit
   guard's copy from the restored `.github/relkit.pyz` when the record names its `blob`
   (`git cat-file blob <blob>` gives the same bytes), else from the file its `saved`
   names. Remove a hook the record lists as not present. Then remove `relkit-guard/`,
   the native guard.
3. Check the result. Each restored file's SHA-256 equals the one the record holds, and
   `python .github/relkit.pyz protect check` passes. Commit the restored tree: the commit
   and the next push run through the restored zipapp hooks, which need Python.
4. Rename `relkit-pyz-layout/` in the Git common directory to
   `relkit-pyz-layout.restored-<UTC time>`, such as
   `relkit-pyz-layout.restored-20261129T120000Z`. Until then `relkit update` refuses
   when the move wrote the guard: the record says `moved`, but the hooks are no longer
   the native guard's. Once it is renamed, `relkit update` can move the tree again, and
   the renamed record keeps what it held; remove it when no one needs it.

Rename the record only after the check in step 3 passes: it is the only copy of the
earlier hooks.

## Removed update flags

The Python release's `update` had flags that `relkit update` no longer takes. Each is
refused with exit `2` and an `invalid_arguments` error that names what replaced it:

| Flag | What does its work now |
| --- | --- |
| `--rollback` | Git holds the previous files. Before the update is committed, `git restore --source=HEAD --staged --worktree -- .github/relkit.pin .github/relkit .github/relkit.ps1 .gitattributes` puts them back; after it, `git revert` does. Then `relkit protect check` shows whether the guard accepts the restored files, and `relkit update --refresh-guard` re-pins them if it does not. A move also replaced the hooks: undo it as [Restoring a tree moved to the native build](#restoring-a-tree-moved-to-the-native-build) describes. |
| `--prune-backups` | `relkit update` keeps no backups. The `relkit-update-*` directories an earlier release-kit left in the Git directory are yours to remove; the move lists them with their size. |
| `--repository` | The release comes from the repository the build names, or from a [mirror](#downloading-from-a-mirror): set `RELKIT_DOWNLOAD_URL` and pass `--release vX.Y.Z`. |
| `--artifact`, `--sha256` | Serve the release's archives and `sha256.sum` from a [mirror](#downloading-from-a-mirror), set `RELKIT_DOWNLOAD_URL` and pass `--release vX.Y.Z`. Every archive is checked against `sha256.sum`. |
