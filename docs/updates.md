# Project updates and recovery

Each adopting repository tracks its own `.github/relkit.pyz`. Updating the source
repository, a Python package or one adopter does not update the others.
For a first installation, use the [quick start](../README.md#first-check-in-an-existing-project).

## Updating a project

From a project containing a 0.6.0-or-newer projection, one command is enough:

```text
python .github/relkit.pyz update
```

It downloads the latest release, prints the plan (the old and new version, the
paths and SHA-256 values of the projection and of an existing owned guard, and any
policy input the guard will newly pin), asks `Apply these changes? [y/N]` and then
applies it. Nothing is written before you answer. `--dry-run` prints the same plan
and stops.

If the Python package is installed, the equivalent command is `relkit update`.
Both update this project's projection, not the global Python package, source
checkout, other projects, policy or CI. No alias or global installation is created.

The default source is the GitHub repository recorded by the distribution builder.
Use `--repository OWNER/REPO` when no source is recorded or to explicitly choose a
different trusted publisher. `--release v0.6.0` selects a particular stable release;
otherwise the latest published non-prerelease release is used. A branch or tag is
not an update source: the publisher must attach `relkit.pyz` to a published release.
The updater refuses downgrades and different bytes bearing the installed version.

GitHub transport uses the optional `gh` CLI and its existing authentication,
including access to private repositories. The native CLI owns authentication and
release download; release-kit stores no token or new authentication flow. The
[release metadata](https://docs.github.com/en/rest/releases/releases#get-the-latest-release),
[asset digest](https://docs.github.com/en/rest/releases/assets) and
[download](https://cli.github.com/manual/gh_release_download) must agree on size,
digest, embedded repository and version. Missing digests are refused. This is an
integrity check against a trusted publisher, not an independent publisher signature.
The release coordinator's signed-publication verification is a separate operation.

For an offline or locally built candidate, supply an independently reviewed digest:

```text
python .github/relkit.pyz update --artifact /path/to/trusted/relkit.pyz --sha256 DIGEST --dry-run
python .github/relkit.pyz update --artifact /path/to/trusted/relkit.pyz --sha256 DIGEST
```

Local-file updates do not need `gh`. Before writing, the command shows old/new
versions, paths and SHA-256 values for the projection and any existing owned guard.
Normal updates require a clean checkout, tracked projection/configuration, ordinary
in-repository Git metadata and a valid existing guard if installed. They do not
auto-stash. Linked worktrees, aliased update paths, Git directory/index environment
overrides, arbitrary hooks and incompatible external dispatchers are refused.
Protected pre-0.5.0 installations need the [guard-owner migration](#migrating-the-guard-owner).

Interactive use asks for confirmation. Non-interactive use refuses, changing
nothing, unless `--yes` is supplied after the plan has been reviewed (`--dry-run`
prints it). `--plan-hash HASH` is optional: it binds `--yes` to exactly the plan
that was reviewed and refuses if the release, the files or the guard change in
between. Separate hook permission required by a project's instructions remains
required. The flag acknowledges approval; it does not override authorization.

`--dry-run` inspects/downloads but never executes the candidate, persists a backup
or changes the projection/guard. A temporary repository-local lock serializes runs.
For structured previews and drift rejection, use `--json`, then apply the same
request with `--yes --plan-hash HASH`; see [reviewed plans](cli-json.md#reviewed-update-plans).

After confirmation the updater checks the candidate runtime version, saves original
files and modes in `.git/relkit-update-<id>/`, records `.git/relkit-update.json`, and
runs the new projection's worktree audit. It refreshes only an already-installed,
intact repository guard and verifies it. An external dispatcher is checked, not
modified; no new guard is installed. `--no-download` also disables audit-engine
downloads. A failed audit restores the old artifact/guard after the updater has
confirmed its owned commands stopped. Concurrent edits that make restoration
unsafe are preserved, and the backup is reported for recovery.

If command cleanup is unconfirmed, the updater returns `2` with
`update_cleanup_unconfirmed` and does not automatically roll back or release the
update lock. It retains the current projection/guard, the pending receipt and
backup if created, and the entire command workspace. JSON reports
`data.process_cleanup: "unconfirmed"`, plus `data.lock` and `data.retained_scratch`
when those resources were allocated;
`next_action` is `null`. A candidate can report this uncertainty even after its
own process exits. Guard refresh follows the same rule.

Review the projection diff, run project tests, commit, then run the clean-history
publication audit, with `--owner` where applicable. Updates do not stage, commit,
push, publish, change refs, relax policy, enable opt-in rules or edit workflows.
Their worktree check is not the final owner publication verdict.

## Already-updated files and guard drift

A policy file the guard pins (`relkit.toml` and the files it names) changes when you
edit it. Once that edit is committed, the next `relkit update` shows it in the plan
as `re-pinned in the guard` and the same confirmation covers it: there is no
separate step. The updater refuses only a guard that is invalid, or whose pinned
**projection** is not the file in the checkout, because trusting a different
executable is not a side effect of an update.

If a projection was manually changed, `protect check` names each changed input with
pinned/current SHA-256 values. Review those changes and obtain any required hook
permission before:

```text
python .github/relkit.pyz update --refresh-guard --dry-run
python .github/relkit.pyz update --refresh-guard
python .github/relkit.pyz protect check
```

This mode permits a dirty checkout, checks current artifact/policy, backs up the old
guard and changes only the supported guard's trust pins. It does not download a
release or edit the projection/configuration. A normal update refuses a changed
projection pin rather than treating an unrelated update as permission to trust it.
Custom or modified hook templates need manual owner review.

The same mode adopts a guard written by an earlier release-kit. An older template
pinning current inputs is not drift and keeps enforcing them: `protect check`
reports it, and refresh rewrites it under backup, validation and rollback. It is
not an emergency requiring a bypass. A guard from before the
[push scope](audit.md#scopes) is such a template: it judges the whole history and a
clean tracked tree at every push until `relkit protect install` adopts the current
one, and it needs the projection to be at least the release that adds `audit --push`
(0.33.0).

The guard calls `audit --push`, so it is never written for an older projection.
`relkit protect install` and `relkit update` both refuse that pairing, before changing
anything, and name the fix: run `relkit update` first to move the projection to 0.33.0
or newer. An update run by a 0.33.0 or newer projection refreshes an installed guard to
the current template in the same transaction. The first update from an older projection
runs that projection's updater, which re-pins the guard but keeps its own template:
afterwards `relkit protect check` reports the guard as outdated, and
`relkit protect install` with the new projection adopts the current one. A project
without a guard is not held to this threshold.

An update does not touch the [commit guard](audit.md#repository-guard): it keeps
running the projection copy taken when it was installed, whatever the update moves
the projection to. After the first update to 0.34.0 or newer, `relkit protect install`
with the new projection adds the commit guard; after later updates, the same command
refreshes its copy.

## First update and rollback

Older embedded versions have no update command. Build or obtain a trusted 0.6.0+
zipapp once and use it to update the older tracked copy:

```text
python /path/to/trusted/relkit.pyz update --root . --artifact /path/to/trusted/relkit.pyz --sha256 DIGEST
```

An external zipapp can also run `update --root . --refresh-guard` when an older
project CLI lacks repair support. Future updates use the project's own command;
building release-kit does not migrate projects.

The native relkit, which no release ships yet, moves a tree on this layout to the native
build instead, once:
`relkit update` in it writes and stages `.github/relkit.pin` and its wrappers, removes
`.github/relkit.pyz` with `git rm` and writes the native guard. It refuses while the
zipapp guard does not accept the tree; review the change and re-pin it with
`python .github/relkit.pyz update --refresh-guard` first. It also refuses while a hook
release-kit does not manage calls the zipapp, such as a pre-commit hook of the project's
own that runs `python "$root/.github/relkit.pyz" audit`, and names each one: make it run
`.github/relkit` instead, or remove it. The move lists, and leaves as they are, the
receipt and backups of earlier zipapp updates with their total size and the tracked files
that still mention `relkit.pyz`. `--rollback` does not undo a move; see
[Restoring a tree moved to the native build](#restoring-a-tree-moved-to-the-native-build).

Restore the most recent transaction, including guard-only refresh, with:

```text
python .github/relkit.pyz update --rollback
```

Keep the trusted external updater available if the restored version predates this
command. Rollback verifies backups and refuses later edits to guarded inputs/hooks.
It does not reset Git or discard user changes. After a crash or unconfirmed
cleanup, inspect `.git/relkit-update.lock`, the receipt and reported workspace.
Verify that the updater and all its owned descendants stopped before removing
that exact lock and requesting rollback; a stopped parent PID alone is insufficient.
A pending receipt requires rollback before another update. Exit `0` means success,
no-op or dry-run; `2` means refusal or operational failure, not proof of no effects.

## Restoring a tree moved to the native build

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
   the native guard's. Once it is
   renamed, `relkit update` can move the tree again, and the renamed record keeps what it
   held; remove it when no one needs it.

Rename the record only after the check in step 3 passes: it is the only copy of the
earlier hooks.

## Backup retention

One receipt names one backup; earlier backups cannot be restored by `--rollback`.
A completed update reports how many remain. `update --prune-backups` removes exactly
those superseded backups, never the current receipt's backup or a directory with
anything other than updater-owned files. Preview with `--dry-run` before approving.
Backups otherwise remain retained recovery data, not generic disposable cache.

## Migrating the guard owner

This section applies to protected **0.3.x/0.4.x** installations migrating across the
0.5.0 ownership boundary, not to first-time installation of the current CLI.
Older installers could create/replace a redirected dispatcher; 0.5.0 and newer
treat it as externally owned.

Save the existing projections, public policies, repository guards and redirected
dispatcher bytes. Have the external hook owner install an executable dispatcher
with `# git-common-dir-hook-dispatcher: pre-push v1` and verify that it invokes the
Git common-directory hooks. Project the same reviewed 0.5.0-or-newer compatible
artifact/policy into every affected adopter. Run `protect install`, `protect check`
and, in each clean adopter, `audit --history --owner` before accepting the migration.

Never refresh a guard with a pre-0.5.0 installer after migrating the dispatcher.
Rollback restores the saved artifact, policy, repository guard and dispatcher as
one coherent set; mixing the two ownership contracts can select the wrong hook.
No migration step grants release-kit permission to alter a separately owned hook.
