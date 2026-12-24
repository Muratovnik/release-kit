# Contributing

Use this repository as an independent Git root. Read [AGENTS.md](https://github.com/Muratovnik/release-kit/blob/main/AGENTS.md)
for ownership and change rules. Report ordinary bugs with a synthetic reproducer;
use [SECURITY.md](SECURITY.md) for sensitive reports.

## Setup

Install Git and [rustup](https://rustup.rs/). In a reviewed source checkout, install
the Rust toolchain `rust-toolchain.toml` pins, with the rustfmt and clippy components
it names:

```text
rustup toolchain install
```

Nothing else is installed by hand. The first download of each pinned tool needs the
network: the first build fetches the crates `Cargo.lock` pins, `cargo xtask check`
downloads cargo-about and `cargo xtask engines` the engines. cargo-about and the
engines come from their official releases, are refused without their recorded digests
and are kept in the ignored `.cache/release-kit/`, where later runs reuse them.

## Running relkit in this repository

This repository pins its own `relkit` build in `.github/relkit.pin`. An installed
`relkit`, and a `relkit` built from this source, hand each command to that pinned
build unless `RELKIT_DELEGATE=0` is set; the wrappers `.github/relkit` and
`.github/relkit.ps1` run it directly. They work from `main`. The tree of tag `v1.0.0`
still carries the pin of the pre-release pilot build, which no release publishes,
until the commit of `relkit update --release v1.0.0` that follows the release: in a
checkout of that tag the pinned build cannot be downloaded, so run a `relkit` you
installed or built with `RELKIT_DELEGATE=0`.

To install the released `relkit`, follow the [README](README.md#install); the
[verified install path](docs/distribution.md#integrity-and-trust) checks the
archive with `gh` before it runs.

## Checks

Choose the check level for your role and the files you changed. Use `edit`
during development and `handoff` before passing on a change. The integrator
runs `integration` once on the integrated head. The release maintainer runs
`release` against the release workflow's candidate files.

| Level | Command | Covers |
|---|---|---|
| `edit` | `cargo test -p relkit --lib -- <module>::`; `cargo test -p xtask` for xtask; `cargo test -p conformance --test cases -- <word>` with `RELKIT_UNDER_TEST` set | the module of the Rust `relkit`, xtask or the conformance cases you changed |
| `handoff` | for each changed crate `cargo fmt --all --check` and `cargo clippy -p <crate> --all-targets -- -D warnings`; `cargo test -p relkit --lib -- <module>::` of each changed module of relkit, `cargo test -p xtask` for xtask, and the conformance cases of what changed, by word, with `RELKIT_UNDER_TEST` naming `target/debug/relkit` after `cargo build -p relkit` | what the task changed |
| `integration` | `cargo xtask check` | every gate of `cargo xtask check` |
| `release` | `relkit release prepare vX.Y.Z --ci-run RUN_ID`, then `plan` and `run` as described in [Releasing this repository](docs/distribution.md#releasing-this-repository) | the release set the release workflow built, with the checks, audits and smoke described under [Release checks](#release-checks) |

Documents are `docs/` and the root `*.md` files, `README*.md` and `CHANGELOG.md`
included: no test reads them. A change to these alone runs the
[publication audit](#publication-audit) and no tests.

### Integration checks

For integrated work, run the full check:

```text
cargo xtask check
```

It runs these gates in order and stops at the first that fails: `cargo fmt --check`,
the [license notices](#third-party-license-notices) check,
`cargo clippy --all-targets -- -D warnings`, the build of `relkit`
(`cargo build -p relkit --bin relkit`), then `cargo test --workspace --no-fail-fast`,
whose conformance cases run against that build. Each gate reports how long it took. The
hosted release gates run the same command.

The gates get a temporary directory of their own, made in the system's one and removed
afterwards. Before the first gate the check refuses a system directory that cannot be
written to, does not keep a file's mode (a Windows drive mounted in WSL without
metadata) or lies inside a Git repository; set `TMPDIR`, or `TEMP` and `TMP` on Windows,
to another one. It also refuses to start where Git cannot run its shell, as in the Codex
sandbox on Windows ([openai/codex#54449](https://github.com/openai/codex/issues/54449)):
run it outside the sandbox. The gates' directory lies below a repository with a pin made for the
check, so a test that depends on what is above its temporary files fails in every run.

Run `cargo xtask engines` once per checkout or cache before it: the conformance
suite's engine cases need the official engine archives. It downloads and verifies
them, and a verified cache is reused. The check looks for the archives before its first
gate and names a missing one.

On a machine with a heavy-process gate (`heavy-gate.json` on PATH, protocol 1),
`cargo clippy`, `cargo build` and `cargo test` run through it as the kinds
`cargo-clippy`, `cargo-build` and `cargo` of `.heavy-gate.toml`, with the worker count
it grants as cargo's `--jobs`. When there is no room, the check exits 75 and says why.
Set `HEAVY_GATE_WAIT=1` to wait for capacity. On a machine without the gate, the
commands run directly.

### Conformance checks

`cargo test` includes the black-box conformance suite in `crates/conformance`, the
specification `relkit` must meet. Each file in `crates/conformance/cases/` is one case
and one test, written as data: fixture repository, command, input, environment and
expected exit code, JSON and stderr text. Every case must pass. The suite runs the
executable named by the absolute path in `RELKIT_UNDER_TEST` and fails, never skips,
without it; `cargo xtask check` names the `relkit` it built. Cases that provision an
engine from a local source copy the official archives from
`RELKIT_CONFORMANCE_ENGINES`, else `RELKIT_CACHE_DIR`, else `.cache/release-kit/`; a
missing archive fails those cases.

To run some cases on their own, run `cargo build -p relkit`, set `RELKIT_UNDER_TEST`
to the absolute path of `target/debug/relkit` (`relkit.exe` on Windows; use the
configured `CARGO_TARGET_DIR` if set), and give a word of the case names:

```text
cargo test -p conformance --test cases -- push
```

A focused rerun can run the already-built case executable (the path `cargo test` prints
after `Running tests\cases.rs`) directly with the same filters, one or several.

`crates/conformance/DIFFERENCES.md` records where `relkit` differs from the Python
releases up to 0.37.x. The guard fixtures in `crates/conformance/guards/` are the
literal bytes 0.37.x wrote; nothing regenerates them.

Cargo runs the tests of a target in parallel threads; `-- --test-threads=1` runs them
one at a time to reproduce a result. Keep new tests independent of execution order: a
test that needs a neighbour to run first is a defect in the test, not a reason to
serialize the gate.

### Release checks

A release is qualified by the tagless run of `.github/workflows/release.yml` (the
dist build and candidate smoke on every target's runner, plus `cargo xtask check`)
and by `relkit release prepare --ci-run`, which runs `[release] checks`,
both publication audits, the guard check and the candidate smoke on the exact files
that run built. Follow [Releasing this repository](docs/distribution.md#releasing-this-repository)
for the commands. Release coordination refuses a linked worktree: run it from the main
checkout. Only checks of the candidate's exact bytes qualify those files for
publication. Missing requirements fail. Tests never register clients, install a real
adopter's hook or publish. Retained evidence identifies the hosts that ran the
checks and the bytes they checked. See the separate
[hosted exposure review](docs/publication-review.md).

Manually dispatch the release workflow with the version to build and test the
release set on every target's runner. A push of a `v*` tag drafts the release
from that set. The maintainer's local `relkit release run` checks and publishes
the draft. In the separate check workflow, a push of a branch starts one job: it
provisions and starts every pinned engine on the Ubuntu 22.04 images, the oldest glibc
the Linux builds support, so a pin that needs a newer one fails there and not in the
release run. Its complete matrix runs only on a manual dispatch. Neither workflow runs
on PRs, and neither publishes a release.

### Publication audit

Run the publication audit in addition to the applicable code checks. For a
document-only change as defined above, run the audit without tests. In a checkout
with a downloadable pin, use the repository wrapper in PowerShell:

```powershell
.\.github\relkit.ps1 audit
```

Use `./.github/relkit audit` in Bash. Add `--owner` when the checkout has a private
owner policy. For a checkout of the pilot pin, follow
[Running relkit in this repository](#running-relkit-in-this-repository) and run
`relkit audit` directly. A history verdict needs
a committed clean tracked tree and all intended refs fetched. Never rewrite history
or publish merely to make a check pass.

## Change and release discipline

Keep patches focused. Add regression tests at the affected boundary; a mocked
process returning zero does not establish startup or real dependency integration.
Report actual commands, outcomes and missing verification, including platform gaps.

Write each commit subject for a reader of the release: a release's dated changelog
entry is drafted from the commits of its range (see AGENTS.md), and context a subject
cannot carry goes in that entry's `Highlights`. Link engineering detail instead of
rewriting history. A release sets its version once, in `crates/relkit/Cargo.toml`,
and `Cargo.lock` moves with it, as
[identity and build](docs/distribution.md#identity-and-build) describes. The READMEs
install from `releases/latest/download` and name no version, so a release changes no
README. Never replace published assets under an old version, including
documentation-only rebuilds.

Publishing, changing visibility and rewriting history are separate maintainer
actions. Opening or merging a PR does not authorize them. Tests use disposable
local fixtures, not real adopter hooks or live hosted publications.

## Third-party license notices

`THIRD-PARTY-LICENSES.md` carries the license texts of the crates linked into the
Rust `relkit`, and every release archive ships it. cargo-about generates it from
`about.toml` and `about.hbs`; `cargo xtask check` fails when it is stale, and
`cargo xtask notices check` runs that check alone. After a change to the dependencies
of `crates/relkit` or to `Cargo.lock`, regenerate it and commit the result with the
change:

```text
cargo xtask notices generate
```

It downloads the pinned cargo-about the first time, into the cache the engines use
(`RELKIT_CACHE_DIR`, else `.cache/release-kit/`). When `RELKIT_CACHE_DIR` names a
directory outside the project that lacks cargo-about and
`RELKIT_APPROVED_EXTERNAL_CACHE` does not approve writing there, it goes into
`.cache/release-kit/` instead. An archive without its recorded digest is refused. A
dependency under a license that
`about.toml` does not accept fails the generation: read what that license requires
before adding it.
