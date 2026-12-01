"""`tools/check.py` and a machine's heavy-process gate: through it where it is, without it else.

A stand-in gate speaks the gate's protocol 1 as far as `check.py` uses it: its
`heavy-gate.json` names a command line, its `run` replaces `{k}` in COMMAND with the
K it grants and exits with COMMAND's code, or exits 75 without starting COMMAND when
it finds no room. The real gate is never started here.
"""

import contextlib
import io
import json
import os
import shutil
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import check
import parallel_tests

GATE = """
import json, subprocess, sys
from pathlib import Path
here = Path(__file__).parent
with (here / "gate-calls.jsonl").open("a", encoding="utf-8") as log:
    log.write(json.dumps(sys.argv[1:]) + "\\n")
if (here / "no-room").exists():
    raise SystemExit(75)
command = sys.argv[sys.argv.index("--") + 1 :]
raise SystemExit(subprocess.call([word.replace("{k}", "3") for word in command]))
"""

RUNNER = """
import json, sys
from pathlib import Path
with (Path(__file__).parent / "runner-calls.jsonl").open("a", encoding="utf-8") as log:
    log.write(json.dumps(sys.argv[1:]) + "\\n")
"""


class CheckHeavyGateTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="check heavy gate ")
        self.addCleanup(temporary.cleanup)
        self.folder = Path(temporary.name).resolve()
        self.bin = self.folder / "bin"
        self.bin.mkdir()
        (self.bin / "gate.py").write_text(GATE, encoding="utf-8")
        self.runner = self.folder / "runner.py"
        self.runner.write_text(RUNNER, encoding="utf-8")
        self.empty = self.folder / "empty"
        self.empty.mkdir()

    def install(self, document):
        text = document if isinstance(document, str) else json.dumps(document)
        (self.bin / "heavy-gate.json").write_text(text, encoding="utf-8")

    def install_gate(self):
        self.install({"protocol": 1, "argv": [sys.executable, str(self.bin / "gate.py")]})

    def calls(self, name):
        path = (self.bin if name == "gate" else self.folder) / f"{name}-calls.jsonl"
        if not path.is_file():
            return []
        return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]

    def check(self, *other_gates, argv=()):
        """Run `check.main` with the stand-in runner as the test suite and this PATH.

        The full run is the runner and `other_gates`; `--rust` runs `other_gates` alone.
        """
        tests = str(self.runner)
        output = io.StringIO()
        path = os.pathsep.join((str(self.empty), str(self.bin)))
        with (
            patch.object(check, "TESTS", tests),
            patch.object(check, "GATES", ([tests], *other_gates)),
            patch.object(check, "RUST_GATES", tuple(other_gates)),
            patch.dict(os.environ, {"PATH": path}),
            contextlib.redirect_stdout(output),
        ):
            code = check.main(argv)
        return code, output.getvalue()

    def test_without_a_gate_the_suite_runs_directly_with_the_runners_default(self):
        for environment in ({"PATH": str(self.empty)}, {"PATH": ""}, {}):
            with self.subTest(environment=environment):
                self.assertEqual(
                    [sys.executable, check.TESTS], check.command([check.TESTS], environment)
                )

    def test_the_suite_runs_under_the_gate_and_gets_the_k_it_grants(self):
        self.install_gate()
        ruff_stand_in = ["-c", "pass"]
        code, output = self.check(ruff_stand_in)
        self.assertEqual(0, code, output)
        # K reaches the runner as its worker count, and nothing else of its line changed.
        self.assertEqual([["--jobs=3"]], self.calls("runner"))
        [gate_call] = self.calls("gate")
        separator = gate_call.index("--")
        self.assertEqual(
            ["run", "--kind", "tests", "--want", str(parallel_tests.default_jobs())],
            gate_call[:separator],
        )
        self.assertEqual(
            [sys.executable, str(self.runner), "--jobs={k}"], gate_call[separator + 1 :]
        )
        self.assertIn("through the heavy-process gate, kind tests", output)
        # Only the test suite is heavy: the lint gates never reach the gate.
        self.assertEqual(1, len(self.calls("gate")))

    def test_no_room_ends_the_check_with_the_gates_code_and_says_how_to_wait(self):
        self.install_gate()
        (self.bin / "no-room").write_text("", encoding="utf-8")
        marker = self.folder / "later-gate-ran"
        code, output = self.check(["-c", f"open({str(marker)!r}, 'w').close()"])
        self.assertEqual(check.HEAVY_GATE_NO_ROOM, code)
        self.assertEqual([], self.calls("runner"))
        self.assertFalse(marker.exists(), "a refused suite must end the check")
        self.assertIn("HEAVY_GATE_WAIT=1", output)

    def test_a_failing_suite_under_the_gate_fails_the_check(self):
        self.install_gate()
        self.runner.write_text(RUNNER + "raise SystemExit(1)\n", encoding="utf-8")
        code, output = self.check()
        self.assertEqual(1, code)
        self.assertNotIn("HEAVY_GATE_WAIT", output)

    def test_an_unusable_gate_entry_runs_the_suite_without_the_gate(self):
        unusable = {
            "not json": "{",
            "another protocol": {"protocol": 2, "argv": [sys.executable, "gate.py"]},
            "no command line": {"protocol": 1, "argv": []},
            "not an object": [1],
        }
        environment = {"PATH": str(self.bin)}
        for name, document in unusable.items():
            with self.subTest(name):
                self.install(document)
                output = io.StringIO()
                with contextlib.redirect_stdout(output):
                    argv = check.command([check.TESTS], environment)
                self.assertEqual([sys.executable, check.TESTS], argv)
                self.assertIn("tests run without the gate", output.getvalue())

    def test_the_first_gate_entry_on_path_decides(self):
        self.install_gate()
        second = self.folder / "second"
        second.mkdir()
        (second / "heavy-gate.json").write_text('{"protocol": 1, "argv": ["other"]}', "utf-8")
        environment = {"PATH": os.pathsep.join((str(self.empty), str(self.bin), str(second)))}
        argv = check.command([check.TESTS], environment)
        self.assertEqual([sys.executable, str(self.bin / "gate.py"), "run"], argv[:3])

    def fake_cargo(self) -> str:
        """An executable named `cargo` in the stand-in gate's directory; never started."""
        path = self.bin / ("cargo.exe" if sys.platform == "win32" else "cargo")
        path.write_text("", encoding="utf-8")
        path.chmod(0o755)
        found = shutil.which("cargo", path=str(self.bin))
        self.assertIsNotNone(found)
        return found

    def test_cargo_builds_go_through_the_gate_as_kind_cargo_with_k_as_jobs(self):
        self.install_gate()
        cargo = self.fake_cargo()
        environment = {"PATH": str(self.bin)}
        for arguments in (
            [check.CARGO, "test", check.CARGO_JOBS],
            [check.CARGO, "clippy", "--all-targets", check.CARGO_JOBS, "--", "-D", "warnings"],
        ):
            with self.subTest(arguments=arguments):
                argv = check.command(arguments, environment)
                separator = argv.index("--")
                self.assertEqual(
                    ["run", "--kind", "cargo", "--want", str(check.CARGO_WANT)],
                    argv[2:separator],
                )
                self.assertEqual([cargo, *arguments[1:]], argv[separator + 1 :])

    def test_without_a_gate_cargo_runs_directly_with_its_own_job_count(self):
        cargo = self.fake_cargo()
        argv = check.command(
            [check.CARGO, "clippy", "--all-targets", check.CARGO_JOBS, "--", "-D", "warnings"],
            {"PATH": str(self.bin)},
        )
        self.assertEqual([cargo, "clippy", "--all-targets", "--", "-D", "warnings"], argv)

    def test_cargo_fmt_is_not_heavy_and_never_reaches_the_gate(self):
        self.install_gate()
        cargo = self.fake_cargo()
        argv = check.command([check.CARGO, "fmt", "--check"], {"PATH": str(self.bin)})
        self.assertEqual([cargo, "fmt", "--check"], argv)

    def test_a_missing_cargo_fails_the_check_before_any_gate_runs(self):
        code, output = self.check([check.CARGO, "fmt", "--check"])
        self.assertEqual(1, code)
        self.assertIn("cargo is not on PATH", output)
        self.assertEqual([], self.calls("runner"))

    def test_cargo_about_is_provisioned_before_any_gate_runs_and_its_failure_fails(self):
        self.fake_cargo()
        failed = check.third_party_licenses.Unavailable("no route to github.com")
        with patch.object(check.third_party_licenses, "resolve", side_effect=failed) as resolve:
            code, output = self.check([check.CARGO, "fmt", "--check"], check.NOTICES)
        resolve.assert_called_once_with(check.ROOT, download=True)
        self.assertEqual(1, code)
        self.assertIn("cargo-about, which the license notices gate runs, cannot be", output)
        self.assertIn("no route to github.com", output)
        self.assertEqual([], self.calls("runner"))

    def test_the_license_notices_run_under_this_python_without_the_heavy_gate(self):
        self.install_gate()
        self.assertEqual(
            [sys.executable, "tools/third_party_licenses.py", "check"],
            check.command(check.NOTICES, {"PATH": str(self.bin)}),
        )

    def test_the_conformance_suite_tests_this_trees_reference_under_this_python(self):
        name = "relkit-reference.exe" if sys.platform == "win32" else "relkit-reference"
        outside = self.folder / "elsewhere"
        for target, expected in (
            (None, ROOT / "target" / "debug" / name),
            ("build/rust", ROOT / "build" / "rust" / "debug" / name),
            (str(outside), outside / "debug" / name),
        ):
            with self.subTest(target=target):
                environment = {} if target is None else {"CARGO_TARGET_DIR": target}
                added = check.conformance(environment)
                self.assertEqual(str(expected), added[check.UNDER_TEST])
                self.assertEqual(sys.executable, added[check.UNDER_TEST_PYTHON])
                self.assertEqual("reference", added[check.LEDGER])

    def test_the_second_suite_run_tests_the_built_rust_relkit_with_its_ledger(self):
        name = "relkit.exe" if sys.platform == "win32" else "relkit"
        environment = {"CARGO_TARGET_DIR": "build/rust", "KEPT": "1"}
        rust = check.gate_environment(check.RUST_SUITE, environment)
        self.assertEqual(str(ROOT / "build" / "rust" / "debug" / name), rust[check.UNDER_TEST])
        self.assertEqual("rust", rust[check.LEDGER])
        self.assertEqual("1", rust["KEPT"])
        self.assertEqual(rust, check.gate_environment(check.RUST_TESTS, environment))
        reference = check.gate_environment([check.CARGO, "test", check.CARGO_JOBS], environment)
        self.assertEqual("reference", reference[check.LEDGER])
        self.assertEqual(environment, check.gate_environment([check.CARGO, "fmt"], environment))
        # The binary is built before the run that tests it.
        self.assertLess(check.GATES.index(check.RUST_BUILD), check.GATES.index(check.RUST_SUITE))
        rust_gates = check.RUST_GATES
        self.assertLess(rust_gates.index(check.RUST_BUILD), rust_gates.index(check.RUST_TESTS))

    def test_rust_mode_runs_the_rust_gates_and_never_the_reference(self):
        self.assertEqual(check.GATES, check.selected(rust_only=False))
        rust = check.selected(rust_only=True)
        self.assertEqual(
            [
                "cargo fmt",
                "tools/third_party_licenses.py check",
                "cargo clippy",
                "cargo build",
                "cargo test",
            ],
            [" ".join(gate[:2]) for gate in rust],
        )
        # Each Rust gate of the full run is here, but the two suite runs are one.
        for gate in check.GATES:
            if gate[:1] == [check.CARGO] and gate[1] != "test" or gate == check.NOTICES:
                self.assertIn(gate, rust)
        for gate in rust:
            ledger = check.gate_environment(gate, {}).get(check.LEDGER)
            self.assertIn(ledger, (None, "rust"), gate)
        # From the command line: the unittest suite does not start.
        code, output = self.check(argv=["--rust"])
        self.assertEqual(0, code, output)
        self.assertEqual([], self.calls("runner"))
        code, output = self.check()
        self.assertEqual(0, code, output)
        self.assertEqual(1, len(self.calls("runner")))

    def test_the_rules_file_declares_the_kind_check_runs_cargo_as(self):
        rules = tomllib.loads((ROOT / ".heavy-gate.toml").read_text(encoding="utf-8"))
        [kind] = [kind for kind in rules["kind"] if kind["name"] == check.CARGO_KIND]
        self.assertLessEqual(kind["workers"]["min"], check.CARGO_WANT)
        self.assertGreaterEqual(kind["workers"]["max"], check.CARGO_WANT)
        heavy = [" ".join(gate[:2]) for gate in check.GATES if check.CARGO_JOBS in gate]
        self.assertEqual(["cargo clippy", "cargo test", "cargo build", "cargo test"], heavy)
        for prefix in heavy:
            self.assertIn(prefix, kind["commands"])
        for gate in check.RUST_GATES:
            if check.CARGO_JOBS in gate:
                self.assertIn(" ".join(gate[:2]), kind["commands"])
        self.assertEqual(check.CARGO_JOBS, kind["suggest"])

    def test_the_rules_file_declares_the_kind_check_runs_the_suite_as(self):
        rules = tomllib.loads((ROOT / ".heavy-gate.toml").read_text(encoding="utf-8"))
        self.assertEqual(1, rules["schema"])
        [kind] = [kind for kind in rules["kind"] if kind["name"] == check.HEAVY_GATE_KIND]
        # The gate fills `{k}` only for a kind with workers, and clamps the want
        # check.py asks for into [min, max]: max must reach the runner's own ceiling.
        self.assertLessEqual(kind["workers"]["min"], 1)
        self.assertGreaterEqual(kind["workers"]["max"], parallel_tests.MAX_WORKERS)
        # The refusal hook knows a hand-started runner by this prefix and offers it
        # back with the worker count the runner takes.
        self.assertIn(f"python {check.TESTS}", kind["commands"])
        self.assertEqual("--jobs={k}", kind["suggest"])
        self.assertFalse(kind.get("self_gated", False))


if __name__ == "__main__":
    unittest.main()
