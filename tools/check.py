"""Run this repository's declared verification gates as one command.

The release coordinator executes configured checks as argv arrays without a shell,
so a gate that needs `src` on the import path needs a runner rather than an exported
variable. This is that runner, and it runs exactly the list AGENTS.md declares. The
publication audits are not here: the coordinator runs the worktree and history audits
itself. Native CI provisions pinned engines for its explicit acceptance tests.

Where a machine-wide heavy-process gate is installed, the test suite goes through it:
the suite starts a process per core, each building real repositories, and two such runs
beside other heavy work fail tests that pass alone. The gate's `heavy-gate.json` on
PATH names how to start it; the suite then runs under the gate's `run` with the kind
`.heavy-gate.toml` declares, and the worker count K the gate grants reaches
`tools/parallel_tests.py` as `--jobs`. A run that finds no room exits 75 with the
gate's reason, at once in an agent's session, where `HEAVY_GATE_WAIT=1` waits instead.
Without the gate, on any system, the suite runs directly with the runner's default.

The Rust workspace's gates follow: `cargo fmt --check`, `cargo clippy` with warnings
denied and `cargo test`, whose conformance suite runs this source tree's Python
reference (`relkit-reference`, with the interpreter running this check) as the relkit
under test with the reference's ledger. Then `relkit`, the Rust implementation, is
built and the conformance cases run a second time against it with the Rust ledger,
which lists the cases it does not meet yet. Clippy, the build and the tests go through
the gate as the kind `cargo`, with K as cargo's `--jobs`. A machine without `cargo`
fails the check: it is a requirement. Each gate reports how long it took.

Among the Rust gates, `tools/third_party_licenses.py check` regenerates
THIRD-PARTY-LICENSES.md with cargo-about and fails when the committed file differs, so a
dependency change cannot ship stale license notices. It is here, and not in a workflow
step, because this runner is what the hosted gates and a release's `[release] checks`
both run, in a checkout or a Git-free snapshot of one. Before any gate runs, the check
provisions cargo-about into the engines' cache (`RELKIT_CACHE_DIR`, else the ignored
`.cache/release-kit/`) when it is missing, from its official archive with the digest
that script records; a machine where that fails fails the check, naming the cause,
never skipping the gate.

`--rust` runs only the Rust gates, for a change that touches no Python and for the
hosted release gates and a release's `[release] checks`: the unittest suite, Ruff and the
reference are skipped. The Rust `relkit` is built first and `cargo test` runs the whole
workspace once, the conformance cases against that build with the Rust ledger.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import sys
import tempfile
import time
from collections.abc import Mapping, Sequence
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
import parallel_tests
import third_party_licenses

from releasekit import processes

# A hosted Windows runner has taken about 30 minutes for `cargo test` alone and slows
# Windows PowerShell runs far more than the other shells, so one gate may take an hour.
GATE_TIMEOUT_SECONDS = 7200
TESTS = "tools/parallel_tests.py"
CARGO = "cargo"
#: Where the gate puts the K it grants; a cargo gate without the gate drops the word.
CARGO_JOBS = "--jobs={k}"
#: The conformance cases against the Rust implementation, after it is built. The run
#: selects the whole workspace, as `cargo test` does, so Cargo resolves the same
#: dependency features and reuses that build instead of compiling the suite again.
RUST_BUILD = [CARGO, "build", "-p", "relkit", "--bin", "relkit", CARGO_JOBS]
RUST_SUITE = [CARGO, "test", "--workspace", "--test", "cases", CARGO_JOBS]
#: `--rust`'s one test run: the whole workspace, the conformance cases against the built
#: Rust `relkit`, so the reference never runs.
RUST_TESTS = [CARGO, "test", "--workspace", CARGO_JOBS]
#: The license notices of the Rust `relkit`, regenerated and compared with the committed file.
NOTICES = ["tools/third_party_licenses.py", "check"]
GATES = (
    # Same discovery, same tests, spread over processes; see tools/parallel_tests.py.
    [TESTS],
    ["-m", "ruff", "check", "src", "tests", "tools"],
    ["-m", "ruff", "format", "--check", "src", "tests", "tools"],
    [CARGO, "fmt", "--check"],
    NOTICES,
    [CARGO, "clippy", "--all-targets", CARGO_JOBS, "--", "-D", "warnings"],
    [CARGO, "test", CARGO_JOBS],
    RUST_BUILD,
    RUST_SUITE,
)
#: The gates `--rust` runs: the Rust ones, with the build before the one test run.
RUST_GATES = (
    [CARGO, "fmt", "--check"],
    NOTICES,
    [CARGO, "clippy", "--all-targets", CARGO_JOBS, "--", "-D", "warnings"],
    RUST_BUILD,
    RUST_TESTS,
)
#: The file beside the gate's entry points that names how to start it without a shell.
HEAVY_GATE_ENTRY = "heavy-gate.json"
HEAVY_GATE_PROTOCOL = 1
#: The kind `.heavy-gate.toml` declares for the test suite.
HEAVY_GATE_KIND = "tests"
#: The kind `.heavy-gate.toml` declares for cargo builds and tests, and the K it asks for.
CARGO_KIND = "cargo"
CARGO_WANT = 8
#: The gate's exit code for a run it found no room for; the runner never exits with it.
HEAVY_GATE_NO_ROOM = 75
#: The conformance suite's executable under test, and the Python the reference shim runs.
UNDER_TEST = "RELKIT_UNDER_TEST"
UNDER_TEST_PYTHON = "RELKIT_UNDER_TEST_PYTHON"
#: The ledger, in `crates/conformance/ledgers/`, of what an implementation does not meet.
LEDGER = "RELKIT_CONFORMANCE_LEDGER"


def temporary_directory() -> str:
    """A temp directory with no link in its path, because the suite writes service paths.

    `storage.checked` deliberately refuses a service path whose components include a
    link, and macOS puts the standard temp directory behind `/var -> /private/var`.
    Fixtures that treat a temp directory as a project root would therefore fail there
    for a reason that has nothing to do with the code under test, which is exactly how
    a suite comes to have never run on one of its supported platforms.
    """
    return str(Path(tempfile.gettempdir()).resolve())


def heavy_gate(environment: Mapping[str, str]) -> list[str] | None:
    """The command line that starts the installed heavy-process gate, or None.

    The first `heavy-gate.json` on PATH decides. One that cannot be used is reported
    and the tests run without the gate, as the gate itself does when it fails: the
    gate decides when heavy work runs, never whether it can.
    """
    for directory in environment.get("PATH", "").split(os.pathsep):
        if not directory.strip():
            continue
        entry = Path(directory) / HEAVY_GATE_ENTRY
        if not entry.is_file():
            continue
        try:
            document = json.loads(entry.read_text(encoding="utf-8"))
        except (OSError, ValueError) as error:
            print(
                f"check: {entry} cannot be read ({error}); tests run without the gate", flush=True
            )
            return None
        argv = document.get("argv") if isinstance(document, dict) else None
        if (
            not isinstance(document, dict)
            or document.get("protocol") != HEAVY_GATE_PROTOCOL
            or not isinstance(argv, list)
            or not argv
            or not all(isinstance(word, str) and word for word in argv)
        ):
            print(
                f"check: {entry} names no protocol {HEAVY_GATE_PROTOCOL} gate command; "
                "tests run without the gate",
                flush=True,
            )
            return None
        return argv
    return None


def cargo(environment: Mapping[str, str]) -> str | None:
    """The `cargo` executable on the gates' PATH, or None."""
    return shutil.which(CARGO, path=environment.get("PATH", ""))


