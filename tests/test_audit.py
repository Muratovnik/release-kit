from __future__ import annotations

import gzip
import io
import os
import stat
import subprocess
import tempfile
import threading
import unittest
import zipfile
from collections.abc import Sequence
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

from git_fixtures import commit_without_hooks

from releasekit import cli
from releasekit.exposure import audit, rules

LEAK = 'command = "python C:\\\\Users\\\\someone\\\\adapter.py"\n'


def _repository(files: dict[str, str]) -> tempfile.TemporaryDirectory[str]:
    """A real Git repository, because the scan reports on what Git would publish."""
    handle = tempfile.TemporaryDirectory()
    root = Path(handle.name)
    for relative, text in files.items():
        target = root / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8")
    # The repository's own hooks only: a host's global hooks may refuse the very commits
    # these fixtures make on purpose, such as one carrying an AI co-author trailer.
    for arguments in (["init", "-q"], ["config", "core.hooksPath", ".git/hooks"], ["add", "-A"]):
        subprocess.run(["git", *arguments], cwd=root, check=True, capture_output=True)
    return handle


def _commit(root: Path, message: str = "test: fixture") -> None:
    for key, value in (
        ("user.name", "Example Writer"),
        ("user.email", "writer@example.invalid"),
    ):
        subprocess.run(["git", "config", key, value], cwd=root, check=True)
    commit_without_hooks(root, message)


WRITER = ("Example Writer", "writer@example.invalid")
CONTRIBUTOR = ("Outside Contributor", "contributor@example.invalid")
HOST = ("Example Host", "host@example.invalid")
AGENT = ("Codex", "agent@example.invalid")
OWNER = "Example Writer <writer@example.invalid>"
MACHINE_TRAILER = "Co-" + "Authored-By: " + "Clau" + "de <bot@example.invalid>"


def _as(author: tuple[str, str], committer: tuple[str, str]) -> dict[str, str]:
    """The environment of a commit someone other than the configured user makes."""
    return {
        **os.environ,
        "GIT_AUTHOR_NAME": author[0],
        "GIT_AUTHOR_EMAIL": author[1],
        "GIT_COMMITTER_NAME": committer[0],
        "GIT_COMMITTER_EMAIL": committer[1],
    }


def _commit_as(
    root: Path, message: str, *, author: tuple[str, str], committer: tuple[str, str]
) -> None:
    commit_without_hooks(root, message, environment=_as(author, committer))


class ArchivePngTests(unittest.TestCase):
    def test_history_audit_checks_pngs_removed_from_the_current_tree(self):
        dirty = b"\x89PNG\r\n\x1a\n" + b"\x00\x00\x00\x00tEXt\x00\x00\x00\x00"
        policy = (
            "[exposure]\ncheck_secrets = false\ncheck_links = false\nforbid_png_metadata = true\n"
        )
        for packed in (False, True):
            with self.subTest(packed=packed), _repository({"relkit.toml": policy}) as name:
                root = Path(name)
                artifact = root / ("artifact.zip" if packed else "picture.png")
                if packed:
                    with zipfile.ZipFile(artifact, "w") as archive:
                        archive.writestr("picture.png", dirty)
                else:
                    artifact.write_bytes(dirty)
                subprocess.run(["git", "add", "."], cwd=root, check=True)
                _commit(root)
                subprocess.run(["git", "rm", "-q", artifact.name], cwd=root, check=True)
                _commit(root, "test: remove current image")
                with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()) as diagnostics:
                    result = cli.main(["audit", "--history", "--root", str(root), "--no-download"])
                self.assertEqual(1, result)
                self.assertIn("png-metadata", diagnostics.getvalue())
                self.assertEqual([], audit.history_failures(root))
                self.assertEqual(
                    [],
                    audit.history_failures(root, forbid_png_metadata=True, exclude=[artifact.name]),
                )

    def test_png_metadata_is_checked_inside_nested_publication_archives(self):
        clean = b"\x89PNG\r\n\x1a\n" + b"\x00\x00\x00\x00IEND\x00\x00\x00\x00"
        dirty = clean[:8] + b"\x00\x00\x00\x00tEXt\x00\x00\x00\x00" + clean[8:]
        for staged in (False, True):
            for payload, expected in ((clean, True), (dirty, False)):
                with self.subTest(staged=staged, clean=expected), _repository({}) as name:
                    root = Path(name)
                    nested = io.BytesIO()
                    with zipfile.ZipFile(nested, "w", compression=zipfile.ZIP_DEFLATED) as archive:
                        archive.writestr("picture.PNG", payload)
                    with zipfile.ZipFile(root / "artifact.zip", "w") as archive:
                        archive.writestr("nested.zip", nested.getvalue())
                    subprocess.run(["git", "add", "artifact.zip"], cwd=root, check=True)
                    report = audit.scan(root, staged=staged, forbid_png_metadata=True)
                    self.assertEqual(expected, report.ok, report.failures)
                    if not expected:
                        self.assertTrue(
                            any(
                                "png-metadata" in f and "picture.PNG" in f for f in report.failures
                            ),
                            report.failures,
                        )
                    self.assertTrue(audit.scan(root, staged=staged).ok)
                    self.assertTrue(
                        audit.scan(
                            root, staged=staged, forbid_png_metadata=True, exclude=["artifact.zip"]
                        ).ok
                    )


