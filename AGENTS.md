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
that test is a case of the conformance suite in `crates/conformance/cases/` (see
Verification commands), so the Rust implementation has to meet it too.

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

Whoever integrates CLI work (`integration` under Checks) runs the canonical base
runner, not a shortened list of commands:

```text
python tools/check.py
```

It runs stdlib unittest discovery, Ruff lint and Ruff format checks with the exact
source import path and a canonical temporary directory. This matters on hosts
where the system temporary path contains a link. It then runs the Rust workspace's
gates: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
`cargo test`, the build of the Rust `relkit` (`crates/relkit`) and a second run of
the conformance cases against that build. Among them,
`python tools/third_party_licenses.py check` fails when `THIRD-PARTY-LICENSES.md` is not
what cargo-about generates now; the check first downloads the digest-pinned
cargo-about into the engines' cache (`RELKIT_CACHE_DIR`, else `.cache/release-kit/`)
when it is missing. The toolchain is pinned in
`rust-toolchain.toml`; a machine without `cargo`, or where cargo-about cannot be
provisioned, fails the check. Each gate reports how long it took.

For a change that touches no Python, run only the Rust gates. They skip the
unittest suite, Ruff and the reference: the Rust `relkit` is built first and one
`cargo test` of the workspace runs the conformance cases against that build. The
hosted release gates run the same:

```text
python tools/check.py --rust
```

The same gates run without Python, in the same order, with the same heavy-process
gate kinds and exit codes and the same environment for the conformance cases:

```text
cargo xtask check
```

The crate `crates/xtask` behind it also replaces two Python tools:
`cargo xtask engines` provisions the engines and
`cargo xtask notices check|generate|provision` is `tools/third_party_licenses.py`.
The Python tools stay until the Python implementation is removed.