def direct(arguments: Sequence[str], environment: Mapping[str, str]) -> list[str]:
    """The command line of one gate run without the heavy-process gate."""
    if arguments[:1] == [CARGO]:
        return [
            cargo(environment) or CARGO,
            *(word for word in arguments[1:] if word != CARGO_JOBS),
        ]
    return [sys.executable, *arguments]


def command(arguments: Sequence[str], environment: Mapping[str, str]) -> list[str]:
    """The command line of one gate: the heavy ones through the heavy-process gate if any."""
    if arguments[:1] == [CARGO] and CARGO_JOBS in arguments:
        if (gate := heavy_gate(environment)) is None:
            return direct(arguments, environment)
        return [
            *gate,
            "run",
            "--kind",
            CARGO_KIND,
            "--want",
            str(CARGO_WANT),
            "--",
            cargo(environment) or CARGO,
            *arguments[1:],
        ]
    if arguments[:1] != [TESTS] or (gate := heavy_gate(environment)) is None:
        return direct(arguments, environment)
    return [
        *gate,
        "run",
        "--kind",
        HEAVY_GATE_KIND,
        "--want",
        str(parallel_tests.default_jobs()),
        "--",
        sys.executable,
        *arguments,
        # The gate replaces `{k}` with the K it granted.
        "--jobs={k}",
    ]


