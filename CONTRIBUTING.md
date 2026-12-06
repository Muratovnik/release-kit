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

For CLI development, run the full check:

```text
cargo xtask check
```

It runs these gates in order and stops at the first that fails: `cargo fmt --check`,
the [license notices](#third-party-license-notices) check,
`cargo clippy --all-targets -- -D warnings`, the build of `relkit`
(`cargo build -p relkit --bin relkit`), then `cargo test --workspace --no-fail-fast`,
which includes the black-box conformance suite in `crates/conformance` run against that
build. Each gate runs with a canonical temporary path, one with no link in it, which
matters on macOS, and reports how long it took.

The suite's engine cases need the official engine archives: run `cargo xtask engines`
once per checkout or cache (it downloads and verifies them; a verified cache is
reused). The suite runs the `relkit` named by the absolute path in `RELKIT_UNDER_TEST`
and fails without it. To run some cases on their own, run `cargo build -p relkit`, set
`RELKIT_UNDER_TEST` to the absolute path of `target/debug/relkit` (`relkit.exe` on
Windows), and give a word of the case names:

```text
cargo test -p conformance --test cases -- push
```

Every case must pass. AGENTS.md lists the narrower checks for a change to one module or
crate.

On a machine with a heavy-process gate (`heavy-gate.json` on PATH, protocol 1),
`cargo clippy`, `cargo build` and `cargo test` run through it as the kinds
`cargo-clippy`, `cargo-build` and `cargo` of `.heavy-gate.toml`, with the worker count
it grants as cargo's `--jobs`; when it has no room the check exits 75 and says why, and
`HEAVY_GATE_WAIT=1` waits instead. Everywhere else they run directly.

A release of the native `relkit` is built and tested by `.github/workflows/release.yml`
and published by the maintainer's local coordinator; see
[releasing this repository](docs/distribution.md#releasing-this-repository). The
release workflow runs on a manual dispatch with the version, which builds and tests
the release set on every target's runner, and on the push of a `v*` tag, which drafts
the release from that set; the local `relkit release run` checks and publishes the
draft. The separate check workflow, which runs `cargo xtask check`, runs only on a
manual dispatch. Neither workflow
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
(`RELKIT_CACHE_DIR`, else `.cache/release-kit/`), and refuses an archive without its
recorded digest. A dependency under a license that
`about.toml` does not accept fails the generation: read what that license requires
before adding it.
