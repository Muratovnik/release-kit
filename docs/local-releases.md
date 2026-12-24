# Releases without a hosting dependency

Preparation uses Git, the project's build/check/smoke commands and ordinary files.
It needs no hosting account, API token, hosted runner or paid provenance service.
The default delivery is a local directory. A hosting adapter is a separate choice.
GitHub delivery and the GitHub Actions adapter remain supported; a GitLab
publishing adapter is not implemented. The prepared files and directory manifest
can be consumed by another delivery tool without changing the build.

## Portable configuration

```toml
[changelog]
profile = "strict"
first_version = "1.0.0"

[release]
publisher = "directory"
directory = ".cache/releases"
version_file = "VERSION"
version_pattern = '^([^\s]+)$'
assets = ["application.zip", "SHA256SUMS"]
checksum_file = "SHA256SUMS"
checks = [["python", "tools/check.py"]]
build = [["python", "tools/build.py", "--output", "{assets}"]]
smoke = [["python", "tools/smoke.py", "--assets", "{assets}"]]
smoke_platforms = ["linux", "darwin", "win32"]
```

These are project-owned commands, not programs supplied by release-kit. Declare
only platforms where that project's smoke can run. Build receives a nonexistent
output directory and must create the exact configured asset set there. It runs
from a snapshot of the committed source; it cannot rely on an implicit Git tag,
ignored dependencies or uncommitted files in that snapshot. Provision dependencies
explicitly in project commands when required. Checks execute in the source checkout.

The destination must be inside the project and ignored by Git. The default is
`.cache/releases`; add `.cache/` to `.gitignore` before preparation. Neither a
remote nor `gh` is needed for directory delivery. Omit `repository` and `branch`.
An absent publisher selects directory delivery, unless a `workflow` is configured,
which selects `github-actions`.

## Releases without files

A library that is consumed from its Git tag, such as a skill collection or a
configuration set, has nothing to package. Declare an empty asset set:

```toml
[release]
publisher = "github"
repository = "example/skills"
version_file = "VERSION"
version_pattern = '^([^\s]+)$'
assets = []
checks = [["python", "tools/check.py", "--all"]]
smoke = [["python", "tools/check.py"]]
smoke_platforms = ["linux", "darwin", "win32"]
```

`build` and `checksum_file` must then be absent: there is no file set to produce
or to list. Everything else is unchanged. The release is the annotated tag, the
committed changelog entry and the source tree at that tag. Smoke runs from the
exact Git-free snapshot of that tree, so it proves the tree works without a
checkout, ignored files or a build step; `{assets}` names an empty directory.
The candidate receipt records an empty file set, directory delivery writes the
manifest and an empty `assets/`, and GitHub delivery creates and publishes the
release without an upload. Verification refuses a file that appears later in
either destination.

For GitHub delivery the immutable-release check binds only the tag object, since
the signed attestation lists no assets. That path is covered by the isolated
fixtures; no live publication of a release without files has been recorded here.

## Commands

```bash
relkit release next --bump patch
relkit release rehearse 1.0.0
relkit release prepare 1.0.0
relkit release plan 1.0.0
relkit release run 1.0.0 --publish --plan-hash REVIEWED
relkit release status 1.0.0
relkit release verify 1.0.0
relkit release notes 1.0.0 --publish
```