class ScopeTests(unittest.TestCase):
    @unittest.skipIf(os.name == "nt", "Windows filenames cannot contain carriage returns")
    def test_carriage_returns_do_not_alias_line_feeds_in_git_inventories(self):
        private, clean = "carriage\rreturn.md", "carriage\nreturn.md"
        with _repository({private: "SyntheticOwnerWorkflow\n", clean: "public content\n"}) as name:
            root = Path(name)
            for staged in (False, True):
                with self.subTest(staged=staged):
                    report = audit.scan(
                        root, staged=staged, owner_workflows=("SyntheticOwnerWorkflow",)
                    )
                    self.assertEqual(
                        [(private, rules.OWNER_WORKFLOW)],
                        [(finding.path, finding.kind) for finding in report.new],
                    )
            self.assertEqual({private, clean}, set(audit.scannable_paths(root)))
            self.assertEqual({private, clean}, set(audit._tracked_modes(root)))
            self.assertEqual({"A  " + private, "A  " + clean}, set(audit.worktree_changes(root)))
            subprocess.run(
                ["git", "update-index", "--skip-worktree", "--", private], cwd=root, check=True
            )
            (root / private).unlink()
            self.assertEqual({private}, audit._skip_worktree_paths(root))
            self.assertEqual({private, clean}, set(audit.worktree_paths(root)))
            report = audit.scan(root, owner_workflows=("SyntheticOwnerWorkflow",))
            self.assertEqual([private], [finding.path for finding in report.new])

    def test_a_directory_reparse_point_refuses_worktree_traversal(self):
        with _repository({"docs/example.md": "public content\n"}) as name:
            root = Path(name)
            original = Path.lstat

            def information(path):
                result = original(path)
                if path == root / "docs":
                    return SimpleNamespace(st_mode=result.st_mode, st_file_attributes=0x400)
                return result

            with patch.object(Path, "lstat", information):
                with self.assertRaisesRegex(RuntimeError, "junction|reparse"):
                    audit.scan(root)
                self.assertTrue(audit.scan(root, staged=True).ok)

    @unittest.skipUnless(os.name == "nt", "native Windows junction control")
    def test_a_native_junction_refuses_worktree_traversal_but_keeps_staged_scope(self):
        with _repository({"docs/example.md": "public content\n"}) as name:
            root = Path(name)
            private = root / ".git/private-source"
            private.mkdir()
            (private / "example.md").write_text("private content\n", encoding="utf-8")
            (root / "docs/example.md").unlink()
            mount = root / "docs"
            mount.rmdir()
            created = subprocess.run(
                ["cmd", "/c", "mklink", "/J", str(mount), str(private)],
                capture_output=True,
                check=False,
            )
            if created.returncode:
                self.skipTest("junction creation unavailable")
            try:
                with self.assertRaisesRegex(RuntimeError, "junction|reparse"):
                    audit.scan(root)
                self.assertTrue(audit.scan(root, staged=True).ok)
            finally:
                mount.rmdir()

    def test_a_symlink_parent_does_not_hide_a_skipped_index_entry(self):
        with _repository(
            {
                "docs/example.md": "IndexedOwnerWorkflow\n",
                "public/example.md": "public content\n",
            }
        ) as name:
            root = Path(name)
            subprocess.run(
                ["git", "update-index", "--skip-worktree", "docs/example.md"],
                cwd=root,
                check=True,
            )
            (root / "docs/example.md").unlink()
            (root / "docs").rmdir()
            try:
                (root / "docs").symlink_to("public", target_is_directory=True)
            except OSError:
                self.skipTest("symlinks unavailable")

            report = audit.scan(root, owner_workflows=("IndexedOwnerWorkflow",))

            self.assertEqual(
                [("docs/example.md", rules.OWNER_WORKFLOW)],
                [(finding.path, finding.kind) for finding in report.new],
            )

    def test_worktree_does_not_read_through_a_directory_replaced_by_a_symlink(self):
        with _repository({"docs/example.md": "public content\n"}) as name:
            root = Path(name)
            private = root / ".git/private-source"
            private.mkdir()
            (private / "example.md").write_text("SyntheticOwnerWorkflow\n", encoding="utf-8")
            (root / "docs/example.md").unlink()
            (root / "docs").rmdir()
            relative_private = Path("..") / root.name / ".git" / "private-source"
            link = root / "docs"
            try:
                link.symlink_to(relative_private, target_is_directory=True)
            except OSError:
                self.skipTest("symlinks unavailable")

            self.assertTrue(link.is_symlink())
            self.assertEqual(private.resolve(), link.resolve(strict=True))
            self.assertEqual(
                "SyntheticOwnerWorkflow\n",
                (link / "example.md").read_text(encoding="utf-8"),
            )
            self.assertEqual(("docs",), audit.worktree_paths(root))
            report = audit.scan(root, owner_workflows=("SyntheticOwnerWorkflow",))
            self.assertEqual(["docs: escapes-repository"], report.failures)
            self.assertFalse(any(finding.kind == rules.OWNER_WORKFLOW for finding in report.new))
            staged_index_only = audit.scan(
                root,
                staged=True,
                include_candidates=False,
                owner_workflows=("SyntheticOwnerWorkflow",),
            )
            self.assertTrue(staged_index_only.ok, staged_index_only.failures)

    def test_an_unreadable_publication_candidate_fails_closed(self) -> None:
        with (
            _repository({"kept.md": "clean\n"}) as name,
            patch.object(audit, "_payload", side_effect=OSError("fixture")),
        ):
            report = audit.scan(Path(name))

        self.assertFalse(report.ok)
        self.assertEqual(["could not read kept.md"], report.failures)

    def test_an_unstaged_deletion_is_absent_from_the_worktree_boundary(self) -> None:
        with _repository({"gone.md": LEAK}) as name:
            (Path(name) / "gone.md").unlink()
            report = audit.scan(Path(name))

        self.assertTrue(report.ok, report.failures)
        self.assertEqual([], report.unreadable)

    def test_the_same_deletion_does_not_change_the_staged_boundary(self) -> None:
        with _repository({"gone.md": LEAK}) as name:
            (Path(name) / "gone.md").unlink()
            report = audit.scan(Path(name), staged=True, include_candidates=False)

        self.assertEqual(["gone.md: home-directory"], report.failures)

    def test_a_staged_scan_reads_indexed_bytes_in_bounded_batches(self) -> None:
        # One `git show` per tracked file made a staged audit of a thousand-file
        # repository take most of a minute.
        files = {f"docs/{index:03}.md": f"{LEAK}# {index}\n" for index in range(300)}
        with _repository(files) as name:
            root = Path(name)
            for relative in files:
                (root / relative).write_text("clean worktree copy\n", encoding="utf-8")
            shown: list[Sequence[str]] = []
            batches: list[int] = []
            read_bytes, read_blobs = audit._git_bytes, audit._batch_blobs

            def git_bytes(root, arguments):
                if arguments[0] == "show":
                    shown.append(arguments)
                return read_bytes(root, arguments)

            def batch_blobs(root, object_ids):
                batches.append(len(object_ids))
                return read_blobs(root, object_ids)

            with (
                patch.object(audit, "_git_bytes", side_effect=git_bytes),
                patch.object(audit, "_batch_blobs", side_effect=batch_blobs),
            ):
                report = audit.scan(root, staged=True, include_candidates=False)

        self.assertEqual(sorted(f"{path}: home-directory" for path in files), report.failures)
        self.assertEqual([], shown)
        self.assertEqual(300, sum(batches))
        self.assertLessEqual(len(batches), 3)

    def test_a_staged_path_without_a_merged_entry_is_unreadable(self) -> None:
        with _repository({"conflict.md": "clean\n"}) as name:
            root = Path(name)
            blob = subprocess.run(
                ["git", "hash-object", "-w", "conflict.md"],
                cwd=root,
                capture_output=True,
                text=True,
                check=True,
            ).stdout.strip()
            entries = f"0 {'0' * 40}\tconflict.md\n" + "".join(
                f"100644 {blob} {stage}\tconflict.md\n" for stage in (1, 2, 3)
            )
            subprocess.run(
                ["git", "update-index", "--index-info"],
                cwd=root,
                input=entries.encode(),
                check=True,
            )
            report = audit.scan(root, staged=True, include_candidates=False)

        self.assertFalse(report.ok)
        self.assertEqual({"conflict.md"}, set(report.unreadable))

    def test_sparse_checkout_entries_are_read_from_the_index(self) -> None:
        with _repository({"sparse.toml": LEAK}) as name:
            root = Path(name)
            subprocess.run(
                ["git", "update-index", "--skip-worktree", "sparse.toml"],
                cwd=root,
                check=True,
            )
            (root / "sparse.toml").unlink()

            report = audit.scan(root)

        self.assertEqual(["sparse.toml: home-directory"], report.failures)

    def test_an_untracked_unignored_file_is_this_gate_s_business(self) -> None:
        """Uncommitted is not safe. It is one `git add -A` from the history."""
        with _repository({"kept.md": "clean\n"}) as name:
            (Path(name) / "scratch.md").write_text(LEAK, encoding="utf-8")
            report = audit.scan(Path(name))

        self.assertEqual(["scratch.md: home-directory"], report.failures)

    def test_an_ignored_file_is_not(self) -> None:
        with _repository({"kept.md": "clean\n", ".gitignore": "scratch.md\n"}) as name:
            (Path(name) / "scratch.md").write_text(LEAK, encoding="utf-8")
            report = audit.scan(Path(name))

        self.assertTrue(report.ok, report.failures)


class RatchetTests(unittest.TestCase):
    def test_a_new_finding_fails(self) -> None:
        with _repository({"config.toml": LEAK}) as name:
            report = audit.scan(Path(name))

        self.assertFalse(report.ok)
        self.assertEqual(["config.toml: home-directory"], report.failures)

    def test_a_recorded_finding_passes_and_is_reported(self) -> None:
        with _repository({"config.toml": LEAK}) as name:
            report = audit.scan(Path(name), baseline={"config.toml": [rules.HOME_DIRECTORY]})

        self.assertTrue(report.ok, report.failures)
        self.assertEqual([audit.Finding("config.toml", rules.HOME_DIRECTORY)], report.baselined)

    def test_a_second_kind_in_a_recorded_file_still_fails(self) -> None:
        """Recording one finding is not a licence for the next one in the same file."""
        with _repository({"config.toml": LEAK + 'args = ["../neighbour/tool.ps1"]\n'}) as name:
            report = audit.scan(Path(name), baseline={"config.toml": [rules.HOME_DIRECTORY]})

        self.assertEqual(["config.toml: escapes-repository"], report.failures)

    def test_owner_privacy_cannot_be_accepted_as_baseline_debt(self) -> None:
        with _repository({"notes.txt": "OwnerTracker instructions\n"}) as name:
            report = audit.scan(
                Path(name),
                owner_workflows=("OwnerTracker",),
                baseline={"notes.txt": [rules.OWNER_WORKFLOW]},
            )

        self.assertEqual(
            ["notes.txt: owner-workflow (declared by the private owner policy)"], report.failures
        )

    def test_a_record_that_no_longer_matches_fails(self) -> None:
        with _repository({"config.toml": "clean = true\n"}) as name:
            report = audit.scan(Path(name), baseline={"config.toml": [rules.HOME_DIRECTORY]})

        self.assertFalse(report.ok)
        self.assertIn("no longer carries", report.failures[0])

    def test_the_baseline_can_only_shrink(self) -> None:
        """Fixing a finding forces the record to be updated in the same change."""
        with _repository({"config.toml": LEAK}) as name:
            root = Path(name)
            before = audit.scan(root, baseline={"config.toml": [rules.HOME_DIRECTORY]})
            (root / "config.toml").write_text("clean = true\n", encoding="utf-8")
            after = audit.scan(root, baseline={"config.toml": [rules.HOME_DIRECTORY]})
            settled = audit.scan(root, baseline={})

        self.assertTrue(before.ok)
        self.assertFalse(after.ok)
        self.assertTrue(settled.ok, settled.failures)


class PrivateValueTests(unittest.TestCase):
    def test_names_come_from_the_caller(self) -> None:
        with _repository({"README.md": "built on Someservice\n"}) as name:
            without = audit.scan(Path(name))
            with_names = audit.scan(Path(name), names=("Someservice",))

        self.assertTrue(without.ok)
        self.assertEqual(["README.md: private-value"], with_names.failures)

    def test_names_are_case_insensitive_and_cover_paths(self) -> None:
        with _repository({"internalservice/README.md": "clean\n"}) as name:
            report = audit.scan(Path(name), names=("InternalService",))

        self.assertEqual(["internalservice/README.md: private-value"], report.failures)

    def test_provider_contract_is_public_but_owner_data_is_private(self) -> None:
        with _repository(
            {
                "provider.md": "AgentMemory supplies opaque memory references.\n",
                "example.md": "namespace = owner/private-workflow\n",
            }
        ) as name:
            report = audit.scan(Path(name), names=("owner/private-workflow",))

        self.assertEqual(["example.md: private-value"], report.failures)

    def test_a_wrapped_owner_value_is_still_private(self) -> None:
        value = "already holds records, so renaming it would orphan them"
        with _repository(
            {"README.md": "already holds records, so renaming it would\norphan them\n"}
        ) as name:
            report = audit.scan(Path(name), names=(value,))

        self.assertEqual(["README.md: private-value"], report.failures)

    def test_a_clone_without_the_list_does_not_fail_on_records_it_cannot_check(self) -> None:
        """A checkout that has no name list runs the structural rules and stays green."""
        with _repository({"README.md": "built on Someservice\n"}) as name:
            report = audit.scan(Path(name), baseline={"README.md": [rules.DECLARED_NAME]})

        self.assertTrue(report.ok, report.failures)


