# release-kit repository instructions

This is an independent Git repository for one publishable tool. These instructions
are complete for a task started at this root; do not rely on a parent directory to
supply ownership, safety, verification, or commit rules. Locate this repository's
own Git root before staging or running checks. Its placement on a workstation does
not change ownership; never stage it as an unintended gitlink in another repository.

## What this repository is for

One publication gate other repositories adopt, plus focused diagnostics, curated
release notes and an optional release coordinator.
The gate composes maintained engines for secrets and links with the policy facts
only an adopting repository can declare. Start reader onboarding with the standalone
CLI; hooks, owner policy and release delivery are optional paths.

## The rule that outranks the others

This tool has to work for anyone, so nothing tracked here may hardcode one user's
world: not a project it guards, not a service it expects to find, not a board, a
host, or a path outside this repository. Everything specific belongs in the adopting
repository's configuration. Test fixtures use invented names (`Someservice`,
`example.invalid`) and placeholder users.

One case is absolute: no list of forbidden names may ever be committed here. That is
the file that would defeat its own purpose, since a tool shipping such a list
publishes precisely what it exists to keep out of published trees.

**This is not anonymity, and must not drift into it.** The maintainer's name and
email belong on every commit, in the LICENSE and in the package metadata, the same as
in any other repository, and a repository that names its own author or its own
sibling projects is doing something ordinary. What the gate is for is material that
*cannot travel*: a path that resolves on exactly one machine, a name a project has
declared it cannot publish yet. Confusing the two produces vaguer documents and no
security, and it costs the reader a concrete reference in exchange for nothing.

## Design constraints

- Every required release capability must have a path without paid services or a
  mandatory hosting account. Preparation, checks and release files are portable;
  hosting publication is an explicit adapter. Hosted CI and paid provenance are
  optional choices, never prerequisites inferred from a failed quota or payment.
  Do not change repository visibility or billing to make the default flow work.
- No Python runtime dependencies in the base CLI. This runs inside other repositories'
  hooks and CI, where a dependency tree is a reason not to adopt it. Betterleaks and
  Lychee are pinned external engines provisioned from verified official archives;
  do not reimplement their parsers or duplicate their pins in adopters. A new
  dependency needs a decision.
- Every rule is an executable check with a test. A rule stated only in prose is not a
  control, which is the failure this repository exists to answer.
- False positives are the primary risk. A gate that cries wolf is switched off, and a
  switched-off gate is worse than none because it reads as coverage. Prefer resolving
  a path over matching its text; prefer a caller-supplied list over a guess.
- A check must be adoptable by a repository that already fails it, or it will not be
  adopted at all. That is what the baseline is for, and why a baseline entry that
  stops matching is itself a failure.
- Public behaviour is what the version protects: the `relkit` command line, its exit
  codes, the finding kinds, and the `relkit.toml` schema.
- Distributed behaviour changes require a new version and dated changelog entry.
  The release version is the `version` of the `relkit` package in
  `crates/relkit/Cargo.toml`: the Rust `relkit` reports it, `[release] version_file`
  in `relkit.toml` names that file and dist builds the release archives from that
  package. Set it there, let `cargo check` without `--locked` move the `relkit` entry
  of `Cargo.lock` with it and commit both; the release workflow's
  `cargo fetch --locked` refuses a lock that does not match. `version_pattern` matches
  only `X.Y.Z`, so a pre-release version there cannot be planned. The READMEs install
  from `releases/latest/download` and name no version, so a release changes no README
  and `tools/set_version.py` no longer touches them. Never hand-edit a version
  elsewhere. Never replace an already-published release asset with different bytes,
  including packaged docs: the releases are immutable, and every adopting
  repository's pin binds each archive's size and digest. The tree of tag `v1.0.0`
  still carries the pin of the pre-release pilot build until the commit of
  `relkit update --release v1.0.0` after the release; CONTRIBUTING.md says how to run
  `relkit` there.

## Python implementation freeze

The tool is being ported to Rust. From release 0.37.0 until the Python implementation
under `src/releasekit` is removed, that implementation takes fixes only: no new
command, flag, finding kind, `relkit.toml` key or JSON field. New capability goes into
the Rust implementation. A Python fix still needs a test that fails without it, and
that test is a case of the conformance suite in `crates/conformance/cases/` (see [Conformance checks](CONTRIBUTING.md#conformance-checks)), so the Rust implementation has to meet it too.

## Service-file ownership

- Keep service files, scratch space, diagnostics and backups inside the owning
  project by default, in managed ignored locations. A path outside it requires
  explicit user agreement on that exact path, including history backups.
- Record ownership before cleanup; never sweep unknown files, follow links or
  junctions, or silently claim another checkout's Git metadata. Preserve necessary
  recovery receipts and report retained files.
- Live release publication tests require a separately agreed disposable repository.
  The ordinary test suite must not publish or mutate a real hosted project.

## Regression tests and changelog

Every change to a rule needs a test that fails without it. A regression that a real
repository hit gets a test that names what it hit, not a generic one.

This repository's own `CHANGELOG.md` uses the `conventional-changelog` profile, with
one entry per published release drafted by `relkit notes <version> --draft` from the
commits of that release's range. Every bullet is one commit, named by its scope and
subject and linked to it, and only `feat`, `fix`, `perf`, `revert` and breaking changes
appear. So the commit subject is the release note: write it for a reader of the release
and put the reasoning in the commit body. Do not hand-write a bullet and do not restate
a commit; draft the entry, then review and commit it. Context a subject cannot carry
goes in a `Highlights` section, which the profile exempts from the commit-link rule.
Adopters choosing `strict`, or no profile, keep curated prose, and for them the guidance
stays: keep notes user-facing, preserve historical entries and move detail to linked
references.

## Checks

Use [Checks in CONTRIBUTING.md](CONTRIBUTING.md#checks) for the applicable
commands and document-only route. A worker stops at `handoff`. Whoever
integrates runs `integration` once on the integrated head. The release
session runs `release`.

## Git

After each coherent task-owned green boundary, make an incremental local commit
by default. Preserve unrelated work and pre-existing staged changes. Stage only
exact task-owned paths in one uninterrupted stage → inspect → commit sequence;
never leave a staged handoff. Never push unless explicitly requested.

Commit subjects are Conventional Commits with the Angular type set: `build`, `chore`,
`ci`, `docs`, `feat`, `fix`, `perf`, `refactor`, `revert`, `style`, `test`; an
optional lowercase scope; `!` for a break. No machine authorship or vendor trailers.