`release notes` republishes the notes of a release published to GitHub from a
changelog entry rewritten and committed later; the directory publisher refuses it.
See [republish the notes of a published release](release-coordinator.md#republish-the-notes-of-a-published-release).

`release rehearse` runs only the build and smoke of a preparation, so a failing
build or smoke shows up before you pay for the checks and audits. Start from a clean
checkout with its own `.git` directory. By default the command reads `HEAD`.
To test an earlier release, run `relkit release rehearse 1.0.0 --commit v1.0.0`.
Use a revision you trust. Its `relkit.toml` supplies the commands to run, and its
version file must match the requested version. The checkout stays on its current
commit. You need no remote, publication branch, unused tag or changelog entry.

Rehearsal builds from the selected commit's Git-free snapshot with the same
placeholders, environment and `command_timeout` as preparation. It checks the files
against `assets` and the checksum file, runs the smoke and verifies that the
checkout is still clean at its original `HEAD`. It skips `checks` and audits,
takes no release lock and writes no receipt or tag.

On success, cleanup removes the temporary directory given to commands, the source
copy they ran in with anything they left there, the log and the unchanged assets. It
reports any unexpected or changed files left elsewhere in the workspace under
`.git/relkit/tmp/`. On failure it keeps `rehearsal.log` and the commands' temporary
files. Retry with `release rehearse` after resolving the problem.
A passing rehearsal creates no candidate. Prepare still runs the whole gate.
With `publisher = "github-actions"` the release workflow builds the candidate, and
rehearse refuses.

Prepare runs checks, publication audits, build, smoke and the
[audit of the built files](#what-the-built-files-are-judged-for) before creating a release
tag. Its receipt binds source SHA, settings, version and all file sizes/digests.
Each failed preparation retains its attempt and can retry the same version.
A failed check is reported with the command as written in `relkit.toml`, its exit code
and the few lines of its output that name the failure, then the path of the full log;
there is no need to search the log first.
Review the resulting plan before run. Run rechecks current local gates and the
prepared bytes, creates the annotated local tag and publishes those exact bytes.
It does not rebuild at publication time. Use `resume VERSION --publish` after an
interruption; it reconciles the saved destination before advancing.

`run` executes the configured commands in the checkout it is started from, so decide
that checkout before the first check. Release coordination needs a main checkout with
its own `.git` directory: it refuses a linked worktree. Project checks can overwrite
generated files a running development server is using: use a project-supported output
isolation or a checkout you own for the release, and do not stop someone else's
server. If the checkout differs from your working one, account for its exact commit,
dependencies and hooks first. A timeout or lost connection during publication is an unknown remote
outcome, not proof that nothing was pushed: read `release status` first, then `resume`.

Release versions are SemVer versions such as `1.2.0`; the optional `v` prefix
is tag syntax and the recorded version has no prefix. `release next` proposes stable
versions only and refuses `--prerelease`. A pre-release version such as `1.0.0-rc.1`,
named explicitly, is released like any other, and the `github` publisher marks it as a
pre-release on GitHub; no conformance case specifies that path. See
[select a version](release-coordinator.md#select-a-version-and-prepare-a-candidate).

When drafting notes, pass the `previous.tag` from `release next` or the plan
explicitly as `notes --draft --from-tag TAG`; the newest Git tag may be an
abandoned attempt. For example, after `0.9.0`,
`relkit notes 1.0.0 --draft --from-tag v0.9.0` drafts the complete range. Review,
update and commit the changelog before planning again.

### What the built files are judged for

The publication audits judge the source and its history. A build can add what no source
file holds, such as a generated file with a token or a path of your machine compiled into
a program. The stage `candidate-audit` therefore opens the prepared files before the tag
exists, for every publisher, and refuses the release when it finds:

| Found | By |
|---|---|
| a private value, workflow name or pattern of the owner policy, in content or a file name | the owner policy, when one applies |
| a path in the home directory of the user who runs `relkit` | the account name; `runner`, other shared accounts and `[exposure] allowed_users` do not count |
| a secret | Betterleaks with the project's own policy; in programs, only what it reports with high confidence |

It reads files, ZIP, tar and gzip archives, archives nested in them, and the printable
text in programs. A file identical to a committed one is passed over, because the source
audits judged it under the project's exclusions. An archive that is damaged, nested more
than four deep or too large to unpack refuses the release.

It does not open xz, bzip2, zstd, 7z, RAR and Cabinet files or Inno Setup and NSIS
installers. The output names each such file. Check what goes into an installer in the
project's own `build` or `smoke`.

The refusal names the file as `ASSET/MEMBER`. Fix the build rather than the archive, for
example with a compiler option that removes source paths. A false secret is allowed in the
Betterleaks policy, as in the source.

### One invocation

```bash
relkit release plan 1.0.0
relkit release run 1.0.0 --publish --prepare --plan-hash REVIEWED
```

`run --prepare` prepares the candidate and publishes it in one process, so the
checks, both audits, the build and the smoke run once. Nothing runs between the gate
and the tag there, so the result needs no second look. The hash to review is the one
`plan` prints before a candidate exists; the candidate is bound to the plan after
preparation, and its receipt is written as usual. The run receipt records `preparation.invocation = "same"`. A `resume`
after an interruption is a new invocation: before the tag it runs each stage of the gate
whose inputs changed or are not known, as
[below](#stages-a-later-invocation-does-not-repeat).
The Actions adapter's candidate comes from CI, so there the flag needs the run that
built it: `run VERSION --publish --prepare --ci-run ID`. See
[one invocation](release-coordinator.md#one-invocation) for what is downloaded once.

### Stages a later invocation does not repeat

`prepare` followed by a separate `run`, a `resume` after a lost connection and a second
`prepare` each go through the gate. A stage that passed earlier counts there, and does
not run, when everything it read is unchanged. The commit alone does not say so: ignored
dependencies, tools, the environment and the owner policy can differ at the same commit.

| Stage | Counts while these are unchanged |
|---|---|
| each | the commit, the version, `relkit` itself, the machine and its OS build, the owner policy, the Git configuration |
| `local-checks` | also the interpreter `{python}` stands for and what `[release.reuse]` declares |
| `worktree-audit` | also the engines and the `RELKIT_*`, `BETTERLEAKS_*`, `GITLEAKS_*`, `LYCHEE_*` and `GIT_CONFIG*` variables |
| `history-audit` | the same as `worktree-audit`, and every ref |
| `candidate-audit` | the same as `worktree-audit`, every prepared file and the account names |

The audits need no configuration. `relkit` cannot know what your checks read, so they run
every time until the project declares it, in full:

```toml
[release.reuse]
# Commands that print the version of each tool the checks run.
tools = [["{python}", "--version"], ["node", "--version"]]
# "installed-by-checks" when the checks install their dependencies from committed lock
# files. Otherwise, commands that print a digest of the installed ones.
dependencies = "installed-by-checks"
# Environment variables the checks read; [] when there are none.
environment = ["NODE_ENV"]
```

The declaration is a promise: a stage whose undeclared input changed still counts. If the
checks read something else, such as a service or a database of advisories, add a command
that prints its state to `tools`. The commands run before the checks would, in the same
directory with the same placeholders. When one fails or prints nothing, the checks run.

The clean checkout and the managed guard are examined every time. A stage also runs when
its record cannot be read, when it failed last time, or when its inputs changed while it
ran. The output names what changed, or when the counted pass was and where its log is.
The records are `.git/relkit/stages/STAGE.json`; they hold digests, not the values of variables or the
text of the policy. Deleting one makes its stage run again.

To run every stage in every invocation, set `enabled = false` in `[release.reuse]`.

Directory delivery writes `VERSION/assets/` and `VERSION/relkit-release.json`
below the destination, staging the complete set before a directory rename.
The portable manifest contains version, source SHA, tag object, notes and digests;
it contains no workstation path or credentials. Published directories are never
overwritten. Their files remain ordinary filesystem files: verification detects
changes, but this is not server-enforced immutability or a signed attestation.
Retain these manifests and Git tags together when moving the release history.
Next derives its version from published manifests, not an uncompleted tag.
Publication receipts from a different destination do not redefine this history.

Every attempt at a version keeps a receipt and a log, `ATTEMPT.json` and `ATTEMPT.log`,
in `.git/relkit/candidates/TAG/`; its prepared files are in `ATTEMPT/` beside them until
the publication is verified. Then `run`, `resume` or `verify`, whichever verified it,
removes the files of all attempts at that version and keeps the receipts and logs. A
publication that is not verified yet, or fails verification, keeps its files for a retry.

- `status`, `verify` and `next` work without the files. `run` refuses such a version and
  `resume` only verifies its publication again; both say that the files were removed.
- `release verify TAG` also removes the files that an earlier release-kit kept for a
  version it published. `release prune` does it for every version at once.
- Files that release-kit cannot account for stay: an attempt without a readable receipt
  or whose preparation is not recorded as ended, a link, or a file beside the prepared
  ones. The output names them, the JSON report has the warning
  `candidate_files_retained`, and the release still passes.

To see what the prepared files of all versions take, and which of them can go:

```text
relkit release prune
```

It lists each version with prepared files, their size and its status, contacts no host
and removes nothing. Add `--remove` to remove the files of every `removable` version, or
name one: `relkit release prune 1.0.0 --remove`. Before each removal it compares the
publication again as `verify` does, with a new download of every published file, but does
not run the smoke. The receipts and logs stay.

| Status | Its files |
|---|---|
| `removable` | published and verified; `--remove` compares the publication and removes them |
| `removed` | removed by this command |
| `unpublished` | stay: no run of it is recorded, or the run did not finish or was abandoned |
| `unverified` | stay: its publication was never found identical to files prepared here |
| `damaged` | stay: its receipt cannot be read, or the folder is not one release-kit made |
| `retained` | stay: release-kit cannot account for them, as above |
| `failed` | stay: the publication could not be compared or differs; the exit code is `1` |

One version's failure does not stop the others. Prepared files that stay for any other
reason do not change the exit code `0`.

Inspect a reported partial export stage before removing it; release-kit never overwrites
unknown output to recover.

## Optional GitHub delivery

Use `publisher = "github"` and `repository = "example/project"` instead of
directory delivery. Keep the same build/check/smoke commands. An optional `branch`
can be pushed along with the tag. This adapter uses native `gh` release commands
and the Releases API, not Actions, Actions artifact storage or hosted minutes.
Use release-kit 0.21.1 or newer for GitHub delivery: unpublished drafts must be
resolved through the authenticated releases list, because the tag endpoint only
returns published releases.
It requires GitHub CLI >= 2.98.0, repository write access and admin read access
for the immutable-release preflight. Enable release immutability before planning.
Visibility and billing settings are never changed by release-kit.

The adapter creates its own marked draft, uploads only missing matching members,
compares the complete draft against the prepared files, then publishes it. It
never clobbers an uploaded file. Saved intents and draft identity let resume
reconcile lost create/upload/publish responses. Foreign drafts, changed notes,
unexpected assets and identity drift cause refusal. Published downloads, GitHub's
signed immutable-release statement and application smoke are checked afterwards.
GitHub may produce its signature after publishing; if verification is not ready,
repeat verify without republishing.

Disable any existing tag-triggered publisher before selecting this adapter; two
independent publishers must not race on the same tag. Hosted checks can stay
manual and optional. CI is reported as `not-required`, never falsely as passed.
There is no automatic downgrade from required CI or provenance after a failure.

`publisher = "github-actions"` selects the [Actions adapter](release-coordinator.md):
CI builds the candidate and drafts the release, the local `run` publishes the draft,
and the adapter's declared jobs and signature obligations apply. Actions quotas and
account policy may block that optional mode. Configuring a self-hosted runner is another operator-owned option, not a
prerequisite introduced by release-kit.

### Release through a protected branch

A GitHub branch with required status checks takes a commit only after those checks passed
on that same commit. A release pushes its commit to `branch` together with the tag, so
without this step GitHub rejects the push. Name a branch for the checks to run on first and
the jobs that must pass there:

```toml
[release]
branch = "main"
check_branch = "candidate"
check_jobs = ["check (ubuntu-latest)", "check (windows-latest)"]
```

- The workflow with these jobs must run on a push to `check_branch`. GitHub's rule does not
  count the jobs of a manually dispatched run.
- Name the jobs as GitHub shows them, the same ones the branch rule requires. A matrix job
  has a name for each leg. The name without the parentheses stands for every leg that
  started, so a leg missing from the workflow goes unnoticed.
- The branch belongs to these checks. A run replaces whatever commit is there and removes the
  branch after publication, unless it holds another commit by then.

After the local gate and before the tag, `run` pushes the release commit to `check_branch`,
prints which jobs it is waiting for and checks them until they pass. A commit whose newest
checks already passed is not pushed there again. Then `run` makes the tag and pushes that
same commit and the tag, as it does without these settings.

| What happens | Result |
|---|---|
| A job failed | Exit `1`. Fix the commit: `release abandon VERSION --reason TEXT`, a new commit, a new run. If the commit is not at fault, rerun the job on GitHub, then `resume` |
| A job was cancelled, timed out or was skipped | Exit `1`, as it did not judge the commit. Rerun it, then `resume` |
| No run started a job within five minutes of the push | Exit `1`, with the names of the jobs that did run |
| The jobs still run after `timeout` seconds | Exit `3`. `resume` waits for the same run |
| `branch` took another commit meanwhile | Exit `1`. Fetch it and prepare a new release commit |

None of these leaves a tag or changes `branch`. `resume` asks GitHub about the commit first
and does not push it to `check_branch` again while it is there. release-kit does not create
or change the branch rule.

### Costs and native commands

The native capabilities and cost boundary are documented by
[GitHub Actions billing](https://docs.github.com/en/billing/concepts/product-billing/github-actions),
[gh release create](https://cli.github.com/manual/gh_release_create) and
[gh release upload](https://cli.github.com/manual/gh_release_upload).
