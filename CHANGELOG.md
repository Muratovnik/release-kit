# Changelog

## [Unreleased]

## [1.2.0](https://github.com/Muratovnik/release-kit/compare/v1.1.2...v1.2.0) (2026-12-25)

### Features

- **audit:** name the line and column of a home-directory finding ([e182068](https://github.com/Muratovnik/release-kit/commit/e18206854adf0534c65fb05880f90df8f650ea9f))
- **audit:** name the temporary directories earlier runs left ([c03fcd9](https://github.com/Muratovnik/release-kit/commit/c03fcd93ff883c2e7017725f6bde25b4416b955f))
- **audit:** name a ref that will fail the history audit before the history is read ([a360fbf](https://github.com/Muratovnik/release-kit/commit/a360fbf6c61adc27529f84dc439a15a568f0bb5b))
- **release:** accept the receipts of a project whose folder was renamed or moved ([642441f](https://github.com/Muratovnik/release-kit/commit/642441f5241325fb7cc4a6cc76d894231a480db2))
- **audit:** stop reading the history once an engine could not finish ([4960d43](https://github.com/Muratovnik/release-kit/commit/4960d4337501aa6f2a05ad94e6b5cdcbccc59b42))
- **release:** remove a version's prepared files once its publication is verified ([b44506e](https://github.com/Muratovnik/release-kit/commit/b44506e6074967584b056c48bba2a678fd85531d))
- **release:** show the prepared files of every version and remove the published ones ([4e133e3](https://github.com/Muratovnik/release-kit/commit/4e133e3ee997952c7b235f5f2be201098e542ce1))
- **wrappers:** download no pinned relkit with --no-download and take it from another cache ([991e3bf](https://github.com/Muratovnik/release-kit/commit/991e3bf4d374a330b2d73a9c12a83bf7a12ad275))
- **release:** count a gate stage that passed on the same inputs instead of running it again ([c180ff0](https://github.com/Muratovnik/release-kit/commit/c180ff0d35f76fe8a7c6c49b01862721a084b182))
- **release:** refuse a candidate whose built files carry a secret or a personal trace ([f46ff43](https://github.com/Muratovnik/release-kit/commit/f46ff43a040ea16d9cd40c2a7a33f3985c06b589))
- **audit:** name at a push the GitHub Actions runs earlier pushes left red ([19bbd38](https://github.com/Muratovnik/release-kit/commit/19bbd387b20a836bf4ed1f8e8e4a6605697a2ac7))
- **release:** pass the checks of a protected branch before the tag ([2a12917](https://github.com/Muratovnik/release-kit/commit/2a12917e8fb36e49eecef10c33c474f2170db3dc))

### Bug Fixes

- **audit:** accept a directory rule for a required path that does not exist yet ([8496a74](https://github.com/Muratovnik/release-kit/commit/8496a74bbf3ae83333d61f4f2dd9d4a7de9ea0cc))
- **release:** read a receipt whose saved notes a later markup rule rejects ([9177f1e](https://github.com/Muratovnik/release-kit/commit/9177f1e3ce5d682b53f0b89fa8550a9344c22385))
- **release:** name the receipt and both checkouts when a recorded root differs ([14cf844](https://github.com/Muratovnik/release-kit/commit/14cf844eef73fac82362f6c80fc3b90be4d8fd43))
- **wrapper:** print relkit's diagnostics in PowerShell as plain lines ([c534c51](https://github.com/Muratovnik/release-kit/commit/c534c51cadc0ad45a64d29baa56f9b47915c6f28))
- **xtask:** run the gates beside a shared engine cache nobody approved for writing ([10b410d](https://github.com/Muratovnik/release-kit/commit/10b410d2b0fbd9dca0c8280a4593b000869a5d37))
- **release:** remove what project commands left in the source copy after a success ([813b01e](https://github.com/Muratovnik/release-kit/commit/813b01e4a14e1091411e8f92ce985cd369dbe26c))
- **audit:** remove the snapshot of an audit that failed or was interrupted while writing it ([30fd99f](https://github.com/Muratovnik/release-kit/commit/30fd99ff1ab7ac9178f8cbe45fff9b77ee2e8534))
- **audit:** refuse a directory in which Git lists nothing to publish ([091daea](https://github.com/Muratovnik/release-kit/commit/091daea64022c59c04077f298b10abba8f8afae9))
- **audit:** run Betterleaks where the user's cache refuses writes ([70fb9d7](https://github.com/Muratovnik/release-kit/commit/70fb9d7853e874b9578bc2d67ee66e577810b44b))
- **audit:** judge a commit message and identity past any control character ([bfa0eee](https://github.com/Muratovnik/release-kit/commit/bfa0eee7f1fcc3b247ec77c1cdcde86800b5aacf))
- **engines:** keep Betterleaks' compiled engine in a cache each run publishes whole ([f434edb](https://github.com/Muratovnik/release-kit/commit/f434edb5f89848f3756119dc8141a1c950e045a7))
- **audit:** refuse a link to a heading its Markdown file does not have ([dca23ba](https://github.com/Muratovnik/release-kit/commit/dca23bacaf1f260f135fdc08a88b44e2822f9d13))

### Performance Improvements

- **release:** look up the commits an entry links in one process ([5b1c311](https://github.com/Muratovnik/release-kit/commit/5b1c311a981e59e36ca3cc76a96e298d5ad0d5d5))
- let child processes share the console on Windows ([bb776b5](https://github.com/Muratovnik/release-kit/commit/bb776b5ad70993506af2bd171f1e4a363618067b))
- **audit:** judge a push with fewer git processes and only its own files ([969e0ce](https://github.com/Muratovnik/release-kit/commit/969e0cee043e8d40a75a21c1fcf4d3b2f6351510))
- **audit:** read each blob once to find what a history search can refuse ([2522900](https://github.com/Muratovnik/release-kit/commit/2522900d0273e2abf985d3145f182ddc0379acc5))

## [1.1.2](https://github.com/Muratovnik/release-kit/compare/v1.1.1...v1.1.2) (2026-12-23)

### Bug Fixes

- **release:** retry temporary GitHub gateway errors while waiting for CI ([e23967b](https://github.com/Muratovnik/release-kit/commit/e23967bf2d40db782037ceabfb08c57258418897))

## [1.1.1](https://github.com/Muratovnik/release-kit/compare/v1.1.0...v1.1.1) (2026-12-16)

### Bug Fixes

- **wrapper:** run relkit in PowerShell's current directory ([befecc7](https://github.com/Muratovnik/release-kit/commit/befecc72c5ace2768336a27fb1c239b05aa908c2))
- **wrapper:** let PowerShell redirect relkit output and diagnostics ([f81c01a](https://github.com/Muratovnik/release-kit/commit/f81c01ad5111a9f3d15506af7f9c33d7e744032f))

## [1.1.0](https://github.com/Muratovnik/release-kit/compare/v1.0.0...v1.1.0) (2026-12-16)

### Features

- **update:** pin a repository that has neither the pin nor the zipapp with --init ([347a549](https://github.com/Muratovnik/release-kit/commit/347a549166a6a59ef4a4e33e07d4fd14ae5b3f5e))
- **release:** add release rehearse to run only the build and smoke ([d634e9c](https://github.com/Muratovnik/release-kit/commit/d634e9cec8b3d5f56ebe0650d716d709ad35e8e0))
- **release:** rehearse a selected commit without publication prerequisites ([718d378](https://github.com/Muratovnik/release-kit/commit/718d378b097e4b7a427668c8b46a07de880aa56d))

### Bug Fixes

- **update:** say when the commit guard is left out and warn as protect install does ([ec8c02b](https://github.com/Muratovnik/release-kit/commit/ec8c02b2332f5552babbac525e3f301bb840bd97))
- **update:** name moving the zipapp guard's hook aside as a way out of its refusal ([ccc5473](https://github.com/Muratovnik/release-kit/commit/ccc5473b0313ca616e49cc6618a459a1b376f095))
- **update:** word the refusals without a release address for a tree that has no pin ([b92670a](https://github.com/Muratovnik/release-kit/commit/b92670a4a86d63d1491206a394a4dd7cdefcb17c))
- **wrappers:** publish the PowerShell wrapper's cache entry by a hard link outside Windows ([5927b3c](https://github.com/Muratovnik/release-kit/commit/5927b3c79b8b0910d3e462013d2bd37b6b0abbf6))
- **release:** give large assets more time to transfer ([656d651](https://github.com/Muratovnik/release-kit/commit/656d6511e77d35013e534ad71d4eff2f577b7938))
- **release:** give pre-push hooks the release timeout ([5a00af3](https://github.com/Muratovnik/release-kit/commit/5a00af37e4b31ffea2300610c2eb0cc55e3d3967))
- **release:** explain how to retry from a shallow checkout ([1d994c1](https://github.com/Muratovnik/release-kit/commit/1d994c19c6df877e2a87b5b1c3d973ce06e229c2))
- **audit:** report unreadable ZIP members and keep scanning ([4073881](https://github.com/Muratovnik/release-kit/commit/40738816e3f19a2e8ab4c9989f55a90cac910acc))
- **guard:** find Git for Windows tools when warming the cache ([3f94ea0](https://github.com/Muratovnik/release-kit/commit/3f94ea01f10efb3ec24a8a934eb14bbfa9bbfe33))
- **release:** keep rehearsal paths short for older Windows installers ([0d562bf](https://github.com/Muratovnik/release-kit/commit/0d562bf2826ddffe3f4607d6743c3aee2cd53ca7))

### Performance Improvements

- **audit:** search unique historical blobs before scanning commit trees ([fb2b3d2](https://github.com/Muratovnik/release-kit/commit/fb2b3d22ed76d37ea6cd5ee5f5def0c2cb680457))

## [1.0.0](https://github.com/Muratovnik/release-kit/compare/v0.37.1...v1.0.0) (2026-11-30)

### Highlights

relkit is now one native executable: it needs Git on PATH and no Python. 1.0.0 is the
first release that publishes it: an archive for Linux on x64 and arm64, macOS on Intel
and Apple silicon and Windows on x64, which Windows on arm64 runs under emulation;
`sha256.sum` with the archives' digests; and the installers `relkit-installer.sh` and
`relkit-installer.ps1`, which put `relkit` on PATH. See
[Install](https://github.com/Muratovnik/release-kit/blob/v1.0.0/README.md#install).

A repository now pins the relkit its hooks and CI run in `.github/relkit.pin` instead of
committing `relkit.pyz`. The wrappers `.github/relkit` (sh) and `.github/relkit.ps1`
(PowerShell) fetch the pinned build into a per-user cache, check its size and SHA-256
digest against the pin and run it. Inside the repository the installed `relkit` hands
every command but `update` to that build, so the terminal gets the verdict the hooks
and CI get. `relkit update` moves the pin to another release. A repository with neither
the pin nor the zipapp is pinned by copying the pin and both wrappers, as
[Pinning a new repository](https://github.com/Muratovnik/release-kit/blob/v1.0.0/docs/updates.md#pinning-a-new-repository)
describes.

### BREAKING CHANGES

Releases from 1.0.0 on publish no `relkit.pyz` and no wheel: the 0.37 releases are the
last of the Python implementation. 1.0.0 distributes no Python modules, so code that
imports one from the zipapp, such as `releasekit.config`, stops working with the move;
the supported surface is the `relkit` command and its JSON result.

Each repository that commits `.github/relkit.pyz` moves to the pin once, with relkit
1.0.0 installed on the machine by its installer. Before the move:

- Remove a relkit installed from the wheel, with `uv tool uninstall release-kit` or
  `pipx uninstall release-kit`: until then, whichever `relkit` comes first on PATH
  answers.
- Remove the `relkit.toml` settings 1.0.0 refuses, listed below, and commit the change;
  where a guard is installed, re-pin it with
  `python .github/relkit.pyz update --refresh-guard`. The move audits the tree with
  1.0.0 and fails while one is set.
- Finish or abandon any release the zipapp started: 1.0.0 does not resume it.

Then, from the root of each repository's working tree, run the installed relkit; the
tree's own `python .github/relkit.pyz update` cannot make this move:

```text
relkit update --release v1.0.0 --dry-run
relkit update --release v1.0.0 --plan-hash HASH
```

`HASH` is the plan hash the dry run printed. The move stages the pin, the wrappers and
their `.gitattributes` lines, removes `.github/relkit.pyz` with `git rm` and replaces an
installed guard with one whose hooks start no Python. Review the staged change and
commit it, then make CI steps that ran `python .github/relkit.pyz` run `.github/relkit`,
or `.github/relkit.ps1` in PowerShell, with the same arguments.
[Moving from the Python release](https://github.com/Muratovnik/release-kit/blob/v1.0.0/docs/updates.md#moving-from-the-python-release)
lists what the move refuses and how to undo it.

1.0.0 refuses these with exit `2`:

- the `relkit exposure` and `relkit overlay` commands; `relkit audit` applies the rules
  `exposure` applied, with both engines;
- `relkit audit --require-overlay`. The Dotbot manifest `install.conf.yaml` in the
  private policy root is no longer read: owner mode does not check the mounted links,
  and the paths they link are no longer private paths;
- `--accept-ci-attempt` of `relkit release`: a rerun of the tag's CI run is refused, so
  release a new version instead;
- `--prerelease` of `relkit release next`, which proposes stable versions only;
- the `--rollback`, `--prune-backups`, `--repository`, `--artifact` and `--sha256`
  flags of `relkit update`; the refusal names what replaced each, as
  [Removed update flags](https://github.com/Muratovnik/release-kit/blob/v1.0.0/docs/updates.md#removed-update-flags)
  does;
- the `[exposure]` keys `check_secrets`, `check_links`, `include_candidates`,
  `inspect_archives`, `allowed_identities` and `forbidden_suffixes`;
  [Removed in 1.0.0](https://github.com/Muratovnik/release-kit/blob/v1.0.0/docs/audit.md#removed-in-100)
  says what stays of each;
- `[changelog.section_aliases]`, the `command` form of `[changelog.generator]`, and
  `profile = "legacy"` or `"vue-like"`: set `conventional-changelog` or `strict`;
- `candidate_artifact` in `[release]`: the CI candidate's artifact is always named
  `release-candidate`;
- a `github-actions` release without `candidate_jobs`: `prepare`, `run` and `resume`
  refuse the tag-first workflow, so adopt the candidate workflow.

These behave differently without a refusal:

- Without a `profile` in `[changelog]`, an entry is read by the `strict` rules, which
  refuse an empty or duplicated entry, instead of the permissive `legacy` rules that
  were the default.
- `{python}` in a `[release]` command is the first `python3`, then `python`, on PATH
  (`python` on Windows), no longer the interpreter that ran the zipapp; a command that
  uses it is refused when there is none.
- In a repository still on the zipapp, the installed relkit runs itself instead of
  handing the command to `.github/relkit.pyz`; `python .github/relkit.pyz` still runs
  the zipapp.

### Bug Fixes

- **processes:** stop release and audit refusing as "owned nested command remains active" with recent Git ([f5068c8](https://github.com/Muratovnik/release-kit/commit/f5068c8088fb54e2411191bfb3a8773d1b5b1ccf))
- **release:** verify a github-actions release instead of refusing it as not carried ([599d3d8](https://github.com/Muratovnik/release-kit/commit/599d3d89774e59e11391289fd39d475097b88bec))
- **cli:** stop listing the withdrawn --prerelease in release help ([4f0f47a](https://github.com/Muratovnik/release-kit/commit/4f0f47a74cc9b7e43f0ef6f93d3dad01f0993a1b))
- **audit:** run Lychee's static build on Linux x64, so the audit no longer refuses on systems older than glibc 2.39, such as Ubuntu 22.04 and Debian 12; the glibc build an earlier release cached is replaced instead of refused ([c3766ee](https://github.com/Muratovnik/release-kit/commit/c3766eecc30e2beb890f8bf7c21832f1028da1f1), [727b4c9](https://github.com/Muratovnik/release-kit/commit/727b4c969c77637b3648095212cfac366ea738b9))
- **audit:** retry a failed engine download up to three times, so one bad transfer no longer fails the audit; each failed attempt is reported with the bytes received and the host it ended at ([4bcf364](https://github.com/Muratovnik/release-kit/commit/4bcf364927b670e9f60df9691ec903192983cb3f))

## [0.37.1](https://github.com/Muratovnik/release-kit/compare/v0.37.0...v0.37.1) (2026-11-30)

### Highlights

Fixes only, in the Python implementation that `relkit.pyz` and the wheel ship. The
credentials in a remote's URL no longer reach a refused release, a failed check's
message or the release log, and the history search no longer puts owner-policy values
on the Git command line, where any process on the machine can read them. Path globs in
`relkit.toml` give the same verdict on every platform.

### Bug Fixes

- **audit:** match path globs case-sensitively on every platform ([9bd5461](https://github.com/Muratovnik/release-kit/commit/9bd546144457305ed0267ca26e5b38f7254a0142))
- **owner:** refuse an owner policy file that is not UTF-8 ([e1abcfc](https://github.com/Muratovnik/release-kit/commit/e1abcfc6c4ee5df69a04d657dbfc531d9cfb5831))
- **exposure:** read text that a byte order mark or a few invalid bytes made empty ([0620efe](https://github.com/Muratovnik/release-kit/commit/0620efefdb73049a333e88d88d252e127b808767))
- **owner:** refuse an owner policy file that is not a regular file ([6a6acd5](https://github.com/Muratovnik/release-kit/commit/6a6acd5da59810dc37d7a6600755ba2c921f7c05))
- **audit:** judge a commit message with the cleanup Git will apply ([721f245](https://github.com/Muratovnik/release-kit/commit/721f245896a03d29f6459783592c72b0b173fc2e))
- **notes:** read the git-cliff override as RELKIT_GIT_CLIFF ([6bf81a9](https://github.com/Muratovnik/release-kit/commit/6bf81a9ba3a3ff387727fef2a31d087ecf688f08))
- **notes:** draft offline with the project's own git-cliff template too ([833bb92](https://github.com/Muratovnik/release-kit/commit/833bb92f53abd43d73835df2a971dd8b9d981f6f))
- **release:** mask the user information of a refused remote URL ([23ef9e9](https://github.com/Muratovnik/release-kit/commit/23ef9e952fd013c28ec0204c33c0c68875128dab))
- **release:** read a release's receipts whatever the spelling of --root ([67658e7](https://github.com/Muratovnik/release-kit/commit/67658e7cbf79329ca346221e667f7e0f1192bd5b))
- **audit:** keep private values off the Git command line in the history search ([f6bdd16](https://github.com/Muratovnik/release-kit/commit/f6bdd16730795cc7c11d61118d6855ae5d9ae9d7))
- **release:** keep the credentials of URLs out of the release log ([6001173](https://github.com/Muratovnik/release-kit/commit/60011731271c9c2398ea24241dabd5a2ddb6bde2))
- **release:** keep the credentials of URLs out of a failed check's refusal ([b85c786](https://github.com/Muratovnik/release-kit/commit/b85c786d5a65f3ce870012adf053623254fe19f9))
- **release:** keep the credentials of URLs an audit engine prints out of the release log ([5b12404](https://github.com/Muratovnik/release-kit/commit/5b1240420c17116c41848520794e57ae3b2f3b89))

## [0.37.0](https://github.com/Muratovnik/release-kit/compare/v0.36.0...v0.37.0) (2026-11-26)

### Highlights

A project can now tighten its private owner policy without rewriting history it has
already published. `audit --history`, `release prepare` and the pre-push guard list an
owner-policy finding in content the remote already holds (a blob, a path or a commit
its remote-tracking refs reach) with its path, kind and count, instead of refusing it.
New content that repeats the same value is still refused, as are public rules, secrets,
ref names, annotated tags and the tree a release ships. A tag alone does not count as
published, and a remote that is a path on this machine counts nothing.

### Features

- **audit:** name the elapsed and per-engine times, and audit a disposable clone with --sandbox ([2434321](https://github.com/Muratovnik/release-kit/commit/2434321660516f181acb6db5f55efc9bd4c80c22))
- **audit:** list owner-policy findings in history the remote already holds instead of refusing them ([2b7992a](https://github.com/Muratovnik/release-kit/commit/2b7992ae49cc5566ac17df43a6cc624baf611173))

### Bug Fixes

- **audit:** stop refusing a push for owner-policy findings in blobs its destination already holds ([8ddd83b](https://github.com/Muratovnik/release-kit/commit/8ddd83be798f34932195831e4c8fe234a4a240c9))
- **audit:** stop asking to rewrite pushed commits when only the push guard is missing ([cff153b](https://github.com/Muratovnik/release-kit/commit/cff153bd17c2a3158198d890adffe1c8eb2848fc))

## [0.36.0](https://github.com/Muratovnik/release-kit/compare/v0.35.0...v0.36.0) (2026-11-22)

### Highlights

relkit now composes the changelog entry instead of only printing a draft.
`relkit notes VERSION --draft --write` inserts the validated draft into the changelog
before its newest entry, for you to review and commit; it refuses when that version
already has an entry. A project whose changes reach the main branch through merges can
set `units = "first-parent"` in `[changelog]`: the draft then has one line per merge,
taken from the merge subject the way a pull request title stands for its commits, and
one per commit made directly on the main branch. The draft names the releasable
commits a merge hides because its own subject is not a release note, and breaking
commits behind a merge not marked breaking. The default stays one line per commit.

### Features

- **notes:** draft one line per merge with `units = "first-parent"` and name the changes a merge hides ([c3cccfc](https://github.com/Muratovnik/release-kit/commit/c3cccfc8ee71ea8aa04fa83db0c598d606d46b7c))
- **notes:** insert a drafted entry into the changelog with `notes --draft --write` ([15c5622](https://github.com/Muratovnik/release-kit/commit/15c5622d21850898160ebbc4e8ced324e6236ea8))

## [0.35.0](https://github.com/Muratovnik/release-kit/compare/v0.34.0...v0.35.0) (2026-11-22)

### Highlights

The notes of a published release can now follow a changelog rewritten after the
release. `relkit release notes VERSION` compares the entry in the committed changelog
with the published notes and changes nothing. With `--publish` it replaces the
published notes with that entry, reads them back and records the change in the
release receipt, so `relkit release verify` keeps passing for that release. Only
GitHub publications can be changed this way: the directory publisher refuses, because
its manifest identifies the release.

### Features

- **release:** republish the notes of a published release from the committed changelog ([49e07c9](https://github.com/Muratovnik/release-kit/commit/49e07c9697a87e7ae2e986844842b9064a7fcf50))

## [0.34.0](https://github.com/Muratovnik/release-kit/compare/v0.33.0...v0.34.0) (2026-11-22)

### Highlights

A private value can now be stopped before the commit that holds it is made.
`relkit protect install` adds a `commit-msg` guard that runs `relkit audit --commit`:
it judges only what the commit adds (added lines, new path names, changed binary
files and the message) against the private owner policy. A commit through the guard
took 0.7 to 0.8 s in the repositories it was measured in, where running the full
owner audit from a hook took 8.6 to 14 s. The guard runs a copy of the projection
taken at install time, so every branch and worktree is judged by the same code.
After updating, run `relkit protect install` once to add it. A `commit-msg` hook
release-kit did not write is left alone and can call
`relkit audit --commit --owner --message "$1"` itself; where `core.hooksPath` points
elsewhere, that `commit-msg` should declare
`# git-common-dir-hook-dispatcher: commit-msg v1`, or `relkit protect check` warns.

A private root named by `RELKIT_PRIVATE_ROOT` or the local `releasekit.privateRoot`
setting now applies to every `audit` scope, to `exposure` and to the release
coordinator without `--owner`. On an owner checkout an ordinary
`relkit audit --history` therefore reports owner findings it did not report before.
A checkout with no configured root, such as a public clone or CI, behaves as before,
and the sibling `../<name>-private` convention still needs `--owner`.

### Features

- **protect:** check every commit against the owner policy before it is made ([0986da9](https://github.com/Muratovnik/release-kit/commit/0986da9cbe0ab41032a39e59cb8f3c2675389fe0))

### Bug Fixes

- **update:** refuse cleanly when the confirmation prompt meets end of input ([2001b45](https://github.com/Muratovnik/release-kit/commit/2001b4586f5f8d3dda235d390f1011cb67680a94))
- **protect:** show what a dry run would write and the plan hash to apply ([3f8b790](https://github.com/Muratovnik/release-kit/commit/3f8b7902470458c5092dda649b3d4e5cb11972cd))

## [0.33.0](https://github.com/Muratovnik/release-kit/compare/v0.32.0...v0.33.0) (2026-10-16)

### Highlights

An audit of a repository of about a thousand tracked files went from about 18 s to
about 4 s, its `--staged` form from about 45 s to about 4 s, and a history audit
roughly fourfold faster: the time went to copying, hashing and spawning per file,
not to the rules, and every finding is unchanged.

The owner pre-push guard now judges the commits a push publishes, read from the
hook's standard input, instead of the whole history and a clean worktree. A dirty
checkout or another branch's finding no longer blocks pushing a clean commit; the
release coordinator and `relkit audit --history` still judge the whole history. A
guard installed by an earlier version keeps working and `relkit protect check`
reports it as outdated. Update the pinned projection first (`relkit update`), then
adopt the new guard with the new projection's `relkit protect install`: the updater of
an older projection re-pins its own template. `relkit protect install` refuses to
install the new guard over an older projection.

Every command ends with `relkit <command>: <status> (exit N, X.Xs)`, stages carry
timestamps and durations, `--json` keeps standard output to exactly one object, and
a failed project command is named with its exit code and first error lines. An
Actions-adapter release can run its local checks once with
`relkit release run --publish --prepare --ci-run ID`, and `relkit release unlock`
removes a lock whose owner is proven gone. A new project needs only `relkit.toml`.

### BREAKING CHANGES

- remove the MCP plugin; agents use the relkit CLI ([c875b11](https://github.com/Muratovnik/release-kit/commit/c875b11e648666a8e01b1d727154c5960d808868))

  the MCP server (`relkit-mcp`, the `release-kit[mcp]` extra),
the `release-kit` plugin and `release-kit-plugin.zip` are no longer provided.
Remove the plugin and any MCP client registration of it, delete a pinned
plugin asset from release automation, and call the CLI directly:
`python .github/relkit.pyz <command>` (or `relkit <command>`) with `--json`
where a structured result is needed, for example `relkit update --dry-run
--json` instead of `relkit_sync`.


### Features

- **audit:** timestamp each audit stage on stderr ([a52a0e9](https://github.com/Muratovnik/release-kit/commit/a52a0e9ddb8549a57fac278686d636114428992e))
- **cli:** end every command with one summary line ([3da615a](https://github.com/Muratovnik/release-kit/commit/3da615a6ad9cbf5c12847657920cac2f6362974d))
- **release:** name the failed project command and its output in the refusal ([2695273](https://github.com/Muratovnik/release-kit/commit/2695273a58897bafe46377d03a4a4e7f69d7f4ad))
- **audit:** inspect only the commits a push publishes ([dea43cb](https://github.com/Muratovnik/release-kit/commit/dea43cb9fbf2668ff9cdc5fa017391fceeebe225))
- **protect:** check only the pushed commits in the pre-push guard ([4bc50f5](https://github.com/Muratovnik/release-kit/commit/4bc50f53d8671cb8007c55fa50159f997ee78eb2))
- **update:** update in one command and re-pin a reviewed policy edit ([28e5a43](https://github.com/Muratovnik/release-kit/commit/28e5a4321e1a36ff09f58615d80d505a62663e7a))
- start a project with one relkit.toml ([d726c66](https://github.com/Muratovnik/release-kit/commit/d726c66387eed02d21dce7072816e55e0d63ab00))
- **release:** log a timestamped start, heartbeat and duration for every coordinator stage ([747fe03](https://github.com/Muratovnik/release-kit/commit/747fe038433b5f98f6fbb3a7f844f5712b92b5f8))
- **release:** let the Actions adapter prepare and publish a CI candidate in one invocation ([2614941](https://github.com/Muratovnik/release-kit/commit/261494142943ee41341b309447ed724b176a22ba))
- **release:** add `release unlock` to remove a stale release lock once its owner is proven gone ([2cb6149](https://github.com/Muratovnik/release-kit/commit/2cb6149e92e74121c8cd5acd01caab8738e231c8))

### Bug Fixes

- **cli:** keep child-process output off stdout under --json ([b748fa6](https://github.com/Muratovnik/release-kit/commit/b748fa6650e7e980bca1b2337241ea6ea82511d0))
- **cli:** name the exact cause and one fitting fix in refusals ([29cb1a1](https://github.com/Muratovnik/release-kit/commit/29cb1a1601be86bde31bc953c14c7f6ca22d4afe))
- **release:** name the untracked files and the .gitignore fix when preparation refuses a dirty tree ([fa626c3](https://github.com/Muratovnik/release-kit/commit/fa626c31c0189eb1f25d3ebdbf7a8fad8248c265))
- **release:** leave no candidate workspace behind a failed preparation except files it does not own ([b77b330](https://github.com/Muratovnik/release-kit/commit/b77b33055f10628d02ce11720b6317a47415ce83))
- **release:** record in the receipt when a held candidate workspace keeps files after a run ([c2e92cf](https://github.com/Muratovnik/release-kit/commit/c2e92cf6c34bda056f1f765d1f9b44122041af5f))

### Performance Improvements

- **storage:** recognise files a run wrote without reading them back ([f6ff995](https://github.com/Muratovnik/release-kit/commit/f6ff995f57304ec1ebbd89b7f35bbe38db98533e))
- **audit:** read staged files in batches instead of one Git process each ([59e2b08](https://github.com/Muratovnik/release-kit/commit/59e2b085d29491692cb4dbe2f31fe9444dd894c9))
- **audit:** decode file text without a per-character Python pass ([d378e31](https://github.com/Muratovnik/release-kit/commit/d378e316e2cd3273ba21c50019f85d77a3a326a0))
- **rules:** prepare each text once and check format characters per distinct character ([c3d550f](https://github.com/Muratovnik/release-kit/commit/c3d550fcb1a4436bdf985babb41e9321773a72ce))
- **audit:** stop repeating per-blob work in the history scan ([859266a](https://github.com/Muratovnik/release-kit/commit/859266acc3d1b69db0f7b36fee84dc5202e9ee70))
- **engines:** build one publication snapshot per run and share it between engines ([05ce648](https://github.com/Muratovnik/release-kit/commit/05ce648343e59c383c92d5d4bf8dd044d8563799))
- **audit:** run the policy checks while the engines run ([2bb24da](https://github.com/Muratovnik/release-kit/commit/2bb24dab36ab0e1756dc29281a1a6680598925e1))
- **audit:** skip content rules that cannot match a file's text ([d486dce](https://github.com/Muratovnik/release-kit/commit/d486dce15a76f426266f96e8c4d69cd5c911e90a))
- **audit:** judge historical blobs while Git answers the other history stages ([00614b5](https://github.com/Muratovnik/release-kit/commit/00614b55675a1c00cb300fd63b078822bd846389))

## [0.32.0](https://github.com/Muratovnik/release-kit/compare/v0.31.0...v0.32.0) (2026-10-10)

### Features

- **release:** support SemVer previews and localized changelog sections ([85f1b1f](https://github.com/Muratovnik/release-kit/commit/85f1b1fe6885bd8d1f624ceb6b53ee54922ad3cc))
- release unified CLI and MCP 0.32.0 ([bdee16c](https://github.com/Muratovnik/release-kit/commit/bdee16cd107f3e937f83077618cbac71ec6e3250))

### Bug Fixes

- **audit:** preserve publication boundaries and owned scanner state ([e36d253](https://github.com/Muratovnik/release-kit/commit/e36d253fefc657ec322d2d5674886d10aa1a9268))
- **audit:** preserve literal filenames across Git inventories and link scans ([69e57f2](https://github.com/Muratovnik/release-kit/commit/69e57f2ac68e1334663cf6f81a29595d46af1e55))
- **runtime:** retain process ownership and verify exact release inputs ([29da007](https://github.com/Muratovnik/release-kit/commit/29da007269636209ebda48b115839940990eab81))
- **mcp:** avoid false cleanup failures after process termination ([f72ecf1](https://github.com/Muratovnik/release-kit/commit/f72ecf115aa4e0a96c9d1a76d828d80366f89dc3))
- **notes:** preserve actionable generator failure diagnostics ([4fe6f80](https://github.com/Muratovnik/release-kit/commit/4fe6f804f3cc11473557fee47af87e88955a295b))
- **runtime:** handle transient group denial and preserve test verdicts ([a2027d5](https://github.com/Muratovnik/release-kit/commit/a2027d5dd2cdb6668c5c840aeefc6f648844ea72))
- **plugin:** count Windows runtime paths in UTF-16 units ([549d8bc](https://github.com/Muratovnik/release-kit/commit/549d8bc9c835db2974c5e8652bbfb38c753bb827))
- **plugin:** validate the Windows installer cache path budget ([fd192e3](https://github.com/Muratovnik/release-kit/commit/fd192e38ed2b0837f8f39d4f6b7946792846e65f))
- **audit:** validate history objects and message encoding ([341fac3](https://github.com/Muratovnik/release-kit/commit/341fac371d42b417223e4bea1c76cc1e29e5b400))

## [0.31.0](https://github.com/Muratovnik/release-kit/compare/v0.30.0...v0.31.0) (2026-09-26)

### Highlights

Every hint release-kit prints says `relkit ...`, yet a repository that pins its
zipapp had no such command: only `python .github/relkit.pyz ...` worked, and a
machine install would have judged the repository with a different version than its
hooks and CI. The installed `relkit` now hands the invocation to the repository's
pinned `.github/relkit.pyz` whenever there is one, from the repository root as the
hooks run it, so both forms give one verdict. The pinned zipapp is repository code
and runs unreviewed; set `RELKIT_DELEGATE=0` before running `relkit` in a checkout
you do not trust.

### Features

- **cli:** run the repository's pinned projection from the installed command ([207abad](https://github.com/Muratovnik/release-kit/commit/207abadfc9dda44f1fc6f3fa596764adf4bfe854))

### Bug Fixes

- **cli:** run a delegated invocation from the repository root ([bd77a8e](https://github.com/Muratovnik/release-kit/commit/bd77a8ea2a6d3d7a42e96bbf61ac6dfc135c7b6a))

## [0.30.0](https://github.com/Muratovnik/release-kit/compare/v0.29.0...v0.30.0) (2026-09-23)

### Highlights

A private repository whose owner runs no hosted jobs showed a failed run on every
push: the host created the run and then refused to start its jobs. That failure is
the configured state, yet every reader took it for a defect. `hosted_ci =
"public-only"` declares the state, and the audit then requires each workflow job to
carry `if: ${{ github.event.repository && !github.event.repository.private }}`, so the
run is skipped instead of refused and starts again once the repository is public.
The repository object is part of the guard because a scheduled event carries none and
the host compares loosely, which makes the bare private check true there.

### Features

- **exposure:** let a private repository declare that it runs no hosted jobs ([1ee8a9b](https://github.com/Muratovnik/release-kit/commit/1ee8a9bd1eab2357be01a52d2c0c2bcf2d370428))

## [0.29.0](https://github.com/Muratovnik/release-kit/compare/v0.28.0...v0.29.0) (2026-09-23)

### Highlights

A closed `allowed_identities` list failed every pull request check. The check runs on
a test merge the host commits under its own identity, and an outside contributor's
commits carry theirs. `forbid_ai_attribution` also judged every commit message, so a
contributor who credited an agent in their own pull request failed the gate too.
`owner_identities` declares the owners instead. The commit-level attribution rule then
judges only the owners' commits, including an agent set as author or committer on one,
and leaves everyone else's attribution to them; the files they add are still checked.
To accept pull requests, replace `allowed_identities` with `owner_identities`. The
closed list keeps its meaning for a history nobody else writes.

### Features

- **exposure:** judge commit attribution only in the owners' own commits ([c4121ac](https://github.com/Muratovnik/release-kit/commit/c4121aca8474bdf0644a2f78645e1c8d6b4b47c4))

## [0.28.0](https://github.com/Muratovnik/release-kit/compare/v0.27.1...v0.28.0) (2026-09-19)

### Highlights

A local release took about twelve minutes, and five of them were a second pass:
`run` repeated the source checks and both audits that `prepare` had just run. The
repetition is deliberate, because a check result is never reused across
invocations; a commit does not identify the dependencies, tools, hooks or owner
policy a later process runs under. `run --prepare` keeps that rule without the
second pass: it prepares the candidate inside the invocation that publishes it, so
nothing runs between the gate and the tag. Review the hash `plan` prints before a
candidate exists, then run once. A `resume` is a new invocation and runs the gate
again; the Actions adapter refuses the flag, since its candidate comes from CI.

### Features

- **release:** prepare and publish in one invocation with run --prepare ([01545a9](https://github.com/Muratovnik/release-kit/commit/01545a9b0fd1af270e0dcef306f423718d4a5a3a))

## [0.27.1](https://github.com/Muratovnik/release-kit/compare/v0.27.0...v0.27.1) (2026-09-19)

### Highlights

A project that adopted the local coordinator with `require_guard = true` could not
push: the guard pinned the release workflow whenever `[release]` existed, and a
local publisher has none, so the empty name resolved to the repository root and
every guard command refused with "guarded publication input is unavailable". The
workflow is now pinned only when one is configured, which is what the documentation
already said. A project on 0.21.1 through 0.27.0 with a local publisher and the
guard should update its projection and re-pin with `relkit protect install`.

### Bug Fixes

- **protect:** pin no workflow for a local publisher instead of the repository root ([8794f45](https://github.com/Muratovnik/release-kit/commit/8794f45b9eaef53721f7308ba87e89c830fa9ec3))

## [0.27.0](https://github.com/Muratovnik/release-kit/compare/v0.26.1...v0.27.0) (2026-09-19)

### Highlights

A library consumed straight from its Git tag, such as a skill collection, has
nothing to package, yet the coordinator demanded an asset set and a build to
produce it, so such projects released by hand and without a receipt. `assets = []`
now declares a release without files: `build` and `checksum_file` must be absent,
checks and smoke still run, smoke from the Git-free snapshot of the tagged tree,
and both delivery adapters publish the tag and notes with an empty file set. The
GitHub path is covered by the isolated fixtures; no live publication of such a
release has been recorded yet.

### Features

- **release:** publish a release without files when assets is empty ([6ca3977](https://github.com/Muratovnik/release-kit/commit/6ca39773b2a5cd0b1ab9871780f7c8e2f4322bec))

## [0.26.1](https://github.com/Muratovnik/release-kit/compare/v0.26.0...v0.26.1) (2026-09-15)

### Highlights

0.25.0 renamed the `vue-like` changelog profile and refused the old name, which closed
this tool's own upgrade path: the installed CLI could not read the new name, so a project
could not fix its configuration first, and the candidate could not read the old one, so
`update` failed its post-update audit and rolled itself back. Any project still naming the
former profile was held between two releases. The name is accepted again and mapped to
`conventional-changelog`, which is what it always meant; `audit` reports it and names the
current one.

The documentation is now also published in Russian and Simplified Chinese, covering
install, first check, audit policy and updates. English remains canonical.

### Bug Fixes

- **changelog:** accept the former profile name instead of stranding its users ([0aa7684](https://github.com/Muratovnik/release-kit/commit/0aa768424a2f5e4ce292fa94bac290db9d658b26))

## [0.26.0](https://github.com/Muratovnik/release-kit/compare/v0.25.0...v0.26.0) (2026-09-14)

### Highlights

A release used to print four lines in ten minutes, so a slow check and a hung one
looked the same. Stages are now numbered against the sequence the run performs, and a
long step reports how long it has been running. The indicator writes only to a
terminal and only to the process's original stderr, so captured logs and CI output
keep the shape they had.

Two publications of this project were lost to a draft that its own run could not find
again: creation reported nothing addressable, so the run searched a list that had not
caught up. Creation now returns the release and it is addressed by that id.

### Features

- **release:** say which stage is running and for how long ([c22d53c](https://github.com/Muratovnik/release-kit/commit/c22d53c9e4a629d52940010959b87f2a4b616c61))

### Bug Fixes

- **check:** remove a successful check run whose child tools filled its tmp ([c916b38](https://github.com/Muratovnik/release-kit/commit/c916b38563c303adb83159b4bea238e302d46240))
- **release:** address the created draft by the id creation returned ([07e9fd7](https://github.com/Muratovnik/release-kit/commit/07e9fd79b7e88d7f89429430e4b430b173725448))

## [0.25.0](https://github.com/Muratovnik/release-kit/compare/v0.24.0...v0.25.0) (2026-09-14)

### Highlights

A project can now declare how its changelog entries are drafted, and `relkit notes
<version> --draft` produces one from history. `engine = "git-cliff"` is provisioned and
verified the way the scanners are; `command = [...]` runs an exact argv the project
supplies, which is how the Node tools are reached. A draft is checked against the
configured profile and written nowhere: publication still reads the entry a person
reviewed and committed.

### BREAKING CHANGES

The `vue-like` changelog profile is now `conventional-changelog`. It named a project
that publishes the layout rather than the layout itself, which is what
`conventional-changelog -p angular` emits. The old value is refused and the error names
the new one; there is no alias.

### Features

- **changelog:** draft entries with a declared generator ([6cefa01](https://github.com/Muratovnik/release-kit/commit/6cefa011698fa79cf13b7cf865bced245d77bbf4))

## [0.24.0](https://github.com/Muratovnik/release-kit/compare/v0.23.2...v0.24.0) (2026-09-14)

### Features

- **build:** publish an installable wheel beside the zipapp ([95964ec](https://github.com/Muratovnik/release-kit/commit/95964ec9ead2d8e7e74707c343e4f72b6070e19b))

### Bug Fixes

- **storage:** stop keeping every run's temporary workspace forever ([a838876](https://github.com/Muratovnik/release-kit/commit/a83887615945ce4c5005b07802ef19549de6394e))
- **storage:** clear the read-only bit Git leaves on objects before removing them ([b8d2306](https://github.com/Muratovnik/release-kit/commit/b8d2306115715bc1cb9d754d6f3c7597d3a371ba))
## [0.23.2](https://github.com/Muratovnik/release-kit/compare/v0.23.1...v0.23.2) (2026-09-14)

### Bug Fixes

- **storage:** retry a receipt rename Windows briefly refuses ([5ae486d](https://github.com/Muratovnik/release-kit/commit/5ae486dbf0c0dcebfcdfbe1af651a207ecd4701a))
- **tools:** resolve the plugin lock online and guard resolved versions ([e207222](https://github.com/Muratovnik/release-kit/commit/e207222162a5df9b47262ef273513c40b3674799))

## [0.23.1](https://github.com/Muratovnik/release-kit/compare/v0.23.0...v0.23.1) (2026-09-14)

### Performance Improvements

- **exposure:** normalize each scanned text once per file ([c31c99a](https://github.com/Muratovnik/release-kit/commit/c31c99aed390d7e5cd0107f3f0646af037366fcf))
- **engines:** pin executable digests and provision both engines at once ([a3d7370](https://github.com/Muratovnik/release-kit/commit/a3d7370d4595a9ed76d48321c37ed0a9aeb139e2))

## [0.23.0](https://github.com/Muratovnik/release-kit/compare/v0.21.1...v0.23.0) (2026-09-14)

### Features

- **checks:** qualify exact distributions and ship focused user guides ([090dec6](https://github.com/Muratovnik/release-kit/commit/090dec6de57df194981e65deaebf9708db1d6fb2))
- **owner:** select the policy root from repository-local Git configuration ([3f76258](https://github.com/Muratovnik/release-kit/commit/3f762589351d284dba10cdc970c4aa6d7a0d85b6))

### Bug Fixes

- **mcp:** bind projects using local release publishers ([cde382b](https://github.com/Muratovnik/release-kit/commit/cde382b4b133ade24d4536dfc88db88bc92d8311))
- **overlay:** parse complete Dotbot manifests with optional YAML support ([1f064c6](https://github.com/Muratovnik/release-kit/commit/1f064c6191bed11fbf0566277ed8be92df9f07d4))
- **release:** retain recovery state until owned command cleanup is confirmed ([43660e7](https://github.com/Muratovnik/release-kit/commit/43660e73f03808287dabe43d5332b5c62791eded))
- **checks:** allow bounded full source suites to finish ([a7f436d](https://github.com/Muratovnik/release-kit/commit/a7f436d589c17b3d8bd3b0aaf9f1d3de1f12876b))
- **plugin:** serialize cold startup and support long Windows paths ([7602699](https://github.com/Muratovnik/release-kit/commit/760269966529105fa6c9080c9aabc25480f67070))
- **plugin:** load compiled dependencies from deeply installed runtimes ([fb862d5](https://github.com/Muratovnik/release-kit/commit/fb862d545e9795636de76bebabe3661226bf2298))

## [0.21.1](https://github.com/Muratovnik/release-kit/compare/v0.18.0...v0.21.1) (2026-09-12)

### Features

- **release:** verify published artifacts and align plugin versions ([db67e08](https://github.com/Muratovnik/release-kit/commit/db67e08b6883d141d4775f5f1074d27689f5e6b9))
- **release:** prepare tagless candidates against published versions ([e871ae3](https://github.com/Muratovnik/release-kit/commit/e871ae3793446910a0a1972bbcceb96a5b512aae))
- **release:** prepare locally and make hosting an optional adapter ([ad1d345](https://github.com/Muratovnik/release-kit/commit/ad1d345fa7f3009c29ad3786dec2f2b1b0128ee2))

### Bug Fixes

- **release:** accept a required CI job that GitHub reports as a matrix ([77a3124](https://github.com/Muratovnik/release-kit/commit/77a31249c050539391b003206da3c625bd86acc0))
- **build:** make the projection a function of the commit, not of the host ([c0b5ab0](https://github.com/Muratovnik/release-kit/commit/c0b5ab0f45242d26b3e37fd7c2523553531c59e6))
- **sync:** migrate guards with the installed verifier ([8d42c07](https://github.com/Muratovnik/release-kit/commit/8d42c0786c1cae5e3b9d4c59ff5232dec4e749a2))
- **plugin:** include portable release guides in the distributed package ([2591a14](https://github.com/Muratovnik/release-kit/commit/2591a14c3136c127e2cc6dd4d634e3ccf46d6a58))
- **release:** resolve unpublished GitHub drafts through the releases list ([5846bd9](https://github.com/Muratovnik/release-kit/commit/5846bd93fb160cde2f28d8e64cb7cc0a8ff0a409))

## [0.18.0](https://github.com/Muratovnik/release-kit/compare/v0.16.0...v0.18.0) (2026-09-07)

### Features

- **update:** prune unrestorable backups and stop leaving scratch behind ([1232610](https://github.com/Muratovnik/release-kit/commit/123261086ac8dc31fd20ae7b81591d6609f40c87))
- **release:** let the adopter declare whether provenance can be verified ([6a485c9](https://github.com/Muratovnik/release-kit/commit/6a485c908201b600892c2c16b6162b54a2730d95))

### Bug Fixes

- **update:** adopt an older guard template instead of reporting one ([dcf8519](https://github.com/Muratovnik/release-kit/commit/dcf85190e957455a6dafa45814e328016aa0a2c6))
- **release:** read a receipt written before provenance was declarable ([78d79d4](https://github.com/Muratovnik/release-kit/commit/78d79d46a5fc9b35adcdfe2d3d6081b1db932f02))

## [0.16.0](https://github.com/Muratovnik/release-kit/compare/v0.6.0...v0.16.0) (2026-09-07)

### Features

- **release:** add resumable publication in 0.7.0 ([53cf1b4](https://github.com/Muratovnik/release-kit/commit/53cf1b4436c59694e4438c7e6f6a2ac533df241c))
- **cli:** add structured results in 0.8.0 ([ca1fb9d](https://github.com/Muratovnik/release-kit/commit/ca1fb9dba300fe203d7a75902e7ca7b97970e549))
- **mcp:** expose full release workflows in 0.9.0 ([2dd686d](https://github.com/Muratovnik/release-kit/commit/2dd686d8a1f3c156675dec926db69ec05802503b))
- **plugin:** bundle skill and multi-project MCP in 0.10.0 ([9c79e9c](https://github.com/Muratovnik/release-kit/commit/9c79e9c2f8363ebb349805ec3938f61c9f8bc665))
- **plugin:** synchronize bundled CLI updates in 0.11.0 ([13ae5bf](https://github.com/Muratovnik/release-kit/commit/13ae5bfe7857926b5c50ea61fe1574ebd3dfdee9))
- **plugin:** honor scoped update authorization in 0.12.0 ([29e291e](https://github.com/Muratovnik/release-kit/commit/29e291e739aff932843793dade3a7f479bb5acd9))
- **mcp:** honor scoped release authorization in 0.13.0 ([6758ebb](https://github.com/Muratovnik/release-kit/commit/6758ebb89e055df3a2cce73e0c92b72c1e64e037))
- **release:** close field-report gaps in 0.14.0 ([23cc059](https://github.com/Muratovnik/release-kit/commit/23cc0596f226884c46eba611881feec3b05155ff))
- **release:** decide the published asset set by GitHub's signed attestation ([6e28845](https://github.com/Muratovnik/release-kit/commit/6e288456af9902e092291052db4f2ac398971dc9))

### Bug Fixes

- **release:** preserve bracketed source paths in 0.7.1 ([d620224](https://github.com/Muratovnik/release-kit/commit/d620224d30beb3d54e1225a26a1262f50423a7ca))
- **toolchain:** detect Windows architecture without processor environment ([e52f5ab](https://github.com/Muratovnik/release-kit/commit/e52f5abda4dceaed5d453c7c57fe9a6c76e47061))
- **notes:** keep commit evidence inline ([48aea43](https://github.com/Muratovnik/release-kit/commit/48aea4348d76faabeba61840399be7ce81451a6c))
- close publication audit gaps in 0.13.2 ([7880d32](https://github.com/Muratovnik/release-kit/commit/7880d32e31cd223c7c2331e8d519242fb2cc54d1))
- close the review findings in 0.15.0 ([a950946](https://github.com/Muratovnik/release-kit/commit/a950946d04afc19ad198c6092a3b058fd218b008))

## [0.6.0] (2026-09-01)

### BREAKING CHANGES

- enforce private owner publication policy ([63e6347](https://github.com/Muratovnik/release-kit/commit/63e634749d1a002accc32eb93101475ca6eff923))
- **protection:** separate dispatcher ownership ([704e254](https://github.com/Muratovnik/release-kit/commit/704e2540c30f5c5096411ce69a6aa8fad32edea4))

### Features

- two gates a repository can adopt without adopting a workspace ([aec2977](https://github.com/Muratovnik/release-kit/commit/aec29776448a2a40c4241960ec2723577a010a11))
- **exposure:** declare a surface private instead of judging it file by file ([1c30fa5](https://github.com/Muratovnik/release-kit/commit/1c30fa55d12bf7e912ecdf545d5e12dce509ff90))
- **overlay:** verify the links, and leave the linking to dotbot ([a5fd017](https://github.com/Muratovnik/release-kit/commit/a5fd017e1ebc295bccdb6b5a405809ab560ea136))
- unify publication auditing ([2ed589b](https://github.com/Muratovnik/release-kit/commit/2ed589b4b4813dfcdfa9397d4bf91e957f6fe814))
- add semantic publication policy ([793380d](https://github.com/Muratovnik/release-kit/commit/793380df7fe7830706418dd28f2ef072fbeacc3d))
- **notes:** validate opt-in curated changelog profiles ([ea8a277](https://github.com/Muratovnik/release-kit/commit/ea8a277b7c9b4888d53506dba0e5b8bb61e01e1c))
- **update:** add safe project upgrades in 0.6.0 ([d7f9ec5](https://github.com/Muratovnik/release-kit/commit/d7f9ec50447a6bcbd4e538933ab97a918a8a55a9))

### Bug Fixes

- exclude worktree deletions from publication input ([367ed67](https://github.com/Muratovnik/release-kit/commit/367ed67d882c0f55b294e2c828fabe5b9d783f14))
- scope commit-message audit to privacy ([5a9f530](https://github.com/Muratovnik/release-kit/commit/5a9f5300de9056bb6c9eccdce34197ad368ca6ab))
- detect wrapped private values ([12eb867](https://github.com/Muratovnik/release-kit/commit/12eb867216ebbb4b18b3311c1b67f821d7561c3b))
- harden publication privacy boundaries ([49f3840](https://github.com/Muratovnik/release-kit/commit/49f3840fc1ae58ed468218a42ceab6ea99adcfdb))

### Performance Improvements

- batch wrapped history scan ([4be5430](https://github.com/Muratovnik/release-kit/commit/4be5430795f203b154d12a183e01ce13bbe37fc1))
