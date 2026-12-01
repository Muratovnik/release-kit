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

For CLI development, run `python tools/check.py`. It runs stdlib tests, Ruff lint
and format checks with a canonical temporary path, important on macOS, then
`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test`,
which includes the black-box conformance suite against the Python reference, then
builds the Rust `relkit` and runs the suite against it with its ledger of cases it does
not meet yet (see AGENTS.md). `python tools/check.py --rust` runs only the Rust
gates, for a change that touches no Python: the suite runs once, against the built Rust
`relkit`, never against the reference. `cargo xtask check` runs the same Rust gates
without Python. Without `cargo` the check fails. The suite's engine cases need the
official engine archives: run `cargo xtask engines` or
`python tools/provision_engines.py` once per checkout or cache (it downloads and
verifies them; a verified cache is reused).
On a machine with a heavy-process gate (`heavy-gate.json` on PATH, protocol 1), the
tests run through it as the `tests` kind of `.heavy-gate.toml`, and `cargo clippy`,
`cargo build` and `cargo test` as the `cargo` kind, with the worker count it grants; when it has no room
the check exits 75 and says why, and `HEAVY_GATE_WAIT=1` waits instead. Everywhere
else they run directly.

The Python implementation's zipapp and wheel, which no release publishes from 1.0.0
on, keep their development check while that implementation is in the tree. Install
`uv` on PATH using its
[official instructions](https://docs.astral.sh/uv/getting-started/installation/), then run:

```text
python tools/check_distribution.py
```

This checks source, builds a test distribution, validates exact membership/hashes,
exercises real-scanner onboarding, installs the wheel and checks generated changelogs.
Missing dependencies and failed subprocesses are failures, not a base-only fallback.
The source phase alone (`--source-only`) needs neither uv nor the network.

Successful run fixtures below `.cache/release-kit-checks/` are removed; failed checks,
unknown run-root entries and leftover process scratch are retained for inspection.
Compact JSON reports remain in `reports/`, and their summary is printed to the job
log.

A release of the native `relkit` is built and tested by `.github/workflows/release.yml`
and published by the maintainer's local coordinator; see
[releasing this repository](docs/distribution.md#releasing-this-repository). The
release workflow runs on a manual dispatch with the version, which builds and tests
the release set on every target's runner, and on the push of a `v*` tag, which drafts
the release from that set; the local `relkit release run` checks and publishes the
draft. The separate check workflow runs only on a manual dispatch. Neither workflow
runs on pushes of branches or on PRs, and neither publishes a release.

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