`cargo test` includes the black-box conformance suite in `crates/conformance`, the
specification any `relkit` implementation must meet. Each file in
`crates/conformance/cases/` is one case and one test, written as data: fixture
repository, command, input, environment and expected exit code, JSON and stderr text.
The suite runs the executable named by the absolute path in `RELKIT_UNDER_TEST` and
fails, never skips, without it. `tools/check.py` names the Python reference shim
`relkit-reference` (built by the same `cargo test`, running this source tree under the
check's interpreter), and with `--rust` the built Rust `relkit`. Cases that provision an engine from a local source copy the
official archives from `RELKIT_CONFORMANCE_ENGINES`, else `RELKIT_CACHE_DIR`, else
`.cache/release-kit/`; a missing archive fails those cases, and
`cargo xtask engines` or `python tools/provision_engines.py` provisions them. With `RELKIT_UNDER_TEST`
set, run the suite alone, or the cases whose names contain a word, with:

```text
cargo test -p conformance --test cases -- push
```

A focused rerun can run the already-built case executable (the path `cargo test` prints
after `Running tests\cases.rs`) directly with the same filters, one or several.

The cases describe the contract, not one implementation. What an implementation does
not meet is listed in its ledger in `crates/conformance/ledgers/`, which
`RELKIT_CONFORMANCE_LEDGER` selects by name: `rust.toml` lists under `[pending]` the
cases the Rust implementation does not meet yet, each with the surface it needs, and
`reference.toml` lists under `[differs]` the cases the reference meets differently by
design, each with its record in `crates/conformance/DIFFERENCES.md`. Without the
variable the suite is strict. Every case still runs: a listed case passes while its
result differs and fails once it is met, until it is removed from the ledger; a ledger
naming an unknown case or record fails every case, and a harness error (no executable,
a fixture that cannot be built, a missing engine archive, an invalid case) is never
absorbed. `tools/check.py` runs the reference with `reference` and the built Rust
`relkit` with `rust`; `--rust` runs only the latter. When the Rust implementation meets a case, remove the case from
`rust.toml` in the same change.

Discovery is the stdlib's, but the tests run across processes through
`tools/parallel_tests.py`, because the suite is dominated by integration tests that
each build a real repository. Every discovered test still runs; only the scheduling
changed. Use `python tools/parallel_tests.py --jobs 1` to reproduce a result
sequentially, and keep new tests independent of execution order — a test that needs
a neighbour to run first is a defect in the test, not a reason to serialize the gate.

A release is qualified by the tagless run of `.github/workflows/release.yml` (the
dist build on every target's runner, the Rust gates and the candidate smoke on six
runners) and by `relkit release prepare --ci-run`, which runs `[release] checks`,
both publication audits, the guard check and the candidate smoke on the exact files
that run built. docs/distribution.md ("Releasing this repository") gives the
commands. Release coordination refuses a linked worktree: run it from the main
checkout. Only checks of the candidate's exact bytes qualify those files for
publication; a passing throwaway build is not transferable evidence.
Missing requirements fail. Tests never register clients, install a real adopter's
hook or publish. Retained evidence identifies the actual host and bytes, not an
unexecuted OS matrix. Hosted exposure review remains separate. See CONTRIBUTING.md
and docs/publication-review.md.

The Python implementation's zipapp and wheel, which no release publishes from 1.0.0
on, keep their development check: provision uv explicitly (the wheel smoke installs
with it) and run:

```text
python tools/check_distribution.py
```

It runs the base gate, a working-tree test build, complete asset validation, CLI
smoke, real-engine onboarding, the wheel installation and the changelog smoke;
`--source-only` needs no uv.

The publication audit is additional to code checks. From source in PowerShell:

```powershell
$env:PYTHONPATH = "src"
python -m releasekit.cli audit
```

Use `PYTHONPATH=src python -m releasekit.cli audit` in Bash. A history verdict needs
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
| `edit` | `python -m unittest discover -s tests -p "test_<module>.py"` with `PYTHONPATH=src`; `cargo test -p relkit --lib -- <module>::`; `cargo test -p conformance --test cases -- <word>` with `RELKIT_UNDER_TEST` set | the test module, the module of the Rust `relkit` or the conformance cases you changed |
| `handoff` | the `edit` tests of what changed; `python -m ruff check` and `python -m ruff format --check` of the changed Python files; for a Rust change `cargo fmt --all --check`, `cargo clippy -p <crate> --all-targets -- -D warnings` of each changed crate, and the conformance cases of what changed, by word, on both ledgers: `RELKIT_UNDER_TEST` naming `target/debug/relkit-reference` with `RELKIT_UNDER_TEST_PYTHON` and `RELKIT_CONFORMANCE_LEDGER=reference`, then `target/debug/relkit` after `cargo build -p relkit` with `RELKIT_CONFORMANCE_LEDGER=rust` | what the task changed |
| `integration` | `python tools/check.py`, or `python tools/check.py --rust` or `cargo xtask check` when the integrated work touches no Python | every gate of the base runner |
| `release` | `relkit release prepare vX.Y.Z --ci-run RUN_ID`, then `plan` and `run`, as docs/distribution.md ("Releasing this repository") gives them | the release set the release workflow built, with the checks, audits and smoke under Verification commands |

Documents are `docs/` and the root `*.md` files except `README*.md` and
`CHANGELOG.md`, which tests read. A change to these alone runs the publication
audit above and no tests.

## Git

After each coherent task-owned green boundary, make an incremental local commit
by default. Preserve unrelated work and pre-existing staged changes. Stage only
exact task-owned paths in one uninterrupted stage → inspect → commit sequence;
never leave a staged handoff. Never push unless explicitly requested.

Commit subjects are Conventional Commits with the Angular type set: `build`, `chore`,
`ci`, `docs`, `feat`, `fix`, `perf`, `refactor`, `revert`, `style`, `test`; an
optional lowercase scope; `!` for a break. No machine authorship or vendor trailers.