class ExclusionTests(unittest.TestCase):
    def test_owner_policy_files_cannot_be_excluded_or_baselined(self) -> None:
        for filename in sorted(rules.DEFAULT_PRIVATE_FILES):
            with (
                self.subTest(filename=filename),
                _repository({filename: "# synthetic policy\n"}) as name,
            ):
                root = Path(name)
                for staged in (False, True):
                    for options in (
                        {"exclude": [filename]},
                        {"baseline": {filename: [rules.PRIVATE_PATH]}},
                    ):
                        with self.subTest(staged=staged, options=options):
                            report = audit.scan(root, staged=staged, **options)
                            self.assertTrue(
                                any(f.kind == rules.PRIVATE_PATH for f in report.new),
                                report,
                            )
                _commit(root)
                self.assertTrue(
                    any(
                        "private-path" in f
                        for f in audit.history_failures(root, exclude=[filename])
                    )
                )

    def test_declared_private_paths_keep_structural_adoption_exceptions(self) -> None:
        relative = "fixture-private/settings.txt"
        with _repository({relative: "synthetic fixture\n"}) as name:
            root = Path(name)
            for options in (
                {"exclude": [relative]},
                {"baseline": {relative: [rules.PRIVATE_PATH]}},
            ):
                with self.subTest(options=options):
                    self.assertTrue(
                        audit.scan(root, private_paths=["fixture-private"], **options).ok
                    )

    def test_an_excluded_path_is_not_scanned(self) -> None:
        """A repository must be able to hold a fixture of what its rules detect."""
        with _repository({"tests/fixture.toml": LEAK}) as name:
            report = audit.scan(Path(name), exclude=["tests/*"])

        self.assertTrue(report.ok, report.failures)
        self.assertEqual(["tests/fixture.toml"], report.excluded)

    def test_exclusion_does_not_leave_a_stale_baseline_behind(self) -> None:
        with _repository({"tests/fixture.toml": LEAK}) as name:
            report = audit.scan(
                Path(name),
                exclude=["tests/*"],
                baseline={"tests/fixture.toml": [rules.HOME_DIRECTORY]},
            )

        self.assertTrue(report.ok, report.failures)

    def test_a_path_outside_the_pattern_is_still_scanned(self) -> None:
        with _repository({"tests/fixture.toml": LEAK, "config.toml": LEAK}) as name:
            report = audit.scan(Path(name), exclude=["tests/*"])

        self.assertEqual(["config.toml: home-directory"], report.failures)

    def test_exclusions_never_suppress_private_owner_rules(self) -> None:
        pattern = rules.PrivatePattern(
            name="private-record",
            kind=rules.PERSONAL_DATA,
            expression=r"rec_[0-9]+",
        )
        with _repository({"tests/fixture.txt": "OwnerTracker uses rec_1234\n"}) as name:
            report = audit.scan(
                Path(name),
                exclude=["tests/*"],
                owner_workflows=("OwnerTracker",),
                private_patterns=(pattern,),
            )

        self.assertTrue(any("owner-workflow" in item for item in report.failures), report.failures)
        self.assertTrue(any("personal-data" in item for item in report.failures), report.failures)

    def test_exclusions_and_baselines_never_suppress_external_lfs_content(self) -> None:
        pointer = f"version https://git-lfs.github.com/spec/v1\noid sha256:{'a' * 64}\nsize 123\n"
        with _repository({"tests/asset.bin": pointer}) as name:
            report = audit.scan(
                Path(name),
                exclude=["tests/*"],
                baseline={"tests/asset.bin": [audit.EXTERNAL_CONTENT]},
            )

        self.assertTrue(any("external-content" in item for item in report.failures))

    def test_exclusions_cannot_hide_uninspected_or_invalid_archives(self) -> None:
        for relative, kind in (
            ("tests/private.tar.gz", audit.EXTERNAL_CONTENT),
            ("tests/broken.zip", audit.ARCHIVE_LIMIT),
            ("tests/history.bundle", audit.EXTERNAL_REPOSITORY),
        ):
            with self.subTest(relative=relative), _repository({relative: "opaque\n"}) as name:
                report = audit.scan(
                    Path(name),
                    exclude=["tests/*"],
                    baseline={relative: [kind]},
                )

            self.assertTrue(any(kind in item for item in report.failures), report.failures)

    def test_an_unsupported_archive_cannot_hide_behind_an_innocent_extension(self) -> None:
        with _repository({"asset.bin": "placeholder\n"}) as name:
            root = Path(name)
            (root / "asset.bin").write_bytes(gzip.compress(b"private payload"))

            report = audit.scan(root)

        self.assertTrue(any("external-content" in item for item in report.failures))


