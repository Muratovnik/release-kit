# Python release tests: where each guarantee lives

The Python reference's tests of `relkit release` and of release-note drafts, one row
per test function, with where its guarantee lives in the Rust port: a black-box
**case** in `cases/`, a **unit** test of the named Rust module, or **withdrawn** with
the surface `DIFFERENCES.md` or the documentation withdraws. A case may carry several
tests. [COVERAGE.md](COVERAGE.md) maps the same surfaces to cases.

## `tests/test_release.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| (rows follow) | | |

## `tests/test_release_one_invocation.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| (rows follow) | | |

## `tests/test_release_stages.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| (rows follow) | | |

## `tests/test_release_failure.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| (rows follow) | | |

## `tests/test_release_local.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| (rows follow) | | |

## `tests/test_release_lock.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| (rows follow) | | |

## `tests/test_release_notes.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| (rows follow) | | |

## `tests/test_release_feedback.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| (rows follow) | | |

## `tests/test_release_versions.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| (rows follow) | | |

## `tests/test_release_candidate.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_prepare_promote_and_draft_keep_exact_bytes_without_preparation_tag` | case | `release-candidate-is-bundled-prepared-promoted-and-its-draft-checked`, `release-draft-with-an-asset-the-candidate-lacks-is-refused` |
| `test_failure_can_retry_same_number_and_keeps_attempts` | case | `release-prepare-after-a-failed-candidate-run-keeps-every-attempt` |
| `test_prepare_names_an_untracked_runtime_file_and_the_one_fix` | case | `release-prepare-names-untracked-files-and-the-fix` |
| `test_a_staged_rename_counts_once_and_names_its_new_path` | case | `release-prepare-counts-a-staged-rename-once-by-its-new-path` |
| `test_run_without_preparation_refuses_before_any_tag` | case | `release-run-needs-a-candidate-prepared-at-this-commit` |
| `test_wrong_sha_event_attempt_or_manifest_cannot_prepare` | case | `release-prepare-refuses-a-run-of-another-commit-event-or-attempt` |
| `test_changed_source_invalidates_successful_preparation` | case | `release-run-needs-a-candidate-prepared-at-this-commit` |
| `test_candidate_manifest_name_is_reserved_on_case_insensitive_hosts` | case | `release-bundle-refuses-an-asset-named-like-the-candidate-manifest` |
| `test_checksum_manifest_extra_file_and_failed_matrix_leg_block_preparation` | case | `release-prepare-refuses-a-failed-job-an-extra-file-or-a-wrong-checksum` |

## `tests/test_release_cleanup.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_cli_returns_a_structured_cleanup_error_without_suggesting_resume` | unit | `release/run.rs` with `process.rs`: an unconfirmed process cleanup gives `release_cleanup_unconfirmed`, no next action and the `lock_retained` warning; only an injected cleanup failure produces it |
| `test_run_retains_receipt_scratch_and_lock_and_refuses_resume` | unit | `release/run.rs`: the receipt, scratch and lock kept after an unconfirmed cleanup, and `resume` refused while the lock stays |
| `test_audit_engine_cleanup_error_retains_release_lock_and_receipt` | unit | `release/checks.rs` with `process.rs`: an engine whose processes may outlive the audit keeps the lock and the receipt |
| `test_completed_audit_engine_error_releases_release_lock` | case | `release-prepare-a-failed-audit-engine-releases-the-lock` |
| `test_status_can_read_its_own_unconfirmed_cleanup_receipt` | case | `release-status-reads-a-receipt-of-unconfirmed-process-cleanup` |
| `test_operator_recovery_can_resume_a_cleanup_unconfirmed_receipt` | unit | `release/run.rs`: `resume` once the operator removed the lock clears `process_cleanup`; its starting receipt comes only from an injected cleanup failure |
| `test_resume_retains_ownership_if_a_new_command_cannot_be_reaped` | unit | `release/run.rs` with `process.rs` |
| `test_owned_workspace_skips_all_cleanup_after_unconfirmed_termination` | unit | `storage.rs` (`Workspace`) |
| `test_local_prepare_preserves_its_evidence_and_refuses_an_immediate_retry` | unit | `release/local.rs` with `release/lock.rs` |
| `test_actions_candidate_retains_attempt_after_unconfirmed_cleanup` | unit | `release/actions.rs` with `process.rs` |

## `tests/test_release_candidate_cleanup.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_a_failed_check_that_wrote_nothing_leaves_no_workspace` | case | `release-prepare-a-failed-candidate-check-that-wrote-nothing-leaves-no-workspace` |
| `test_a_refused_candidate_manifest_leaves_nothing_behind` | case | `release-prepare-refuses-a-run-of-another-commit-event-or-attempt` |
| `test_output_a_project_command_left_behind_is_kept_and_named` | case | `release-prepare-keeps-and-names-what-a-failed-candidate-check-left` |
| `test_an_unrelated_file_in_the_workspace_is_never_swept` | case | `release-prepare-never-sweeps-a-file-it-did-not-create` |
| `test_a_workspace_is_never_cleaned_after_unconfirmed_termination` | unit | `storage.rs` (`Workspace`) with `process.rs` |
| `test_a_failed_local_check_that_wrote_nothing_leaves_no_workspace` | case | `release-prepare-a-failed-local-check-that-wrote-nothing-leaves-no-workspace` |
| `test_local_output_a_project_command_left_behind_is_kept_and_named` | case | `release-prepare-keeps-and-names-what-a-failed-local-check-left` |

