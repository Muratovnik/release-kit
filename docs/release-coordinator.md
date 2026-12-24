# GitHub Actions release adapter

This page describes the optional `publisher = "github-actions"` mode and its
legacy receipts. For the default hosting-independent path and optional GitHub
delivery without Actions, see [local releases](local-releases.md).
The guarantees below apply to the selected Actions mode, not to every release.

Status: release-kit releases itself in this mode from 1.0.0, in a public repository
with build provenance required; [releasing this repository](distribution.md#releasing-this-repository)
describes its workflow. The conformance cases specify the adapter of the native
`relkit`, including the publication of the draft the tag's workflow leaves, against a
stand-in `gh`. The earlier Python implementation's adapter was accepted by one live
publication, release-kit 0.18.0 on 2026-09-07, in a private repository without build
provenance.

## Ownership and prerequisites

`relkit release` is optional. Existing `audit`, `notes`, `protect` and `update`
remain independent. The coordinator owns ordering, Git/ref checks, observation,
verification and its local receipts. **The project's tag-triggered GitHub Actions
workflow creates a draft with the release files; the local `relkit release run`
publishes it after checking the draft against the prepared candidate and the committed
notes.** In this mode release-kit never creates a GitHub release, uploads assets, reruns
CI, commits changes or repairs a tag. A workflow that still publishes the release itself
keeps working: `run` verifies what it published.

The adapter supports github.com, stable SemVer `vX.Y.Z` tags and a main checkout with
its `.git` directory inside the project: release coordination refuses a linked worktree.
It requires complete history, matching
local/remote published tags, ordinary portable source files (no links/submodules), an active
workflow and GitHub CLI 2.98.0 or newer. `gh` is an explicitly provisioned native
integration, not an automatically installed runtime dependency.

Use the existing checkout by default. An additional local clone is an optional
project-specific way to isolate checks from active development, not a release
requirement. Configured commands run in the selected checkout and may modify
ignored build output; choose that checkout and verify its prerequisites before
long checks. A disposable hosted repository is for testing this coordinator's
publication machinery, not a prerequisite for every ordinary project release.

Before adoption, configure the workflow to:

- build the candidate in a tagless `workflow_dispatch` run, as
  [preparing a candidate](#select-a-version-and-prepare-a-candidate) describes, and
  name every job that must pass in `candidate_jobs`;
- in the run of the tag's push, promote exactly the candidate the tag names and create
  a draft holding exactly the configured files, including any checksum manifest, with
  the committed changelog entry as its body, then check it with `relkit release draft`
  and leave it a draft;
- produce GitHub build-provenance attestations for **every configured asset** in that
  tag run, with the tag as source ref, unless the project declares
  `require_provenance = false`;
- expose the configured required job names in the selected workflow run, each
  declared as a job id or literal `name:` in a block-style `jobs:` mapping;
  planning refuses an undeclared `required_jobs` entry before any tag exists and
  matches matrix labels by their prefix before ` (`.

Enable immutable releases for the repository: `run` refuses a published release that is
not immutable. The coordinator does not enable repository settings, change CI or grant
permissions. The operator must review this integration before allowing a push. The
candidate is validated before the tag exists, and `release draft` in the workflow and
`run` locally check the draft before it is published. A missing build-provenance
attestation and the signed release attestation, which GitHub creates on publication,
are still checked only **after publication**; this is not a server-side transaction or
a promise that a bad release can be unpublished.
Network failures, expired CI artifacts, permission changes and delayed signatures
can still require recovery; preparation is not an atomic transaction with GitHub.
The earlier tag-first workflow without `candidate_jobs` is withdrawn: `prepare`, `run`
and `resume` refuse a `github-actions` release that configures no `candidate_jobs`.
Adopt the candidate workflow and policy together.
Reusable signer workflows, alternative signature schemes, automatic
build dispatch and multi-platform local execution are not supported by this version.
Artifacts for every platform are verified; application smoke runs only on the
current explicitly declared host platform.

## Configuration

Add an opt-in section to the adopting project's committed `relkit.toml`:

```toml
[changelog]
profile = "conventional-changelog"
first_version = "1.0.0"

[release]
repository = "example/project"
publisher = "github-actions"
remote = "origin"
workflow = ".github/workflows/release.yml"
required_jobs = ["publish"]
candidate_jobs = ["candidate"]
version_file = "VERSION"
version_pattern = '^([^\s]+)$'
changelog = "CHANGELOG.md"
assets = ["example-{version}.zip", "SHA256SUMS"]
checksum_file = "SHA256SUMS"
checks = [["python", "tools/check.py"]]
smoke = [["python", "tools/smoke.py", "--assets", "{assets}"]]
smoke_platforms = ["linux", "darwin", "win32"]
timeout = 1800
command_timeout = 600
require_guard = false
owner_audit = false
# Optional: set false where the platform cannot persist build provenance, for example
# a user-owned private repository. The published set is then decided by the signed
# release attestation alone. Never inferred; declaring it is the only way to opt out.
require_provenance = true
# Optional: also push this existing branch, which must point to the release SHA.
# branch = "main"
# Optional, when that branch requires status checks: run these jobs on this branch first.
# check_branch = "candidate"
# check_jobs = ["test"]
```

`timeout` defaults to 1800 seconds. A publishing push gets its own budget of
that length, with a minimum of 120 seconds, and so does the wait for the
[checks of a protected branch](local-releases.md#release-through-a-protected-branch). Time spent in the repository's
pre-push hook counts toward the push budget.

For GitHub release files, each upload and download gets at least 600 seconds.
For larger files the deadline allows 120 seconds plus one second per 32 KiB,
rounding up and counting at most 2 GiB per file. The release log records the
file size in bytes and the deadline before each transfer. This budget covers
the whole transfer, including any stalls.

Commands are argv arrays, not implicitly interpreted shell strings. Supported
placeholders are `{python}` (the first `python3`, then `python`, on `PATH`; on Windows
the first `python.exe`), `{source}`, `{assets}`,
`{temp}`, `{version}`, `{tag}` and `{commit}`. Escape literal braces as `{{`/`}}`.
Do not put credentials in configuration or argv. Build language, archive layout,
platform coverage and downloaded-application behavior belong to these project
commands. Checks run in the current clean checkout; smoke runs in a fresh snapshot
of exact Git blobs, without checkout filters, archive export attributes, `.git`,
ignored dependencies or later local edits. Scripts must provision any needed
dependencies locally and use `{temp}` for scratch output. `{assets}` is populated
only for smoke, not for the checks. Executing project scripts is an explicit
trust boundary, not an operating-system sandbox.

`version_pattern` must have exactly one capture and match exactly one requested
version. Asset templates support only `{version}` and `{tag}` and must expand to
distinct portable filenames; an empty list declares a
[release without files](local-releases.md#releases-without-files), which has no
`build` and no `checksum_file`. Otherwise `checksum_file` is optional: GitHub SHA-256 asset
digests are always checked; a declared manifest additionally must contain exactly
one standard `SHA256  filename` or `SHA256 *filename` line for every other asset.

`require_provenance` declares whether this repository's platform can persist build
provenance for its assets. It defaults to `true`, so the strongest verification stays
the default and opting out is always explicit and visible in the plan's operator
block. With `false` the immutable release, its signed release attestation, the exact
asset names, sizes and SHA-256 digests, the checksum manifest and the downloaded
application smoke are all still verified; what is not proven is which workflow run
produced those bytes, because that claim lives only in the provenance certificate.
The capability is a platform policy rather than a fact about the artifacts, and this
tool does not infer it from repository visibility, owner type or plan.

`require_guard = true` verifies the existing owned guard and compatible dispatcher
during planning, before project commands and again afterward to detect drift;
it does not install or refresh either. `owner_audit = true` additionally requires
the existing private owner policy and `require_guard = true`. These options do not
grant permission to alter project hooks or override its instructions.

## Select a version and prepare a candidate

`relkit release next --bump patch` chooses the next patch from the highest published
stable version on this ancestry. Use `minor` or `major` explicitly for those bumps.
Drafts, prereleases and tags without releases do not advance this boundary. An
occupied target is reported without silently skipping to another number. Review
its existing receipt and refs; the tool never deletes or rewrites them. The first
release needs `changelog.first_version`. A published tag outside the current
ancestry, local/remote published-tag drift, or a deleted/replaced release known to
local receipts requires explicit reconciliation. A release deleted before this
checkout ever observed it cannot be distinguished from an unpublished tag.

Each receipt records the folder of the checkout that wrote it. After you rename or move
the project, its receipts still count once nothing is left at the old path, if this
checkout publishes to the same repository. The release commands name the old path on
standard error. While a folder is still there, this checkout is treated as a copy and
its receipts are refused. A `directory` destination inside the project moves with it and
so becomes another destination: its receipts are refused after a rename too.

`release next` proposes stable versions only, and every action refuses `--prerelease`.
A pre-release version such as `1.0.0-rc.1`, named to `plan` and `run`, is not refused,
though no conformance case specifies that path. It is planned like any other version: it
must advance the latest publication on this ancestry, where a published pre-release
counts only for a pre-release of the same `X.Y.Z`. On GitHub the release carries the
pre-release flag: the `github` publisher sets it, and the checks before and after
publication require it, so with `publisher = "github-actions"` the tag's workflow must
create its draft with `gh release create --prerelease`, or `run` refuses the draft. The
Python releases' `rc.N` numbering is withdrawn from 1.0.0.

Curate and commit the requested version and notes before preparation. The heading
compares against the published predecessor. Commit-linked changes from skipped
candidate entries must appear in the new entry; editorial summaries still require
human curation. Old saved plans retain their original predecessor and fingerprint.
When drafting with git-cliff, use `notes VERSION --draft --from-tag TAG`, taking
`TAG` from `previous.tag` in `next` or the plan. This fixes the range at the
publication boundary even when newer abandoned tags are present.

For tagless preparation, configure `candidate_jobs` with every build, platform
smoke and packaging job that must pass. The artifact is always named
`release-candidate`: the `candidate_artifact` key that once renamed it is withdrawn,
and a `relkit.toml` that sets it is refused. Keep `required_jobs` for the tag
publication run. The same committed workflow must accept `workflow_dispatch` with an
explicit `version` input, build that version without consulting a nonexistent tag, and
upload one complete artifact after `relkit release bundle VERSION --assets DIRECTORY`
validates it. `bundle` describes the committed tree of a clean checkout, so write the
build output to an ignored directory.
The artifact includes a manifest binding source SHA, workflow digest, version,
CI run/attempt and every file's size and SHA-256. The CI job itself has not completed
when it writes the manifest; `prepare` independently requires the completed run and
all configured jobs to pass. Ordinary push/PR CI cannot qualify.

Use GitHub's native dispatch on a reviewed remote branch containing the exact commit,
and run the coordinator from the main checkout:

```bash
gh workflow run release.yml --ref BRANCH -f version=v1.0.0
# After that run finishes:
relkit release prepare v1.0.0 --ci-run RUN_ID
relkit release plan v1.0.0
relkit release run v1.0.0 --publish --plan-hash REVIEWED_SHA256
```

Dispatch requires the workflow on the default branch. Publishing the source branch
is a separate owner action; preparation never pushes it or dispatches CI implicitly.
Preparation downloads the complete candidate, runs the existing local checks and
audits plus smoke from pinned source, opens the files for
[secrets and personal traces](local-releases.md#what-the-built-files-are-judged-for), and saves an attempt receipt without making a
tag. Repeat the same version after failure, even with a new source commit. Successful
preparation is reused only by an identical plan; changed source, policy, predecessor
or host requires preparation again. Each attempt remains under the project's
service directory `candidates/TAG/`; `ready.json` selects the latest successful one.

At publication in a separate invocation, the gate's stages run again unless their inputs
are [unchanged](local-releases.md#stages-a-later-invocation-does-not-repeat), and the
candidate is downloaded/revalidated before creating the release annotation. The annotation records
run, attempt and manifest fingerprint. The tag job runs `relkit release promote VERSION --assets
DIRECTORY` to retrieve exactly those bytes into an empty directory, then creates
the draft. `relkit release draft VERSION --assets DIRECTORY` checks the draft
against the promoted files and the committed notes. These helpers never publish. The
workflow should not rebuild and silently substitute other bytes. Branch build/SBOM
provenance keeps its branch identity; a separate tag promotion attestation must not
claim the original build ran under a tag.

`run` waits for the tag's run and holds every leg of each required job to the planned
commit. When the run leaves a draft, `run` checks it against the prepared candidate:
the unpublished draft of the tag, not marked as a pre-release, its body the committed
changelog entry and its files exactly the candidate's by name, size and digest. It
then publishes that release by its id, reads it again and verifies it as any
publication. A draft that fails the check is refused with exit `1` and stays a draft;
the refusal says that nothing was published.

### Workflow example

A minimal workflow for the configuration above. The tagless run builds, smokes and
describes the candidate in one job, `candidate`; the tag's run drafts exactly that
candidate in `publish` and leaves the draft for `release run`. `tools/build.py` and
`tools/smoke.py` stand for the project's own commands, `.cache/` is ignored, and
`.github/relkit` is the wrapper that runs the `relkit` build the repository pins.

```yaml
name: release

on:
  workflow_dispatch:
    inputs:
      version:
        description: Version to prepare (vX.Y.Z)
        required: true
        type: string
  push:
    tags: ["v*"]

permissions: {}

env:
  VERSION: ${{ inputs.version || github.ref_name }}

jobs:
  candidate:
    if: github.event_name == 'workflow_dispatch'
    runs-on: ubuntu-24.04
    permissions:
      contents: read
    steps:
      # The whole history: release bundle refuses a shallow clone.
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          fetch-depth: 0
          persist-credentials: false
      - run: python tools/build.py --output .cache/candidate
      - run: python tools/smoke.py --assets .cache/candidate
      - run: .github/relkit release bundle "$VERSION" --assets .cache/candidate
      - uses: actions/upload-artifact@043fb46d1a93c77aae656e7c1c64a875d1fc6a0a # v7.0.1
        with:
          name: release-candidate
          path: .cache/candidate
          if-no-files-found: error

  publish:
    if: github.event_name == 'push'
    runs-on: ubuntu-24.04
    permissions:
      contents: write
      actions: read
      id-token: write
      attestations: write
      artifact-metadata: write
    env:
      GH_TOKEN: ${{ github.token }}
    steps:
      # The whole history: promotion reads the annotated tag.
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          fetch-depth: 0
          persist-credentials: false
      - run: .github/relkit release promote "$VERSION" --assets .cache/promoted
      - run: .github/relkit notes "$VERSION" --output .cache/notes.md
      - uses: actions/attest@1e69f48acb82d1966a394da916b4c1698aa569d6 # v4.2.2
        with:
          subject-path: .cache/promoted/*
      - run: >-
          gh release create "$VERSION" --verify-tag --draft --title "$VERSION"
          --notes-file .cache/notes.md .cache/promoted/*
      - run: .github/relkit release draft "$VERSION" --assets .cache/promoted
```

No step publishes the draft. When the local `run` is interrupted after its push, the
draft waits, and `resume VERSION --publish` checks and publishes it.

### One invocation

```bash
relkit release plan v1.0.0
relkit release run v1.0.0 --publish --prepare --ci-run RUN_ID --plan-hash REVIEWED_SHA256
```

`prepare` followed by a separate `run` goes through the local gate twice, once in each
process.
`run --prepare --ci-run RUN_ID` does what `prepare` does and then publishes inside the
same process, so the checks, both audits and the candidate smoke run once. The hash to
review is the one `plan` prints before a candidate exists, as for a
[local candidate](local-releases.md#one-invocation); the candidate is bound to that plan
after preparation and its receipt is written as usual. The run receipt records
`preparation.invocation = "same"`, the attempt and the CI run.

Nothing runs between that gate and the tag but the coordinator. A later `resume`, or a
`run` after a separate `prepare`, is a new invocation, which repeats the stages whose
inputs changed or are not known. Before the
tag, the candidate is revalidated from the bytes already on disk: the CI run, its jobs and
attempt are read again, every file is hashed again and compared with the manifest.

The candidate is downloaded once. Any `run` that downloaded the candidate in its own
invocation verifies from those bytes, so this also holds for `run` after a separate
`prepare`; `resume` downloaded nothing and downloads the published files.
After publication, verification takes each published
asset from those bytes when its size and SHA-256 equal the published identity, which
`relkit` has already matched to GitHub's signed release attestation; the signature,
provenance and smoke checks then run on the copies. A candidate file that changed on disk
is not trusted: that asset is downloaded and verified as in `resume`, which always
downloads. Published files that differ from the prepared candidate still fail verification.

This uses native [workflow dispatch](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/manually-run-a-workflow)
and [run artifact downloads](https://cli.github.com/manual/gh_run_download), with
project-owned builds. A separate build service or publisher would add lifecycle
cost and change ownership without solving the exact-source/asset binding by itself.
The manifest supplies that missing binding; the coordinator continues to compose
GitHub's existing run, job, release and attestation APIs.

## Plan, run, inspect, verify and resume

```bash
relkit release plan v1.0.0
relkit release run v1.0.0 --publish --plan-hash REVIEWED_SHA256
relkit release status v1.0.0
# After an interruption:
relkit release resume v1.0.0 --publish
# To verify a recorded publication again, publishing nothing:
relkit release verify v1.0.0
# Only after the owner removed the remote tag of an attempt that will never publish:
relkit release abandon v1.0.0 --reason "CI cancelled; remote tag removed"
# After committing a rewritten changelog entry for a published release:
relkit release notes v1.0.0
relkit release notes v1.0.0 --publish
```

In a repository that pins its build in `.github/relkit.pin`, an installed `relkit`
hands each command to the pinned build, and the wrappers `.github/relkit` (POSIX sh)
and `.github/relkit.ps1` run that build without an installed `relkit`. In a tree still
on the zipapp layout, the actions that write release state refuse and name
`relkit update`, which moves the tree to the pin. `--root` selects the owning project.
`--no-download` prevents downloads of audit engines and of the pinned build, not the
release asset downloads needed for verification.

`plan` performs read-only Git and GitHub queries. The terminal shows the source
SHA, previous tag, steps, asset names, caveats and command with the plan fingerprint.
Use `--json` for the complete plan including previous tag/object, notes, workflow
identity and refspecs.
It does not run project commands, create service files, tag, push or publish.
`--publish` on `plan` still cannot publish. A stale `--plan-hash` stops execution.
Without a supplied hash, `run --publish` authorizes its freshly computed plan.

`plan` also prints an operator block on stderr: the exact asset set,
the post-publication timing of its verification, the checksum-manifest rule, jobs
it could not verify statically, workflow jobs outside `required_jobs`, and the
fact that local checks ran on this host only while CI owns the platform matrix.
JSON callers read the same facts from `data.plan.caveats`, `workflow_jobs` and
`host`. A green local run is never evidence for the other platforms.

`run` requires a clean repository including untracked candidates. It runs each
declared check once, the worktree and history audits, and configured guard checks, less
the checks and audits an earlier invocation passed on the same inputs.
It creates an annotated tag, checks the newly introduced tag metadata and pushes
only the planned exact refs with Git's atomic push. Existing pre-push hooks still
run; their independent trust boundary is not bypassed to eliminate repeated scans.
Tag signing follows the user's existing Git configuration. No force push, automatic
stash, history rewrite, blanket ref push, global Git change or external-hook edit
is performed. History backups are neither created nor needed by this workflow.

The saved receipt binds the plan, repository ID, SHA, tag object, CI run/attempt,
release ID, asset IDs/sizes/digests and separate publication/verification/cleanup
results. A repository-wide exclusive lock prevents concurrent runs; it is never
stolen automatically. A busy lock reports its recorded PID, tag and root together
with whether that PID is still running. After a crash, `relkit release unlock
[VERSION]` removes that exact lock once it has proven the owner is gone, and
otherwise refuses with the unmet condition and the lock's path; see
[removing a stale lock](#removing-a-stale-lock).

`resume` first checks actual remote identity/refs/release, including after a lost
push response. It never adopts an unrelated tag/release or silently substitutes
another successful CI run. A complete draft the tag's run left is checked and
published as by `run`; a draft of a failed run stays unpublished: resolve its CI failure
rather than creating a duplicate. A rerun of the tag's run is not accepted: once the
coordinator has observed one run and attempt, another refuses, so review it and release
a new version. Missing/deleted/rewritten objects require owner investigation, not
automatic repair. Keep the same release-kit version and checkout for an unfinished run:
`resume` refuses a plan another tool version made.

With `publisher = "github-actions"`, `release verify` reads the tag's workflow run again
and repeats the checks `run` makes after publication: the release is published and
immutable with the committed notes, the downloaded files match the receipt and the
candidate, GitHub's signed release statement names them, and each file's build
provenance was signed by the observed attempt of the tag's run. It publishes nothing.
After a failed tag workflow it verifies the artifacts and leaves the release unaccepted,
with exit `1`. With the `github` and `directory` publishers, `verify` checks a
publication from its local receipt, as [local releases](local-releases.md) describe.
Missing or invalid signatures fail verification.

While CI runs, the coordinator polls the selected workflow run with a backoff from
5 to 30 seconds and reconciles the full remote state on entry, when the run
completes and about once a minute in between. Reconciling on every poll would
spend an hour-long wait against GitHub's secondary rate limits.

Planning compares published stable tags between the local checkout and remote.
Unpublished candidate tags do not define a predecessor. A relevant published tag
outside the release ancestry or with different local/remote identity requires
explicit reconciliation.

`abandon` is the sanctioned end of an attempt that will never publish, for example
a tag that CI rejected and that the owner then deleted from the remote. It needs
`--reason`, the repository lock, an absent remote tag and no release or draft; a
published release cannot be abandoned, and no `--publish` is involved. It records
the outcome in the existing receipt without deleting any ref, log or scratch file,
and reports a remaining local tag that the owner must delete explicitly. `resume`
then refuses that attempt; the next `run` for the same version archives the receipt
as `.git/relkit/releases/vX.Y.Z.abandoned-<timestamp>/` and starts a new one. An
older receipt can be abandoned by a newer release-kit.

A later invocation counts a stage of the gate that passed on the same inputs instead of
running it. A commit SHA does not identify ignored dependencies, environment, tool
binaries or hooks, so more than the commit is compared, and the project's `checks` count
only once `[release.reuse]` declares what they read; see
[stages a later invocation does not repeat](local-releases.md#stages-a-later-invocation-does-not-repeat).
After an interruption past the annotated tag the history audit runs again, because the
tag is a new ref. After a verified push,
new local edits are left alone and reported separately; they do not become release
inputs. A repeated resume re-verifies publication without pushing or publishing
again. It can therefore detect later edits to notes, which GitHub still allows on
immutable releases.

### Republish the notes of a published release

The notes of a release are the changelog entry at its tag commit. A rewrite of that
entry committed later reaches the published release only through `notes`:

- `relkit release notes vX.Y.Z` changes nothing. It reads the local receipt, takes
  the entry for the version from the changelog committed at the current `HEAD`, reads
  the published release and shows the release ID, the SHA-256 of the published body
  and of the entry, whether they differ and whether a revision would be recorded.
- `relkit release notes vX.Y.Z --publish` takes the repository lock, replaces the
  published body with that entry, reads the release back and requires the body to
  equal the entry. It then appends a revision to the receipt. When the body already
  equals the entry it edits nothing, and records the revision only if the receipt
  does not yet expect that entry.

Both forms refuse with exit `2`, before any edit, unless all of these hold: the
receipt records `publication = published` for this checkout; the changelog
file has no uncommitted changes; `HEAD` descends from the tag commit; and the entry
passes the checks publication applied at the tag: the `[changelog]` profile in the
`relkit.toml` committed at `HEAD`, and commit links inside the release's own range.
The changelog path, repository and release boundary stay the ones pinned by the
plan. Notes are the only thing that changes: the tag, the assets and the receipt's
plan stay as they are.

`verify` and `resume` then expect the entry at the source commit of the latest
recorded revision, extracted from Git again rather than read from the receipt. If
that entry no longer matches the digest the revision recorded, the receipt and the
repository disagree and verification fails. A notes digest that a recorded
revision explains is not an identity change. A body edited by hand without the
command still fails with "published notes differ from the committed changelog
entry". A receipt without revisions verifies against the entry at the tag, as
before.

The GitHub adapters edit the body with `PATCH /repos/OWNER/REPO/releases/ID`; GitHub
allows that on an immutable release. The directory publisher refuses: its manifest
holds the notes and identifies the publication, which is never rewritten, so a
corrected text belongs to a new version there.

## Evidence and boundaries

Git, not the changelog generator, determines the predecessor and commit membership.
Loose and packed tags have identical semantics. Local/remote tag disagreement fails
closed; no implicit fetch or `pack-refs` repair takes place. The first version must
be explicitly declared, never inferred from an empty generator result. A subsequent
heading must compare the actual previous tag to the current tag in this repository.
Commit links outside editorial sections are checked for existence, matching label,
repository, reachability and exclusion from the previous release. The conventional-changelog
profile additionally requires each top-level change bullet to carry a matching
commit link on its opening source line; continuation-line links render as detached
rows and are rejected. The `strict` profile cannot prove provenance for prose that
supplies none. Standalone `notes` stays Git-free.

CI selection checks workflow ID/path, repository ID, push event, tag name, exact SHA,
creation time and run attempt, then every required job. A same-named branch is
refused. The REST run's branch-name field alone cannot prove a tag; final verification
also uses native `gh attestation verify` with full `refs/tags/...`, source SHA and
signer workflow/SHA. Its verified **certificate extensions**, not the workflow's
editable predicate, must identify the repository ID, push trigger and exact CI
run/attempt URL; that whole paragraph applies only where `require_provenance` is
true. Native `gh release verify` and `verify-asset` validate the immutable release's
signature and asset membership, and they are performed either way. Every downloaded file is size/hash checked
before smoke; metadata and file digests are checked again afterward.

The maintained integration is based on the official
[workflow-run API](https://docs.github.com/en/rest/actions/workflow-runs),
[release-asset API](https://docs.github.com/en/rest/releases/assets),
[attestation verification](https://cli.github.com/manual/gh_attestation_verify),
[release verification](https://cli.github.com/manual/gh_release_verify) and
[immutable-release contract](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases).
The certificate field spelling is defined by
[sigstore-go](https://github.com/sigstore/sigstore-go/blob/v1.3.0/pkg/fulcio/certificate/extensions.go);
the invocation URL is constructed by the
[GitHub certificate identity provider](https://github.com/sigstore/fulcio/blob/main/pkg/identity/github/principal.go).
GitHub CLI 2.98.0 routes its TUF cache through
[the CLI-owned cache directory](https://github.com/cli/cli/blob/v2.98.0/pkg/cmd/attestation/verification/tuf.go).
release-kit sets process-local cache/temp paths, not user-wide GitHub settings.

## Removing a stale lock

`relkit release unlock [VERSION]` is the one sanctioned way to remove
`.git/relkit/release.lock`. It exists because the lock is kept on purpose, never taken
over, and a stopped PID alone is not enough to know it is stale: the owner's project
commands and their descendants may still be writing to the checkout. It removes the lock
only after proving all of the following, and otherwise refuses, naming the unmet
condition and the lock path. It never signals or stops a process.

- The owner record is readable and names this root; `VERSION`, if given, is the tag the
  lock is held for. A lock taken on another host is refused, since this machine cannot
  see that host's processes. A record written before hosts were recorded is judged on the
  rest.
- The recorded PID is not running. A running process with that PID is refused even if it
  is a different one that reused the number, because release-kit cannot tell.
- No receipt for that tag written while the lock existed (`state.json`, the candidate
  attempts) records that owned commands could not be confirmed stopped. That is the case
  the lock is retained for; verify the commands by hand, then remove the lock by hand.
  A receipt that cannot be read is refused the same way.
- No such receipt was left mid-stage by the owner's death, unless the platform ends the
  owner's commands with it. A Windows job object does. A POSIX process group does not,
  and its members are not recorded, so there a lock left mid-stage is removed by hand
  after checking that the commands have stopped.
- The lock is unchanged between the inspection and the removal.

With no lock it reports that and exits `0`; a refusal exits `2`. `--json` reports
`data.unlock` with the lock path, `removed` and, on removal, the owner and the proof.

## Stage lines in the logs

A release spends its minutes in a few long steps whose output goes to the owned log:
the project's checks, the audits, a download of the candidate, a pre-push hook. Each
coordinator stage therefore writes timestamped lines into the log it runs under, in the
same shape as the audit's [stage lines](cli-json.md#summary-line-and-stage-lines):

```text
[2026-10-16T12:34:56+03:00] stage local-checks: start
[2026-10-16T12:35:26+03:00] stage local-checks: running (30s)
[2026-10-16T12:41:02+03:00] stage local-checks: done (366.1s)
```

The outcome is `done` or `failed`, with the stage's duration; a heartbeat appears every
30 seconds while a stage runs, so a silent stage can be told from a hung one. A run's
lines are in `run.log` under its receipt directory; a preparation's are in the
attempt's log beside its receipt. `run --prepare` prepares in the same invocation and
writes the preparation's stage lines to both, so `run.log` has no unexplained gap; it is
opened before the candidate is prepared, so a preparation that fails still leaves its
lines there. The audit's own engine stages appear inside `worktree-audit` and
`history-audit`. A stage counted from an earlier invocation has no such lines; one line
says when it passed and names its log.

| Stage | What it covers |
| --- | --- |
| `preflight` | Reconciling remote refs, release and identity; re-checking plan inputs |
| `local-checks` | The project's `checks` commands |
| `worktree-audit`, `history-audit` | The two publication audits |
| `source-snapshot` | Materializing the committed tree for smoke |
| `build` | The project's `build` commands (local preparation) |
| `candidate-download` | Downloading the CI candidate artifact |
| `candidate-smoke` | Smoke commands before a tag exists |
| `candidate-audit` | Secrets and personal traces in the files to publish, before a tag exists |
| `branch-checks` | Pushing the release commit to `check_branch` and waiting for `check_jobs`, when they are set |
| `annotated-tag` | Creating the tag and checking its metadata |
| `push` | The atomic push, including any pre-push hook. Before it the output names [what GitHub Actions left on earlier pushes](audit.md#earlier-github-actions-runs) |
| `publish` | Draft, upload and publication by the local GitHub or directory adapter |
| `ci` | Waiting for the tag workflow to publish |
| `publication-verification` | Published identity, notes, assets and checksums |
| `asset-download` | Downloading published assets for verification |
| `signatures` | Signature and provenance verification |
| `application-smoke` | Smoke commands against the published files |
| `cleanup` | Removing the run's inventoried scratch files |

These are labels for a reader, not stable identifiers; `state.json` keeps its own,
older stage record.

## Service-file policy and cleanup

All release-kit service files default to locations **inside the owning project**.
An external location requires explicit user agreement on that exact path; an
inherited environment variable or a blanket approval is not enough. This applies
equally to diagnostics, downloads and any separately requested history backup.

Normal checkouts use `.git/relkit/tmp/` for owned scratch space and
`.git/relkit/releases/vX.Y.Z/` for receipts/logs. These locations are automatically
outside the tracked tree. Audit snapshots in linked worktrees use the checkout's
ignored `.cache/release-kit/`, never the other checkout's Git directory; the command
refuses if that local fallback is not ignored. The release coordinator itself does not
support external Git metadata: it refuses a linked worktree, so run it from the main
checkout. `relkit update` also works in a linked worktree.

`relkit update` keeps no backups: the pin and the wrappers are tracked files, so Git
holds their earlier state. The one-time move of a tree from the zipapp layout writes a
record, `relkit-pyz-layout/record.json`, in the Git common directory, with the earlier
hooks a restore needs; see [updates](updates.md). The Python implementation's update
receipt and backups are listed by that move and left in place. Downloads stay in
project-local scratch space. No sibling/parent backup directory is created.

Engine caches default to ignored `.cache/release-kit/`. Reading an already complete,
verified external cache or explicitly provisioned executable remains supported.
Writing an external cache now requires both `RELKIT_CACHE_DIR` and the same exact
absolute path in `RELKIT_APPROVED_EXTERNAL_CACHE`, set only after the user's approval.
Unset the override to use the project default. release-kit does not change these
user-wide variables itself.

Only inventoried, unchanged files are deleted. Unknown/changed files, symlinks,
junctions and hard-linked service paths cannot be swept as generic scratch data.
Success removes disposable downloads and snapshots but keeps the compact receipt
and detailed log required for repeat verification. Errors retain those diagnostics
and any data that cannot safely be removed; the command reports the directory.
The directory handed to project commands as their `{temp}` and the source copy they
work in are declared disposable before they run, so a run that raises nothing discards
both together with whatever those commands left inside, such as `node_modules` or
`target`; a failed run keeps what they left as a diagnostic. Unknown files
anywhere else are still never claimed retroactively. Logs may contain private command output and must be
reviewed before sharing.

A failed preparation (its `tmp/candidate-*` workspace) removes what it inventoried and
found unchanged: the downloaded candidate, the source snapshot, the tool's own `gh` and
Git scratch and the empty scratch directory. It keeps the rest, which is output a project
command left in `{temp}` or in the source copy, or a file that changed, and names those files
(`kept in DIR: project-temp/evidence.txt`); the attempt's receipt records them as
`retained`. It never follows a link, and after an unconfirmed termination it removes
nothing. A workspace an earlier release-kit version left behind is not claimed
retroactively.

Later runs preserve retained workspaces regardless of age. A timestamp cannot
establish ownership or whether recovery data is still needed. Inspect the reported
directory and reconcile its owned processes before explicitly removing reviewed
residue. `relkit audit` and `relkit audit --history` name what is older than a day, with
the count and the oldest date, as the warning `leftover_workspaces`. Receipts and logs are retained separately from `tmp/`.

Exit codes: `0` published and verified (cleanup can separately report retained
files); `1` a recorded run failed a check; `2` invalid request/preconditions;
`3` waiting/transport timeout or a draft requiring continuation. The ordinary
output gives stage, result, reason, diagnostics and the resume command. No live
publication test is authorized by running the isolated test suite.

`release status vX.Y.Z` reads the saved receipt without changing files or checking
GitHub. Its exit `0` means the read succeeded, not that the published release is
currently valid. The saved notes must still be the entry of the changelog at the
released commit, but a layout rule the profile gained since does not refuse them.
`release abandon` exits `0` once the outcome is recorded and `2`
when it is refused. `release notes` exits `0` for a plan or a completed republish,
`2` when it is refused or the read-back differs, and `3` when a hosting call timed
out; run it again to reconcile. All commands accept the opt-in [structured CLI contract](cli-json.md);
recorded publication, verification and cleanup remain separate fields.
Status can also inspect a receipt whose process cleanup is unconfirmed. The
retained release lock continues to block execution until the operator confirms
that the owned commands and descendants have stopped and removes that exact lock by
hand, because `release unlock` refuses a lock whose receipt records unconfirmed
cleanup; reading the receipt does not authorize another run.
