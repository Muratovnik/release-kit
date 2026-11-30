"""Generate THIRD-PARTY-LICENSES.md, or check that the committed file is current.

The released `relkit` executable statically links its dependencies, whose licenses
require their notices to travel with every copy; dist ships this file in each archive.
cargo-about writes it from `about.toml` and the template `about.hbs`, over the graph of
the `relkit` package alone (`--manifest-path crates/relkit/Cargo.toml`, no
`--workspace`): the conformance crate and the other workspace members do not ship.

    python tools/third_party_licenses.py generate    # after a dependency change
    python tools/third_party_licenses.py check       # the gate: exits 1 on a stale file
    python tools/third_party_licenses.py provision   # only fetch cargo-about

Each action first provisions cargo-about when the cache has no copy, so a fresh
checkout or a Git-free snapshot of one needs no step of its own: it downloads the
official release archive for this platform, refused unless the archive has the digest
recorded here, and never builds it with `cargo install`. The cache is the one the pinned
engines use: `RELKIT_CACHE_DIR` when set (an external path needs
`RELKIT_APPROVED_EXTERNAL_CACHE` naming it), else the ignored `.cache/release-kit/`,
under `cargo-about/<version>/`. A copy that cannot be provisioned (no network, a
platform without an archive, another digest) fails the action, naming the cause.
`check` regenerates into a scratch directory and fails when the result differs from the
committed file by a single byte.
"""

from __future__ import annotations

import argparse
import difflib
import os
import subprocess
import sys
import tempfile
from collections.abc import Sequence
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
from releasekit import storage, toolchain

NOTICES = "THIRD-PARTY-LICENSES.md"
CONFIG = "about.toml"
TEMPLATE = "about.hbs"
MANIFEST = "crates/relkit/Cargo.toml"
PROVISION = "python tools/third_party_licenses.py provision"
GENERATE = "python tools/third_party_licenses.py generate"
#: cargo metadata may download the locked crates the first time.
GENERATE_TIMEOUT_SECONDS = 900
#: How much of a difference `check` prints.
DIFF_LINES = 40

# The archive digests are those of the release's per-archive .sha256 files, which
# GitHub's asset digests repeat. The executable digests were taken from those verified
# archives, so a cached copy is checked against a stated value on every run.
CARGO_ABOUT = toolchain.Tool(
    name="cargo-about",
    version="0.9.3",
    repository="EmbarkStudios/cargo-about",
    release="0.9.3",
    executable="cargo-about.exe" if sys.platform == "win32" else "cargo-about",
    assets={
        ("darwin", "arm64"): toolchain.Asset(
            "cargo-about-0.9.3-aarch64-apple-darwin.tar.gz",
            "45520df8680978a6e7c4023ace0e3f311c73efc208cd68e5a7f4ed4822fa0349",
            "d43f3ad43c48c36eb6c7a5abb2c7104396bea6117273cf0e6b74ad58add27af6",
        ),
        ("linux", "arm64"): toolchain.Asset(
            "cargo-about-0.9.3-aarch64-unknown-linux-musl.tar.gz",
            "eb4d9ff6ebd2518152a8308729431a04b3836e71d2bd5ead7aea69f91a71162e",
            "fcd4948a2b6bffbfc83112de0e6057ff664e23fb4da8fae37c51889e6770b792",
        ),
        ("linux", "x64"): toolchain.Asset(
            "cargo-about-0.9.3-x86_64-unknown-linux-musl.tar.gz",
            "3ad1e94ea1e63d69d1961f4fb15ccbbe9575d906111f96d2cb4dce6df48f71b4",
            "e902609296601f873c08ca912acea0c37b375128ea3940eb307a76080afb8211",
        ),
        ("windows", "arm64"): toolchain.Asset(
            "cargo-about-0.9.3-aarch64-pc-windows-msvc.tar.gz",
            "f05a79c38eeffa45098091f6325682ef0801a1078b4e706e024585fa2bfb641b",
            "445f03a8487ace635f88e059e2ea9ce44ded6f3a1665b884bfa9276a43a7d321",
        ),
        ("windows", "x64"): toolchain.Asset(
            "cargo-about-0.9.3-x86_64-pc-windows-msvc.tar.gz",
            "9e2942533ef1c592c4a70bdb384cae1550a3f5fc9ae40379b6662e3d2f16fe02",
            "1d865e2cd72823b466a64831462046e6c9f7b6fb5d2984abfc186ccba1df9d89",
        ),
    },
)


class Unavailable(RuntimeError):
    """cargo-about is not provisioned here, or its copy is not the pinned one."""


def cache_directory(root: Path) -> Path:
    """Where the archive and the executable are kept: the pinned engines' cache."""
    cache = Path(os.environ.get("RELKIT_CACHE_DIR", root / ".cache" / "release-kit"))
    if not cache.is_absolute():
        cache = root / cache
    return cache / CARGO_ABOUT.name / CARGO_ABOUT.version


def asset(key: tuple[str, str]) -> toolchain.Asset:
    """The pinned archive for the platform `key`, or Unavailable naming the platform."""
    try:
        return CARGO_ABOUT.assets[key]
    except KeyError:
        raise Unavailable(
            f"cargo-about {CARGO_ABOUT.version} publishes no archive for {'-'.join(key)}; "
            f"generate {NOTICES} on a platform it does"
        ) from None


