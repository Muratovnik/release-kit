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

## Checks

For CLI development, run `python tools/check.py`. It runs stdlib tests, Ruff lint
and format checks with a canonical temporary path, important on macOS, then
`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test`,
which includes the black-box conformance suite against the Python reference, then
builds the Rust `relkit` and runs the suite against it with its ledger of cases it does
not meet yet (see AGENTS.md). `python tools/check.py --rust` runs only these Rust
gates, for a change that touches no Python. Without `cargo` the check fails. The suite's engine cases need the
official engine archives: run `python tools/provision_engines.py` once per checkout or
cache (it downloads and verifies them; a verified cache is reused).
On a machine with a heavy-process gate (`heavy-gate.json` on PATH, protocol 1), the
tests run through it as the `tests` kind of `.heavy-gate.toml`, and `cargo clippy`,
`cargo build` and `cargo test` as the `cargo` kind, with the worker count it grants; when it has no room
the check exits 75 and says why, and `HEAVY_GATE_WAIT=1` waits instead. Everywhere
else they run directly.

For the full development check, install `uv` on PATH using its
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
log. See [distribution](docs/distribution.md) for storage, locking and explicit
snapshot-parent behavior.

The local release coordinator checks source with `--source-only`, then checks its
actual committed-source candidate with `--assets`, `--version` and `--work-dir`.
The manual release workflow follows the same order: source matrix, one candidate
build, one package matrix. It does not also qualify throwaway builds on each OS.
The separate manual check workflow retains the full development check. Neither
workflow runs automatically on pushes/PRs/tags or publishes a release.

## Change and release discipline

Keep patches focused. Add regression tests at the affected boundary; a mocked
process returning zero does not establish startup or real dependency integration.
Report actual commands, outcomes and missing verification, including platform gaps.

Add user-facing changes under `Unreleased`, with required action and compatibility
first. Link engineering detail instead of rewriting history. Before distributing
new bytes, advance all component versions and add the dated entry as described in
[distribution](docs/distribution.md). Never replace published assets under an old
version, including documentation-only rebuilds.

Publishing, changing visibility and rewriting history are separate maintainer
actions. Opening or merging a PR does not authorize them. Tests use disposable
local fixtures, not real adopter hooks or live hosted publications.

## Third-party license notices

`THIRD-PARTY-LICENSES.md` carries the license texts of the crates linked into the
Rust `relkit`, and every release archive ships it. cargo-about generates it from
`about.toml` and `about.hbs`; `python tools/check.py` and `--rust` fail when it is
stale. After a change to the dependencies of `crates/relkit` or to `Cargo.lock`,
regenerate it and commit the result with the change:

```text
python tools/third_party_licenses.py generate
```

The script downloads the pinned cargo-about the first time, into the cache the engines
use (`RELKIT_CACHE_DIR`, else `.cache/release-kit/`), and refuses an archive without its
recorded digest. A dependency under a license that
`about.toml` does not accept fails the generation: read what that license requires
before adding it.