## `tests/test_release_prerelease.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_explicit_semver_and_optional_tag_prefix_are_accepted` | withdrawn | `--prerelease` and prerelease versions |
| `test_non_ascii_numbers_and_malformed_prereleases_are_rejected` | case | `release-a-malformed-version-is-refused` |
| `test_stable_and_prerelease_predecessors_follow_distinct_publication_boundaries` | withdrawn | `--prerelease` and prerelease versions |
| `test_initial_stable_declaration_allows_rc_and_initial_rc_allows_final` | withdrawn | `--prerelease` and prerelease versions |
| `test_prerelease_must_advance_even_when_only_build_metadata_changes` | withdrawn | `--prerelease` and prerelease versions |
| `test_equal_precedence_publications_need_an_explicit_identity_reconciliation` | case | `release-next-equal-precedence-publications-refuse` |
| `test_next_rc_increments_published_numbers_and_reports_an_occupied_retry` | withdrawn | `--prerelease` and prerelease versions |
| `test_next_starts_at_declared_core_and_respects_a_declared_rc_floor` | withdrawn | `--prerelease` and prerelease versions |
| `test_next_channel_cannot_move_backwards_or_accept_an_invalid_identifier` | withdrawn | `--prerelease` and prerelease versions |
| `test_deleted_recorded_rc_is_detected_even_when_selecting_a_stable_release` | withdrawn | `--prerelease` and prerelease versions |
| `test_final_notes_must_carry_commit_links_from_published_rcs` | withdrawn | `--prerelease` and prerelease versions |
| `test_rc_releases_and_final_are_published_verified_and_advanced_offline` | withdrawn | `--prerelease` and prerelease versions |
| `test_interrupted_github_rc_publication_resumes_without_duplicate_writes` | withdrawn | `--prerelease` and prerelease versions |
| `test_native_create_request_derives_prerelease_flag_from_exact_tag` | withdrawn | `--prerelease` and prerelease versions; a stable release's `"prerelease": false` is in `release-run-publishes-a-prepared-candidate-to-github` |
| `test_tagless_rc_candidate_promotes_and_validates_a_prerelease_draft` | withdrawn | `--prerelease` and prerelease versions |

## `tests/test_release_inputs.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_committed_metadata_link_cannot_follow_a_clean_ignored_target` | withdrawn | the build of release-kit's own wheel and zipapp (`tools/build_wheel.py`, `tools/build_zipapp.py`, `tools/build_release.py`) |
| `test_an_uninitialized_gitlink_cannot_qualify_as_committed_release_source` | withdrawn | the build of release-kit's own wheel and zipapp (`tools/build_wheel.py`, `tools/build_zipapp.py`, `tools/build_release.py`) |
| `test_untracked_and_ignored_modules_cannot_join_a_committed_release` | withdrawn | the build of release-kit's own wheel and zipapp (`tools/build_wheel.py`, `tools/build_zipapp.py`, `tools/build_release.py`) |
| `test_missing_tracked_module_cannot_silently_disappear_from_release` | withdrawn | the build of release-kit's own wheel and zipapp (`tools/build_wheel.py`, `tools/build_zipapp.py`, `tools/build_release.py`) |
| `test_crlf_worktree_must_match_the_committed_bytes` | withdrawn | the build of release-kit's own wheel and zipapp (`tools/build_wheel.py`, `tools/build_zipapp.py`, `tools/build_release.py`) |
| `test_declared_ignored_readme_cannot_change_a_clean_commit_build` | withdrawn | the build of release-kit's own wheel and zipapp (`tools/build_wheel.py`, `tools/build_zipapp.py`, `tools/build_release.py`) |
| `test_ignored_fixed_license_cannot_change_a_clean_commit_build` | withdrawn | the build of release-kit's own wheel and zipapp (`tools/build_wheel.py`, `tools/build_zipapp.py`, `tools/build_release.py`) |
| `test_alternate_tracked_readme_remains_a_valid_wheel_input` | withdrawn | the build of release-kit's own wheel and zipapp (`tools/build_wheel.py`, `tools/build_zipapp.py`, `tools/build_release.py`) |
| `test_readme_path_cannot_escape_or_alias_a_committed_file` | withdrawn | the build of release-kit's own wheel and zipapp (`tools/build_wheel.py`, `tools/build_zipapp.py`, `tools/build_release.py`) |
| `test_broken_checkout_cannot_claim_to_be_a_git_free_snapshot` | withdrawn | the build of release-kit's own wheel and zipapp (`tools/build_wheel.py`, `tools/build_zipapp.py`, `tools/build_release.py`) |
| `test_git_free_snapshot_never_discovers_a_parent_checkout` | withdrawn | the build of release-kit's own wheel and zipapp (`tools/build_wheel.py`, `tools/build_zipapp.py`, `tools/build_release.py`) |

## `tests/test_generation.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| (rows follow) | | |

## `tests/test_changelog_generation.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| (rows follow) | | |

## `tests/test_notes_write.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| (rows follow) | | |

## `tests/test_draft_units.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| (rows follow) | | |

## `tests/test_draft_export.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| (rows follow) | | |

## `tests/test_changelog_smoke.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| (rows follow) | | |