class PathTests(unittest.TestCase):
    def test_git_lfs_objects_are_not_silently_treated_as_audited_blobs(self) -> None:
        pointer = f"version https://git-lfs.github.com/spec/v1\noid sha256:{'a' * 64}\nsize 123\n"
        with _repository({"asset.bin": pointer}) as name:
            report = audit.scan(Path(name))

        self.assertTrue(any("external-content" in item for item in report.failures))

    def test_a_staged_gitlink_is_an_unaudited_external_repository(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root)
            commit = subprocess.run(
                ["git", "rev-parse", "HEAD"],
                cwd=root,
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()
            subprocess.run(
                ["git", "update-index", "--add", "--cacheinfo", f"160000,{commit},vendor"],
                cwd=root,
                check=True,
            )

            staged = audit.scan(
                root,
                staged=True,
                include_candidates=False,
                exclude=["vendor"],
                baseline={"vendor": [audit.EXTERNAL_REPOSITORY]},
            )
            _commit(root)
            historical = audit.history_failures(root, exclude=["vendor"])

        self.assertTrue(any("external-repository" in item for item in staged.failures))
        self.assertTrue(any("external-repository" in item for item in historical), historical)

    def test_historical_gitlink_to_unavailable_donor_commit_is_reported(self) -> None:
        with _repository({"donor.txt": "donor content\n"}) as donor_name:
            donor = Path(donor_name)
            _commit(donor)
            donor_commit = subprocess.run(
                ["git", "rev-parse", "HEAD"],
                cwd=donor,
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()

            with _repository({"kept.md": "clean\n"}) as name:
                root = Path(name)
                _commit(root)
                subprocess.run(
                    [
                        "git",
                        "update-index",
                        "--add",
                        "--cacheinfo",
                        f"160000,{donor_commit},vendor",
                    ],
                    cwd=root,
                    check=True,
                )
                _commit(root)

                fsck = subprocess.run(
                    ["git", "fsck", "--strict"],
                    cwd=root,
                    check=False,
                    capture_output=True,
                    text=True,
                )
                failures = audit.history_failures(root)

        self.assertEqual(0, fsck.returncode, fsck.stderr)
        self.assertIn(
            "history vendor: external-repository (Git submodule content is not audited)",
            failures,
        )

    def test_staged_git_symlink_target_cannot_leave_the_repository(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            blob = subprocess.run(
                ["git", "hash-object", "-w", "--stdin"],
                cwd=root,
                input="../outside/private.txt",
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()
            subprocess.run(
                ["git", "update-index", "--add", "--cacheinfo", f"120000,{blob},link"],
                cwd=root,
                check=True,
            )

            report = audit.scan(root, staged=True, include_candidates=False)

        self.assertTrue(
            any("escapes-repository" in item for item in report.failures), report.failures
        )

    def test_a_worktree_file_replacing_an_index_symlink_is_scanned_as_a_file(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            blob = subprocess.run(
                ["git", "hash-object", "-w", "--stdin"],
                cwd=root,
                input="../outside/private.txt",
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()
            subprocess.run(
                ["git", "update-index", "--add", "--cacheinfo", f"120000,{blob},link"],
                cwd=root,
                check=True,
            )
            (root / "link").write_text("ordinary file\n", encoding="utf-8")

            report = audit.scan(root)

        self.assertTrue(report.ok, report.failures)

    def test_a_symlink_target_that_stays_inside_the_repository_is_portable(self) -> None:
        self.assertFalse(audit._symlink_target_escapes("docs/link", b"../src/module.py"))

    def test_utf16_owner_values_are_scanned(self) -> None:
        payload = "SECRET OWNER VALUE".encode("utf-16")

        details = audit._payload_details(
            "notes.txt",
            payload,
            names=("SECRET OWNER VALUE",),
            owner_workflows=(),
            private_patterns=(),
            forbidden_suffixes=(),
            private_paths=(),
            private_files=(),
            private_suffixes=(),
            allowed_users=(),
            forbid_ai_attribution=False,
            forbid_internal_planning=False,
            forbid_machine_observations=False,
            providers={},
            inspect_archives=False,
        )

        self.assertIn(rules.DECLARED_NAME, details)

    def test_ascii_private_values_inside_non_utf_binary_are_scanned(self) -> None:
        details = audit._payload_details(
            "artifact.bin",
            b"\xff\x80prefix SECRET OWNER VALUE suffix\x00\xfe",
            names=("SECRET OWNER VALUE",),
            owner_workflows=(),
            private_patterns=(),
            forbidden_suffixes=(),
            private_paths=(),
            private_files=(),
            private_suffixes=(),
            allowed_users=(),
            forbid_ai_attribution=False,
            forbid_internal_planning=False,
            forbid_machine_observations=False,
            providers={},
            inspect_archives=False,
        )

        self.assertIn(rules.DECLARED_NAME, details)

    def test_utf16_without_a_bom_is_scanned_when_the_byte_lanes_identify_it(self) -> None:
        payload = "SECRET OWNER VALUE".encode("utf-16-le")

        details = audit._payload_details(
            "notes.txt",
            payload,
            names=("SECRET OWNER VALUE",),
            owner_workflows=(),
            private_patterns=(),
            forbidden_suffixes=(),
            private_paths=(),
            private_files=(),
            private_suffixes=(),
            allowed_users=(),
            forbid_ai_attribution=False,
            forbid_internal_planning=False,
            forbid_machine_observations=False,
            providers={},
            inspect_archives=False,
        )

        self.assertIn(rules.DECLARED_NAME, details)

    def test_utf32_without_a_bom_is_scanned_when_the_byte_lanes_identify_it(self) -> None:
        for encoding in ("utf-32-le", "utf-32-be"):
            with self.subTest(encoding=encoding):
                payload = "SECRET OWNER VALUE".encode(encoding)
                details = audit._payload_details(
                    "notes.txt",
                    payload,
                    names=("SECRET OWNER VALUE",),
                    owner_workflows=(),
                    private_patterns=(),
                    forbidden_suffixes=(),
                    private_paths=(),
                    private_files=(),
                    private_suffixes=(),
                    allowed_users=(),
                    forbid_ai_attribution=False,
                    forbid_internal_planning=False,
                    forbid_machine_observations=False,
                    providers={},
                    inspect_archives=False,
                )

                self.assertIn(rules.DECLARED_NAME, details)

    def test_a_forbidden_extension_is_reported_even_when_unreadable_as_text(self) -> None:
        with _repository({"placeholder.md": "x\n"}) as name:
            root = Path(name)
            (root / "store.sqlite3").write_bytes(b"\x00\x01binary\xff")
            subprocess.run(["git", "add", "-A"], cwd=root, check=True, capture_output=True)
            report = audit.scan(root)

        self.assertEqual(["store.sqlite3: forbidden-kind"], report.failures)

    def test_staged_scan_reads_the_index_not_a_cleaner_worktree_copy(self) -> None:
        with _repository({"config.toml": LEAK}) as name:
            root = Path(name)
            (root / "config.toml").write_text("clean = true\n", encoding="utf-8")
            report = audit.scan(root, staged=True)

        self.assertEqual(["config.toml: home-directory"], report.failures)

    def test_png_metadata_can_be_forbidden_once_for_all_fixtures(self) -> None:
        with _repository({"placeholder.md": "x\n"}) as name:
            root = Path(name)
            payload = b"\x89PNG\r\n\x1a\n" + b"\x00\x00\x00\x00tEXt" + b"\x00\x00\x00\x00"
            (root / "fixture.png").write_bytes(payload)
            subprocess.run(["git", "add", "fixture.png"], cwd=root, check=True)
            report = audit.scan(root, forbid_png_metadata=True, staged=True)

        self.assertEqual(["fixture.png: png-metadata (PNG tEXt chunk)"], report.failures)

    def test_a_truncated_png_says_so_instead_of_naming_a_metadata_chunk(self) -> None:
        # The owner action differs: one file has metadata to strip, the other is
        # damaged and nothing can be concluded about it.
        with _repository({"placeholder.md": "x\n"}) as name:
            root = Path(name)
            (root / "fixture.png").write_bytes(
                b"\x89PNG\r\n\x1a\n" + b"\x00\x00\x10\x00IDAT" + b"\x00" * 8
            )
            subprocess.run(["git", "add", "fixture.png"], cwd=root, check=True)
            report = audit.scan(root, forbid_png_metadata=True, staged=True)

        self.assertEqual(
            [
                (
                    "fixture.png: png-metadata (PNG chunk stream is truncated; "
                    "metadata cannot be ruled out)"
                )
            ],
            report.failures,
        )


class SemanticPublicationTests(unittest.TestCase):
    def test_owner_workflow_internal_planning_and_machine_observation_are_separate(self) -> None:
        with _repository(
            {
                "AGENTS.md": "Someservice coordinates local work.\n",
                "docs/plan.md": "card: 123\n",
                "tests/support.py": "# The real installation has 42 folders.\n",
            }
        ) as name:
            report = audit.scan(
                Path(name),
                owner_workflows=("Someservice",),
                forbid_internal_planning=True,
                forbid_machine_observations=True,
            )

        self.assertTrue(any("owner-workflow" in item for item in report.failures))
        self.assertTrue(any("internal-planning" in item for item in report.failures))
        self.assertTrue(any("machine-observation" in item for item in report.failures))

    def test_provider_contract_does_not_allow_personal_provider_data(self) -> None:
        pattern = rules.PrivatePattern(
            name="private-namespace",
            kind=rules.PERSONAL_DATA,
            expression=r"owner/private-[a-z]+",
        )
        with _repository(
            {
                "docs/provider.md": (
                    "Someservice supplies opaque records.\nnamespace=owner/private-workflow\n"
                )
            }
        ) as name:
            report = audit.scan(
                Path(name),
                private_patterns=(pattern,),
                providers={"Someservice": ("docs/*",)},
            )

        self.assertEqual(1, len(report.failures))
        self.assertIn("personal-data", report.failures[0])

    def test_provider_mentions_outside_the_public_contract_are_findings(self) -> None:
        with _repository({"AGENTS.md": "Someservice runs local tasks.\n"}) as name:
            report = audit.scan(Path(name), providers={"Someservice": ("src/*", "docs/*")})

        self.assertIn("provider-surface", report.failures[0])


UNGUARDED_WORKFLOW = "on: push\njobs:\n  check:\n    runs-on: ubuntu-latest\n"
GUARDED_WORKFLOW = (
    "on: push\njobs:\n  check:\n"
    "    if: ${{ github.event.repository && !github.event.repository.private }}\n"
    "    runs-on: ubuntu-latest\n"
)


class HostedCiTests(unittest.TestCase):
    def test_public_only_hosted_ci_requires_every_workflow_job_to_skip_in_private(
        self,
    ) -> None:
        # A private repository that runs no hosted jobs got a red run on every push,
        # because its jobs were requested and then refused; readers took it for a defect.
        with _repository(
            {
                ".github/workflows/ci.yml": UNGUARDED_WORKFLOW,
                ".github/workflows/guarded.yml": GUARDED_WORKFLOW,
                ".github/workflows/fragments/ignored.yml": UNGUARDED_WORKFLOW,
            }
        ) as name:
            undeclared = audit.scan(Path(name))
            declared = audit.scan(Path(name), hosted_ci_mode="public-only")

        self.assertTrue(undeclared.ok, undeclared.failures)
        self.assertEqual(
            [".github/workflows/ci.yml: hosted-ci (job 'check' can start in a private repository)"],
            declared.failures,
        )

    def test_the_staged_verdict_reads_the_workflow_from_the_index(self) -> None:
        with _repository({".github/workflows/ci.yml": GUARDED_WORKFLOW}) as name:
            root = Path(name)
            (root / ".github/workflows/ci.yml").write_text(UNGUARDED_WORKFLOW, encoding="utf-8")
            staged = audit.scan(root, hosted_ci_mode="public-only", staged=True)
            worktree = audit.scan(root, hosted_ci_mode="public-only")

        self.assertTrue(staged.ok, staged.failures)
        self.assertFalse(worktree.ok)

    def test_audit_reads_hosted_ci_from_the_public_policy(self) -> None:
        policy = (
            '[exposure]\ncheck_secrets = false\ncheck_links = false\nhosted_ci = "public-only"\n'
        )
        with (
            _repository(
                {"relkit.toml": policy, ".github/workflows/ci.yml": UNGUARDED_WORKFLOW}
            ) as name,
            redirect_stdout(io.StringIO()) as output,
            redirect_stderr(io.StringIO()) as errors,
        ):
            result = cli.main(["audit", "--root", name, "--no-download"])

        self.assertEqual(1, result)
        self.assertIn("hosted-ci", output.getvalue() + errors.getvalue())


class ProvenanceTests(unittest.TestCase):
    def test_required_fixture_provenance_must_be_declared(self) -> None:
        with _repository({"tests/generated/data.json": "{}\n"}) as name:
            missing = audit.scan(Path(name), provenance_required=("tests/generated/*",))
            synthetic = audit.scan(
                Path(name),
                provenance_required=("tests/generated/*",),
                provenance={"tests/generated/*": "synthetic"},
            )

        self.assertIn("provenance-missing", missing.failures[0])
        self.assertTrue(synthetic.ok, synthetic.failures)

    def test_machine_derived_material_is_a_finding_even_when_declared(self) -> None:
        with _repository({"tests/generated/data.json": "{}\n"}) as name:
            report = audit.scan(Path(name), provenance={"tests/generated/*": "machine-derived"})

        self.assertIn("machine-derived", report.failures[0])


class ArchiveTests(unittest.TestCase):
    def test_invalid_directory_offsets_do_not_hide_later_findings(self) -> None:
        # The directory ends at byte zero but claims a length of 100 bytes.
        damaged = bytes.fromhex("504b0506000000000100010064000000000000000000")
        with _repository({}) as name:
            root = Path(name)
            (root / "report.gz").write_bytes(damaged)
            with zipfile.ZipFile(
                root / "bundle.zip", "w", compression=zipfile.ZIP_DEFLATED
            ) as archive:
                archive.writestr("report.bin", damaged)
                archive.writestr("later.txt", "SyntheticPrivateOwnerValue")
            report = audit.scan(root, names=("SyntheticPrivateOwnerValue",))
            findings = {(finding.path, finding.kind) for finding in report.new}
            self.assertIn(("report.gz", audit.ARCHIVE_LIMIT), findings)
            self.assertIn(("bundle.zip", audit.ARCHIVE_LIMIT), findings)
            self.assertIn(("bundle.zip", rules.DECLARED_NAME), findings)

    def test_unsafe_archive_names_cannot_hide_owner_policy_or_compressed_private_values(self):
        with _repository({}) as name:
            root = Path(name)
            artifact = root / "artifact.zip"
            with zipfile.ZipFile(artifact, "w", compression=zipfile.ZIP_DEFLATED) as archive:
                archive.writestr("../.publication-owner.toml", "# synthetic owner policy\n")
                archive.writestr("../data.txt", "SyntheticPrivateOwnerValue\n")
            subprocess.run(["git", "add", "artifact.zip"], cwd=root, check=True)
            for staged in (False, True):
                for options in (
                    {"exclude": ("artifact.zip",)},
                    {
                        "baseline": {
                            "artifact.zip": [
                                audit.ARCHIVE_PATH,
                                rules.ESCAPES_REPOSITORY,
                                rules.PRIVATE_PATH,
                                rules.DECLARED_NAME,
                            ]
                        }
                    },
                ):
                    with self.subTest(staged=staged, options=options):
                        report = audit.scan(
                            root, staged=staged, names=("SyntheticPrivateOwnerValue",), **options
                        )
                        self.assertTrue(
                            {rules.PRIVATE_PATH, rules.DECLARED_NAME}.issubset(
                                {finding.kind for finding in report.new}
                            ),
                            report.failures,
                        )
            _commit(root)
            failures = audit.history_failures(
                root, names=("SyntheticPrivateOwnerValue",), exclude=("artifact.zip",)
            )
            self.assertTrue(any("private-path" in item for item in failures), failures)
            self.assertTrue(any("private-value" in item for item in failures), failures)
            with zipfile.ZipFile(artifact, "w", compression=zipfile.ZIP_DEFLATED) as archive:
                archive.writestr("../data.txt", "public synthetic fixture\n")
            self.assertTrue(audit.scan(root, exclude=("artifact.zip",)).ok)

    def test_nested_owner_policy_files_cannot_be_excluded_or_baselined(self) -> None:
        with _repository({}) as name:
            root = Path(name)
            nested = io.BytesIO()
            with zipfile.ZipFile(nested, "w") as archive:
                for filename in sorted(rules.DEFAULT_PRIVATE_FILES):
                    archive.writestr("package/" + filename, "# synthetic policy\n")
            with zipfile.ZipFile(root / "artifact.zip", "w") as archive:
                archive.writestr("nested.zip", nested.getvalue())
            subprocess.run(["git", "add", "artifact.zip"], cwd=root, check=True)
            for staged in (False, True):
                for options in (
                    {"exclude": ["artifact.zip"]},
                    {"baseline": {"artifact.zip": [rules.PRIVATE_PATH]}},
                ):
                    with self.subTest(staged=staged, options=options):
                        report = audit.scan(root, staged=staged, **options)
                        self.assertTrue(
                            any(f.kind == rules.PRIVATE_PATH for f in report.new), report
                        )
            _commit(root)
            self.assertTrue(
                any(
                    "private-path" in f
                    for f in audit.history_failures(root, exclude=["artifact.zip"])
                )
            )

    @staticmethod
    def _archive(entries: dict[str, str]) -> bytes:
        output = io.BytesIO()
        with zipfile.ZipFile(output, "w") as archive:
            for name, text in entries.items():
                archive.writestr(name, text)
        return output.getvalue()

    def test_private_values_inside_a_publication_archive_are_scanned(self) -> None:
        with _repository({"keep.md": "clean\n"}) as name:
            root = Path(name)
            (root / "artifact.pyz").write_bytes(
                self._archive({"package/config.txt": "uses Someservice\n"})
            )
            subprocess.run(["git", "add", "artifact.pyz"], cwd=root, check=True)
            report = audit.scan(root, names=("Someservice",))

        self.assertEqual(1, len(report.failures))
        self.assertIn("private-value", report.failures[0])
        self.assertIn("archive entry", report.failures[0])

    def test_zip_containers_are_recognized_by_content_not_only_extension(self) -> None:
        payload = self._archive({"word/document.xml": "uses Someservice\n"})
        for relative in ("report.docx", "artifact.bin"):
            with self.subTest(relative=relative), _repository({"keep.md": "clean\n"}) as name:
                root = Path(name)
                (root / relative).write_bytes(payload)
                subprocess.run(["git", "add", relative], cwd=root, check=True)

                report = audit.scan(root, names=("Someservice",))

            self.assertTrue(any("private-value" in item for item in report.failures))

    def test_archive_entries_cannot_escape_the_artifact_root(self) -> None:
        with _repository({"keep.md": "clean\n"}) as name:
            root = Path(name)
            (root / "artifact.zip").write_bytes(self._archive({"../outside.txt": "clean\n"}))
            subprocess.run(["git", "add", "artifact.zip"], cwd=root, check=True)
            report = audit.scan(root)

        self.assertIn("archive-path", report.failures[0])

    def test_a_file_with_an_archive_suffix_must_be_a_readable_archive(self) -> None:
        with _repository({"artifact.zip": "not an archive\n"}) as name:
            report = audit.scan(Path(name))

        self.assertTrue(any("archive-limit" in item for item in report.failures), report.failures)

    def test_nested_archives_are_scanned(self) -> None:
        nested = self._archive({"package/private.txt": "uses Someservice\n"})
        output = io.BytesIO()
        with zipfile.ZipFile(output, "w") as archive:
            archive.writestr("nested.zip", nested)
        with _repository({"keep.md": "clean\n"}) as name:
            root = Path(name)
            (root / "artifact.zip").write_bytes(output.getvalue())
            subprocess.run(["git", "add", "artifact.zip"], cwd=root, check=True)
            report = audit.scan(root, names=("Someservice",))

        self.assertTrue(any("private-value" in item for item in report.failures), report.failures)

    def test_nested_archives_share_one_uncompressed_size_budget(self) -> None:
        nested = self._archive({"package/data.txt": "x" * 20})
        output = io.BytesIO()
        with zipfile.ZipFile(output, "w") as archive:
            archive.writestr("nested.zip", nested)
        with _repository({"keep.md": "clean\n"}) as name:
            root = Path(name)
            (root / "artifact.zip").write_bytes(output.getvalue())
            subprocess.run(["git", "add", "artifact.zip"], cwd=root, check=True)
            with patch.object(audit, "MAX_ARCHIVE_TOTAL_SIZE", len(nested) + 10):
                report = audit.scan(root)

        self.assertTrue(any("archive-limit" in item for item in report.failures), report.failures)

    def test_an_unsupported_archive_nested_in_zip_fails_closed(self) -> None:
        with _repository({"keep.md": "clean\n"}) as name:
            root = Path(name)
            (root / "artifact.zip").write_bytes(
                self._archive({"package/private.tar.gz": "opaque compressed data"})
            )
            subprocess.run(["git", "add", "artifact.zip"], cwd=root, check=True)

            report = audit.scan(root)

        self.assertTrue(
            any("external-content" in item for item in report.failures), report.failures
        )

    def test_archive_symlinks_cannot_escape_the_artifact_root(self) -> None:
        output = io.BytesIO()
        with zipfile.ZipFile(output, "w") as archive:
            entry = zipfile.ZipInfo("package/link")
            entry.create_system = 3
            entry.external_attr = (stat.S_IFLNK | 0o777) << 16
            archive.writestr(entry, "../../private")
        with _repository({"keep.md": "clean\n"}) as name:
            root = Path(name)
            (root / "artifact.zip").write_bytes(output.getvalue())
            subprocess.run(["git", "add", "artifact.zip"], cwd=root, check=True)
            report = audit.scan(root)

        self.assertTrue(any("archive-path" in item for item in report.failures), report.failures)

    def test_archive_symlinks_may_target_a_sibling_inside_the_artifact(self) -> None:
        output = io.BytesIO()
        with zipfile.ZipFile(output, "w") as archive:
            archive.writestr("target.txt", "clean\n")
            entry = zipfile.ZipInfo("package/link")
            entry.create_system = 3
            entry.external_attr = (stat.S_IFLNK | 0o777) << 16
            archive.writestr(entry, "../target.txt")
        with _repository({"keep.md": "clean\n"}) as name:
            root = Path(name)
            (root / "artifact.zip").write_bytes(output.getvalue())
            subprocess.run(["git", "add", "artifact.zip"], cwd=root, check=True)

            report = audit.scan(root)

        self.assertTrue(report.ok, report.failures)


class HistoryTests(unittest.TestCase):
    def test_tree_and_blob_targets_of_other_public_refs_are_still_inspected(self):
        for prefix in (
            "refs/notes",
            "refs/pull",
            "refs/merge-requests",
            "refs/changes",
            "refs/remotes/origin",
        ):
            with self.subTest(prefix=prefix), _repository({"kept.md": "clean\n"}) as name:
                root = Path(name)
                _commit(root)
                blob = subprocess.run(
                    ["git", "hash-object", "-w", "--stdin"],
                    cwd=root,
                    input="ScopedOwnerWorkflow\n",
                    check=True,
                    capture_output=True,
                    text=True,
                ).stdout.strip()
                tree = subprocess.run(
                    ["git", "mktree"],
                    cwd=root,
                    input=f"100644 blob {blob}\tprivate.txt\n",
                    check=True,
                    capture_output=True,
                    text=True,
                ).stdout.strip()
                for kind, object_id in (("tree", tree), ("blob", blob)):
                    with self.subTest(kind=kind):
                        reference = f"{prefix}/export"
                        subprocess.run(
                            ["git", "update-ref", reference, object_id], cwd=root, check=True
                        )
                        failures = audit.history_failures(
                            root, owner_workflows=("ScopedOwnerWorkflow",)
                        )
                        self.assertTrue(
                            any("owner-workflow" in item for item in failures), failures
                        )
                        subprocess.run(["git", "update-ref", "-d", reference], cwd=root, check=True)

    def test_tagged_trees_keep_every_path_and_mode_outside_commit_history(self):
        shared = "Some\nService supplies records.\n"
        with _repository({"allowed.txt": shared}) as name:
            root = Path(name)
            _commit(root)
            shared_blob = subprocess.run(
                ["git", "rev-parse", "HEAD:allowed.txt"],
                cwd=root,
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()
            target_blob = subprocess.run(
                ["git", "hash-object", "-w", "--stdin"],
                cwd=root,
                input="../../outside.txt",
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()
            for mode, blob, relative in (
                ("100644", shared_blob, "资料/.publication-owner.toml"),
                ("100644", shared_blob, "restricted/provider.txt"),
                ("120000", target_blob, "docs/link"),
            ):
                subprocess.run(
                    ["git", "update-index", "--add", "--cacheinfo", f"{mode},{blob},{relative}"],
                    cwd=root,
                    check=True,
                )
            tree = subprocess.run(
                ["git", "write-tree"],
                cwd=root,
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()
            subprocess.run(["git", "tag", "exported-tree", tree], cwd=root, check=True)
            subprocess.run(["git", "reset", "-q", "HEAD"], cwd=root, check=True)

            failures = audit.history_failures(root, providers={"Some Service": ("allowed.txt",)})
            self.assertTrue(
                any("资料/.publication-owner.toml: private-path" in item for item in failures),
                failures,
            )
            self.assertTrue(
                any("restricted/provider.txt: provider-surface" in item for item in failures),
                failures,
            )
            self.assertTrue(
                any("docs/link: escapes-repository" in item for item in failures),
                failures,
            )
            self.assertTrue(
                any("private-path" in item for item in audit.history_failures(root, exclude=("*",)))
            )
            subprocess.run(
                ["git", "tag", "-d", "exported-tree"], cwd=root, check=True, capture_output=True
            )
            self.assertEqual(
                [], audit.history_failures(root, providers={"Some Service": ("allowed.txt",)})
            )

    def test_deleted_unicode_and_whitespace_paths_keep_their_history_rules(self) -> None:
        directories = ["资料", " leading space"]
        if os.name != "nt":
            directories.append("line\nbreak")
        for directory in directories:
            relative = directory + "/.publication-owner.toml"
            with (
                self.subTest(relative=relative),
                _repository({relative: "# synthetic policy\n"}) as name,
            ):
                root = Path(name)
                _commit(root)
                subprocess.run(["git", "rm", "-q", "--", relative], cwd=root, check=True)
                _commit(root, "test: remove current owner-policy fixture")
                self.assertTrue(audit.scan(root).ok)
                failures = audit.history_failures(root)
                self.assertIn(f"history {relative}: private-path", failures)

    def test_replace_refs_and_grafts_invalidate_a_history_verdict(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root)
            commit = subprocess.run(
                ["git", "rev-parse", "HEAD"],
                cwd=root,
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()
            subprocess.run(
                ["git", "update-ref", f"refs/replace/{commit}", commit],
                cwd=root,
                check=True,
            )
            graft = root / ".git" / "info" / "grafts"
            graft.write_text(f"{commit}\n", encoding="utf-8")

            failures = audit.history_failures(root)

        self.assertTrue(any("replace ref" in item for item in failures), failures)
        self.assertTrue(any("info/grafts" in item for item in failures), failures)

    def test_shallow_history_cannot_produce_a_complete_verdict(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root)
            original_git = audit._git

            def shallow_git(repository, arguments, *, stdin=None, strict_utf8=False):
                if arguments == ["rev-parse", "--is-shallow-repository"]:
                    return subprocess.CompletedProcess(arguments, 0, stdout="true\n", stderr="")
                return original_git(repository, arguments, stdin=stdin, strict_utf8=strict_utf8)

            with patch.object(audit, "_git", side_effect=shallow_git):
                failures = audit.history_failures(root)

        self.assertTrue(any("non-shallow" in item for item in failures), failures)

    def test_raw_commit_headers_are_scanned_for_owner_metadata(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            payload = (
                b"tree 0000000000000000000000000000000000000000\n"
                b"x-owner-workflow OwnerTracker\n\nclean message\n"
            )
            with patch.object(
                audit,
                "_batch_objects",
                return_value=[("a" * 40, payload)],
            ):
                failures = audit._commit_metadata_failures(
                    Path(name),
                    ("a" * 40,),
                    names=(),
                    owner_workflows=("OwnerTracker",),
                    private_patterns=(),
                    allowed_users=(),
                    forbid_ai_attribution=False,
                    forbid_internal_planning=False,
                    forbid_machine_observations=False,
                )

        self.assertTrue(any("commit-metadata: owner-workflow" in item for item in failures))

    def test_public_tree_with_missing_blob_fails_closed_and_valid_tree_aliases_scan(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root)
            missing = "1" * 40
            tree = subprocess.run(
                ["git", "mktree", "--missing"],
                cwd=root,
                input=f"100644 blob {missing}\tghost.md\n".encode("ascii"),
                check=True,
                capture_output=True,
            ).stdout.strip()
            tree = tree.decode("ascii")
            subprocess.run(["git", "update-ref", "refs/notes/export", tree], cwd=root, check=True)

            failures = audit.history_failures(root)

        self.assertTrue(any("missing" in failure for failure in failures), failures)

        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root)
            blob = subprocess.run(
                ["git", "rev-parse", "HEAD:kept.md"],
                cwd=root,
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()
            tree = subprocess.run(
                ["git", "mktree"],
                cwd=root,
                input=f"100644 blob {blob}\tMüller.md\n".encode(),
                check=True,
                capture_output=True,
            ).stdout.strip()
            tree = tree.decode("ascii")
            subprocess.run(["git", "update-ref", "refs/notes/export", tree], cwd=root, check=True)

            paths = audit._changed_blob_paths(root, ())
            failures = audit.history_failures(root)

        self.assertEqual({"kept.md", "Müller.md"}, paths[blob])
        self.assertEqual([], failures)

    def test_history_object_inventory_rejects_unreconciled_batch_rows(self) -> None:
        for malformed in (
            "{object_id} missing\n",
            "malformed response\n",
            "{object_id} tree 5\n",
            "{object_id} blob invalid\n",
            "{object_id} blob 999\n",
            "{object_id} blob 5\n{object_id} blob 5\n",
            "",
        ):
            with self.subTest(response=malformed), _repository({"kept.md": "clean\n"}) as name:
                root = Path(name)
                _commit(root)
                paths = audit._changed_blob_paths(root, ())
                object_id = next(iter(paths))
                response = malformed.format(object_id=object_id)
                original_git = audit._git

                def git_with_batch_response(
                    repository,
                    arguments,
                    *,
                    stdin=None,
                    strict_utf8=False,
                    response=response,
                    original_git=original_git,
                ):
                    if arguments == [
                        "cat-file",
                        "--batch-check=%(objectname) %(objecttype) %(objectsize)",
                    ]:
                        return subprocess.CompletedProcess(arguments, 0, stdout=response, stderr="")
                    return original_git(repository, arguments, stdin=stdin, strict_utf8=strict_utf8)

                with patch.object(audit, "_git", side_effect=git_with_batch_response):
                    failures = audit.history_failures(root)

                self.assertTrue(failures, response)

    def test_history_commit_message_encoding_is_pinned_to_utf8(self) -> None:
        marker = "MüllerWorkflow"
        for legacy_commit in (False, True):
            with (
                self.subTest(legacy_commit=legacy_commit),
                _repository({"kept.md": "clean\n"}) as name,
            ):
                root = Path(name)
                _commit(root)
                subprocess.run(
                    ["git", "config", "i18n.logOutputEncoding", "ISO-8859-1"],
                    cwd=root,
                    check=True,
                )
                parent = subprocess.run(
                    ["git", "rev-parse", "HEAD"],
                    cwd=root,
                    check=True,
                    capture_output=True,
                ).stdout.strip()
                tree = subprocess.run(
                    ["git", "rev-parse", "HEAD^{tree}"],
                    cwd=root,
                    check=True,
                    capture_output=True,
                ).stdout.strip()
                identity = b"Example Writer <writer@example.invalid> 1700000000 +0000"
                encoding_header = b"encoding ISO-8859-1\n" if legacy_commit else b""
                encoding = "iso-8859-1" if legacy_commit else "utf-8"
                payload = (
                    b"tree "
                    + tree
                    + b"\nparent "
                    + parent
                    + b"\nauthor "
                    + identity
                    + b"\ncommitter "
                    + identity
                    + b"\n"
                    + encoding_header
                    + b"\n"
                    + f"{marker} private workflow\n".encode(encoding)
                )
                commit = subprocess.run(
                    ["git", "hash-object", "-t", "commit", "-w", "--stdin"],
                    cwd=root,
                    input=payload,
                    check=True,
                    capture_output=True,
                ).stdout.strip()
                subprocess.run(["git", "update-ref", "HEAD", commit], cwd=root, check=True)

                failures = audit.history_failures(root, owner_workflows=(marker,))

                self.assertTrue(
                    any("commit-message: owner-workflow" in failure for failure in failures),
                    failures,
                )

        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root, "ordinary ASCII commit message")
            failures = audit.history_failures(root, owner_workflows=(marker,))

        self.assertFalse(
            any("commit-message: owner-workflow" in failure for failure in failures), failures
        )

    def test_history_message_decode_failure_is_reported_without_raising(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root)
            original_git = audit._git

            def git_with_invalid_utf8(repository, arguments, *, stdin=None, strict_utf8=False):
                if "--format=%H%x1f%B%x1e" in arguments:
                    raise UnicodeDecodeError("utf-8", b"\xff", 0, 1, "invalid byte")
                return original_git(repository, arguments, stdin=stdin, strict_utf8=strict_utf8)

            with patch.object(audit, "_git", side_effect=git_with_invalid_utf8):
                failures = audit.history_failures(root)

        self.assertTrue(
            any("Git history message inventory was not valid UTF-8" in item for item in failures),
            failures,
        )

    def test_history_checks_wrapped_owner_values(self) -> None:
        value = "already holds records, so renaming it would orphan them"
        with _repository(
            {"README.md": "already holds records, so renaming it would\norphan them\n"}
        ) as name:
            root = Path(name)
            _commit(root)
            failures = audit.history_failures(root, names=(value,))

        self.assertTrue(any("private-value" in item for item in failures), failures)

    def test_history_checks_commit_messages_for_declared_names(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root, "docs: explain InternalService workflow")
            failures = audit.history_failures(root, names=("InternalService",))

        self.assertTrue(any("commit-message: private-value" in item for item in failures))

    def test_history_commit_messages_may_describe_a_traversal_fixture(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root, "test: reject an ../ traversal attempt")
            failures = audit.history_failures(root)

        self.assertFalse(any("commit-message" in item for item in failures), failures)

    def test_history_scope_ignores_synthetic_client_checkpoint_refs(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root)
            branch = subprocess.run(
                ["git", "branch", "--show-current"],
                cwd=root,
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()
            subprocess.run(["git", "switch", "-q", "-c", "client-checkpoint"], cwd=root, check=True)
            private = root / ".someclient" / "settings.json"
            private.parent.mkdir()
            private.write_text("{}\n", encoding="utf-8")
            subprocess.run(["git", "add", "-A"], cwd=root, check=True)
            _commit(root)
            checkpoint = subprocess.run(
                ["git", "rev-parse", "HEAD"],
                cwd=root,
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()
            subprocess.run(["git", "switch", "-q", branch], cwd=root, check=True)
            subprocess.run(
                ["git", "branch", "-D", "client-checkpoint"],
                cwd=root,
                check=True,
                capture_output=True,
            )
            subprocess.run(
                ["git", "update-ref", "refs/codex/checkpoints/test", checkpoint],
                cwd=root,
                check=True,
            )

            failures = audit.history_failures(root, private_paths=[".someclient"])

        self.assertEqual([], failures)

    def test_history_scope_includes_fetched_pull_request_refs(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root)
            branch = subprocess.run(
                ["git", "branch", "--show-current"],
                cwd=root,
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()
            subprocess.run(["git", "switch", "-q", "-c", "pull-fixture"], cwd=root, check=True)
            private = root / ".someclient" / "settings.json"
            private.parent.mkdir()
            private.write_text("{}\n", encoding="utf-8")
            subprocess.run(["git", "add", "-A"], cwd=root, check=True)
            _commit(root)
            pull = subprocess.run(
                ["git", "rev-parse", "HEAD"],
                cwd=root,
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()
            subprocess.run(["git", "switch", "-q", branch], cwd=root, check=True)
            subprocess.run(
                ["git", "branch", "-D", "pull-fixture"],
                cwd=root,
                check=True,
                capture_output=True,
            )
            subprocess.run(["git", "update-ref", "refs/pull/123/head", pull], cwd=root, check=True)

            failures = audit.history_failures(root, private_paths=[".someclient"])

        self.assertTrue(any("private-path" in item for item in failures), failures)

    def test_history_verdict_can_require_a_clean_worktree(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root)
            self.assertEqual((), audit.worktree_changes(root))
            (root / "kept.md").write_text("changed\n", encoding="utf-8")

            changes = audit.worktree_changes(root)

        self.assertEqual(1, len(changes))
        self.assertIn("kept.md", changes[0])

    def test_history_checks_paths_content_and_identities(self) -> None:
        with _repository(
            {
                ".someclient/settings.json": "{}\n",
                "config.toml": LEAK,
            }
        ) as name:
            root = Path(name)
            _commit(root)
            failures = audit.history_failures(
                root,
                private_paths=[".someclient"],
                allowed_identities=["Somebody Else <else@example.invalid>"],
            )

        self.assertTrue(any("private-path" in failure for failure in failures), failures)
        self.assertTrue(any("home-directory" in failure for failure in failures), failures)
        self.assertTrue(any("identity is not allowed" in failure for failure in failures), failures)

    def test_history_checks_public_ref_names_and_annotated_tag_messages(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root)
            subprocess.run(
                ["git", "branch", "OwnerTracker-private"],
                cwd=root,
                check=True,
            )
            subprocess.run(
                ["git", "tag", "-a", "v1", "-m", "OwnerTracker release instructions"],
                cwd=root,
                check=True,
            )

            failures = audit.history_failures(
                root,
                owner_workflows=("OwnerTracker",),
            )

        self.assertTrue(any("history ref" in item for item in failures), failures)
        self.assertTrue(any("history tag" in item for item in failures), failures)

    def test_history_identity_policy_includes_annotated_taggers(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root)
            environment = {
                **os.environ,
                "GIT_COMMITTER_NAME": "Unexpected Tagger",
                "GIT_COMMITTER_EMAIL": "tagger@example.invalid",
            }
            subprocess.run(
                ["git", "tag", "-a", "v1", "-m", "release"],
                cwd=root,
                check=True,
                env=environment,
            )

            failures = audit.history_failures(
                root,
                allowed_identities=["Example Writer <writer@example.invalid>"],
            )

        self.assertTrue(any("tag identity is not allowed" in item for item in failures), failures)

    def test_history_exclusions_are_for_deliberate_rule_fixtures(self) -> None:
        with _repository({"tests/fixture.toml": LEAK}) as name:
            root = Path(name)
            _commit(root)
            failures = audit.history_failures(root, exclude=["tests/*"])

        self.assertEqual([], failures)

    def test_history_exclusions_never_suppress_private_owner_rules(self) -> None:
        with _repository({"tests/fixture.txt": "OwnerTracker internal workflow\n"}) as name:
            root = Path(name)
            _commit(root)
            failures = audit.history_failures(
                root,
                exclude=["tests/*"],
                owner_workflows=("OwnerTracker",),
            )

        self.assertTrue(any("owner-workflow" in item for item in failures), failures)

    def test_history_checks_ai_attribution_trailers(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root)
            original_git = audit._git

            def git_with_machine_trailer(
                repository: Path,
                arguments: list[str] | tuple[str, ...],
                *,
                stdin=None,
                strict_utf8=False,
            ):
                if "--format=%H%x1f%B%x1e" in arguments:
                    marker = "Co-" + "Authored-By: " + "Clau" + "de <bot@example.invalid>"
                    return subprocess.CompletedProcess(
                        arguments,
                        0,
                        stdout=f"{'a' * 40}\x1ffeat: fixture\n\n{marker}\x1e",
                        stderr="",
                    )
                return original_git(repository, arguments, stdin=stdin, strict_utf8=strict_utf8)

            with patch.object(audit, "_git", side_effect=git_with_machine_trailer):
                failures = audit.history_failures(root, forbid_ai_attribution=True)

        self.assertTrue(any("commit-message: ai-attribution" in item for item in failures))

    def test_owner_identities_leave_a_contributor_pull_request_and_its_test_merge_unjudged(
        self,
    ) -> None:
        # A pull request check runs on a merge the host commits as itself on top of the
        # contributor's commits. A closed identity list failed every such check.
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root)
            base = subprocess.run(
                ["git", "rev-parse", "HEAD"], cwd=root, check=True, capture_output=True, text=True
            ).stdout.strip()
            subprocess.run(["git", "switch", "-q", "-c", "contribution"], cwd=root, check=True)
            _commit_as(
                root,
                f"feat: contribution\n\n{MACHINE_TRAILER}",
                author=CONTRIBUTOR,
                committer=CONTRIBUTOR,
            )
            _commit_as(root, "fix: follow-up", author=AGENT, committer=CONTRIBUTOR)
            subprocess.run(["git", "switch", "-q", "--detach", base], cwd=root, check=True)
            subprocess.run(
                ["git", "merge", "-q", "--no-ff", "-m", "Merge contribution", "contribution"],
                cwd=root,
                check=True,
                env=_as(CONTRIBUTOR, HOST),
            )
            subprocess.run(["git", "update-ref", "refs/pull/1/merge", "HEAD"], cwd=root, check=True)
            subprocess.run(
                ["git", "update-ref", "refs/pull/1/head", "contribution"], cwd=root, check=True
            )

            closed = audit.history_failures(
                root, allowed_identities=[OWNER], forbid_ai_attribution=True
            )
            scoped = audit.history_failures(
                root, owner_identities=[OWNER], forbid_ai_attribution=True
            )

        self.assertTrue(any("identity is not allowed" in item for item in closed), closed)
        self.assertTrue(any("commit-message: ai-attribution" in item for item in closed), closed)
        self.assertEqual([], scoped)

    def test_owner_identities_still_judge_the_owners_own_commits(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root, f"feat: fixture\n\n{MACHINE_TRAILER}")
            # An agent that takes the author field instead of adding a trailer.
            _commit_as(root, "fix: follow-up", author=AGENT, committer=WRITER)
            # The owner applying a contributor's commit does not make its trailer theirs.
            _commit_as(
                root,
                f"feat: contribution\n\n{MACHINE_TRAILER}",
                author=CONTRIBUTOR,
                committer=WRITER,
            )
            failures = audit.history_failures(
                root, owner_identities=[OWNER], forbid_ai_attribution=True
            )

        self.assertEqual(
            1, sum("commit-message: ai-attribution" in item for item in failures), failures
        )
        self.assertEqual(
            1, sum("commit-identity: ai-attribution" in item for item in failures), failures
        )

    def test_owner_identities_that_author_no_commit_exempt_nothing(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            _commit(root, f"feat: fixture\n\n{MACHINE_TRAILER}")
            failures = audit.history_failures(
                root,
                owner_identities=["Example Writer <writer@example.test>"],
                forbid_ai_attribution=True,
            )

        self.assertTrue(any("owner_identities match no commit author" in item for item in failures))
        self.assertTrue(any("commit-message: ai-attribution" in item for item in failures))

    def test_audit_reads_owner_identities_from_the_public_policy(self) -> None:
        policy = (
            "[exposure]\ncheck_secrets = false\ncheck_links = false\n"
            f'forbid_ai_attribution = true\nowner_identities = ["{OWNER}"]\n'
        )
        with _repository({"relkit.toml": policy}) as name:
            root = Path(name)
            _commit(root)
            _commit_as(
                root,
                f"feat: contribution\n\n{MACHINE_TRAILER}",
                author=CONTRIBUTOR,
                committer=CONTRIBUTOR,
            )
            with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()) as diagnostics:
                result = cli.main(["audit", "--history", "--root", str(root), "--no-download"])

        self.assertEqual(0, result, diagnostics.getvalue())

    def test_history_checks_internal_planning_in_old_blobs(self) -> None:
        with _repository({"docs/plan.md": "card: 123\n"}) as name:
            root = Path(name)
            _commit(root)
            (root / "docs/plan.md").write_text("public plan\n", encoding="utf-8")
            subprocess.run(["git", "add", "-A"], cwd=root, check=True)
            _commit(root)
            failures = audit.history_failures(root, forbid_internal_planning=True)

        self.assertTrue(any("internal-planning" in item for item in failures), failures)

    def test_history_checks_typed_owner_rules_in_old_blobs(self) -> None:
        pattern = rules.PrivatePattern(
            name="record-reference",
            kind=rules.PERSONAL_DATA,
            expression=r"rec_[0-9]+",
        )
        with _repository({"AGENTS.md": "Someservice coordinates rec_1234.\n"}) as name:
            root = Path(name)
            _commit(root)
            (root / "AGENTS.md").write_text("public instructions\n", encoding="utf-8")
            subprocess.run(["git", "add", "-A"], cwd=root, check=True)
            _commit(root)
            failures = audit.history_failures(
                root,
                owner_workflows=("Someservice",),
                private_patterns=(pattern,),
            )

        self.assertTrue(any("owner-workflow" in item for item in failures), failures)
        self.assertTrue(any("personal-data" in item for item in failures), failures)

    def test_history_checks_inside_archives(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            archive = io.BytesIO()
            with zipfile.ZipFile(archive, "w") as output:
                output.writestr("package/config.txt", "uses Someservice\n")
            (root / "artifact.pyz").write_bytes(archive.getvalue())
            subprocess.run(["git", "add", "artifact.pyz"], cwd=root, check=True)
            _commit(root)
            failures = audit.history_failures(root, names=("Someservice",))

        self.assertTrue(any("archive entry" in item for item in failures), failures)

    def test_history_checks_utf16_structural_and_owner_content(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            (root / "old.txt").write_bytes(
                r"C:\Users\User\private SECRET OWNER VALUE".encode("utf-16")
            )
            subprocess.run(["git", "add", "old.txt"], cwd=root, check=True)
            _commit(root)
            (root / "old.txt").write_text("clean\n", encoding="utf-8")
            subprocess.run(["git", "add", "old.txt"], cwd=root, check=True)
            _commit(root)

            failures = audit.history_failures(root, names=("SECRET OWNER VALUE",))

        self.assertTrue(any("home-directory" in item for item in failures), failures)
        self.assertTrue(any("private-value" in item for item in failures), failures)

    def test_history_checks_git_symlink_targets(self) -> None:
        with _repository({"kept.md": "clean\n"}) as name:
            root = Path(name)
            blob = subprocess.run(
                ["git", "hash-object", "-w", "--stdin"],
                cwd=root,
                input="/outside/private.txt",
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()
            subprocess.run(
                ["git", "update-index", "--add", "--cacheinfo", f"120000,{blob},link"],
                cwd=root,
                check=True,
            )
            _commit(root)

            failures = audit.history_failures(root)

        self.assertTrue(any("escapes-repository" in item for item in failures), failures)

    def test_history_checks_every_path_when_one_blob_is_copied_to_multiple_surfaces(self) -> None:
        wrapped = "Some\nService supplies records.\n"
        with _repository(
            {
                "000-allowed/provider.txt": wrapped,
                "zzz-disallowed/provider.txt": wrapped,
            }
        ) as name:
            root = Path(name)
            _commit(root)
            blob_paths = audit._changed_blob_paths(root, ())
            failures = audit.history_failures(
                root,
                providers={"Some Service": ("000-allowed/*",)},
            )

        self.assertTrue(
            any(
                paths == {"000-allowed/provider.txt", "zzz-disallowed/provider.txt"}
                for paths in blob_paths.values()
            ),
            blob_paths,
        )
        self.assertTrue(
            any(
                "zzz-disallowed/provider.txt" in item and "provider-surface" in item
                for item in failures
            ),
            failures,
        )


BLOB_STAGE = {
    "names": (),
    "owner_workflows": (),
    "private_patterns": (),
    "forbidden_suffixes": (),
    "private_paths": (),
    "private_files": (),
    "private_suffixes": (),
    "allowed_users": (),
    "forbid_ai_attribution": False,
    "forbid_internal_planning": False,
    "forbid_machine_observations": False,
    "providers": {},
    "inspect_archives": True,
    "exclude": (),
}


def _many_blobs() -> dict[str, str]:
    """More blobs than one read batch, with a leak every few dozen of them."""
    return {
        f"docs/{index:03}.md": (f"{LEAK}# {index}\n" if index % 37 == 0 else f"# page {index}\n")
        for index in range(300)
    }


def _blob_scan_threads() -> list[threading.Thread]:
    return [t for t in threading.enumerate() if t.name == "relkit-history-blobs"]


class HistoryBlobStageTests(unittest.TestCase):
    """The blob stage runs beside the other history stages and is collected last."""

    def test_findings_keep_their_order_and_the_blob_stage_runs_on_its_own_thread(self) -> None:
        files = _many_blobs()
        self.assertGreater(len(files), audit.HISTORY_BATCH_OBJECTS)
        threads: list[str] = []
        blob_stage = audit._blob_history_failures

        def record(*args, **kwargs):
            threads.append(threading.current_thread().name)
            return blob_stage(*args, **kwargs)

        with _repository(files) as name:
            root = Path(name)
            _commit(root, "test: C:\\Users\\someone\\x")
            serial = blob_stage(root, **BLOB_STAGE)
            with patch.object(audit, "_blob_history_failures", side_effect=record):
                failures = audit.history_failures(root)

        blobs = [item for item in failures if item.startswith("history blob ")]
        self.assertEqual(["relkit-history-blobs"], threads)
        self.assertEqual(len(range(0, 300, 37)), len(blobs))
        self.assertEqual(serial, blobs)
        self.assertEqual(blobs, failures[-len(blobs) :])
        self.assertGreater(len(failures), len(blobs))
        self.assertEqual([], _blob_scan_threads())

    def test_an_exception_in_the_blob_stage_reaches_the_caller(self) -> None:
        with _repository(_many_blobs()) as name:
            root = Path(name)
            _commit(root)
            with (
                patch.object(audit, "_history_batches", side_effect=ZeroDivisionError("stage")),
                self.assertRaisesRegex(ZeroDivisionError, "stage"),
            ):
                audit.history_failures(root)

        self.assertEqual([], _blob_scan_threads())

    def test_a_failed_blob_read_is_still_reported_as_a_finding(self) -> None:
        with _repository(_many_blobs()) as name:
            root = Path(name)
            _commit(root)
            with patch.object(audit, "_batch_blobs", side_effect=RuntimeError("reader failed")):
                failures = audit.history_failures(root)

        self.assertEqual("reader failed", failures[-1])

    def test_a_history_that_cannot_be_listed_stops_the_blob_stage_and_drops_its_findings(
        self,
    ) -> None:
        original = audit._git

        def git(repository, arguments, **options):
            if arguments[0] == "rev-list":
                return subprocess.CompletedProcess(arguments, 128, stdout="", stderr="fatal: boom")
            return original(repository, arguments, **options)

        with _repository(_many_blobs()) as name:
            root = Path(name)
            _commit(root)
            with patch.object(audit, "_git", side_effect=git):
                failures = audit.history_failures(root)

        self.assertIn("fatal: boom", failures)
        self.assertEqual([], [item for item in failures if item.startswith("history blob ")])
        self.assertEqual([], _blob_scan_threads())

    def test_the_history_is_listed_once_for_both_stages(self) -> None:
        with _repository(_many_blobs()) as name:
            root = Path(name)
            _commit(root)
            with patch.object(
                audit, "_changed_blob_paths", wraps=audit._changed_blob_paths
            ) as listed:
                audit.history_failures(root)

        self.assertEqual(1, listed.call_count)


if __name__ == "__main__":
    unittest.main()
