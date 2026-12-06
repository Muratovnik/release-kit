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

The tool is the Rust `relkit` in `crates/relkit`. Its Python implementation is removed
from this repository; the last Python release, 0.37.1, stays available among the
published releases and at tag `v0.37.1`.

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
  from `releases/latest/download` and name no version, so a release changes no README.
  Never hand-edit a version elsewhere. Never replace an already-published release
  asset with different bytes, including packaged docs: the releases are immutable, and
  every adopting repository's pin binds each archive's size and digest. The tree of
  tag `v1.0.0` still carries the pin of the pre-release pilot build until the commit
  of `relkit update --release v1.0.0` after the release; CONTRIBUTING.md says how to
  run `relkit` there.

## Service-file ownership

- Keep service files, scratch space, diagnostics and backups inside the owning
  project by default, in managed ignored locations. A path outside it requires
  explicit user agreement on that exact path, including history backups.
- Record ownership before cleanup; never sweep unknown files, follow links or
  junctions, or silently claim another checkout's Git metadata. Preserve necessary
  recovery receipts and report retained files.
- Live release publication tests require a separately agreed disposable repository.
  The ordinary test suite must not publish or mutate a real hosted project.

## Verification commands

Whoever integrates CLI work (`integration` under Checks) runs the canonical gate
runner, not a shortened list of commands:

```text
cargo xtask check
```

It runs these gates in order and stops at the first that fails: `cargo fmt --check`;
the license notices check; `cargo clippy --all-targets -- -D warnings`; the build of
the Rust `relkit` (`cargo build -p relkit --bin relkit`); then
`cargo test --workspace --no-fail-fast`, whose conformance cases run against that
build. Every gate runs in the repository root with a canonical temporary directory,
one with no link in its path. This matters on hosts where the system temporary path
contains a link. The license notices check fails when `THIRD-PARTY-LICENSES.md` is not
what cargo-about generates now; the check first downloads the digest-pinned
cargo-about into the engines' cache (`RELKIT_CACHE_DIR`, else `.cache/release-kit/`)
when it is missing. The toolchain is pinned in `rust-toolchain.toml`; a machine
without `cargo`, or where cargo-about cannot be provisioned, fails the check. Each
gate reports how long it took. The hosted release gates run the same command.

On a machine with the heavy-process gate (`heavy-gate.json` on PATH, protocol 1),
clippy, the build and the tests run through it as the kinds `cargo-clippy`,
`cargo-build` and `cargo` of `.heavy-gate.toml`, with the worker count it grants as
cargo's `--jobs`. When it has no room, the check exits 75 and says why;
`HEAVY_GATE_WAIT=1` waits instead. Elsewhere the gates run directly.

The crate `crates/xtask` behind the check has two more commands:
`cargo xtask engines` provisions the engine archives the conformance cases copy, and
`cargo xtask notices check|generate|provision` checks `THIRD-PARTY-LICENSES.md`,
regenerates it, or only provisions cargo-about.

`cargo test` includes the black-box conformance suite in `crates/conformance`, the
specification `relkit` must meet. Each file in `crates/conformance/cases/` is one case
and one test, written as data: fixture repository, command, input, environment and
expected exit code, JSON and stderr text. The suite runs the executable named by the
absolute path in `RELKIT_UNDER_TEST` and fails, never skips, without it;
`cargo xtask check` names the `relkit` it built. The suite is strict: every case must
pass. Cases that provision an engine from a local source copy the official archives
from `RELKIT_CONFORMANCE_ENGINES`, else `RELKIT_CACHE_DIR`, else `.cache/release-kit/`;
a missing archive fails those cases, and `cargo xtask engines` provisions them. With
`RELKIT_UNDER_TEST` naming the absolute path of `target/debug/relkit` after
`cargo build -p relkit`, run the suite alone, or the cases whose names contain a word,
with:

```text
cargo test -p conformance --test cases -- push
```

A focused rerun can run the already-built case executable (the path `cargo test` prints
after `Running tests\cases.rs`) directly with the same filters, one or several.

`crates/conformance/DIFFERENCES.md` records where the Rust `relkit` differs from the
Python releases up to 0.37.x. The guard fixtures in `crates/conformance/guards/` are
the literal bytes 0.37.x wrote; nothing regenerates them.

Cargo runs the tests of a target in parallel threads; `-- --test-threads=1` runs them
one at a time to reproduce a result. Keep new tests independent of execution order — a
test that needs a neighbour to run first is a defect in the test, not a reason to
serialize the gate.

A release is qualified by the tagless run of `.github/workflows/release.yml` (the
dist build on every target's runner, `cargo xtask check` on three runners and the
candidate smoke on six) and by `relkit release prepare --ci-run`, which runs `[release] checks`,
both publication audits, the guard check and the candidate smoke on the exact files
that run built. docs/distribution.md ("Releasing this repository") gives the
commands. Release coordination refuses a linked worktree: run it from the main
checkout. Only checks of the candidate's exact bytes qualify those files for
publication; a passing throwaway build is not transferable evidence.
Missing requirements fail. Tests never register clients, install a real adopter's
hook or publish. Retained evidence identifies the actual host and bytes, not an
unexecuted OS matrix. Hosted exposure review remains separate. See CONTRIBUTING.md
and docs/publication-review.md.

The publication audit is additional to code checks. From source:

```text
cargo run -p relkit -- audit
```

Set `RELKIT_DELEGATE=0` first (`$env:RELKIT_DELEGATE = "0"` in PowerShell) for the
`relkit` built from this source to judge the tree; without it, that build hands the
command to the build `.github/relkit.pin` names. A history verdict needs
a committed clean tracked tree and all intended refs fetched. Never rewrite history
or publish merely to make a check pass.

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

Run the level of your role, not the largest you can start. A worker on one task
stops at `handoff`; whoever integrates the work runs `integration` once, on the
integrated head; the release session runs `release`.

| Level | Command | Covers |
|---|---|---|
| `edit` | `cargo test -p relkit --lib -- <module>::`; `cargo test -p xtask` for xtask; `cargo test -p conformance --test cases -- <word>` with `RELKIT_UNDER_TEST` set | the module of the Rust `relkit`, xtask or the conformance cases you changed |
| `handoff` | for each changed crate `cargo fmt --all --check` and `cargo clippy -p <crate> --all-targets -- -D warnings`; `cargo test -p relkit --lib -- <module>::` of each changed module of relkit, `cargo test -p xtask` for xtask, and the conformance cases of what changed, by word, with `RELKIT_UNDER_TEST` naming `target/debug/relkit` after `cargo build -p relkit` | what the task changed |
| `integration` | `cargo xtask check` | every gate of `cargo xtask check` |
| `release` | `relkit release prepare vX.Y.Z --ci-run RUN_ID`, then `plan` and `run`, as docs/distribution.md ("Releasing this repository") gives them | the release set the release workflow built, with the checks, audits and smoke under Verification commands |

Documents are `docs/` and the root `*.md` files, `README*.md` and `CHANGELOG.md`
included: no test reads them. A change to these alone runs the publication audit
above and no tests.

## Git

After each coherent task-owned green boundary, make an incremental local commit
by default. Preserve unrelated work and pre-existing staged changes. Stage only
exact task-owned paths in one uninterrupted stage → inspect → commit sequence;
never leave a staged handoff. Never push unless explicitly requested.

Commit subjects are Conventional Commits with the Angular type set: `build`, `chore`,
`ci`, `docs`, `feat`, `fix`, `perf`, `refactor`, `revert`, `style`, `test`; an
optional lowercase scope; `!` for a break. No machine authorship or vendor trailers.
