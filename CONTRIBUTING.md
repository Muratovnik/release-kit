# Contributing

Use this repository as an independent Git root. Read [AGENTS.md](https://github.com/Muratovnik/release-kit/blob/main/AGENTS.md)
for ownership and change rules. Report ordinary bugs with a synthetic reproducer;
use [SECURITY.md](SECURITY.md) for sensitive reports.

## Isolated setup

Install Python 3.11+, Git and [rustup](https://rustup.rs/), which provides the Rust
toolchain `rust-toolchain.toml` pins. From a reviewed source checkout, create a local
virtual environment; this repository already ignores `.cache/`:

```text
python -m venv .cache/dev-venv
```

In **PowerShell**:

```powershell
.cache/dev-venv/Scripts/Activate.ps1
$env:PIP_CACHE_DIR = "$PWD/.cache/pip"
New-Item -ItemType Directory -Force .cache/install-tmp | Out-Null
$env:TEMP = "$PWD/.cache/install-tmp"
$env:TMP = $env:TEMP
```

In **Bash**:

```bash
. .cache/dev-venv/bin/activate
mkdir -p .cache/install-tmp
export PIP_CACHE_DIR="$PWD/.cache/pip"
export TMPDIR="$PWD/.cache/install-tmp"
```

Then install the declared development tools:

```text
python -m pip install --disable-pip-version-check --requirement requirements-dev.txt
```

No editable application install is needed: the runners set the source path.
Keep cache/temp overrides local to this shell, not global settings.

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
| `edit` | `python -m unittest discover -s tests -p "test_<module>.py"` with `PYTHONPATH=src`; `cargo test -p relkit --lib -- <module>::`; `cargo test -p conformance --test cases -- <word>` with `RELKIT_UNDER_TEST` set | the test module, the module of the Rust `relkit` or the conformance cases you changed |
| `handoff` | the `edit` tests of what changed; `python -m ruff check` and `python -m ruff format --check` of the changed Python files; for a Rust change `cargo fmt --all --check`, `cargo clippy -p <crate> --all-targets -- -D warnings` of each changed crate, and the conformance cases of what changed, by word, on both ledgers: `RELKIT_UNDER_TEST` naming `target/debug/relkit-reference` with `RELKIT_UNDER_TEST_PYTHON` and `RELKIT_CONFORMANCE_LEDGER=reference`, then `target/debug/relkit` after `cargo build -p relkit` with `RELKIT_CONFORMANCE_LEDGER=rust` | what the task changed |
| `integration` | `python tools/check.py`, or `python tools/check.py --rust` or `cargo xtask check` when the integrated work touches no Python | every gate of the base runner |
| `release` | `relkit release prepare vX.Y.Z --ci-run RUN_ID`, then `plan` and `run` as described in [Releasing this repository](docs/distribution.md#releasing-this-repository) | the release set the release workflow built, with the checks, audits and smoke described under [Release checks](#release-checks) |

Documents are `docs/` and the root `*.md` files except `README*.md` and
`CHANGELOG.md`, which tests read. A change to these alone runs the
[publication audit](#publication-audit) and no tests.

### Integration checks

For integrated CLI work involving Python, run the base runner:

```text
python tools/check.py
```

It runs stdlib unittest discovery, Ruff lint and Ruff format checks with the exact
source import path and a canonical temporary directory. This matters on hosts
where the system temporary path contains a link. It then runs the Rust workspace's
gates, including `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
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

On a machine with a heavy-process gate (`heavy-gate.json` on PATH, protocol 1), the
tests run through it as the `tests` kind of `.heavy-gate.toml`, and `cargo clippy`,
`cargo build` and `cargo test` as the `cargo` kind, with the worker count it grants. When there is no room,
the check exits 75 and says why. Set `HEAVY_GATE_WAIT=1` to wait for capacity. On a machine
without the gate, the commands run directly.

### Conformance checks

`cargo test` includes the black-box conformance suite in `crates/conformance`, the
specification any `relkit` implementation must meet. Each file in
`crates/conformance/cases/` is one case and one test, written as data: fixture
repository, command, input, environment and expected exit code, JSON and stderr text.
The suite runs the executable named by the absolute path in `RELKIT_UNDER_TEST` and
fails, never skips, without it. `tools/check.py` names the Python reference shim
`relkit-reference` (built by the same `cargo test`, running this source tree under the
check's interpreter), and with `--rust` the built Rust `relkit`. Cases that
provision an engine from a local source copy the official archives from
`RELKIT_CONFORMANCE_ENGINES`, else `RELKIT_CACHE_DIR`, else `.cache/release-kit/`; a missing archive fails those cases, and
`cargo xtask engines` or `python tools/provision_engines.py` downloads and verifies
them once per checkout or cache. The tools reuse a verified cache.

For a focused handoff from a fresh checkout, build the reference shim with
`cargo build -p conformance --bin relkit-reference`. Point `RELKIT_UNDER_TEST` at
the absolute path to the executable from each build, including the `.exe` suffix
on Windows. Use the configured `CARGO_TARGET_DIR` if set. For the reference run,
set `RELKIT_UNDER_TEST_PYTHON` to the Python interpreter in your development
environment. Run the same case filter for each executable and its ledger. For example:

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
`relkit` with `rust`; `--rust` runs only the latter.
When the Rust implementation meets a case, remove it from `rust.toml` in the same change.

Discovery is the stdlib's, but the tests run across processes through
`tools/parallel_tests.py`, because the suite is dominated by integration tests that
each build a real repository. Every discovered test still runs; only the scheduling
changed. Use `python tools/parallel_tests.py --jobs 1` to reproduce a result
sequentially, and keep new tests independent of execution order — a test that needs
a neighbour to run first is a defect in the test, not a reason to serialize the gate.

### Release checks

A release is qualified by the tagless run of `.github/workflows/release.yml` (the
dist build and candidate smoke on every target's runner, plus the Rust gates)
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
the draft. The separate check workflow runs only on a manual dispatch. Neither
workflow runs on pushes of branches or on PRs, and neither publishes a release.

### Legacy Python distribution checks

For changes affecting the Python implementation's zipapp or wheel, run the
distribution check. Those packages ceased shipping with release 1.0.0. Install
`uv` on PATH using its [official instructions](https://docs.astral.sh/uv/getting-started/installation/)
for the wheel smoke, then run:

```text
python tools/check_distribution.py
```

It runs the base gate, builds a working-tree test distribution, validates asset
membership and hashes, runs CLI smoke and real-engine onboarding, installs the wheel
and checks generated changelogs. Missing dependencies and failed subprocesses fail
the check. The source phase alone (`--source-only`) needs neither uv nor the network.

Successful run fixtures below `.cache/release-kit-checks/` are removed; failed checks,
unknown run-root entries and leftover process scratch are retained for inspection.
Compact JSON reports remain in `reports/`, and their summary is printed to the job
log.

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
README and `tools/set_version.py` does not touch them. Never replace published
assets under an old version, including documentation-only rebuilds.

Publishing, changing visibility and rewriting history are separate maintainer
actions. Opening or merging a PR does not authorize them. Tests use disposable
local fixtures, not real adopter hooks or live hosted publications.

## Third-party license notices

`THIRD-PARTY-LICENSES.md` carries the license texts of the crates linked into the
Rust `relkit`, and every release archive ships it. cargo-about generates it from
`about.toml` and `about.hbs`; `python tools/check.py`, `--rust` and `cargo xtask check`
fail when it is stale. After a change to the dependencies of `crates/relkit` or to
`Cargo.lock`, regenerate it and commit the result with the change:

```text
cargo xtask notices generate
```

`python tools/third_party_licenses.py generate` does the same. Each downloads the pinned cargo-about the first time, into the cache the engines
use (`RELKIT_CACHE_DIR`, else `.cache/release-kit/`), and refuses an archive without its
recorded digest. A dependency under a license that
`about.toml` does not accept fails the generation: read what that license requires
before adding it.