def resolve(root: Path, *, download: bool, key: tuple[str, str] | None = None) -> Path:
    """The verified cargo-about executable, downloading its archive when `download`.

    The archive is refused unless its SHA-256 is the recorded one, the executable is
    extracted from it alone, and every run checks the executable's digest and version.
    `key` names the platform, this one's by default.
    """
    try:
        return _resolve(root, download=download, key=key or toolchain._platform_key())
    except (toolchain.ToolchainError, storage.StorageError) as error:
        raise Unavailable(str(error)) from error


def _resolve(root: Path, *, download: bool, key: tuple[str, str]) -> Path:
    pinned = asset(key)
    directory = cache_directory(root)
    executable = directory / CARGO_ABOUT.executable
    archive = directory / pinned.filename
    if not executable.is_file():
        if not archive.is_file():
            if not download:
                raise Unavailable(
                    f"cargo-about {CARGO_ABOUT.version} is not provisioned at {executable}. "
                    f"Run `{PROVISION}`, which downloads its official release archive and "
                    "verifies its recorded digest, and run again"
                )
            storage.cache_write_path(root, directory)
            directory.mkdir(parents=True, exist_ok=True)
            partial = archive.with_name(archive.name + ".partial")
            try:
                toolchain._download(CARGO_ABOUT.url(pinned), partial)
                observed = toolchain._sha256(partial)
                if observed != pinned.sha256:
                    raise Unavailable(
                        f"{pinned.filename} has SHA-256 {observed}, not the recorded "
                        f"{pinned.sha256}"
                    )
                partial.replace(archive)
            finally:
                partial.unlink(missing_ok=True)
        observed = toolchain._sha256(archive)
        if observed != pinned.sha256:
            raise Unavailable(
                f"cached {archive} has SHA-256 {observed}, not the recorded {pinned.sha256}"
            )
        storage.cache_write_path(root, executable)
        toolchain._extract_executable(archive, CARGO_ABOUT.executable, executable)
    if toolchain._sha256(executable) != pinned.executable_sha256:
        raise Unavailable(
            f"{executable} is not the executable of the recorded archive; delete "
            f"{directory} and run `{PROVISION}`"
        )
    toolchain._verify(CARGO_ABOUT, executable)
    return executable


def generate(cargo_about: Sequence[str], root: Path, output: Path) -> int:
    """Run cargo-about (the command line `cargo_about`) over the `relkit` package's graph
    into `output`, and return its exit code."""
    completed = subprocess.run(
        [
            *cargo_about,
            "generate",
            "--locked",
            "--fail",
            "--manifest-path",
            str(root / MANIFEST),
            "--config",
            str(root / CONFIG),
            "--output-file",
            str(output),
            str(root / TEMPLATE),
        ],
        cwd=root,
        check=False,
        timeout=GENERATE_TIMEOUT_SECONDS,
    )
    if completed.returncode != 0:
        print(
            f"third_party_licenses: cargo-about failed with exit {completed.returncode}",
            file=sys.stderr,
        )
    return completed.returncode


def difference(committed: bytes, fresh: bytes) -> list[str]:
    """The first lines of a unified diff from the committed file to the fresh one."""
    lines = difflib.unified_diff(
        committed.decode("utf-8", "replace").splitlines(keepends=True),
        fresh.decode("utf-8", "replace").splitlines(keepends=True),
        f"{NOTICES} (committed)",
        f"{NOTICES} (generated)",
    )
    return [line.rstrip("\n") for _, line in zip(range(DIFF_LINES), lines, strict=False)]


def check(cargo_about: Sequence[str], root: Path) -> int:
    """0 when a fresh generation is byte for byte the committed file, else 1."""
    committed_path = root / NOTICES
    with tempfile.TemporaryDirectory(prefix="third-party-licenses-") as scratch:
        fresh_path = Path(scratch) / NOTICES
        if generate(cargo_about, root, fresh_path) != 0:
            return 1
        fresh = fresh_path.read_bytes()
    if not committed_path.is_file():
        print(f"third_party_licenses: {NOTICES} is missing; run `{GENERATE}`", file=sys.stderr)
        return 1
    committed = committed_path.read_bytes()
    if committed == fresh:
        print(f"third_party_licenses: {NOTICES} is current")
        return 0
    print(
        f"third_party_licenses: {NOTICES} differs from what cargo-about generates now; "
        f"run `{GENERATE}` and commit the result",
        file=sys.stderr,
    )
    for line in difference(committed, fresh):
        print(line, file=sys.stderr)
    return 1


def main(argv: Sequence[str] = ()) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0], allow_abbrev=False)
    parser.add_argument("action", choices=("provision", "generate", "check"))
    action = parser.parse_args(list(argv)).action
    try:
        executable = resolve(ROOT, download=True)
    except (Unavailable, OSError) as error:
        print(f"third_party_licenses: {error}", file=sys.stderr)
        return 1
    if action == "provision":
        print(executable)
        return 0
    if action == "check":
        return check([str(executable)], ROOT)
    return generate([str(executable)], ROOT, ROOT / NOTICES)


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
