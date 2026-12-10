# Python release tests: where each guarantee lives

The Python reference's tests of `relkit release` and of release-note drafts, one row
per test function, with where its guarantee lives in the Rust port: a black-box
**case** in `cases/`, a **unit** test of the named Rust module, or **withdrawn** with
the surface `DIFFERENCES.md` or the documentation withdraws. A case may carry several
tests. [COVERAGE.md](COVERAGE.md) maps the same surfaces to cases.

## `tests/test_release.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_existing_checkout_with_current_required_guard_can_plan_without_a_clone` | case | `release-plan-with-the-required-guard-installed-plans` |
| `test_missing_required_guard_fails_before_project_checks` | case | `release-run-without-the-required-guard-refuses-before-the-checks` |
| `test_first_release_and_repeat_resume_use_real_git_and_project_commands` | case | `release-run-on-actions-waits-for-the-tag-workflow-and-verifies-its-release` (run, resume, repeated run); `release-run-publishes-a-prepared-candidate-to-github` |
| `test_provenance_is_required_by_default_and_reported_as_such` | case | `release-run-on-actions-requires-build-provenance-by-default` |
| `test_declared_undeclared_provenance_publishes_without_verifying_it` | case | `release-run-on-actions-without-declared-provenance-verifies-only-the-release` |
| `test_a_plan_written_before_the_setting_existed_still_requires_provenance` | case | `release-status-of-a-receipt-older-than-the-provenance-setting-requires-provenance` |
| `test_the_coordinators_own_child_state_is_not_reported_as_retained` | unit | `release::run`: the scratch inventory is taken after the last `gh` call |
| `test_plan_is_read_only_even_when_publish_is_given` | case | `release-plan-is-read-only-even-with-publish` |
| `test_permission_required_before_creating_service_files` | case | `release-run-without-publish-refuses-before-any-service-file` |
| `test_wrong_version_and_dirty_tree_fail_before_tag` | case | `release-run-refuses-a-dirty-worktree-and-another-committed-version` |
| `test_invalid_changelog_fails_before_tag` | case | `release-run-refuses-an-empty-changelog-entry-before-the-tag` |
| `test_first_release_is_not_inferred` | case | `release-plan-of-a-first-release-needs-the-declared-first-version` |
| `test_local_remote_tag_drift_is_not_repaired` | case | `release-plan-refuses-a-published-tag-that-differs-locally` |
| `test_a_tag_outside_the_stable_line_is_not_a_reason_to_refuse` | case | `release-plan-does-not-refuse-tags-outside-the-stable-line` |
| `test_a_stable_tag_outside_the_release_ancestry_still_stops_the_plan` | case | `release-plan-refuses-a-published-tag-outside-the-release-ancestry` |
| `test_preexisting_tag_or_draft_not_adopted` | case | `release-plan-refuses-a-planned-tag-that-already-exists`, `release-plan-refuses-a-draft-of-the-planned-tag` |
| `test_lost_push_response_is_reconciled_without_duplicate_push` | case | `release-run-reconciles-a-push-whose-response-was-lost` |
| `test_ci_failure_records_publication_separately` | case | `release-run-on-actions-records-a-failed-tag-workflow-apart-from-the-publication` |
| `test_draft_is_not_republished_and_can_later_resume` | case | `release-run-on-actions-checks-and-publishes-a-draft-the-tag-workflow-left` (the Rust implementation publishes a checked draft instead of reporting it pending, [dx-actions-1](DIFFERENCES.md#dx-actions-1); no second release is created) |
| `test_checksum_and_signature_failures_do_not_run_smoke` | case | `release-run-with-an-unverifiable-asset-signature-does-not-smoke`, `release-run-needs-the-signed-release-statement` (a corrupt download: unit `release::run`, the stand-in serves the bytes it hashed) |
| `test_a_required_matrix_job_gates_publication_on_every_leg` | case | `release-run-on-actions-needs-every-leg-of-a-required-matrix-job` |
| `test_one_failed_matrix_leg_names_itself_and_refuses` | case | `release-run-on-actions-names-the-failed-leg-of-a-required-matrix-job` |
| `test_no_other_green_run_or_missing_job_is_accepted` | case | `release-run-on-actions-refuses-two-matching-tag-runs`, `release-run-on-actions-refuses-a-run-without-a-required-job` |
| `test_wrong_tag_times_out_even_with_same_sha` | case | `release-run-on-actions-waits-out-a-run-of-another-tag` |
| `test_changed_run_attempt_is_not_silently_adopted` | withdrawn | `--accept-ci-attempt` (a new attempt of the tag run is not resumed; the path forward is a new version) |
| `test_mutable_release_wrong_notes_and_extra_assets_fail` | case | `release-run-on-actions-refuses-a-mutable-release`, `release-run-on-actions-refuses-notes-that-differ-from-the-changelog`, `release-run-on-actions-refuses-an-asset-outside-the-plan` |
| `test_the_signed_release_attestation_decides_the_published_asset_set` | case | `release-run-needs-the-signed-release-statement` (a statement whose digests or subjects differ from the assets: unit `release::run`, the stand-in signs what it serves) |
| `test_an_attestation_for_another_tag_or_predicate_is_refused` | unit | `release::run`: the statement's predicate type, repository, release and tag object |
| `test_changed_artifact_identity_is_not_adopted_on_resume` | unit | `release::run`: the recorded artifact identity against a later observation |
| `test_local_edits_during_ci_do_not_change_snapshot_smoke_or_commit` | unit | `release::run`: the snapshot, smoke and `local_changes` after edits during the CI wait, which a case cannot make |
| `test_stale_plan_and_concurrent_lock_block_writes` | case | `release-run-refuses-a-stale-plan-hash`, `release-run-refuses-while-another-release-holds-the-lock` |
| `test_branch_tag_name_collision_rejected` | case | `release-plan-refuses-a-branch-named-as-the-tag` |
| `test_foreign_temp_files_are_preserved` | unit | `release::run`: cleanup keeps a file it did not inventory in its scratch |
| `test_second_project_uses_different_commands_and_asset_names` | case | `release-run-follows-the-projects-own-version-file-commands-and-assets` |
| `test_previous_release_uses_loose_or_packed_tags_identically` | case | `release-plan-reads-loose-and-packed-tags-alike` |
| `test_wrong_compare_boundary_and_old_commit_are_rejected` | case | `release-plan-refuses-a-compare-link-from-another-boundary` (a link to a commit of the previous release: unit `release::plan`, since a committed changelog cannot name a fixture commit's hash) |
| `test_pre_push_hook_is_not_bypassed_and_run_can_resume` | case | `release-run-stops-at-a-refusing-pre-push-hook-and-resumes` |
| `test_snapshot_ignores_export_attributes` | case | `release-run-smokes-the-exact-committed-blobs` |
| `test_snapshot_keeps_literal_bracket_routes_from_git` | case | `release-run-smokes-the-exact-committed-blobs` |
| `test_tree_paths_keep_portability_and_traversal_guards` | unit | `config::release`: repository-relative paths and tree paths |
| `test_checksum_manifest_is_not_just_trusted_from_release_digest` | case | `release-prepare-refuses-a-checksum-manifest-that-does-not-match`, `release-run-publishes-a-checksum-manifest-that-matches` |
| `test_exact_optional_branch_push_does_not_push_other_refs` | case | `release-run-pushes-only-the-planned-branch-and-tag` |
| `test_bad_saved_plan_does_not_turn_into_a_new_run` | case | `release-resume-refuses-an-unreadable-receipt-and-pushes-nothing` |
| `test_completed_release_does_not_keep_passed_status_after_bad_resume` | unit | `release::state`: a failed resume rewrites `verification`; the case would need GitHub to change between steps |
| `test_interruption_after_push_resumes_without_another_push` | unit | `release::run`: an interruption after the push is pending and resumes without a push |
| `test_tampered_receipt_cannot_add_a_force_push` | case | `release-verify-refuses-a-receipt-that-adds-a-force-push` |
| `test_plan_prints_the_exact_asset_set_and_caveats_outside_the_json` | case | `release-plan-on-actions-prints-the-asset-set-and-caveats-outside-the-json` |
| `test_required_job_missing_from_the_workflow_fails_before_any_tag` | case | `release-run-on-actions-refuses-a-required-job-the-workflow-does-not-declare` |
| `test_matrix_labels_literal_names_and_optional_jobs_are_read_statically` | case | `release-plan-on-actions-reads-matrix-labels-names-and-optional-jobs` |
| `test_flow_style_and_expression_job_names_are_reported_not_guessed` | case | `release-plan-on-actions-reports-workflow-jobs-it-cannot-read`, `release-plan-on-actions-reports-required-jobs-behind-expression-names` |
| `test_workflow_job_parser_reads_only_what_it_can_prove` | unit | `release::plan`: the static reading of a workflow's jobs |
| `test_busy_lock_reports_its_recorded_owner_and_liveness` | case | `release-run-names-the-recorded-owner-of-a-held-lock` (a running owner: unit `release::lock`) |
| `test_abandon_records_the_outcome_and_frees_the_version_once_the_remote_tag_is_gone` | case | `release-abandon-frees-the-version-once-the-remote-tag-is-gone` |
| `test_abandon_refuses_a_published_release_and_misplaced_reasons` | case | `release-abandon-refuses-a-published-release-and-reasons-elsewhere` |
| `test_abandon_refuses_while_a_release_or_draft_exists_without_the_tag` | case | `release-abandon-refuses-while-a-draft-exists-without-its-tag` |
| `test_unpublished_draft_is_found_through_authenticated_listing` | case | `release-plan-refuses-a-draft-of-the-planned-tag`, `release-plan-refuses-two-drafts-of-the-planned-tag` |
| `test_creation_verifies_the_tag_and_returns_the_release_it_created` | unit | `release::github`: the draft is created only for the tag object this run pushed |
| `test_local_delivery_allows_a_slow_large_transfer_without_clobbering` | case | `release-run-publishes-a-prepared-candidate-to-github` (the log records both transfer deadlines, `stand-in-gh` refuses `--clobber` and records `--draft=false` as `publish`) |
| `test_verified_signature_from_other_ci_attempt_is_rejected` | case | `release-run-on-actions-refuses-provenance-of-another-attempt` |
| `test_native_signature_policy_pins_full_ref_sha_and_workflow` | case | `release-run-on-actions-waits-for-the-tag-workflow-and-verifies-its-release` (`stand-in-gh` verifies provenance only for the tag ref, the commit and the workflow of the tag's run) |
| `test_release_membership_is_verified_without_provenance_when_not_declared` | case | `release-run-on-actions-without-declared-provenance-verifies-only-the-release` |
| `test_remote_url_cannot_redirect_publication` | case | `release-plan-refuses-a-remote-of-another-repository`, `release-plan-refuses-a-remote-on-another-host`, `release-plan-refuses-a-remote-url-without-printing-its-credential` |
| `test_unknown_release_settings_fail_existing_config_loader` | case | `release-plan-refuses-an-unknown-release-setting` |
| `test_path_and_filename_aliases_are_rejected` | unit | `config::release`: path and asset file name aliases |
| `test_own_release_needs_no_hosted_runner_or_paid_provenance` | unit | the repository's own `relkit.toml`, read by a test of `crates/relkit` (not a behaviour of relkit) |
| `test_hosted_checks_are_manual_and_cannot_publish_on_a_tag` | unit | the repository's own workflows, read by a test of `crates/relkit` (not a behaviour of relkit) |
| `test_the_declared_asset_set_is_exactly_what_the_builder_produces` | withdrawn | the Python build of release-kit itself (`tools/build_release.py`, the wheel and the zipapp) |
| `test_the_version_file_and_changelog_describe_exactly_this_version` | unit | the repository's own version file and changelog, read by a test of `crates/relkit` (not a behaviour of relkit) |
| `test_declared_project_commands_exist_in_this_checkout` | unit | the repository's own `relkit.toml` commands, read by a test of `crates/relkit` (not a behaviour of relkit) |
| `test_a_briefly_held_fixture_tree_is_removed_after_a_retry` | withdrawn | the Python test fixtures, removed with the Python tests |
| `test_a_permanently_held_fixture_tree_still_fails_teardown` | withdrawn | the Python test fixtures, removed with the Python tests |

## `tests/test_release_one_invocation.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_the_gate_runs_once_and_the_candidate_is_downloaded_once` | case | `release-run-prepare-gates-once-and-publishes-the-verified-candidate` |
| `test_separate_invocations_still_run_the_gate_again` | case | `release-run-in-a-later-invocation-runs-the-gate-again` |
| `test_resume_downloads_the_published_files_because_nothing_was_verified_here` | case | `release-resume-after-one-invocation-downloads-the-published-files` |
| `test_a_candidate_file_changed_since_it_was_verified_is_downloaded_not_trusted` | unit | `release::run`: verification takes a held candidate file only when its size and digest equal the published asset, else downloads it; the file changes while CI runs, which no command result can arrange |
| `test_a_corrupt_download_after_a_changed_candidate_file_still_fails_verification` | unit | `release::run`: the same path, with the fallback download corrupt |
| `test_published_files_that_differ_from_the_candidate_fail_verification` | case | `release-run-prepare-refuses-published-files-other-than-the-candidate` |
| `test_a_signed_attestation_that_disagrees_with_the_published_files_still_fails` | case | `release-run-prepare-refuses-a-signed-statement-that-disagrees` |
| `test_the_candidate_is_revalidated_from_disk_before_the_tag` | unit | `release::actions`: the held candidate is hashed again from disk before the tag; nothing outside the process runs between preparation and tag |
| `test_a_new_ci_attempt_between_preparation_and_the_tag_is_caught` | unit | `release::actions`: the CI run is read again before the tag; a case would bind the port to the reference's number of reads |
| `test_prepare_in_run_needs_the_ci_run_and_creates_nothing_without_it` | case | `release-run-prepare-without-a-ci-run-creates-nothing` |
| `test_a_stale_hash_stops_before_the_candidate_is_downloaded` | case | `release-run-prepare-with-a-stale-plan-hash-prepares-nothing` |
| `test_ci_run_without_prepare_is_refused_for_run` | case | `release-run-with-a-ci-run-but-without-prepare-is-refused` |
| `test_run_log_carries_the_preparation_stages_of_the_same_invocation` | case | `release-run-prepare-gates-once-and-publishes-the-verified-candidate` |
| `test_a_failed_preparation_leaves_its_stage_lines_and_allows_a_retry` | case | `release-run-prepare-a-failed-candidate-run-leaves-its-stage-lines-and-allows-a-retry` |
| `test_plan_names_the_one_invocation_command_for_the_actions_adapter` | case | `release-plan-names-the-one-invocation-command-for-actions` |
| `test_a_failure_after_the_tag_cleans_the_held_candidate_workspace` | case | `release-run-prepare-a-failure-after-the-tag-cleans-the-held-candidate` |
| `test_a_preparation_that_fails_cleans_what_it_owns_and_keeps_the_rest` | case | `release-run-prepare-a-failed-check-keeps-only-what-it-does-not-own` |
| `test_an_unconfirmed_termination_in_a_held_preparation_retains_everything` | unit | `release::actions` with `process`: a held preparation whose commands cannot be confirmed stopped keeps its workspace and the lock; no project command fails that way on every platform |

## `tests/test_release_stages.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_every_stage_of_a_hosted_run_writes_start_and_done_with_a_duration` | case | `release-run-on-actions-logs-every-stage-with-its-duration` |
| `test_a_failing_stage_is_logged_as_failed_with_its_duration` | case | `release-run-a-failed-check-names-the-failure-before-the-log` |
| `test_a_long_stage_writes_heartbeats_while_it_runs` | unit | `output::StageLog`: the heartbeat is every 30 seconds, and a case may not wait for one |
| `test_lines_are_the_documented_timestamped_shape` | case | every stage-line expectation checks the shape of every stage line of its log; `release-run-on-actions-logs-every-stage-with-its-duration` |
| `test_local_preparation_logs_its_build_and_smoke_stages` | case | `release-local-preparation-and-publication-log-their-stages` |
| `test_publication_of_a_local_candidate_logs_publish_and_verification` | case | `release-local-preparation-and-publication-log-their-stages` |

## `tests/test_release_failure.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_total` | not a test | `def test_total():` is a line of the `PYTEST_OUTPUT` fixture text, the pytest output `test_pytest_output_names_the_failing_test` reads; the `grep -c` count includes it |
| `test_unittest_output_names_the_failing_test_and_the_assertion` | unit | `release::failure` (line selection) |
| `test_pytest_output_names_the_failing_test` | unit | `release::failure` (line selection) |
| `test_named_failures_win_when_there_are_more_matches_than_room` | unit | `release::failure` (line selection) |
| `test_the_answer_is_capped_and_keeps_the_output_order` | unit | `release::failure` (line selection) |
| `test_without_a_marker_the_tail_is_the_fallback` | unit | `release::failure` (line selection) |
| `test_a_clean_summary_and_a_passing_test_name_are_not_failures` | unit | `release::failure` (line selection) |
| `test_color_codes_and_very_long_lines_are_tamed` | unit | `release::failure` (line selection) |
| `test_empty_output_has_no_lines` | unit | `release::failure` (line selection) |
| `test_it_is_still_a_command_error_that_keeps_the_process_result` | unit | `release::failure` (the project command error) |
| `test_it_names_the_configured_command_exit_code_and_evidence_before_the_log` | unit | `release::failure` (the project command error); in a run, `release-run-a-failed-check-names-the-failure-before-the-log` |
| `test_both_streams_are_searched_and_undecodable_bytes_do_not_break_it` | unit | `release::failure` (the project command error) |
| `test_a_very_long_command_is_shortened` | unit | `release::failure` (the project command error) |
| `test_the_refusal_names_the_command_the_exit_code_and_the_failed_test_before_the_log` | case | `release-run-a-failed-check-names-the-failure-before-the-log` |
| `test_a_failed_release_audit_names_its_findings_before_the_log` | case | `release-run-a-failed-audit-names-its-findings-before-the-log` |
| `test_json_carries_the_same_evidence_in_the_error_message` | case | `release-run-a-failed-check-names-the-failure-before-the-log` |

## `tests/test_release_local.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_a_draft_absent_from_a_stale_list_is_still_published` | case | `release-local-github-publishes-a-draft-the-releases-list-omits` |
| `test_prepare_publish_verify_without_actions_or_payment_capabilities` | case | `release-local-github-prepares-publishes-and-verifies-without-actions` |
| `test_lost_remote_responses_resume_without_duplicate_writes` | case | `release-local-github-resumes-lost-responses-without-duplicate-writes` |
| `test_modified_candidate_is_refused_before_tag` | case | `release-local-github-refuses-a-modified-candidate-before-the-tag` |
| `test_foreign_or_corrupted_draft_is_never_published` | case | `release-local-github-never-publishes-a-draft-someone-renamed` |
| `test_changed_uploaded_file_is_not_overwritten_on_resume` | case | `release-local-github-does-not-overwrite-a-changed-file-on-the-draft` |
| `test_failed_build_retries_same_number_without_tag` | case | `release-local-a-failed-build-leaves-no-tag-and-the-version-prepares-again` |
| `test_disabled_immutability_refuses_plan_before_any_tag` | case | `release-local-github-plan-refuses-without-immutable-releases` |
| `test_local_mode_rejects_ci_and_paid_provenance_requirements` | case | `release-local-github-refuses-provenance`, `release-local-github-refuses-ci-candidate-jobs` |
| `test_offline_prepare_export_verify_and_next_without_hosting_or_remote` | case | `release-local-directory-exports-verifies-and-proposes-the-next-version`, `release-local-directory-verify-refuses-a-changed-exported-file` |
| `test_interrupted_export_can_be_abandoned_without_hosting` | case | `release-local-directory-an-interrupted-export-can-be-abandoned` |
| `test_gitlab_commit_links_are_checked_against_local_git` | case | `release-local-directory-gitlab-commit-links-are-checked-against-local-git` |
| `test_a_release_without_files_is_created_published_and_verified` | case | `release-local-github-publishes-a-release-without-files` |
| `test_a_file_someone_attached_afterwards_fails_verification` | unit | `release/local.rs`: verification compares the published files with the planned exact set. GitHub refuses a file added to an immutable release, and so does `stand-in-gh`, so no command can reach that state |
| `test_plan_says_that_no_files_are_published` | case | `release-local-github-plan-says-that-no-files-are-published` |
| `test_offline_release_without_files_exports_the_manifest_and_an_empty_set` | case | `release-local-directory-exports-a-release-without-files` |
| `test_an_empty_asset_set_needs_no_build_and_no_checksum_manifest` | case | `release-local-directory-exports-a-release-without-files` |
| `test_a_build_or_checksum_file_without_assets_is_refused` | case | `release-local-refuses-a-build-without-assets`, `release-local-refuses-a-checksum-file-without-assets` |
| `test_a_local_release_with_files_still_needs_a_build` | case | `release-local-refuses-assets-without-a-build` |
| `test_run_with_prepare_publishes_in_one_invocation_and_runs_the_gate_once` | case | `release-local-github-runs-prepare-and-publish-in-one-invocation` |
| `test_a_stale_hash_stops_before_any_preparation` | case | `release-local-github-one-invocation-refuses-a-stale-plan-hash-before-preparing` |
| `test_a_local_candidate_needs_no_ci_run_and_nothing_is_created_for_one` | case | `release-local-github-one-invocation-takes-no-ci-run` |
| `test_the_one_invocation_logs_the_preparation_stages_in_run_log` | case | `release-local-github-runs-prepare-and-publish-in-one-invocation` |
| `test_resume_is_a_new_invocation_and_reruns_the_gate_before_the_tag` | case | `release-local-github-resume-reruns-the-gate-before-the-tag` |
| `test_prepare_flag_is_accepted_only_by_run` | case | `release-local-prepare-is-accepted-only-by-run` |
| `test_plan_names_the_one_invocation_command_before_a_candidate_exists` | case | `release-local-github-plan-names-the-one-invocation-command` |
| `test_the_actions_adapter_refuses_to_prepare_inside_run` | case | `release-actions-adapter-refuses-to-prepare-inside-run` |

## `tests/test_release_lock.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_a_lock_with_a_dead_owner_is_removed_and_a_release_can_then_run` | case | `release-unlock-removes-a-lock-whose-owner-is-gone-and-a-release-can-then-run` |
| `test_a_lock_whose_owner_is_running_is_refused_and_the_owner_is_left_alone` | case | `release-unlock-refuses-a-lock-whose-owner-pid-is-running` |
| `test_this_process_as_owner_is_refused` | unit | `release/lock.rs`: the liveness check finds the calling process itself running; a case cannot name the PID of the command under test before it starts |
| `test_liveness_that_cannot_be_checked_is_not_proof` | unit | `release/lock.rs`: a liveness answer of unknown refuses; no command input makes the check fail |
| `test_an_unreadable_or_malformed_owner_record_is_refused_with_the_path` | case | `release-unlock-refuses-a-lock-whose-owner-record-is-not-json`, `release-unlock-refuses-a-lock-whose-owner-record-names-no-owner`, `release-unlock-refuses-a-lock-whose-owner-record-pid-is-not-a-number` |
| `test_a_lock_taken_for_another_root_tag_or_host_is_refused` | case | `release-unlock-refuses-a-lock-taken-for-another-root`, `release-unlock-refuses-a-lock-taken-for-another-tag`, `release-unlock-refuses-a-lock-taken-for-another-host` |
| `test_omitting_the_version_unlocks_whatever_tag_holds_the_lock` | case | `release-unlock-without-a-version-removes-the-lock-of-any-tag` |
| `test_no_lock_is_reported_without_error` | case | `release-unlock-reports-that-no-lock-exists` |
| `test_an_older_lock_without_a_host_is_judged_on_the_evidence_it_has` | case | `release-unlock-judges-a-lock-without-a-host-on-the-evidence-it-has` |
| `test_a_lock_that_changes_while_it_is_checked_is_not_removed` | unit | `release/lock.rs`: the lock's bytes are read again just before removal; the change has to land between two reads of one command |
| `test_a_lock_a_real_run_takes_records_its_owner_identity` | case | `release-lock-a-run-takes-records-its-owner`, `release-unlock-removes-a-lock-whose-owner-is-gone-and-a-release-can-then-run` |
| `test_unlock_accepts_no_publication_flags` | case | `release-unlock-accepts-no-publication-flags` |
| `test_unconfirmed_cleanup_is_never_proven_by_a_stopped_pid` | case | `release-unlock-refuses-while-a-receipt-records-unconfirmed-cleanup` |
| `test_an_unconfirmed_receipt_older_than_the_lock_is_not_this_locks_evidence` | case | `release-unlock-ignores-a-receipt-older-than-the-lock` |
| `test_a_candidate_attempt_with_unconfirmed_cleanup_blocks_removal` | case | `release-unlock-refuses-while-a-candidate-attempt-records-unconfirmed-cleanup` |
| `test_a_receipt_that_cannot_be_read_is_not_proof` | case | `release-unlock-refuses-while-a-receipt-cannot-be-read` |
| `test_a_dead_owner_left_mid_command_is_refused_where_commands_can_outlive_it` | unit | `release/lock.rs`: the platform rule refuses a receipt left mid-stage outside Windows; a case's expectation cannot differ by platform |
| `test_a_dead_owner_left_mid_command_is_removed_where_its_job_ends_with_it` | unit | `release/lock.rs`: on Windows a receipt left mid-stage does not block removal, because the job object ends the owner's commands with it |
| `test_the_platform_rule_matches_the_job_object_the_owner_runs_commands_in` | unit | `release/lock.rs`, with `process.rs`: the rule holds exactly where commands run in a job object |
| `test_the_json_envelope_reports_the_removal_and_the_refusal` | case | `release-unlock-removes-a-lock-whose-owner-is-gone-and-a-release-can-then-run`, `release-unlock-refuses-a-lock-whose-owner-pid-is-running` |

## `tests/test_release_notes.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_the_plan_shows_the_entry_and_changes_neither_the_release_nor_the_receipt` | case | `release-notes-plan-shows-the-entry-and-changes-nothing` |
| `test_refuses_without_a_receipt` | case | `release-notes-refuses-without-a-receipt` |
| `test_refuses_a_receipt_that_records_no_publication` | case | `release-notes-refuses-a-receipt-that-records-no-publication` |
| `test_refuses_a_changelog_that_is_not_committed_and_clean` | case | `release-notes-refuses-a-changelog-that-is-not-committed` |
| `test_refuses_a_head_that_does_not_descend_from_the_tag` | case | `release-notes-refuses-a-head-that-does-not-descend-from-the-tag` |
| `test_refuses_an_entry_that_fails_the_configured_profile` | case | `release-notes-refuses-an-entry-the-profile-refuses` |
| `test_publish_edits_the_body_reads_it_back_and_records_the_revision` | case | `release-notes-publish-replaces-the-body-and-records-a-revision` |
| `test_a_body_that_does_not_read_back_as_the_entry_records_nothing` | case | `release-notes-a-body-that-does-not-read-back-records-nothing` |
| `test_a_timed_out_edit_points_back_to_release_notes_and_records_nothing` | unit | `release::republish`: a case would have to outlast the 120-second timeout of a `gh` call |
| `test_a_rerun_edits_nothing_and_records_the_revision_once` | case | `release-notes-a-rerun-edits-nothing-and-records-the-revision-once` |
| `test_verify_accepts_the_recorded_revision` | case | `release-verify-checks-a-recorded-notes-revision-against-git` |
| `test_verify_still_refuses_a_body_changed_without_the_command` | case | `release-verify-refuses-a-hosted-body-changed-without-release-notes` |
| `test_verify_extracts_the_revision_again_instead_of_trusting_the_receipt` | case | `release-verify-checks-a-recorded-notes-revision-against-git` |
| `test_a_receipt_without_revisions_verifies_against_the_tag_entry_as_before` | case | `release-verify-checks-a-recorded-notes-revision-against-git` |
| `test_a_malformed_revision_makes_the_receipt_unreadable` | case | `release-status-refuses-a-malformed-notes-revision` |
| `test_the_release_lock_is_held_while_publishing` | case | `release-notes-refuses-while-another-release-holds-the-lock` |
| `test_flags_of_other_actions_are_refused` | case | `release-notes-refuses-the-flags-of-other-actions` |
| `test_the_directory_publisher_refuses_to_rewrite_notes` | case | `release-notes-the-directory-publisher-refuses-to-rewrite-notes` |
| `test_the_body_is_patched_through_a_request_file_that_is_removed` | case | `release-notes-publish-replaces-the-body-and-records-a-revision` (the `gh` stand-in models a body edit only as `--input FILE`) |

## `tests/test_release_feedback.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_pushed_tag_without_release_is_reported_separately` | case | `release-status-shows-a-pushed-tag-without-a-release-apart` |
| `test_failed_ci_can_verify_artifacts_without_accepting_the_release` | case | `release-status-shows-failed-ci-beside-verified-artifacts`, `release-run-on-actions-records-a-failed-tag-workflow-apart-from-the-publication` |
| `test_compatible_old_receipt_can_be_verified_without_rewriting_plan` | case | `release-verify-accepts-a-compatible-receipt-of-an-older-version` |
| `test_human_plan_explains_actions_without_losing_json_contract` | case | `release-plan-ignores-an-unpublished-higher-tag-and-explains-itself` |
| `test_verify_refuses_required_job_failure_even_if_workflow_is_green` | case | `release-status-shows-failed-ci-beside-verified-artifacts`; the required-job verdict of a `github-actions` run belongs to the cases of the release run on GitHub, with the stand-in's Actions runs |
| `test_verify_does_not_accept_corrupt_downloads_or_a_changed_tag` | case | `release-verify-refuses-a-corrupt-download-and-a-moved-tag` |
| `test_verify_refuses_unpublished_tag_and_never_prepares_it` | case | `release-verify-refuses-a-release-that-was-never-published` |
| `test_verify_still_refuses_invalid_signature_and_changed_ci_identity` | case | `release-verify-checks-the-signed-release-statement-each-time`; a changed CI run of a `github-actions` release belongs to the cases of the release run on GitHub, with the stand-in's Actions runs |

## `tests/test_release_versions.py`

| Test | Where | Cases, module or surface |
| --- | --- | --- |
| `test_deleted_known_publication_cannot_become_a_failed_candidate` | case | `release-next-a-receipt-whose-release-disappeared-refuses` |
| `test_skipped_candidate_changes_must_be_in_curated_current_entry` | unit | `release::versions`: the changes of a skipped candidate; a case would need a changelog that names fixture commit hashes |
| `test_other_destination_receipt_does_not_redefine_current_history` | case | `release-next-a-receipt-of-another-destination-is-not-this-history` |
| `test_failed_tag_does_not_consume_version_and_collision_is_reported` | case | `release-next-an-occupied-tag-is-reported-and-not-skipped`, `release-next-minor-resets-the-patch`, `release-next-major-resets-the-minor-and-the-patch` |
| `test_draft_prerelease_and_unpublished_higher_tags_are_not_boundaries` | case | `release-next-on-github-only-a-stable-published-release-is-a-boundary`, `release-next-an-unpublished-higher-tag-is-not-a-boundary` |
| `test_published_tag_requires_matching_local_and_remote_identity` | case | `release-next-on-github-a-published-tag-missing-here-refuses`, `release-next-a-published-tag-missing-here-refuses` |
| `test_external_publication_is_used_without_a_local_receipt` | case | `release-next-on-github-only-a-stable-published-release-is-a-boundary` |
| `test_first_release_is_explicit_and_invalid_bump_is_rejected` | case | `release-next-first-release-is-the-declared-first-version`, `release-next-unknown-bump-is-a-usage-error`, `release-next-without-a-first-version-refuses` |
| `test_plan_ignores_unpublished_higher_tag` | case | `release-plan-ignores-an-unpublished-higher-tag-and-explains-itself` |
| `test_unreachable_published_line_is_explicitly_rejected` | case | `release-next-on-github-a-published-release-outside-this-history-refuses`, `release-next-a-published-tag-outside-this-history-refuses` |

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
