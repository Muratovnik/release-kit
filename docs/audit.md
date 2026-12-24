# Audit policy and scopes

For a first check use the [minimal CLI setup](../README.md#first-check-in-an-existing-project).
The `audit` command composes project rules with Betterleaks secret scanning and
Lychee offline local-link checking.

The built-in text rules match concrete patterns, normalize selected text and apply
owner-declared exact values/regular expressions. They do not perform general
language understanding or upload a tree/private policy to an LLM. A passing result
establishes only the configured checks over the inspected scope.

## Configuration

`relkit.toml` belongs to the guarded repository. This is an **extended example**,
not a mandatory default; declare only rules meaningful for your project:

```toml
[exposure]
private_paths = [".private", ".codex"]
private_files = ["AGENTS.local.md", ".mcp.json"]
private_suffixes = [".local.md"]
required_ignores = [".private", ".codex", "AGENTS.local.md", ".mcp.json"]
allowed_users = ["example-owner"]
owner_identities = ["Example Maintainer <maintainer@example.invalid>"]
forbid_png_metadata = true
forbid_ai_attribution = true
forbid_internal_planning = true
forbid_machine_observations = true
provenance_required = ["tests/generated/*", "docs/screenshots/*"]
betterleaks_config = ".betterleaks.toml"

# Deliberate synthetic fixtures where structural rules are not meaningful.
# This does not suppress the secret scanner or non-excludable owner findings.
exclude = ["tests/fixtures/*"]

# Adoption debt can only shrink; a stale entry also fails.
[exposure.baseline]
"legacy/config.toml" = ["home-directory"]

# A public provider name is allowed only on declared product surfaces.
[exposure.providers.Someservice]
role = "product-data-provider"
allowed_surfaces = ["src/*", "docs/*", "tests/provider/*"]

# These declarations record review; they do not anonymize or generate files.
[exposure.provenance]
"tests/generated/*" = "synthetic"
"docs/screenshots/*" = "anonymized"
```

The path patterns of `exclude`, `provenance_required`, `[exposure.provenance]` and
`allowed_surfaces` are shell-style globs matched against repository paths, which use
`/`. Matching is case-sensitive on every platform, as Git records paths, so an audit
gives the same verdict on Windows as on Linux. `*` also matches `/`: `tests/*` covers
`tests/a/b.toml`.

The `home-directory` rule also reports a path that names no user: the root user's own
home directory, written alone or with a path below it. `allowed_users` does not lift it.

A provider's name is not private just because an owner uses its service. The
provider role vocabulary is closed: an owner-only workflow cannot be relabeled
as a product provider. Material declared `machine-derived` remains a finding and
must be replaced before publication; `anonymized` is the project's assertion that
review occurred, not an automatic anonymization guarantee.

### Commit identities and attribution

`forbid_ai_attribution` covers the tree, file history, annotated tags and commits.
Attribution in a commit is a statement by whoever made it, so `owner_identities`
declares the owners in the `Name <email>` spelling Git prints, and then:

- a commit an owner authored carries no AI attribution in its message or headers;
- a commit an owner authored or committed names no AI tool as author or committer;
- commits by anyone else, including the test merge a host builds for their pull
  request, are not judged for attribution. The files they add still are.

At least one declared identity must author a commit in the history scope. A misspelt
entry would otherwise exempt every commit, so the audit fails instead. Without
`owner_identities`, the message rule judges every commit.

### Hosted CI in a private repository

A host that runs no jobs for a private repository still creates a run for every push
and then refuses to start its jobs, so every commit shows a failure that is really the
configured state. `hosted_ci = "public-only"` declares that state. The audit then
requires every job in `.github/workflows/*.yml` to skip itself unless its event proves
the repository public:

```yaml
jobs:
  check:
    if: ${{ github.event.repository && !github.event.repository.private }}
```

Both conjuncts are required, and they may stand among others joined by `&&` but never
behind `||`. A scheduled event carries no repository, and the host compares loosely,
so a bare `!github.event.repository.private` is true there and is refused. A guarded
job is skipped instead of failed. Once the repository is public it starts again on
every event except a schedule. A job whose layout the audit cannot read, such as a
flow mapping or a merge key, fails as `hosted-ci` instead of passing. Only the current
tree is checked.

Every audit that reaches the engines runs both: no key of `relkit.toml` switches
either off. A project needs no `.betterleaks.toml`:
without one, Betterleaks scans with its maintained default rules, explicitly selected
so the result does not depend on a configuration found in the environment or in your
home directory. The same applies when `betterleaks_config` names a file that does not
exist. The guard pins that absence, so adding the file later is a reviewed change, not
a silent one. A normal `.betterleaks.toml` extends maintained defaults:

```toml
title = "project secret scanning"
betterleaksMinVersion = "1.8.1"

[extend]
useDefault = true
```

Keep secret allowlists narrow, targeting a rule/path/value. Structural `exclude`
patterns are not secret-scanner allowlists. Baselines record existing adoption debt;
exclusions describe places where a structural rule is inappropriate. `--strict`
also fails on remaining baselines. Invalid or stale baseline entries do not create
a permanent green exception.

## Scopes

```text
relkit audit
relkit audit --staged
relkit audit --history
relkit audit --push --remote origin   # lines on standard input
relkit audit --commit --message .git/COMMIT_EDITMSG
```

Worktree scope includes tracked files and untracked/unignored publication candidates.
Replacing a tracked directory with a symlink publishes the link text; the scanner
does not read the old child paths through that link.
Sparse-checkout entries still belong to the index. A symlink that conflicts with
an indexed sparse path requires manual resolution before engine worktree scanning.
A directory in which Git lists no publishable file, such as an archive unpacked into an
ignored directory of another repository, is refused with exit `2`: nothing in it would be
read. Directory junctions and other directory reparse points refuse worktree traversal;
the staged scope can inspect the raw Git index without following those mounts.
Staged scope reads the Git index: `relkit.toml`, Betterleaks configuration and its
relative policy files must be indexed. Unstaged policy edits are not part of that
verdict. Betterleaks scans staged changes; policy and Markdown inspect the index.
Scanner snapshots read raw Git blobs, preserving link text and indexed line
endings without running checkout filters such as Git LFS smudge commands.
The link checker preserves exact Markdown filenames, including Unicode, spaces,
leading `#`, literal glob characters and, where the filesystem permits them, line
breaks. Relative links keep their original parent directory. Ordinary names use an
owned input list; names with line breaks use bounded argument batches sharing one
600-second engine deadline. An operational error in any batch refuses the audit.
Scanner caches and temporary files occupy a separate owned directory. Completed
scans remove that scratch; operational failures preserve available diagnostic files.
The regular expression engine Betterleaks compiles at its first start is then kept in
`relkit/engines` beside [the binary cache](distribution.md), under Betterleaks's
version, and later runs start from it. A run that may not write there compiles its own.
On macOS Betterleaks keeps it in `~/Library/Caches`.
Timeouts stop owned engine descendants. If their cleanup cannot be confirmed,
audit refuses with `engine_cleanup_unconfirmed` and retains the entire workspace.

An engine that could not finish, for example at its 600-second limit, ends the audit
with exit `2` whatever the history holds. `audit --history` then stops reading the
history, says so and adds the warning `history_stopped` under `--json`. The worktree's
findings are still reported; the history has no verdict until the audit runs again.

relkit tells its own temporary files from others by what it recorded when it wrote
them, not by reading them back. For each file it writes there (the snapshot of the
tree or index the engines read, an engine's configuration and input lists) it records
the file's identity and write metadata and marks the file read-only: on Windows the
volume, file index, attributes, size, last-write and creation times and link count;
elsewhere the device, inode, mode, size, modification and status-change times and
link count. Cleanup removes only a file whose record still matches. Any other file,
and anything added, replaced or linked in, stays, and relkit prints
`relkit: retained unowned or changed temporary files: <directory>`. The verdict and
exit code do not depend on cleanup. On Windows this proof is weaker than a digest: a
process the audit runs could clear the read-only mark, rewrite a file with the same
number of bytes and restore its last-write time and the mark, and cleanup would then
remove that file. Elsewhere the status-change time, which a process cannot set,
reveals such a rewrite. The effect stays inside the run's own temporary directory:
the only file that can be removed is one relkit itself wrote there.

A run that was killed, or kept files as above, leaves its directory in `.git/relkit/tmp/`
(`.cache/release-kit/tmp/` in a linked worktree). Audits of the worktree and of history
name such directories older than a day: how many, where and the oldest date, with the
warning `leftover_workspaces` under `--json`. The verdict does not depend on them, and
relkit never removes them: review what they hold, then delete them.

History scope requires a clean **tracked** tree and complete local history. It
checks current `HEAD`, local/remote branches, tags, Git notes and fetched GitHub
pull, GitLab merge-request and Gerrit change refs. Ref names, annotated tag messages
and tagger identities are checked alongside commits and blobs. A ref whose name breaks
the private owner policy is reported on stderr as `relkit audit: will fail: history ref
...` before the history is read, so it can be renamed without waiting for the verdict;
the audit goes on and judges everything else. Synthetic client
checkpoint refs are deliberately outside this scope. Untracked/unignored files
can still be inspected by the worktree candidate pass; they are not magically
part of Git history. History rejects shallow clones, replace refs and nonempty
Git grafts, and disables replacement semantics in its Git/scanner processes.
Public refs pointing directly to a tree or blob are included even when no commit contains
that object; tree entries retain every path and symlink mode for policy checks.

A rewrite cannot take back what a remote already holds, and a host that keeps releases
immutable allows none. So history scope, the release that runs it, and push scope list
the [private owner policy](#private-owner-policy)'s findings in that history instead of
refusing them: `private-value`, `owner-workflow`, `personal-data`, and
`machine-observation` while `forbid_machine_observations` is off, since that public rule
reports the same kind. The remote is `[release] remote`, or `origin`, for history scope,
and the destination of the push for push scope. It holds what its
remote-tracking refs, `refs/remotes/<remote>/*`, reach, judged by object: a blob it
holds, a path its trees name, a commit it has. A new commit that inherits such a blob
unchanged is listed with it. A new blob that keeps the same line is new content and is
refused, as are ref names, annotated tags, the tree a release ships and every public rule.
A tag alone counts for nothing: a release creates its tag before it pushes. Remote-tracking
refs are trusted as push scope trusts them: one behind the host lists less, and one for a
branch the host has since deleted counts until a prune removes it, because what that
branch held was published. Nothing counts
when the remote is a path on this machine (a clone of the working checkout has the
checkout's local branches as `origin`), has no remote-tracking refs or is not configured.
The output names what counted, then one line per path, `commit message` or
`commit header`, and kind, with its number of occurrences.

Push scope is what the [repository guard](#repository-guard) runs. It reads the lines
Git writes to a `pre-push` hook (`<local ref> <local sha> <remote ref> <remote sha>`) and
`--remote`, the destination Git names as the hook's first argument, and judges only what
that push publishes: its commits, the remote ref names and annotated tag objects, with
the rules history scope applies, including the secret scanner over those commits. It
neither needs a clean worktree nor reads any other ref, so one session's unfinished
edits, or another branch's finding, cannot refuse a clean push. An update is judged
from the remote's current tip; a new ref, or a tip this checkout never fetched, from
what the remote-tracking refs of that remote do not hold, so the first push to an empty
remote is judged in full. Deletions and empty input pass. A path no pushed commit
changes is not read again. `--strict` does not apply. Push scope
narrows the verdict on purpose: a private value that lives only in a local branch that
is never pushed does not surface at push. The release and `audit --history` still judge
the whole history, so run that before publishing. An owner finding in a blob the
destination already holds is [listed](#scopes), whether a pushed commit inherits that
blob, a merge brings it in or a revert restores it: the push does not publish it again.

### Earlier GitHub Actions runs

A push that passes also says what GitHub Actions left on earlier pushes, because a run
usually ends after everyone has stopped waiting for it. For a public repository on
github.com relkit reads the newest hundred runs with `gh` and looks at those of the pushed
branches and of tags, except the runs of pull requests:

- `GitHub Actions is red`: a job failed, and no later run of that workflow on that ref
  passed. The line names the jobs and the `gh run view` command that shows their log.
- `GitHub Actions reached no verdict`: the newest run was cancelled, timed out or waits for
  an approval, and no job of it failed.

Each attempt of a run is said once, and `.git/relkit/ci-verdicts.json` keeps which. The
lines never refuse the push; under `--json` they are `ci_verdict` warnings. A private
repository gets no line. When the runs cannot be read within 15 seconds a call, the push
passes and the output says so.

The runs of the push itself have not ended yet, so the next push names them. Before you stop
pushing for a while, read them yourself:

```text
gh run list --commit "$(git rev-parse HEAD)"
```

Commit scope is what the [commit guard](#repository-guard) runs on every commit. It
judges only what the next commit adds against the [private owner
policy](#private-owner-policy): the lines the staged diff adds, the names of paths it
creates or renames, the whole of each changed file Git shows as binary (archives
included), and, with `--message`, the commit message Git will record, cleaned up as
`commit.cleanup` or Git's default says: after an editor its comment lines and the diff
`git commit --verbose` appends are dropped, while a message given with `-m` or `-F` keeps
its comment lines, as Git records them. A value already in a file is
not judged again when a commit edits another line. Public rules, both engines,
`relkit.toml`, the baseline and the guards are not read: a repository that still fails
a public rule can keep committing, and the full audit keeps those verdicts. Its cost
follows the size of the change rather than of the repository, so it is fast enough
for a hook. Without a configured policy and without `--owner`, it passes with a
notice that it had nothing to judge. `--strict` does not apply.

Fetch host-only refs before a recovery review: local checks cannot inspect objects
the checkout does not possess. Neither Git history scanning nor its link checker
covers hosted issues, Actions logs or independently uploaded release files. See
[publication review](publication-review.md) for those separate surfaces.

CI normally uses `--history` without `--owner`; a public clone cannot know private
owner values. On the owner's checkout, a [configured policy](#private-owner-policy)
applies to every scope without a flag. Before a release, use:

```text
relkit audit --history --owner
```

Owner mode additionally requires the private policy and a valid installed pre-push
guard, and reports a commit guard that is missing or cannot run as a warning. These
flags are not required for the [basic public-policy audit](../README.md#first-check-in-an-existing-project).

A disposable clone made to audit history away from the working checkout carries none
of these guards, so an owner audit there would always be refused for them. Add
`--sandbox` to such a run: the pre-push and commit guards are not checked, the output
and a `guards_not_checked` warning say so, and every verdict on content stays, the
private policy included. `--push`, which judges what a push publishes,
and `--commit` refuse the flag.

```text
relkit audit --history --owner --sandbox
```

### Archives and external objects

ZIP-family containers are recognized by content in worktree, index and reachable
history: `.zip`, `.whl`, `.jar`, `.pyz`, Office/OpenDocument packages and
extensionless ZIPs. Unsafe entry paths/symlinks, malformed or over-budget containers,
private paths and matching text rules fail, including bounded nested ZIPs and
Unicode entries. Diagnostics identify the outer artifact and entry.
Unsafe member names still undergo bounded privacy inspection in memory; no member
is extracted to a filesystem path.

`forbid_png_metadata`, when enabled, also checks PNG entries and reachable historical
PNGs/archives. Its structural exclusions remain applicable.

Unsupported compressed formats (including tar/gzip, 7z and RAR) fail closed rather
than receiving a verdict over undecoded bytes. Malformed/over-budget declared ZIPs
are non-excludable inspection failures.

Git LFS pointers and submodule gitlinks fail because their external content is not
contained in the inspected Git blobs. Audit external repositories as separate roots;
review/migrate LFS material explicitly. Those failures and private owner-policy
findings cannot be accepted through a baseline or structural exclusion. Owner findings
in history the remote already holds are [listed instead](#scopes), not accepted.

### Links

A local link in a Markdown file fails the audit when its file is missing or the file
has no heading or HTML anchor of that name. A link to a line, such as
`src/main.rs#L10` or `docs/guide.md?plain=1#L10-L12`, needs the file alone. Links to
other sites are not opened.

### Engines and their platform

Betterleaks and Lychee run at pinned releases. The first audit downloads their official
archives into the project's `.cache/release-kit/`, which Git must ignore, checks each
archive's digest, unpacks only the executable and checks its own digest and version
before it runs. `RELKIT_CACHE_DIR` selects another cache; a cache outside the project is
written only when `RELKIT_APPROVED_EXTERNAL_CACHE` names its exact absolute path. A
download takes its proxy from `HTTPS_PROXY` and its relatives only: a proxy set only in
the Windows system settings is not used. A download is tried up to three times, whether
the network failed or the archive did not match its digest, and each failed attempt is
reported on standard error with the bytes received and the host it ended at after any
redirects. `--no-download` makes an engine missing from the cache an operational failure,
and so a [pinned relkit](updates.md) missing from its cache.

relkit provisions the engines for the platform it was compiled for, not the one it runs
on. The release builds it for Linux GNU on x64 and arm64, macOS on x64 and arm64, and
Windows on x64. Windows on arm64 has no native build: the x64 build runs there under
emulation and provisions the x64 engines, which run under emulation too. Neither relkit nor the engines' GNU builds promise musl or
Alpine.

`RELKIT_BETTERLEAKS` and `RELKIT_LYCHEE` name an executable to run instead of the
pinned release. It is used when it reports the pinned version, and only that version
is checked, so verifying the executable is the operator's job. See
[distribution details](distribution.md) for the release's own builds.

## Private owner policy

Private topology, exact forbidden values, owner workflows and personal-data
expressions do not belong in public configuration. Owner mode discovers
the policy root in this order:

1. A non-empty `RELKIT_PRIVATE_ROOT`. A relative value keeps the original
   compatibility behavior and resolves from the public checkout's parent.
2. The public repository's single `releasekit.privateRoot` value from local Git
   configuration. A relative value resolves from the public checkout root.
3. The conventional `../<checkout-name>-private` sibling.

Owner audits, the installed owner guards and the release coordinator all use this same
selection order.

When the first or second source names a root, `audit` in every scope and the release
coordinator apply its rules without `--owner`: a check its callers must
remember to ask for is the one they forget. A named root that is missing or invalid
still refuses. The sibling convention is a guess, so on its own it never turns the
policy on; `--owner` still follows it. `--owner` is what additionally requires the
installed pre-push guard, so an ordinary audit on the owner's
checkout is not refused while a guard waits for its reviewed refresh.

Set the persistent repository choice without creating a tracked project file:

```text
git config --local releasekit.privateRoot "<absolute-owner-policy-path>"
```

Global and system Git configuration and included files are not policy sources.
An absent local key permits the sibling fallback. Duplicate, empty, malformed or
unreadable local values refuse the owner check, as does a configured directory that
is missing; an invalid configured choice is never replaced by the sibling fallback.
For a non-Git root, local configuration lookup is skipped and the environment and
sibling choices keep working without Git.
Linked worktrees share repository-local configuration, so use an absolute path when
all worktrees must select the same policy. A relative local value is deliberately
resolved against each worktree's own public root.

The selected root owns `.publication-private-values`. Exact values may include
workspace names, private namespaces, record identifiers and path fragments; do not
publish the list.

The same root may contain `.publication-owner.toml`:

```toml
version = 1
owner_workflows = ["OwnerTracker"]

[[patterns]]
name = "private-record-reference"
kind = "personal-data"
expression = '''\brec_[0-9a-f]{12}\b'''

[[patterns]]
name = "local-inventory-observation"
kind = "machine-observation"
expression = '''(?i)observed on the maintainer's machine'''
```

Pattern kinds are `owner-workflow`, `personal-data` and `machine-observation`.
Owner mode needs at least one exact value, workflow or pattern; an empty/missing
policy cannot produce a structural-only owner pass. Both owner-policy filenames
are unconditionally private if found in a public tree or archive.

Human authorship, license metadata and a project's own public identity are not
anonymity violations. The owner decides what cannot travel. A scanner cannot make
that decision solely from a name occurring in text.

## Repository guard

Install a guard only after reviewing its inputs and obtaining any separately
required permission to change a hook:

```text
relkit protect install --dry-run
relkit protect install --plan-hash REVIEWED
relkit protect check
```

The installed guard lives at `<git-common-dir>/hooks/pre-push` and runs the
[push scope](#scopes) of the gate, `audit --push --owner`, with mandatory private owner
policy. It is not required for the basic CLI installation. Its hooks start no Python:
they run a reviewed copy of the sh wrapper in `<git-common-dir>/hooks/relkit-guard/`,
which runs the build named by the copy of the pin beside it. The record there,
`guard.toml`, pins the guarded inputs: `relkit.toml`, the configured secret policy, the
release workflow `[release] workflow` names, the pin and both wrappers (on a branch still
on the zipapp layout, the zipapp in place of these three). It does not pin the code they
call: a script, a test or a local action the workflow uses can change without drift, so
review it like any other code. For each input it accepts the digest every live worktree
carried when the owner reviewed it, so worktrees on different policies pass under one
guard.
`protect install` also writes the tree's wrappers with their `.gitattributes` lines,
then puts the pinned build in the cache so the first push downloads nothing; a second
installation writes nothing.

An update to another release re-pins the files it writes and rewrites the guard.
Other reviewed changes to guarded inputs require an explicit
[guard refresh](updates.md#already-updated-files-and-guard-drift). In a tree still on
the zipapp layout, `protect install` refuses and names `relkit update`, which
[moves the tree](updates.md#moving-from-the-python-release) to the native build.

If `core.hooksPath` redirects Git elsewhere, that external owner must first provide
an executable dispatcher with `# git-common-dir-hook-dispatcher: pre-push v1`.
Release-kit verifies compatibility before writing its repository guard; it never
creates/replaces the external dispatcher. A guard that changed, or that an earlier
release-kit wrote in an older form, is reported as drifted, and `protect check` names
the command that writes the current one.

`protect install` also writes the commit guard, `<git-common-dir>/hooks/commit-msg`,
which runs the [commit scope](#scopes), `audit --commit --owner`, on every commit. It
catches a private value while the commit is still unmade, instead of at the push, when
the history holding it already has to be rewritten. It runs the same reviewed copy as
the pre-push guard, so every branch and worktree is judged by the same reviewed build;
it pins nothing else, because the policy it applies lives outside the repository. It
is silent when a commit passes. When a commit changes a guarded input, it warns
`guarded_input_changed` and names what the push will need. A merge is judged by what
it brings into the branch it is made on. `git cherry-pick`, `git rebase` and
`git revert --no-edit` do not run `commit-msg`, so the commits they make are left to the
pre-push guard.

The commit guard is the early warning; the pre-push guard stays the gate. So
`protect install` leaves the commit guard out, and says why, when `commit-msg` is a
hook release-kit did not write. To keep such a hook, call
`relkit audit --commit --owner --message "$1"` from it; `protect check` accepts a hook
that does, and names `chmod +x` when it is not executable. Where `core.hooksPath`
redirects Git, the external owner's `commit-msg` should declare
`# git-common-dir-hook-dispatcher: commit-msg v1`. A missing, outdated or unreachable
commit guard is a warning from `protect check` and `audit --owner`, not a refusal.
`git commit --no-verify` skips it, as it skips every commit hook; the push still judges
the commit.

The local pre-push guard is not server-side branch protection. Do not bypass it or
weaken owner policy to make a release pass.

## Diagnostic and automation interfaces

Release-note extraction and validation are separate from `audit` because they require a
requested version; see [notes](notes.md). Every command can opt into the
[structured CLI result](cli-json.md), whose exit/status semantics are part of the
public interface. A configuration or execution error is not evidence of safety.

Each stage of an audit (`policy-rules`, `history`, `provision`, `snapshot`,
`betterleaks`, `lychee`) writes timestamped `start` and `done (X.Xs)` lines to stderr,
with a heartbeat at least every 30 seconds while it runs, so a slow audit can be
attributed to a stage afterwards. The policy stages run beside the engines, so their
times overlap and do not add up to the audit's; its report ends with one line that
names the elapsed time, then each stage in turn, then those that ran at the same time:
`relkit audit: 14.1s elapsed; provision 0.5s, snapshot 3.9s, betterleaks 0.7s, lychee
0.6s; at the same time: policy-rules 7.7s`. Every command also ends with
`relkit <command>: <status> (exit N, X.Xs)`: the last line of stdout, or of stderr
under `--json`, where stdout stays exactly one JSON object. See
[the contract](cli-json.md#summary-line-and-stage-lines).

## Removed in 1.0.0

The Python releases read settings and ran commands that relkit 1.0.0 no longer has.

These `[exposure]` keys of `relkit.toml` are withdrawn. A `relkit.toml` that sets one
refuses the audit with exit `2` and a `configuration_error` that names the key; remove
it:

| Key | What stays |
| --- | --- |
| `check_secrets`, `check_links` | Both engines run in every audit; neither can be switched off. |
| `include_candidates` | Untracked files that are not ignored are judged. |
| `inspect_archives` | Archives are inspected. |
| `allowed_identities` | Nothing replaces the closed list of identities; `owner_identities` still names the owners whose commits are judged for attribution. |
| `forbidden_suffixes` | `private_suffixes` refuses a path by its ending. |

The `relkit exposure` and `relkit overlay` commands, the `--require-overlay` flag and the
overlay manifest `install.conf.yaml` in the private policy root are withdrawn: owner
mode no longer checks mounted links. `--require-overlay` is refused with exit `2`.
