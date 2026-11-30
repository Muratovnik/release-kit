"""`tools/third_party_licenses.py`: the pinned cargo-about and the freshness check.

A stand-in cargo-about writes chosen bytes to its `--output-file`; the real one runs in
the gate itself (`tools/check.py`), never here, and nothing here downloads.
"""

import contextlib
import io
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import third_party_licenses as notices

STAND_IN = """
import sys
from pathlib import Path
arguments = sys.argv[1:]
output = Path(arguments[arguments.index("--output-file") + 1])
source = Path(__file__).with_name("generated")
if not source.exists():
    raise SystemExit(3)
output.write_bytes(source.read_bytes())
"""


class ThirdPartyLicensesTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="third party licenses ")
        self.addCleanup(temporary.cleanup)
        self.folder = Path(temporary.name).resolve()
        self.root = self.folder / "root"
        self.root.mkdir()
        self.tool = self.folder / "tool"
        self.tool.mkdir()
        (self.tool / "cargo-about.py").write_text(STAND_IN, encoding="utf-8")
        self.cargo_about = [sys.executable, str(self.tool / "cargo-about.py")]

    def generates(self, data: bytes):
        (self.tool / "generated").write_bytes(data)

    def commit(self, data: bytes):
        (self.root / notices.NOTICES).write_bytes(data)

    def check(self):
        output, errors = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(output), contextlib.redirect_stderr(errors):
            code = notices.check(self.cargo_about, self.root)
        return code, output.getvalue() + errors.getvalue()

    def test_a_committed_file_equal_to_a_fresh_generation_passes(self):
        self.generates(b"# Third-party licenses\n\nMIT\n")
        self.commit(b"# Third-party licenses\n\nMIT\n")
        code, output = self.check()
        self.assertEqual(0, code, output)
        self.assertIn("is current", output)

    def test_a_stale_file_fails_and_names_the_line_and_how_to_regenerate(self):
        self.generates(b"# Third-party licenses\n\n- zip 9.8.2\n")
        self.commit(b"# Third-party licenses\n\n- zip 9.8.1\n")
        code, output = self.check()
        self.assertEqual(1, code)
        self.assertIn(notices.GENERATE, output)
        self.assertIn("-- zip 9.8.1", output)
        self.assertIn("+- zip 9.8.2", output)

    def test_line_endings_alone_make_the_file_stale(self):
        self.generates(b"MIT\n")
        self.commit(b"MIT\r\n")
        code, _ = self.check()
        self.assertEqual(1, code)

    def test_a_missing_committed_file_fails(self):
        self.generates(b"MIT\n")
        code, output = self.check()
        self.assertEqual(1, code)
        self.assertIn(f"{notices.NOTICES} is missing", output)

    def test_a_failing_cargo_about_fails_the_check(self):
        self.commit(b"MIT\n")
        code, output = self.check()
        self.assertEqual(1, code)
        self.assertIn("cargo-about failed with exit 3", output)

    def test_without_a_provisioned_copy_resolve_names_the_provision_command(self):
        for key in notices.CARGO_ABOUT.assets:
            with self.subTest(key=key), self.assertRaises(notices.Unavailable) as raised:
                notices.resolve(self.root, download=False, key=key)
            self.assertIn(notices.PROVISION, str(raised.exception))

    def test_an_archive_with_another_digest_is_refused_and_not_kept(self):
        def download(url, destination):
            self.assertTrue(url.startswith("https://github.com/EmbarkStudios/cargo-about/"))
            destination.write_bytes(b"not the release archive")

        key = ("linux", "x64")
        with (
            patch.object(notices.toolchain, "_download", download),
            self.assertRaises(notices.Unavailable) as raised,
        ):
            notices.resolve(self.root, download=True, key=key)
        self.assertIn(
            f"not the recorded {notices.CARGO_ABOUT.assets[key].sha256}", str(raised.exception)
        )
        self.assertEqual([], list(notices.cache_directory(self.root).iterdir()))

    def test_a_platform_without_a_release_archive_is_named(self):
        with self.assertRaises(notices.Unavailable) as raised:
            notices.resolve(self.root, download=True, key=("darwin", "x64"))
        self.assertIn("publishes no archive for darwin-x64", str(raised.exception))

    def test_the_pins_are_the_releases_archives_for_the_gates_runners(self):
        self.assertEqual(
            {
                ("darwin", "arm64"),
                ("linux", "arm64"),
                ("linux", "x64"),
                ("windows", "arm64"),
                ("windows", "x64"),
            },
            set(notices.CARGO_ABOUT.assets),
        )
        for asset in notices.CARGO_ABOUT.assets.values():
            self.assertTrue(
                asset.filename.startswith(f"cargo-about-{notices.CARGO_ABOUT.version}-")
            )
            for digest in (asset.sha256, asset.executable_sha256):
                self.assertRegex(digest, r"^[0-9a-f]{64}$")

    def test_cargo_about_reads_the_targets_dist_builds(self):
        about = tomllib.loads((ROOT / notices.CONFIG).read_text(encoding="utf-8"))
        dist = tomllib.loads((ROOT / "dist-workspace.toml").read_text(encoding="utf-8"))
        self.assertEqual(dist["dist"]["targets"], about["targets"])
        self.assertTrue(about["ignore-dev-dependencies"])
        self.assertIn(notices.NOTICES, dist["dist"]["include"])


if __name__ == "__main__":
    unittest.main()