def built(environment: Mapping[str, str], name: str) -> Path:
    """The debug executable `name` in the target directory `CARGO_TARGET_DIR` names
    (relative to this root) or `target/`."""
    target = Path(environment.get("CARGO_TARGET_DIR") or "target")
    executable = f"{name}.exe" if sys.platform == "win32" else name
    return (target if target.is_absolute() else ROOT / target) / "debug" / executable


def conformance(environment: Mapping[str, str]) -> dict[str, str]:
    """What `cargo test` adds: the Python reference as the conformance suite's relkit.

    `cargo test` builds the shim before the suite starts. The reference runs under the
    interpreter running this check, so a result names one Python.
    """
    return {
        UNDER_TEST: str(built(environment, "relkit-reference")),
        UNDER_TEST_PYTHON: sys.executable,
        LEDGER: "reference",
    }


def rust_conformance(environment: Mapping[str, str]) -> dict[str, str]:
    """What a suite run against Rust adds: the built Rust `relkit` and its ledger."""
    return {UNDER_TEST: str(built(environment, "relkit")), LEDGER: "rust"}


def gate_environment(arguments: Sequence[str], environment: Mapping[str, str]) -> dict[str, str]:
    """The environment one gate runs with: a conformance run names its relkit and ledger."""
    if list(arguments) in (RUST_SUITE, RUST_TESTS):
        return {**environment, **rust_conformance(environment)}
    if list(arguments[:2]) == [CARGO, "test"]:
        return {**environment, **conformance(environment)}
    return dict(environment)


def selected(rust_only: bool) -> tuple[list[str], ...]:
    """The gates a run executes: all of them, or with `--rust` only the Rust ones."""
    return RUST_GATES if rust_only else GATES


def main(argv: Sequence[str] = ()) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0], allow_abbrev=False)
    parser.add_argument(
        "--rust",
        action="store_true",
        help="run only the Rust gates, without the reference, for a change that touches no Python",
    )
    options = parser.parse_args(list(argv))
    gates = selected(options.rust)
    scratch = temporary_directory()
    if scratch != tempfile.gettempdir():
        print(f"check: temp directory canonicalized to {scratch}", flush=True)
    # An exact import path and temp directory, not inherited ones: a gate must not
    # depend on the operator's profile to decide what it imports or where it writes.
    environment = {
        **os.environ,
        "PYTHONPATH": str(ROOT / "src"),
        "TMPDIR": scratch,
        "TEMP": scratch,
        "TMP": scratch,
    }
    if any(arguments[:1] == [CARGO] for arguments in gates) and cargo(environment) is None:
        print(
            "check: cargo is not on PATH. The Rust gates are part of this check: install "
            "rustup, which reads the toolchain rust-toolchain.toml pins, and run again",
            flush=True,
        )
        return 1
    if NOTICES in gates:
        try:
            third_party_licenses.resolve(ROOT, download=True)
        except (third_party_licenses.Unavailable, OSError) as error:
            print(
                f"check: cargo-about, which the license notices gate runs, cannot be "
                f"provisioned: {error}. `python tools/third_party_licenses.py provision` "
                "retries the download",
                flush=True,
            )
            return 1
    for arguments in gates:
        argv = command(arguments, environment)
        gated = argv != direct(arguments, environment)
        kind = CARGO_KIND if arguments[:1] == [CARGO] else HEAVY_GATE_KIND
        through = f" through the heavy-process gate, kind {kind}" if gated else ""
        program = CARGO if arguments[:1] == [CARGO] else "python"
        words = arguments[1:] if arguments[:1] == [CARGO] else arguments
        print(f"check: {program} {' '.join(words)}{through}", flush=True)
        started = time.monotonic()
        # Relay cancellation so a nested cleanup failure reaches the check owner.
        completed = processes.run(
            argv,
            cwd=ROOT,
            env=gate_environment(arguments, environment),
            check=False,
            timeout=GATE_TIMEOUT_SECONDS,
        )
        print(
            f"check: {program} {' '.join(words)}: exit {completed.returncode} after "
            f"{time.monotonic() - started:.1f}s",
            flush=True,
        )
        if completed.returncode == HEAVY_GATE_NO_ROOM and gated:
            print(
                f"check: the heavy-process gate found no room for kind {kind} (its reason is "
                "above); run again later, or set HEAVY_GATE_WAIT=1 to wait for room",
                flush=True,
            )
        if completed.returncode != 0:
            return completed.returncode
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
