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
| `test_a_renamed_profile_is_accepted_and_says_what_it_is_now_called` | withdrawn | the `vue-like` profile ([D6](DIFFERENCES.md#d6)) |
| `test_a_current_profile_is_not_reported_as_deprecated` | withdrawn | the notice for the `vue-like` profile ([D6](DIFFERENCES.md#d6)) |
| `test_a_profile_that_was_never_a_name_is_still_refused` | case | `notes-unknown-profile-refuses` |
| `test_an_engine_is_recorded_and_an_unknown_one_is_refused` | case | `notes-draft-unknown-generator-engine-refuses`, `notes-draft-asks-git-cliff-for-the-unreleased-entry-of-the-version` |
| `test_a_command_is_recorded_exactly_as_written` | withdrawn | `generator.command` ([D6](DIFFERENCES.md#d6)) |
| `test_exactly_one_of_engine_and_command_is_required` | case | `notes-draft-generator-without-an-engine-refuses`; an engine beside a command is `generator.command` ([D6](DIFFERENCES.md#d6)) |
| `test_an_unknown_generator_key_is_refused` | case | `notes-draft-unknown-generator-key-refuses` |
| `test_no_generator_leaves_the_project_on_curated_entries` | case | `notes-draft-without-a-generator-refuses`, `notes-prints-the-entry-byte-for-byte-and-reports-on-stderr` |
| `test_draft_units_default_to_commits_and_accept_first_parent` | case | `notes-draft-commits-units-list-every-releasable-commit`, `notes-draft-first-parent-lists-merges-and-direct-commits` |
| `test_unknown_draft_units_are_refused_with_the_allowed_values` | case | `notes-draft-unknown-units-refuse` |
| `test_a_project_without_a_generator_is_told_so` | case | `notes-draft-without-a-generator-refuses` |
| `test_a_declared_command_runs_exactly_as_written` | withdrawn | `generator.command` ([D6](DIFFERENCES.md#d6)) |
| `test_an_engine_is_resolved_and_asked_for_the_pending_tag` | case | `notes-draft-asks-git-cliff-for-the-unreleased-entry-of-the-version` |
| `test_a_failing_generator_reports_its_own_last_line` | case | `notes-draft-failing-git-cliff-reports-its-diagnostic` |
| `test_an_empty_draft_is_refused_rather_than_returned` | case | `notes-draft-empty-git-cliff-output-is-refused` |
| `test_a_produced_draft_is_returned_unchanged` | case | `notes-draft-asks-git-cliff-for-the-unreleased-entry-of-the-version`, `notes-draft-keeps-the-line-endings-and-text-of-the-git-cliff-output` |

## `tests/test_changelog_generation.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_explicit_range_keeps_only_its_verified_tag_boundary` | case | `notes-draft-from-tag-keeps-only-its-tag-as-the-boundary` |
| `test_unknown_branch_and_invalid_ref_are_refused_before_resolving_engine` | case | `notes-draft-from-tag-refuses-a-name-that-is-no-local-tag` |
| `test_tag_outside_head_ancestry_is_refused` | case | `notes-draft-from-tag-refuses-a-tag-outside-the-history-of-head` |
| `test_a_tag_sharing_its_short_name_with_a_branch_is_refused` | case | `notes-draft-from-tag-refuses-a-tag-named-like-a-branch` |
| `test_custom_command_does_not_run_when_from_tag_cannot_be_applied` | withdrawn | `generator.command` ([D6](DIFFERENCES.md#d6)) |
| `test_failed_generator_cli_preserves_multiline_cause_and_hint` | case | `notes-draft-failing-git-cliff-reports-its-diagnostic` |
| `test_failed_generator_bounds_diagnostics_and_keeps_both_ends` | unit | `notes::draft`: the diagnostic bounded to 4096 characters, keeping its first and last part |
| `test_failed_generator_replaces_invalid_utf8_without_losing_the_cause` | case | `notes-draft-git-cliff-diagnostic-that-is-not-utf8-keeps-its-cause`; each invalid byte read as U+FFFD: `notes::draft` |
| `test_failed_generator_uses_stdout_when_stderr_has_no_text` | case | `notes-draft-failing-git-cliff-without-a-diagnostic-reports-its-stdout` |
| `test_silent_failed_generator_still_reports_its_exit_status` | case | `notes-draft-silent-git-cliff-failure-reports-its-exit-status` |
| `test_custom_command_receives_exact_declared_arguments` | withdrawn | `generator.command` ([D6](DIFFERENCES.md#d6)) |
| `test_custom_command_output_is_utf8_and_keeps_internal_line_endings` | case | `notes-draft-keeps-the-line-endings-and-text-of-the-git-cliff-output`, `notes-draft-git-cliff-output-that-is-not-utf8-is-refused` |
| `test_timed_out_generator_cannot_leave_a_child_writing_after_return` | unit | `process`: git-cliff's process tree ended with it at the draft's timeout, which `notes::draft` sets |

## `tests/test_notes_write.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_the_entry_goes_after_the_title_and_unreleased_and_before_the_newest_entry` | case | `notes-draft-write-puts-the-entry-after-the-title-and-unreleased` |
| `test_crlf_changelog_keeps_its_newline_style` | case | `notes-draft-write-keeps-the-crlf-of-the-changelog` |
| `test_a_changelog_without_entries_gets_the_entry_at_its_end` | case | `notes-draft-write-appends-to-a-changelog-without-entries` |
| `test_an_existing_entry_for_the_version_is_refused_and_the_file_untouched` | case | `notes-draft-write-refuses-an-existing-entry-for-the-version` |
| `test_a_missing_changelog_is_refused_and_not_created` | case | `notes-draft-write-refuses-without-a-changelog` |
| `test_write_without_draft_is_refused_before_reading_anything` | case | `notes-write-without-draft-is-refused` |
| `test_a_composition_the_profile_would_not_find_is_refused` | case | `notes-draft-write-refuses-a-changelog-the-entry-would-be-lost-in` |
| `test_a_draft_without_write_leaves_the_changelog_alone` | case | `notes-draft-without-write-leaves-the-changelog` |
| `test_headings_inside_code_do_not_count_as_the_first_entry` | case | `notes-draft-write-skips-headings-inside-code` |
| `test_entry_newlines_follow_the_file_not_the_generator` | case | `notes-draft-write-takes-the-newlines-of-the-changelog-not-of-git-cliff` |

## `tests/test_draft_units.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_commits_units_keep_the_engine_output_byte_for_byte` | case | `notes-draft-commits-units-list-every-releasable-commit` |
| `test_first_parent_lists_merges_and_direct_commits_with_the_built_in_template` | case | `notes-draft-first-parent-lists-merges-and-direct-commits` |
| `test_first_parent_without_from_tag_drafts_after_the_latest_tag` | case | `notes-draft-first-parent-without-from-tag-drafts-after-the-latest-tag` |
| `test_first_parent_renders_with_a_project_owned_template` | case | `notes-draft-first-parent-renders-with-the-project-template` |
| `test_the_hint_names_commits_behind_a_skipped_merge_and_an_unmarked_break` | case | `notes-draft-first-parent-lists-merges-and-direct-commits` |
| `test_a_breaking_merge_does_not_flag_the_break_it_already_carries` | case | `notes-draft-first-parent-does-not-flag-a-break-the-merge-carries` |
| `test_only_merges_with_skipped_subjects_name_that_cause` | case | `notes-draft-first-parent-names-the-merges-that-hide-every-releasable-commit`; its control, commits inside merged branches drafted as units: `notes-draft-commits-units-list-every-releasable-commit` |
| `test_cli_prints_the_hint_and_reports_it_in_json` | case | `notes-draft-first-parent-lists-merges-and-direct-commits` |
| `test_a_custom_command_is_refused_before_it_runs` | withdrawn | `generator.command` ([D6](DIFFERENCES.md#d6)) |

## `tests/test_draft_export.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_draft_output_cannot_replace_default_or_custom_changelog` | case | `notes-draft-output-may-not-replace-the-changelog` |
| `test_draft_output_cannot_replace_hardlink_to_changelog` | unit | `notes`: `an_output_naming_the_changelog_or_the_policy_is_refused_by_any_name` in `crates/relkit/src/notes/tests.rs`; a fixture cannot make a hard link |
| `test_draft_output_cannot_replace_symlink_to_changelog` | unit | `notes`: the same refusal for a symbolic link; a fixture commits a link through the index only, leaving none in the worktree |
| `test_separate_output_receives_draft_and_preserves_history_and_policy` | case | `notes-draft-output-writes-the-draft-and-leaves-the-changelog-and-policy` |
| `test_unknown_generation_cleanup_remains_an_explicit_structured_refusal` | unit | `notes::draft` with `process`: a cleanup of git-cliff's process tree that cannot be confirmed is `generation_cleanup_unconfirmed`, exit 2, and no output file |

## `tests/test_changelog_smoke.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_existing_workspace_is_refused_without_modifying_it` | withdrawn | the changelog smoke of the Python distribution check, `tools/smoke_changelog.py` on the zipapp; its draft scenario is in the cases of the next row |
| `test_fixture_contains_real_output_safety_controls_without_a_hosted_remote` | case | `notes-draft-keeps-the-draft-on-stdout-and-runs-no-template-command`, `notes-draft-builds-offline-from-a-copy-of-release-kit-s-template` |
