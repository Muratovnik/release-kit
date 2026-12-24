# Conformance coverage: surface → cases

Which public surface of `relkit` the cases in `cases/` specify, so a port knows what it
must meet and a gap is visible. One row per surface item: a command or flag, a
`relkit.toml` key, an owner-policy file or setting, a finding kind or a behaviour the
documentation promises. A case file may cover several rows.

Where `relkit` is meant to differ from release-kit 0.37.x, the Python implementation
it replaces and *the reference* below, [DIFFERENCES.md](DIFFERENCES.md) records the
difference and its approval.

Status:

- **port**: carried into any new implementation as it is; the cases specify it.
- **port, simplified**: carried in a smaller form; the cases specify the part that stays.
- **withdrawn**: not carried; no case, and a new implementation may refuse it.
- **later slice**: carried, specified by cases of a later slice (another scope or command).
- **not black-box**: carried, but no observable command result distinguishes it; the
  unit tests named in the note keep it.

This table covers `relkit audit` in the worktree scope (the default) with owner policy
and engines; the index, commit, push and history scopes and published history have
sections of their own, and so do `notes`, `release next`, `protect` and `update`. The
other `release` actions are later slices; their rows appear only where a case of these
scopes also touches them.

## Commands and flags

| Surface | Status | Cases |
| --- | --- | --- |
| `audit` (worktree scope, default) | port | every `audit-*` case; `audit-worktree-clean` |
| `audit --json` envelope, exit/status pairing | port | every case with `expect.json`; `audit-usage-error-json` |
| exit codes `0`, `1`, `2` | port | `audit-worktree-clean`, `audit-worktree-private-value`, `audit-configured-missing-policy-refuses` |
| a directory Git lists no publishable file in, such as an archive unpacked into an ignored directory: refused with exit 2, `check_error`, before an engine runs ([dx-audit-3](DIFFERENCES.md#dx-audit-3)) | port | `audit-a-directory-git-lists-nothing-in-is-refused` |
| workspaces older than a day that earlier runs left are named by the worktree and history audits, not by a hook's ([dx-audit-2](DIFFERENCES.md#dx-audit-2)); a snapshot that fails halfway leaves none | not black-box | a case cannot date a directory or lose a Git object; the unit tests `a_worktree_audit_names_old_workspaces_and_keeps_them` and `a_snapshot_that_fails_halfway_leaves_no_workspace` in `crates/relkit/src/audit.rs` |
| `relkit.toml` missing: exit 2, `configuration_error` | port | `audit-missing-repository-policy-refuses` |
| a refused policy's `data`: the scope and `engines` with no result | port | `audit-invalid-policy-refusal-reports-no-engine-run` |
| summary line `relkit audit: <status> (exit N, X.Xs)`, the last line of stdout after the engines' output | port | `audit-summary-and-stage-lines-without-json`, `audit-findings-in-text-output`, `audit-summary-is-the-last-line-after-the-engines-output` |
| stage lines and the elapsed-time report; `data.timing` | port | `audit-summary-and-stage-lines-without-json`, `audit-timing-in-json`, `audit-engine-operational-exit-refuses` |
| `--root` | port | `audit-root-flag-names-the-repository` |
| `--owner` | port | `audit-owner-flag-requires-the-guard`, `audit-owner-flag-follows-the-sibling-policy`, `audit-owner-without-policy-refuses`, `audit-owner-intact-guard-passes` |
| `--sandbox` (no guard checked, `data.sandbox`, `guards_not_checked`) | port, simplified | `audit-owner-flag-follows-the-sibling-policy`; that it checks no guard, by the Rust unit tests in `crates/relkit/src/guard/tests.rs` |
| `--strict` | port, simplified | `audit-strict-fails-on-a-remaining-baseline` |
| `--no-download` | port | `engine-local-archive`, `engine-tampered-archive`, `audit-no-download-without-a-cached-engine-refuses` |
| `--require-overlay` | withdrawn | — (overlay is withdrawn) |
| `exposure` | withdrawn | — (a subset of `audit`) |
| `overlay` | withdrawn | — |
| `--version`, as text and under `--json` | port | `version-names-the-engine-pins`, `version-json-lists-the-engine-pins` |
| bad usage under `--json` | port | `audit-usage-error-json` |
| `--no-download` covers the pinned build: absent from the cache it is refused before any request, and `RELKIT_PINNED_CACHE` names a cache whose checked archive stands in for the download | port | `delegate-runs-the-pinned-build-with-the-same-arguments-input-and-exit-code`; the wrappers by `crates/conformance/tests/wrappers.rs` |
| the installed relkit hands an invocation to the build `.github/relkit.pin` names, never to `.github/relkit.pyz` ([dx-delegate-1](DIFFERENCES.md#dx-delegate-1)) | port, simplified | `delegate-runs-the-pinned-build-with-the-same-arguments-input-and-exit-code`, `delegate-a-pinned-build-in-the-cache-runs-itself`, `delegate-update-runs-itself`, `delegate-a-tree-on-the-zipapp-layout-is-judged-without-starting-the-zipapp`, `delegate-a-failure-before-the-pinned-build-runs-exits-3`; the order of the rules and the root by the Rust unit tests in `crates/relkit/src/delegate/tests.rs` |
| `RELKIT_DELEGATE=0` keeps the installed relkit | port | `delegate-zero-keeps-the-installed-relkit` |

## `relkit.toml` keys (`[exposure]`)

| Key | Status | Cases |
| --- | --- | --- |
| a key `[exposure]` does not know is refused by name | port | `audit-unknown-exposure-key-refuses` |
| `exclude` | port | `audit-excluded-path-is-not-scanned`, `audit-exclude-glob-is-case-sensitive`, `audit-configured-owner-pattern-in-file-content`, `audit-exclusions-never-suppress-external-lfs-content`, `audit-owner-policy-files-cannot-be-excluded-or-baselined`, `audit-excluded-archive-is-judged-by-the-owners-rules` |
| `baseline` | port, simplified | `audit-recorded-finding-passes-and-is-reported`, `audit-second-kind-in-a-recorded-file-still-fails`, `audit-record-that-no-longer-matches-fails`, `audit-strict-fails-on-a-remaining-baseline`, `audit-owner-privacy-cannot-be-baseline-debt`; a recorded `private-value` is stale only while private values are declared: `audit-recorded-private-value-with-owner-values-goes-stale`, `audit-recorded-private-value-without-owner-values-is-not-stale`; an archive with an owner-policy member: `audit-owner-policy-file-inside-an-archive-cannot-be-baselined` |
| `private_paths` | port | `audit-private-path-surfaces`, `audit-declared-private-paths-keep-structural-exceptions` |
| `private_files` | port | `audit-private-path-surfaces` |
| `private_suffixes` | port | `audit-private-path-surfaces`, `audit-untracked-candidate-is-scanned` |
| `required_ignores`; a directory rule for a path that does not exist yet ([dx-audit-1](DIFFERENCES.md#dx-audit-1)) | port | `audit-required-ignores` |
| `allowed_users` | port | `audit-allowed-users-add-a-project-placeholder` |
| `betterleaks_config` | port | `audit-project-secret-policy-is-used`, `audit-named-secret-policy-is-used`, `audit-missing-secret-policy-falls-back-to-the-default` |
| `hosted_ci = "public-only"` | port | `audit-hosted-ci-public-only` |
| `forbid_png_metadata` | port | `audit-png-metadata` |
| `forbid_ai_attribution` | port | `audit-ai-attribution` |
| `forbid_internal_planning` | port | `audit-internal-planning-and-machine-observation` |
| `forbid_machine_observations` | port | `audit-internal-planning-and-machine-observation` |
| `[exposure.providers.*] role, allowed_surfaces` | port | `audit-provider-surface`, `audit-provider-cannot-be-an-owner-workflow` |
| `provenance_required`, `[exposure.provenance]` | port | `audit-provenance` |
| `owner_identities` | port | the push and history sections: `push-owner-commit-may-not-credit-an-agent`, `history-owner-identities` |
| `check_secrets`, `check_links` | withdrawn | — (no case sets them; cases run the engine stand-ins instead, see below) |
| `forbidden_suffixes`, `allowed_identities`, `include_candidates`, `inspect_archives` | withdrawn | the Rust implementation refuses them by name ([D6](DIFFERENCES.md#d6)): `audit-withdrawn-policy-key-refuses`; the behaviour of the last two defaults stays: `audit-untracked-candidate-is-scanned`, archive cases |
| `[changelog]` and `[release]` read and validated by every audit | port | `audit-invalid-changelog-settings-refuse`, `audit-invalid-release-settings-refuse` |
| `[changelog] profile`, `first_version` as `notes` reads them; `[release]` and `first_version` as `release next` reads them | port | the sections `notes` and `release next` below |
| `[changelog]` and `[release]` keys, as the other commands that use them read them | later slice | — |
| `[release] version_pattern` compiled with the owner pattern syntax ([D2](DIFFERENCES.md#d2)) | port | `audit-invalid-release-settings-refuse`; the refused constructs by the Rust unit tests in `crates/relkit/src/config/tests.rs` |
| `[changelog] section_aliases`, `generator.command`, `[release] candidate_artifact`, renamed changelog profile `vue-like`, profile `legacy` | withdrawn | refused by name ([D6](DIFFERENCES.md#d6)); the Rust unit tests in `crates/relkit/src/config/tests.rs` |

No key switches the engines off, so an audit that reaches them runs both. A case that
does not exercise a real engine runs the stand-ins this crate builds (`src/bin/`):
`run.env` sets `RELKIT_BETTERLEAKS` to `${stand_in_betterleaks}` and `RELKIT_LYCHEE` to
`${stand_in_lychee}`, with the pinned versions in `STAND_IN_BETTERLEAKS_VERSION` and
`STAND_IN_LYCHEE_VERSION`. Only an override's version is checked, so the command takes
its whole engine path, with no archive and no network, and each stand-in reports a clean
scan (exit `0` in `data.engines`) unless the case asks for a finding or a failure. A
case that exercises a real engine sets only the other engine's stand-in.

## Owner policy

| Surface | Status | Cases |
| --- | --- | --- |
| `.publication-private-values` | port | `audit-worktree-private-value`, `audit-private-values-are-case-insensitive-and-cover-paths`, `audit-wrapped-owner-value-is-still-private`, `audit-utf16-owner-value-is-scanned`, `audit-private-value-in-utf16-without-bom-and-in-binary` |
| a private value in text that is not clean UTF-8: behind a byte order mark that does not decode, in UTF-8 beside control characters that look like UTF-16, in UTF-8 with an invalid byte | port | `audit-private-value-behind-a-byte-order-mark-that-does-not-decode`, `audit-private-value-in-utf8-beside-control-characters-that-look-like-utf16`, `audit-private-value-in-utf8-with-an-invalid-byte`; the decodings themselves by the table `crates/relkit/tests/python/decode.json` |
| `.publication-owner.toml` `owner_workflows` | port | `audit-owner-workflow-and-patterns`, `audit-owner-privacy-cannot-be-baseline-debt` |
| `.publication-owner.toml` `[[patterns]]` (`personal-data`, `machine-observation`), searched in a file's whole text | port | `audit-owner-workflow-and-patterns`, `audit-configured-owner-pattern-in-file-content`, `audit-owner-pattern-dollar-before-a-final-newline` |
| invalid pattern refused | port | `audit-invalid-owner-pattern-is-refused` |
| `.publication-owner.toml` `version` other than 1, or a key it does not know, refused | port | `audit-owner-semantic-policy-other-version-refuses`, `audit-owner-semantic-policy-unknown-key-refuses` |
| an owner policy file that is not UTF-8 refused | port | `audit-owner-private-values-not-utf8-refuses`, `audit-owner-semantic-policy-not-utf8-refuses` |
| an owner policy file that exists but is not a regular file refused | port | `audit-owner-private-values-that-are-a-directory-refuse`, `audit-owner-semantic-policy-that-is-a-directory-refuses`; broken links and links to a directory by the unit tests in `crates/relkit/src/owner/tests.rs` |
| pattern syntax: look-around, backreferences and `(?a)` refused at load, `$` only at the end of the text ([D2](DIFFERENCES.md#d2)) | port, simplified | `audit-owner-pattern-with-look-around-is-refused`, `audit-owner-pattern-with-ascii-flag-is-refused`, `audit-owner-pattern-dollar-before-a-final-newline`; backreferences, atomic groups and conditionals by the Rust unit tests in `crates/relkit/src/owner/tests.rs` |
| a provider also declared as an owner workflow is refused | port | `audit-provider-cannot-be-an-owner-workflow` |
| empty or missing policy is no owner pass | port | `audit-owner-without-policy-refuses` |
| `RELKIT_PRIVATE_ROOT` | port | `audit-worktree-private-value`, `audit-relative-environment-root-resolves-from-the-parent`, `audit-environment-override-precedes-the-local-setting` |
| local `releasekit.privateRoot` | port | `audit-configured-owner-pattern-in-file-content`, `audit-configured-policy-applies-without-the-guard-requirement`, `audit-configured-policy-finds-a-private-value`, `audit-configured-missing-policy-refuses`, `audit-duplicate-local-setting-refuses` |
| sibling `<checkout>-private` only with `--owner` | port | `audit-unconfigured-sibling-is-ignored`, `audit-owner-flag-follows-the-sibling-policy` |
| owner-policy filenames private in any public tree | port | `audit-owner-policy-files-cannot-be-excluded-or-baselined` |
| `install.conf.yaml` overlay manifest | withdrawn | — |
| owner pre-push guard required by `--owner`: installed, intact, executable and reached by Git | port | `audit-owner-flag-requires-the-guard`, `audit-owner-intact-guard-passes`, `audit-owner-guard-without-the-projection-cannot-be-verified`; an intact guard with other line endings or its pins in another order, and one that is not executable, by the Rust unit tests in `crates/relkit/src/guard/tests.rs` |
| pre-push guard drift: each changed guarded input named with its pinned and current digest | port | `audit-owner-guard-names-each-changed-input`; the `[release] workflow` as a guarded input: `audit-owner-guard-pins-the-release-workflow` |
| pre-push guard templates older than the one `protect install` writes ([D7](DIFFERENCES.md#d7)) | withdrawn | `audit-owner-previous-guard-template-is-withdrawn` |
| a hook that is not UTF-8 ([D8](DIFFERENCES.md#d8)) | port, simplified | `audit-owner-guard-not-utf8-is-drifted`; a dispatcher by the Rust unit tests |
| `core.hooksPath` dispatchers with the `git-common-dir-hook-dispatcher` marker | port | `audit-owner-dispatcher-that-does-not-reach-the-guard-fails`, `audit-owner-compatible-dispatcher-reaches-the-guard` |
| commit guard as a `commit_guard` warning: missing, drifted, without its projection copy, a copy older than 0.34.0, an own hook without `audit --commit`; an own hook that is not executable naming `chmod +x` ([dx-guard-6](DIFFERENCES.md#dx-guard-6)) | port | `audit-owner-flag-requires-the-guard`, `audit-owner-drifted-commit-guard-is-a-warning`, `audit-owner-commit-guard-without-its-copy-is-a-warning`, `audit-owner-commit-guard-copy-too-old-is-a-warning`; an own hook by the Rust unit tests, its mode, which no case can set on Windows, in `crates/relkit/src/guard/native/tests.rs` on Unix |
| the command a guard message names works in the tree that shows it ([dx-guard-7](DIFFERENCES.md#dx-guard-7)): the zipapp guard in a tree on the zipapp layout naming the zipapp's installation and refresh; a tree on neither layout naming the installation from a worktree on the pin layout, under either guard; a pre-push hook without the guard's marker line named with moving it aside before the installation, on either layout | port | `audit-owner-guard-names-each-changed-input`, `audit-owner-guard-pins-the-release-workflow`, `audit-owner-drifted-commit-guard-is-a-warning`, `audit-owner-commit-guard-without-its-copy-is-a-warning`, `audit-owner-commit-guard-copy-too-old-is-a-warning`, `audit-owner-previous-guard-template-is-withdrawn`, `audit-owner-guard-not-utf8-is-drifted`, `protect-check-names-a-changed-input`, `protect-check-drifted-commit-guard-is-a-warning`, `push-missing-guard-alone-asks-no-rewrite`; a hook without the marker line and a hook that is not executable, on Unix, by the Rust unit tests in `crates/relkit/src/guard/tests.rs`; the trees on neither layout and both kinds of hook on the pin layout by those in `crates/relkit/src/guard/native/tests.rs` |
| the native guard on the pin layout ([dx-guard-1](DIFFERENCES.md#dx-guard-1)): intact, a changed input named, a changed copy, an input the record has no set for, the zipapp guard naming `.github/relkit protect install`, a tree on neither layout refused; two worktrees on different `relkit.toml` files passing audit and push under one record | port | `audit-owner-native-guard-intact-passes`, `push-owner-native-guard-passes-two-worktrees-on-different-policies`, `staged-owner-native-guard-names-a-changed-input`, `audit-owner-native-guard-changed-copy-has-drifted`, `audit-owner-native-guard-refuses-an-input-the-record-has-no-set-for`, `audit-owner-zipapp-guard-on-the-pin-layout-names-protect-install`, `push-owner-native-guard-in-a-tree-without-either-layout-refuses`; each input and hook state by the Rust unit tests in `crates/relkit/src/guard/native/tests.rs` |
| a tree on the zipapp layout under the native guard, judged against `[legacy]` ([dx-guard-2](DIFFERENCES.md#dx-guard-2)); a branch from before the move pushed with no refresh, its zipapp kept in `[legacy]` by the move and by a later refresh; its drift, at `protect check` and at a real push, naming the refresh from a worktree on the pin layout, which then re-pins it and lets the push pass; a missing or invalid record, a missing or changed copy, a missing or drifted commit hook and the zipapp commit guard beside the native pre-push hook naming the installation from a worktree on the pin layout, which then restores the guard, a missing record keeping the moved tree's zipapp in `[legacy]`; a deleted pre-push hook beside a record that parses named so at `protect check` and the push guard, the installation then letting a real push pass, a record that does not parse leaving the tree to the zipapp check; a pre-push hook of neither guard beside a record that parses named so too, one release-kit did not write with moving it aside, which the installation from the main worktree then needs before it restores the guard and lets a real push pass; an intact zipapp template beside such a record left to the zipapp check | port | `audit-owner-native-guard-judges-a-zipapp-tree-by-its-legacy-digests`, `push-owner-native-guard-refuses-a-changed-zipapp-by-name`, `push-owner-native-guard-passes-a-branch-from-before-the-move`, `push-owner-native-guard-drift-in-a-branch-from-before-the-move-names-a-refresh-on-the-pin-layout`, `protect-check-in-a-branch-from-before-the-move-with-a-changed-guard-copy-names-the-installation-on-the-pin-layout`, `protect-check-in-a-branch-from-before-the-move-with-a-drifted-commit-hook-names-the-installation-on-the-pin-layout`, `protect-check-in-a-branch-from-before-the-move-with-a-zipapp-commit-guard-copy-too-old-names-the-installation-on-the-pin-layout`, `protect-check-in-a-branch-from-before-the-move-with-an-invalid-guard-record-names-the-installation-on-the-pin-layout`, `protect-check-in-a-branch-from-before-the-move-with-the-zipapp-commit-guard-without-its-copy-names-the-installation-on-the-pin-layout`, `protect-check-in-a-branch-from-before-the-move-without-the-commit-hook-names-the-installation-on-the-pin-layout`, `protect-check-in-a-branch-from-before-the-move-without-the-guard-copy-names-the-installation-on-the-pin-layout`, `protect-check-in-a-branch-from-before-the-move-without-the-guard-record-names-the-installation-on-the-pin-layout`, `protect-check-in-a-branch-from-before-the-move-without-the-pre-push-hook-names-the-installation-on-the-pin-layout`, `push-owner-native-guard-without-its-pre-push-hook-in-a-branch-from-before-the-move-names-the-installation-on-the-pin-layout`, `protect-check-in-a-branch-from-before-the-move-with-a-foreign-pre-push-hook-names-the-installation-on-the-pin-layout`, `push-owner-native-guard-with-a-foreign-pre-push-hook-in-a-branch-from-before-the-move-names-the-installation-on-the-pin-layout`; a record that does not parse, a damaged hook release-kit wrote and an intact zipapp template beside a record that parses by the Rust unit tests in `crates/relkit/src/guard/native/tests.rs`; a hook that is not executable, which no case can make on Windows, by the Rust unit tests in `crates/relkit/src/guard/native/tests.rs` |
| a guarded input that cannot be examined is no absence ([dx-guard-3](DIFFERENCES.md#dx-guard-3)) | port | `audit-owner-native-guard-input-that-cannot-be-examined-refuses`; the record's reading, writing, sets and absence by the Rust unit tests in `crates/relkit/src/guard/record/tests.rs` |

## Finding kinds

| Kind | Status | Cases |
| --- | --- | --- |
| `home-directory` | port | `audit-escaped-windows-path-is-a-finding`, `audit-home-paths-and-placeholder-users`, `audit-allowed-users-add-a-project-placeholder` |
| `escapes-repository` | port | `audit-climb-out-of-the-repository` |
| `forbidden-kind` | port | `audit-forbidden-extension-even-when-unreadable-as-text` |
| `private-value` | port | `audit-worktree-private-value` and the owner-policy rows |
| `private-path` | port | `audit-private-path-surfaces`, `audit-owner-policy-files-cannot-be-excluded-or-baselined` |
| `not-ignored` | port | `audit-required-ignores` |
| `owner-workflow`, `personal-data`, `machine-observation` | port | `audit-owner-workflow-and-patterns`, `audit-configured-owner-pattern-in-file-content` |
| `internal-planning` | port | `audit-internal-planning-and-machine-observation` |
| `ai-attribution` | port | `audit-ai-attribution` |
| `provider-surface` | port | `audit-provider-surface` |
| `png-metadata` | port | `audit-png-metadata` |
| `provenance-missing`, `provenance-conflict`, `machine-derived` | port | `audit-provenance` |
| `external-content` | port | `audit-exclusions-never-suppress-external-lfs-content`, `audit-unsupported-compressed-file-is-external-content` |
| `external-repository` | port | `audit-gitlink-is-an-unaudited-external-repository` |
| `archive-path` | port | `audit-archive-entries-cannot-escape-the-artifact`, `audit-archive-symlinks` |
| `archive-limit` | port | `audit-unreadable-archive-is-archive-limit`, `audit-archive-nested-deeper-than-the-limit`; a member that cannot be read: `audit-archive-with-a-corrupt-member-is-archive-limit` ([D9](DIFFERENCES.md#d9)); a central directory said to start before the file: `audit-archive-whose-directory-starts-before-it-is-archive-limit` ([D11](DIFFERENCES.md#d11)); the member and size budgets: Rust unit tests held to the reference's table (`crates/relkit/tests/python/archives.json`) |
| archive contents (`private-value` in an entry, nested, by content) | port | `audit-private-values-inside-archives`, `audit-archive-nested-deeper-than-the-limit`; under an excluded path, by the owner's rules: `audit-excluded-archive-is-judged-by-the-owners-rules` |
| `hosted-ci` | port | `audit-hosted-ci-public-only`; the workflow reading: Rust unit tests held to the table the reference produced (`crates/relkit/tests/python/hosted_ci.json`) |
| overlay kinds | withdrawn | — |
| Betterleaks findings (engine exit `10`) | port | `engine-stand-in-finding`, `audit-project-secret-policy-is-used`, `engine-default-rules-find-a-credential` |
| Lychee link findings (engine exit `2`) | port | `audit-broken-local-link`, `audit-broken-heading-link`, `audit-heading-and-line-links` |
| engine operational failure (`engine_error`, exit `2`) | port | `audit-engine-operational-exit-refuses`, `engine-tampered-archive`, `audit-no-download-without-a-cached-engine-refuses` |

## Scope boundary of the worktree

| Behaviour | Status | Cases |
| --- | --- | --- |
| untracked, unignored candidates are judged; ignored files are not | port | `audit-untracked-candidate-is-scanned` |
| the worktree is read, not the index: an unstaged edit or deletion counts | port | `audit-worktree-reads-the-worktree-not-the-index` |
| a skip-worktree path is judged by its indexed bytes, present in the worktree or not | port | `audit-skip-worktree-path-is-judged-by-its-indexed-bytes` |
| symlinks, junctions and reparse points in the worktree | not black-box | portable fixtures cannot make them on every host; the Rust unit tests: for symlinks `a_path_below_a_symlink_is_not_in_the_worktree_but_the_symlink_is` in `crates/relkit/src/inventory.rs` and `a_symlink_is_judged_by_the_target_it_records` in `crates/relkit/src/exposure/scan/tests.rs`; for junctions, on Windows, `a_tracked_path_below_a_junction_refuses_the_worktree_and_names_the_junction` and `an_untracked_junction_is_refused_rather_than_read_as_the_repositorys` in `crates/relkit/src/inventory.rs`; another directory reparse point takes the same branch, by its tag not being a symlink's |
| engine scratch cleanup, `engine_cleanup_unconfirmed` | not black-box | needs an engine that cannot be stopped; the Rust unit test `an_engine_that_may_still_run_refuses_by_its_own_code_and_keeps_its_workspace` in `crates/relkit/src/audit.rs` |
| engine provisioning from a verified local archive | port | `engine-local-archive`, `engine-tampered-archive`, `audit-no-download-without-a-cached-engine-refuses` |
| engine download from the pinned release address over HTTPS, the proxy from the environment only ([D1](DIFFERENCES.md#d1)) | not black-box | a case cannot reach the release host; the Rust unit tests in `crates/relkit/src/engines/provision/tests.rs` download from a local HTTPS server under a test certificate authority, directly and through a proxy |
| operator-provisioned engines (`RELKIT_BETTERLEAKS`, `RELKIT_LYCHEE`), only their version checked | port | `engine-stand-in-finding`, `audit-engine-operational-exit-refuses`, and every case run with the stand-ins |

## Index scope (`audit --staged`)

The index audit judges what the next commit would publish: the policy scan and both
engines read the index, with `relkit.toml` and every tracked path's bytes taken from it,
whatever the worktree holds. The harness stages changes without committing them with
`[fixture.staged]`, and leaves a path unmerged with `[fixture.staged.conflicts]`.

| Behaviour | Status | Cases |
| --- | --- | --- |
| tracked content is read from the index: an unstaged edit or deletion does not change the verdict, a staged new file counts; `data.scope` is `staged` | port | `staged-judges-the-index-not-the-worktree` |
| untracked candidates are not judged | port | `staged-untracked-candidate-is-not-judged` |
| `relkit.toml` is read from the index: a worktree copy that does not parse is not read, and one that relaxes the policy does not apply | port | `staged-policy-is-read-from-the-index`, `staged-unstaged-policy-cannot-relax-the-index-verdict` |
| `relkit.toml` the index does not hold refuses with exit 2, `configuration_error`, whatever the worktree holds | port | `staged-policy-missing-from-the-index-refuses` |
| an unmerged index refuses with exit 2: `engine_error`, and each stage of a conflicted path unreadable | port | `staged-unmerged-index-refuses` |
| the index's own bytes, without Git filters: no smudge filter runs, a Git LFS pointer is `external-content` | port | `staged-index-is-read-without-git-filters` |
| a staged submodule entry is `external-repository` without a checkout; an indexed symbolic link is judged by the target it records | port | `staged-gitlink-is-an-external-repository-without-a-checkout`, `staged-symbolic-link-is-judged-by-its-indexed-target` |
| Lychee checks the Markdown of an export of the index | port | `staged-links-are-checked-in-the-indexed-markdown`, `staged-broken-link-in-the-index-fails` |
| Betterleaks scans the staged change in its `git --pre-commit --staged` mode, under the indexed secret policy and its relative files | port | `staged-secret-scan-judges-only-the-staged-change`, `staged-secret-scan-uses-the-indexed-policy` |
| `--strict` with `--staged`: the indexed baseline's findings fail | port | `staged-strict-fails-on-a-baseline-the-index-records` |
| `--owner` with `--staged`: owner values in the indexed bytes, the pre-push guard required, the commit guard a warning | port | `staged-owner-audit-judges-the-index-and-requires-the-guard` |
| `--owner` with `--staged`: the pre-push guard is checked against the worktree's relkit.toml, and cannot be verified when that copy does not load | port | `staged-owner-guard-with-an-unloadable-worktree-policy-cannot-be-verified` |
| run by a pre-commit hook of `git commit --all`, where Git names the commit's index in `GIT_INDEX_FILE`: that index is judged, and nothing stays in `.git/relkit/tmp` after a pass or a refusal | port | `staged-from-a-commit-hook-leaves-no-workspace` |
| text output and `--json` | port | `staged-policy-is-read-from-the-index` (text), every other index case (`--json`) |
| the indexed bytes are read in pieces bounded by bytes, one Git process each, not one per file | not black-box | the Rust unit tests in `crates/relkit/src/exposure/index.rs` |
| a worktree junction or symlinked directory does not change the index audit | not black-box | portable fixtures cannot make them on every host; the Rust unit test `a_directory_replaced_by_a_link_does_not_change_the_index_scope` in `crates/relkit/src/inventory.rs`, with a junction on Windows and a symlink elsewhere |

## Commit scope (`audit --commit`)

The commit audit judges what the next commit adds against the owner policy alone. It
reads no `relkit.toml`, except under `--owner` to name the inputs the native guard pins,
and runs no engine, so its cases set no engine stand-in. The
harness stages changes with `[fixture.staged]` and writes a message file with
`[fixture.outside]`.

| Behaviour | Status | Cases |
| --- | --- | --- |
| a staged added line naming a private value refuses with exit 1; the finding names the path; the hint says only what the commit adds was checked; `data` reports `scope`, `changed_paths`, `message_checked`, `owner_policy` | port | `commit-added-line-private-value` |
| only added lines are judged: an old line in an edited file, what an only-removing change leaves and a deleted file are not; a deletion is not counted | port | `commit-judges-only-what-the-commit-adds` |
| a name Git quotes in its diff is matched back to its change and reported unquoted | port | `commit-quoted-name-is-judged-by-its-added-lines` |
| a new path is judged by its name | port | `commit-new-path-name-carries-the-value` |
| a rename without a change is judged by its new name, not its old content | port | `commit-rename-is-judged-by-its-new-name` |
| an owner policy file entering the index is a `private-path` | port | `commit-owner-policy-file-entering-the-index` |
| a file Git shows as binary is judged whole by its decoded text | port | `commit-binary-file-is-judged-whole-by-its-text` |
| an archive Git shows as binary is judged whole, its members included | port | `commit-changed-archive-is-judged-whole` |
| a staged gitlink is judged by its path; its object is not read | port | `commit-gitlink-is-judged-by-its-path-only` |
| only the owner's kinds and `private-path` are judged; public findings are left to the full audit | port | `commit-public-findings-are-left-to-the-full-audit` |
| owner workflows and private patterns on added lines, with their details, in kind order | port | `commit-owner-workflow-and-patterns-on-added-lines` |
| `--message`: the message is judged without its comment lines and the verbose diff below the scissors line | port | `commit-message-is-judged-without-comments-or-verbose-diff` |
| `--message` without an editor (`GIT_EDITOR=:`): comment lines and what follows the scissors line are judged, as Git records them | port | `commit-message-without-an-editor-keeps-its-comment-lines` |
| `--message` and `commit.cleanup`: `strip`, `scissors` and `verbatim` are applied as Git applies them | port | `commit-message-cleanup-strip-drops-comments-without-an-editor`, `commit-message-cleanup-scissors-cuts-after-an-editor`, `commit-message-cleanup-scissors-without-an-editor-keeps-what-follows`, `commit-message-cleanup-verbatim-judges-what-follows-the-scissors` |
| a message naming a private value refuses as `commit message` | port | `commit-message-naming-the-value-refuses` |
| nothing staged passes; the report goes to standard output without `--json` | port | `commit-nothing-staged-passes` |
| before the first commit everything staged counts as added | port | `commit-first-commit-of-a-repository-is-judged` |
| no `relkit.toml` is read | port | `commit-needs-no-repository-policy`, and every commit case without one |
| no engine runs | port | every commit case, none of which provides an engine |
| no configured policy: exit 0, saying there is nothing to judge; the sibling only with `--owner` | port | `commit-without-a-configured-policy-judges-nothing`, `commit-added-line-private-value` |
| local `releasekit.privateRoot` and `RELKIT_PRIVATE_ROOT` turn the policy on without `--owner` | port | `commit-configured-policy-applies-without-the-flag`, and the cases that set `RELKIT_PRIVATE_ROOT` |
| a configured private root that is missing refuses with exit 2, `configuration_error` | port | `commit-configured-missing-policy-refuses` |
| Git cannot list the staged changes: exit 2, `check_error` | port | `commit-outside-a-repository-refuses` |
| a message file that cannot be read: exit 2, `check_error` | port | `commit-unreadable-message-refuses` |
| `--commit --strict` refused with exit 2 | port | `commit-refuses-strict` |
| `--commit --require-overlay` refused with exit 2 | withdrawn | — (`--require-overlay` is withdrawn) |
| `--commit --sandbox` refused with exit 2 | port | `commit-refuses-sandbox` |
| `--message` without `--commit` refused with exit 2 | port | `commit-message-needs-the-commit-scope` |
| `--owner` under the native guard: a staged change to a guarded input, a rename by either name, warns `guarded_input_changed` with its path and keeps the verdict and exit; a deleted required input, `relkit.toml` among them and the zipapp of a tree on the zipapp layout, asks for the file back instead of a guard refresh; in a tree on the zipapp layout, the refresh named is the one from a worktree on the pin layout; an unguarded change, a change the record accepts and a repository without the record do not warn ([dx-guard-4](DIFFERENCES.md#dx-guard-4)) | port | `commit-owner-change-to-a-guarded-input-warns-by-name`, `commit-owner-rename-out-of-a-guarded-input-warns-and-fails-on-its-finding`, `commit-owner-deleted-required-guarded-input-must-be-restored`, `commit-owner-deleted-policy-must-be-restored`, `commit-owner-deleted-zipapp-of-a-branch-from-before-the-move-must-be-restored`, `push-owner-native-guard-drift-in-a-branch-from-before-the-move-names-a-refresh-on-the-pin-layout`, `commit-owner-change-to-an-unguarded-file-does-not-warn`, `commit-owner-change-the-guard-already-accepts-does-not-warn`, `commit-owner-without-a-guard-record-does-not-warn`; the path comparison by the Rust unit tests in `crates/relkit/src/exposure/commit/tests.rs`, the text for a required and an optional input in `crates/relkit/src/guard/native/tests.rs` |
| private paths mounted by the `install.conf.yaml` overlay manifest | withdrawn | — (the overlay manifest is withdrawn) |
| the commit-msg hook `protect install` writes; `commit -a`, a pathspec, an amend, a merge and a linked worktree judged through it | port | the native hook on the pin layout ([dx-guard-1](DIFFERENCES.md#dx-guard-1)): `protect-install-commit-guard-judges-commits-through-git`; the suite builds no zipapp the reference's hook could run |

## Push scope (`audit --push`)

The push audit judges what one push publishes, as the pre-push hook runs it: the update
lines Git writes to the hook arrive on standard input, `--remote` names the destination.
It judges the commits the remote does not hold, the remote ref names and the objects
pushed, by the history rules below, and runs the secret scanner over those commits.
Cases give the updates in `run.stdin`; the harness sets fetched branches, tags and other
refs with `fixture.refs` and `[[fixture.tags]]`, makes commits on other branches with
`branch`, `start` and `merge`, and names a hosted `origin` with `remote_url`.

| Behaviour | Status | Cases |
| --- | --- | --- |
| the update lines on standard input decide what is judged; `data` reports `scope`, `remote`, `pushed_commits` | port | `push-stdin-judges-only-the-pushed-range`, `push-stdin-private-value` |
| an update subtracts the remote tip it names: the commits the remote holds are not judged | port | `push-stdin-judges-only-the-pushed-range` |
| a private value in a pushed commit: named by blob and path and by commit and line, exit 1 | port | `push-stdin-private-value` |
| the refusal says only the pushed commits were checked and asks to rewrite them, not the full audit's advice | port | `push-stdin-private-value` |
| a pushed commit's message | port | `push-commit-message-private-value` |
| the remote ref name a push creates | port | `push-remote-ref-name-private-value` |
| an annotated tag object a push carries | port | `push-annotated-tag-message-private-value` |
| a tag of a commit the remote holds pushes no commit and passes; no secret scan then | port | `push-tag-of-a-published-commit-pushes-no-commit` |
| a tag of an unpushed commit judges that commit | port | `push-tag-of-an-unpushed-commit-judges-it` |
| a ref aimed at a tree: the tree's files are read | port | `push-tree-object-is-read` |
| a new remote ref subtracts what the remote's tracking refs hold | port | `push-new-branch-judges-what-the-remote-does-not-hold`, `push-commit-another-tracking-ref-holds-is-not-judged-again` |
| a remote tip this checkout never fetched falls back to the tracking refs | port | `push-unfetched-remote-tip-falls-back-to-the-tracking-refs` |
| a remote with no tracking refs: every commit is judged | port | `push-to-a-remote-without-tracking-refs-judges-every-commit` |
| a destination named by URL subtracts nothing | port | `push-to-a-url-subtracts-nothing` |
| other branches, fetched or local, are outside the verdict | port | `push-judges-no-ref-the-push-does-not-carry` |
| the worktree is not read: a dirty checkout does not block a clean push | port | `push-dirty-worktree-does-not-block-a-clean-push` |
| a shallow checkout is not refused | port | `push-shallow-checkout-is-not-refused` |
| nothing on standard input, or deletions only: exit 0 before any policy is read | port | `push-empty-input-passes-without-reading-the-policy`, `push-deletion-pushes-nothing` |
| a push that carries commits reads relkit.toml: one that does not parse refuses with exit 2, `configuration_error` | port | `push-invalid-policy-refuses` |
| a malformed input line: exit 2, `invalid_arguments`, naming the line | port | `push-malformed-input-is-refused` |
| what GitHub Actions left on earlier pushes, said once and never refusing ([dx-audit-4](DIFFERENCES.md#dx-audit-4)): a failed job as red, a timed-out one as no verdict, a settled failure, another branch and a pull request passed over; a private repository in silence; runs that cannot be read named; the push of a release | port | `push-names-once-the-runs-of-earlier-pushes-that-failed-or-reached-no-verdict`, `push-says-nothing-about-the-runs-of-a-private-repository`, `push-passes-when-the-runs-of-earlier-pushes-cannot-be-read`, `release-local-github-runs-prepare-and-publish-in-one-invocation`; which run stands for a workflow by the Rust unit tests in `crates/relkit/src/release/ci_verdicts.rs` |
| a pushed object the checkout lacks: exit 2, `check_error` | port | `push-of-an-object-this-checkout-lacks-refuses` |
| `--push` without `--remote`, `--remote` without `--push`, `--push --strict`, `--push --sandbox`: exit 2, `invalid_arguments` | port | `push-needs-a-remote`, `push-remote-needs-the-push-scope`, `push-refuses-strict`, `push-refuses-sandbox` |
| `--push --require-overlay` refused | withdrawn | — (`--require-overlay` is withdrawn) |
| standard input from a terminal is refused | not black-box | a case's standard input is never a terminal, and no unit test exercises it |
| `--owner` requires the pre-push guard; a guard problem alone gives no rewrite hint | port | `push-missing-guard-alone-asks-no-rewrite` |
| `owner_identities`: an owner commit may not credit an agent; a contributor's commit may; a push of contributors' commits only is no misspelt identity; an identity matching nobody fails | port | `push-owner-commit-may-not-credit-an-agent`, `push-of-contributor-commits-leaves-their-attribution-to-them`, `push-misspelt-owner-identity-fails` |
| the secret scanner runs over the pushed commits: its finding exit refuses with exit 1, another failure with exit 2, `engine_error` | port | `push-secret-finding-refuses`, `push-secret-scanner-failure-refuses` |
| the scanner is given exactly the pushed range as its log options | not black-box | the engine stand-in does not read Git objects; the Rust unit test `the_secret_scanner_is_given_the_pushed_range_and_no_other_ref` in `crates/relkit/src/exposure/push/tests.rs` keeps it |
| the pre-push hook `protect install` writes runs `audit --push --owner --remote "$1"`; a real `git push` through it, a tag push and a deletion, a changed pinned projection | port | the native hook on the pin layout ([dx-guard-1](DIFFERENCES.md#dx-guard-1)), from a PATH without Python, with a changed pin as the changed pinned tool: `protect-install-writes-the-native-guard-that-a-real-push-runs`; the suite builds no zipapp the reference's hook could run |
| an older whole-history guard is recognised, refreshable and named with its adoption command; a pinned projection without `--push` refuses the guard | port, simplified | refreshed by `protect install`: `protect-install-replaces-an-older-whole-history-guard`; a zipapp older than `audit --push` refused naming `relkit update`: `protect-install-refuses-a-zipapp-too-old-to-run-the-push-audit`; the older template's own verdict is withdrawn ([D7](DIFFERENCES.md#d7)): `audit-owner-previous-guard-template-is-withdrawn` |

## History scope (`audit --history`)

The history audit judges the worktree as the default audit does, then every commit, blob,
path name, ref name and annotated tag that the publishable refs reach (`HEAD`, branches,
remote-tracking refs, tags and `refs/pull`, `refs/merge-requests`, `refs/changes`,
`refs/notes`), and runs both engines.

| Behaviour | Status | Cases |
| --- | --- | --- |
| a clean history passes; `data` reports `scope`, `untracked_present`, both engines | port | `history-clean-history-passes` |
| a tracked change refuses with exit 1, naming it; an untracked file is only counted | port | `history-requires-a-clean-tracked-tree` |
| a value a later commit removed: by blob and by commit and line | port | `history-removed-value-is-still-refused` |
| the content search keeps private values and owner workflow names off the Git command line, so a Git trace log holds neither | port | `history-content-search-keeps-private-values-off-the-command-line` |
| commit messages and raw commit headers | port | `history-commit-message-and-header` |
| path names in history | port | `history-path-name-carries-the-value` |
| public ref names and annotated tag messages; a ref name that will fail the audit is named before the history is read | port | `history-ref-names-and-tag-messages` |
| every publishable ref is read, such as a pull-request ref | port | `history-reads-every-publishable-ref` |
| the content checks over every blob: archive members, PNG metadata, a symbolic link leaving the repository; a submodule entry is `external-repository` | port | `history-blob-content-checks` |
| the public rules (home paths by blob and line, declared private paths by name, `provenance_required` by path) | port | `history-public-rules-judge-history` |
| `exclude` suppresses the public rules in history, never the owner policy, owner-policy file names or path names carrying an owner value | port | `history-exclusions-keep-the-owner-kinds` |
| a shallow checkout is refused, naming `git fetch --unshallow` | port | `history-shallow-checkout-is-refused` |
| a replace ref and an `info/grafts` file are refused, naming how to remove them | port | `history-replace-refs-and-grafts-are-refused` |
| `owner_identities` narrows attribution to the owners' commits | port | `history-owner-identities` |
| `allowed_identities`: commit and tag identities outside the list | withdrawn | — (the key is withdrawn, see `audit-withdrawn-policy-key-refuses`) |
| a history Git cannot walk is refused in Git's words, `check_failed`; a history scan that could not run refuses with exit 2, `check_error` | not black-box | needs a Git that misbehaves; the Rust unit tests `a_history_git_cannot_walk_is_refused_in_gits_words` in `crates/relkit/src/exposure/history/tests.rs` and `the_history_scan_runs_beside_the_engines_and_joins_the_verdict` in `crates/relkit/src/audit.rs` |
| `--history` with `--staged`, `--push` or `--commit` refused as two scopes | port | the Rust unit tests in `crates/relkit/src/cli.rs` |

## Published history

What a remote already holds cannot be taken back by rewriting it, so the push and history
audits list the owner policy's findings in that history instead of refusing them (the
`already_published` warning and `data.already_published`). Published means reachable from
`refs/remotes/<remote>/` of a remote whose URL is not a path on this machine: `origin`,
or `[release] remote` for the history audit, the pushed-to remote for a push.

| Behaviour | Status | Cases |
| --- | --- | --- |
| an owner finding in published history is listed, not refused: the warning, `remote`, `commits`, and each subject, kind and count, in data and as lines | port | `published-history-lists-what-the-remote-holds` |
| a finding only in unpushed commits is refused; the listing is empty and no warning is given | port | `published-value-only-in-unpushed-commits-is-refused` |
| listing is by object: unpushed commits and merges that inherit a published blob unchanged are listed | port | `published-blob-an-unpushed-merge-inherits-is-listed`, `published-push-inheriting-a-published-file-passes`, `published-push-merge-bringing-published-blobs-passes`, `published-push-revert-restoring-a-published-blob-passes` |
| a new blob that keeps a published line is refused | port | `published-new-blob-keeping-a-published-line-is-refused`, `published-push-new-blob-keeping-a-published-line-is-refused` |
| a published path name is listed; a new path name is refused | port | `published-path-name-is-listed-a-new-one-refused` |
| a tag does not publish its commit | port | `published-local-tag-does-not-publish` |
| public rules are never listed | port | `published-public-rules-still-refuse` |
| `machine-observation` is listed only while `forbid_machine_observations` is off | port | `published-observation-is-listed-while-the-public-rule-is-off`, `published-observation-is-refused-while-the-public-rule-is-on` |
| the worktree a release ships is still judged | port | `published-tree-a-release-ships-is-still-judged` |
| `[release] remote` decides which remote's history counts | port | `published-release-remote-decides-what-is-published` |
| nothing counts as published, saying why: a remote at a local path, no tracking refs, an unconfigured remote, a name that cannot be a remote | port | `published-remote-at-a-local-path-publishes-nothing`, `published-remote-without-tracking-refs-publishes-nothing`, `history-clean-history-passes`, `push-to-a-url-subtracts-nothing` |
| which URLs Git reaches on this machine (`file://`, a path, `C:/` only on Windows) | not black-box | the unit test `urls_are_read_as_git_reads_them` in `crates/relkit/src/exposure/published.rs` keeps the table |
| without an owner policy nothing is looked up: `already_published` is null | port | `published-nothing-is-looked-up-without-an-owner-policy` |
| `release prepare` names the listing and where its log is | later slice (`release`) | — |

## Owner guards (`protect install`, `protect check`)

`protect install` writes the native guard of the pin layout, where the reference wrote
its zipapp guard. Cases give the tree both layouts, so `relkit` reaches the hooks it
would write.

| Behaviour | Status | Cases |
| --- | --- | --- |
| a pre-push hook without the guard's marker line is refused with exit 2, `protection_error`, nothing written | port | `protect-install-refuses-to-replace-a-foreign-pre-push-hook` |
| a `core.hooksPath` hook that is not a compatible dispatcher is refused with exit 2 | port | `protect-install-refuses-a-hooks-path-that-is-not-a-compatible-dispatcher` |
| a hook with the guard's marker line is replaced, an edited one and an older template alike | port | `protect-install-replaces-a-hook-with-the-guard-marker-line`, `protect-install-replaces-an-older-whole-history-guard` |
| a commit-msg hook of someone else's leaves the commit guard out: `commit_guard` `skipped` and a warning with the reason | port | `protect-install-leaves-a-foreign-commit-msg-hook-and-says-why` |
| `--dry-run` prints the plan and its `plan_sha256` and writes nothing; another `--plan-hash` refuses with exit 2; the plan's own installs | port | `protect-install-dry-run-writes-nothing-and-binds-the-plan`; that a plan writes nothing and keeps its hash by the Rust unit tests in `crates/relkit/src/guard/install/tests.rs` |
| a tree with neither the pin nor the zipapp, or with a zipapp too old for `audit --push`, is refused with exit 2; a tree on neither layout before its hooks are judged ([dx-guard-7](DIFFERENCES.md#dx-guard-7)), the Rust implementation naming `relkit update --init` ([dx-update-4](DIFFERENCES.md#dx-update-4)) | port | `protect-install-refuses-a-tree-on-neither-layout`, `protect-install-refuses-a-zipapp-too-old-to-run-the-push-audit`; the order of the refusals and their text by the Rust unit tests in `crates/relkit/src/guard/native/tests.rs` |
| the native guard on the pin layout: hooks, `relkit-guard/` with the copies and the record, the tree's wrappers and `.gitattributes`, the pinned build placed in the cache, a second installation writing nothing ([dx-guard-1](DIFFERENCES.md#dx-guard-1)) | port | `protect-install-writes-the-native-guard-that-a-real-push-runs`, `protect-install-commit-guard-judges-commits-through-git`; the newest pin among the live worktrees and the installed copy, never moved to an older one, by the Rust unit tests in `crates/relkit/src/guard/install/tests.rs` |
| a tree on the zipapp layout is refused by the Rust implementation, naming `relkit update` ([dx-guard-5](DIFFERENCES.md#dx-guard-5)), a linked worktree among them; under the native guard naming the refresh from a worktree on the pin layout instead of the zipapp's command, nothing written; under a damaged native guard, its pre-push hook deleted or replaced by one of neither guard or its record missing, naming the installation from a worktree on the pin layout, after which the refusal names the refresh again; a hook release-kit did not write named with moving it aside, in place of the refusal to replace it; a linked worktree on the pin layout planned in the hooks of the common directory | port | `protect-install-refuses-a-tree-on-the-zipapp-layout`, `protect-install-in-a-linked-worktree-refuses-or-plans-by-its-layout`, `protect-install-in-a-branch-from-before-the-move-names-the-native-commands`, `protect-install-in-a-branch-from-before-the-move-without-the-pre-push-hook-names-the-installation-on-the-pin-layout`, `protect-install-in-a-branch-from-before-the-move-with-a-damaged-pre-push-hook-names-the-installation-on-the-pin-layout`; a missing record and a hook release-kit did not write by the Rust unit tests in `crates/relkit/src/guard/native/tests.rs` |
| `protect check`: an intact guard passes, a changed input fails with exit 1 and names it, a drifted commit guard is a `commit_guard` warning | port | `protect-check-intact-guard-passes`, `protect-check-names-a-changed-input`, `protect-check-drifted-commit-guard-is-a-warning`; each hook state through the `audit --owner` cases above, which share the check |
| `protect check` with `--dry-run` or `--plan-hash`: exit 2, `invalid_arguments`, naming the installation's preview in a worktree on the pin layout ([dx-guard-7](DIFFERENCES.md#dx-guard-7)) | port | `protect-check-refuses-dry-run-and-plan-hash` |

## Pin maintenance (`update`)

`update` on the pin layout is the Rust implementation's ([dx-update-1](DIFFERENCES.md#dx-update-1)),
and so are the move of a tree on the zipapp layout to it ([dx-update-2](DIFFERENCES.md#dx-update-2))
and the first pin of a tree on neither layout ([dx-update-4](DIFFERENCES.md#dx-update-4)):
the reference updated `.github/relkit.pyz`. A move case's tree carries a zipapp
(`fixture.zipapp`): since `relkit` judges a zipapp without running it, a stand-in
written member for member. The cases serve a second release of the relkit
under test on a mirror of its own (`fixture.next_release`), so an update of the version
downloads, checks and runs a real candidate.

| Behaviour | Status | Cases |
| --- | --- | --- |
| `--json` without `--dry-run` or `--yes`: exit 2, `confirmation_required`, nothing read | port | `update-json-without-yes-or-dry-run-needs-confirmation` |
| mode `version`: the release's `sha256.sum` and archives downloaded and checked, the pin written and staged, the candidate's `--version` and audit run, then the guard both hooks run rewritten, with no `protect install` | port, simplified | `update-version-pins-the-next-release-and-rewrites-the-guard-both-hooks-run` |
| mode `current`: nothing downloaded, written or re-pinned; a guard that no longer accepts the tree is a `guard_not_current` warning naming `--refresh-guard` | port, simplified | `update-current-says-the-release-is-pinned-and-re-pins-nothing` |
| mode `refresh` (`--refresh-guard` at the pinned version): nothing downloaded or written in the tree, the changed input alone re-pinned, a real push through the refreshed guard passing; without a guard, exit 2 naming `relkit protect install` | port, simplified | `update-refresh-re-pins-a-changed-input-at-the-pinned-version`, `update-refresh-without-a-guard-names-protect-install` |
| "re-pinned" only for an input whose digest changes; an update of the version re-pins only the files it writes, another changed input refuses with exit 2 naming it and `--refresh-guard`; with `--refresh-guard` it is re-pinned too | port, simplified | `update-version-refuses-a-changed-input-it-does-not-write-without-refresh-guard`, `update-version-pins-the-next-release-and-rewrites-the-guard-both-hooks-run`; the sets by the Rust unit tests in `crates/relkit/src/update/tests.rs` |
| `--dry-run` writes nothing; the plan and its `plan_sha256` are stable across runs; another `--plan-hash` refuses with exit 2 | port | `update-dry-run-writes-nothing-and-plan-hash-binds-the-apply`; the plan's bytes and digest by the Rust unit tests |
| a failed candidate restores the tree: written paths from `HEAD`, created ones removed, nothing staged | port, simplified | `update-failed-candidate-restores-the-tree`; the restore by the Rust unit tests |
| the sh wrapper indexed as 100755, missing wrappers written, `.gitattributes` keeping them LF; exactly those paths staged | port | `update-indexes-the-sh-wrapper-as-a-program-and-keeps-the-wrappers-lf` |
| a linked worktree: its pin written and staged there, the guard accepting both worktrees' pins | port | `update-in-a-linked-worktree-keeps-the-pin-of-the-other` |
| refused with exit 2 before a download: tracked changes, a foreign pre-push hook, a pending update or move, a mirror without `--release` (named by its variable, never its value); a pending update of the Python implementation naming the tree its rollback runs in; a tree on neither layout refused before a pending update or move ([dx-update-1](DIFFERENCES.md#dx-update-1)), naming `relkit update --init` ([dx-update-4](DIFFERENCES.md#dx-update-4)) | port | `update-refuses-a-tree-with-tracked-changes`, `update-refuses-a-foreign-pre-push-hook-before-it-downloads`, `update-refuses-while-an-earlier-update-is-pending`, `update-from-a-mirror-needs-the-release-named`, `update-in-a-tree-on-neither-layout-refuses-before-an-unfinished-update`; the tree a receipt names by the Rust unit tests in `crates/relkit/src/update/tests.rs` |
| `--rollback`, `--prune-backups`, `--repository`, `--artifact`, `--sha256`: exit 2, `invalid_arguments`, each naming what replaced it, `--rollback` also the restore of a move | withdrawn | `update-withdrawn-options-name-what-replaced-them` |
| mode `move` ([dx-update-2](DIFFERENCES.md#dx-update-2)): a tree on the zipapp layout moved once: the record written `pending` first, the pin and wrappers written and staged (sh wrapper 100755), `.github/relkit.pyz` removed with `git rm`, the candidate checked, the native guard written last, the record then `moved`; the Python update's receipt and backups with their total size and tracked files naming `relkit.pyz` listed, not changed; a real commit and push through the new hooks without Python | port | `update-move-moves-a-zipapp-tree-to-the-pin-and-records-what-it-replaced`; the record's bytes in both states, the hook bytes it keeps and the lists by the Rust unit tests in `crates/relkit/src/update/moving/tests.rs` |
| a move of a linked worktree: its own pin, wrappers and `git rm`, the record gaining only its tree; the guard accepting both trees | port | `update-move-in-a-linked-worktree-adds-its-tree-to-the-record`; a later move's entry by the Rust unit tests |
| the restore order of `docs/updates.md`: each restored file's SHA-256 equal to the record's, the commit guard's copy among them, `relkit-guard/` gone, `relkit protect check` finding the owner's pre-push and commit guards installed; the `moved` record beside those hooks refusing with exit 2 until its directory is renamed `relkit-pyz-layout.restored-<UTC time>`; under a `core.hooksPath` of dispatchers outside the repository, the record naming `<common>/hooks` as `hooks_path` and the restore there leaving the dispatchers' bytes and `core.hooksPath` as they were; the `moved` record beside a deleted native pre-push hook whose guard record still parses refusing with exit 2 in either worktree, naming the installation that writes the hook again, after which the move of the other tree passes, and so beside a pre-push hook of neither guard ([dx-update-2](DIFFERENCES.md#dx-update-2)) | port | `update-move-restore-puts-the-zipapp-tree-and-its-hooks-back-from-the-record`, `update-move-restore-under-an-outside-hooks-path-leaves-the-dispatcher-alone`, `update-move-of-a-branch-from-before-the-move-without-the-pre-push-hook-names-the-installation-on-the-pin-layout`; a hook of neither guard, and an intact zipapp template left to the restore's last step, by the Rust unit tests in `crates/relkit/src/update/tests.rs` |
| the restore's own check: `python .github/relkit.pyz protect check` passing on the restored tree, and a commit and a push through the restored zipapp hooks | not black-box | running the restored zipapp needs Python, which the suite never runs: no case runs it |
| an interrupted move: the pending record refuses with exit 2 naming the restore order, nothing changed or downloaded | port | `update-move-interrupted-leaves-a-pending-record-that-names-the-restore`, `update-refuses-while-an-earlier-update-is-pending` |
| a move in a repository without a guard: the record `moved` with nothing written outside the tree, a later update not refused as after a restore | port | `update-move-without-a-guard-lets-the-next-update-run` |
| a move over a guard that does not accept the tree: exit 2 naming the change and the command that re-pins it ([dx-update-3](DIFFERENCES.md#dx-update-3)); under the native guard without its record, naming the installation from a worktree on the pin layout, after which the move passes | port | `update-move-refuses-a-tree-the-zipapp-guard-does-not-accept`, `update-move-of-a-branch-from-before-the-move-without-the-guard-record-names-the-installation-on-the-pin-layout` |
| a hook release-kit does not manage that calls the zipapp: the move refused with exit 2 before a download, naming each such hook | port | `update-move-refuses-hooks-of-the-project-that-run-the-zipapp` |
| `--refresh-guard` on the zipapp layout: exit 2 naming the zipapp's `update --refresh-guard` and the move, in a linked worktree too; under the native guard naming the refresh from a worktree on the pin layout and the move, each of which then exits 0 and leaves the guard valid; under a damaged native guard naming the installation from a worktree on the pin layout | port | `update-refresh-guard-on-the-zipapp-layout-names-both-commands`, `protect-install-in-a-linked-worktree-refuses-or-plans-by-its-layout`, `update-refresh-guard-in-a-branch-from-before-the-move-names-the-native-commands`; the damaged guard by the Rust unit tests in `crates/relkit/src/update/tests.rs` |
| mode `init` (`--init`, [dx-update-4](DIFFERENCES.md#dx-update-4)): a tree on neither layout pinned once: the plan with `pinned` `null`, the pin, both wrappers (sh wrapper 100755) and `.gitattributes` created and staged, no record, the candidate checked, the native guard installed though none was, accepting the tree's policy and pin; `--dry-run` writing nothing and its `plan_sha256` binding the apply; a real commit and push through the new hooks without Python | port | `update-init-pins-a-tree-on-neither-layout-and-installs-the-guard-both-hooks-run`; the plan's empty earlier pin by the Rust unit tests in `crates/relkit/src/update/tests.rs`, the guard's record planned before the pin is written equal to the one the installation then takes by those in `crates/relkit/src/guard/install/tests.rs` |
| a first pin under an installed native guard, in a linked worktree: a guarded input it does not write refused with exit 2 naming `--init --refresh-guard`, nothing staged; with `--refresh-guard` that input re-pinned beside the other worktree's, which stays valid | port | `update-init-in-a-linked-worktree-under-the-native-guard-re-pins-its-policy-only-with-refresh-guard`; the refusal's text by the Rust unit tests in `crates/relkit/src/update/tests.rs` |
| `--init` in a tree with the pin or the zipapp: exit 2 before a download, naming `relkit update` without it; a first pin refused before a download without `relkit.toml` or under the zipapp guard, the latter naming both ways out | port | `update-init-refuses-a-tree-with-a-pin-or-a-zipapp-naming-the-update-that-applies`; the zipapp guard's refusal word for word, and that its hook moved aside lets a first pin through, by the Rust unit tests in `crates/relkit/src/update/tests.rs` |
| a first pin beside a commit-msg hook release-kit did not write: the plan and the result say the commit guard is not installed and why, `guard.commit_guard` `skipped` with the `commit_guard` warning `protect install` gives, the project's hook byte for byte as it was; an apply with another `--plan-hash` refused with exit 2, nothing written | port | `update-init-leaves-a-commit-msg-hook-of-the-project-alone-and-warns` |
| the latest release from the repository's `releases/latest` redirect | not black-box | no case reaches GitHub; the tag read from the redirect by the Rust unit tests |

## Release notes (`notes`)

`relkit notes VERSION` prints the entry the changelog already carries for a version,
checked against the `[changelog] profile`; it never regenerates it. Its standard output
is that entry, so a case states it whole with `expect.stdout_exact`, and states the files
`--output` leaves with `[expect.files]` and `expect.files_absent`. The profiles a
consumer can select are `strict` and `conventional-changelog`; without a profile an
entry is read by the `strict` rules, as a release reads it, because the reference's
default there, `legacy`, is withdrawn ([D6](DIFFERENCES.md#d6),
[dx-notes-1](DIFFERENCES.md#dx-notes-1)).

| Behaviour | Status | Cases |
| --- | --- | --- |
| the entry from its heading to the next version's heading, without trailing blank lines and with one newline; a tag names the entry of its version without the v | port | `notes-prints-the-entry-byte-for-byte-and-reports-on-stderr`, `notes-the-last-entry-runs-to-the-end-of-the-changelog` |
| standard output is the entry alone and the summary goes to standard error; on failure standard output stays empty | port | `notes-prints-the-entry-byte-for-byte-and-reports-on-stderr`, `notes-missing-version-fails-with-empty-stdout`, `notes-changelog-that-is-not-utf8-refuses` |
| `--output`: the same bytes in the file, relative to the root, the summary on standard output; a changelog's CRLF and hard breaks kept | port | `notes-output-writes-the-entry-and-reports-on-stdout`, `notes-crlf-and-markdown-hard-breaks-are-kept-in-the-export` |
| `--output` refused, exit 2, when it would replace the changelog or `relkit.toml`, or its directory is missing; the file left as it was | port | `notes-output-may-not-replace-the-changelog`, `notes-output-may-not-replace-the-policy`, `notes-output-into-a-missing-directory-refuses` |
| `--output` naming a hard link to the changelog refused | not black-box | the fixture cannot make a hard link; `an_output_naming_the_changelog_or_the_policy_is_refused_by_any_name` in `crates/relkit/src/notes/tests.rs` keeps it |
| a failed replacement keeps the previous file and leaves no temporary file | not black-box | needs a replacement that fails; `a_failed_replacement_keeps_what_was_there_and_leaves_no_temporary_file` in `crates/relkit/src/notes/tests.rs` keeps it |
| `--json`: `data.version`, `data.notes`, `data.output`; the summary on standard error | port | `notes-json-carries-the-entry-in-data`, `notes-json-output-names-the-written-file` |
| `--changelog` | port | `notes-changelog-flag-reads-another-file` |
| `--root`: the policy, the changelog and a relative `--output` there; no Git repository needed | port | `notes-root-names-the-policy-changelog-and-output-without-git` |
| no entry for the version: exit 1, `missing_notes` at line 1; no `--output` file | port | `notes-missing-version-fails-with-empty-stdout`, `notes-missing-version-is-missing-notes-and-writes-no-output` |
| an entry the profile refuses: exit 1, `invalid_notes` with the path and line; an existing `--output` kept | port | `notes-invalid-entry-fails-at-its-line-and-keeps-the-previous-output`, `notes-invalid-entry-is-invalid-notes-with-its-line` |
| an unknown profile, a `relkit.toml` that does not parse or is not UTF-8: exit 2 naming the policy | port | `notes-unknown-profile-refuses`, `notes-policy-that-is-not-toml-refuses`, `notes-policy-that-is-not-utf8-refuses` |
| a changelog that is missing or not UTF-8: exit 2, `io_error` | port | `notes-missing-changelog-refuses`, `notes-changelog-that-is-not-utf8-refuses` |
| no version argument: a usage error | port | `notes-without-a-version-is-a-usage-error` |
| headings inside comments and fenced code neither start nor end an entry | port | `notes-headings-inside-code-and-comments-are-not-entries`, `notes-comment-opened-inside-code-does-not-hide-the-next-release` |
| `strict`: any heading form and prose; empty and duplicate entries refused | port | `notes-strict-profile-keeps-hand-written-prose`, `notes-strict-profile-refuses-an-empty-entry`, `notes-strict-profile-refuses-a-duplicate-entry-at-the-second-heading` |
| `conventional-changelog` heading: `## [SemVer](compare URL) (YYYY-MM-DD)`, a real date, a compare link from a different previous version to this one | port | `notes-conventional-heading-needs-a-valid-date`, `notes-conventional-heading-needs-its-date`, `notes-compare-link-must-join-a-previous-version-to-this-one`, `notes-own-changelog-compare-link-between-commits-is-refused` |
| `conventional-changelog` first release: a releases/tag link only for `first_version` | port | `notes-first-release-needs-the-declared-first-version`, `notes-declared-first-version-takes-a-release-link` |
| `conventional-changelog` sections: the closed set, editorial `Highlights` and `BREAKING CHANGES`, a visible commit link naming its own commit on each change's top-level line | port | `notes-curated-entry-keeps-highlights-details-and-breaking-explanation`, `notes-unsupported-section-is-refused`, `notes-commit-link-on-a-continuation-line-is-refused`, `notes-commit-link-in-a-comment-does-not-count`, `notes-commit-link-in-a-code-span-does-not-count`, `notes-commit-link-must-name-its-own-commit` |
| `--strict` does not weaken `conventional-changelog`; without a profile it applies the strict checks | port | `notes-strict-flag-cannot-weaken-the-conventional-profile`, `notes-strict-flag-without-a-profile-refuses-an-empty-entry`, `notes-strict-flag-without-a-profile-refuses-a-duplicate-entry`, `notes-strict-flag-without-a-profile-keeps-hand-written-prose` |
| `notes` without a profile and without `--strict`: the `strict` rules, not the reference's `legacy` | port, simplified | `notes-without-a-profile-reads-the-entry-as-strict` ([dx-notes-1](DIFFERENCES.md#dx-notes-1)) |
| `[changelog] section_aliases` | withdrawn | — ([D6](DIFFERENCES.md#d6)) |
| `--draft`, `--from-tag`, `--write` | port | the cases of [Release-note drafts](#release-note-drafts-notes---draft---from-tag---write) |

## Next release number (`release next`)

`relkit release next --bump {patch,minor,major}` proposes the next version from the
latest stable publication. The cases publish through the portable `directory`
publisher, one through `stand-in-gh`: a publication is `.cache/releases/vX.Y.Z/relkit-release.json`, left in the
worktree, and the annotated tag this checkout holds.

| Behaviour | Status | Cases |
| --- | --- | --- |
| no publication: `changelog.first_version`, whatever the bump; refused without it | port | `release-next-first-release-is-the-declared-first-version`, `release-next-version-tags-without-a-publication-leave-the-first-version`, `release-next-without-a-first-version-refuses` |
| `--bump patch`, `minor`, `major` from the highest publication, resetting the lower parts | port | `release-next-patch-follows-the-published-version`, `release-next-minor-resets-the-patch`, `release-next-major-resets-the-minor-and-the-patch` |
| text lines and the summary; `--json` `data.next` with the previous publication | port | `release-next-patch-follows-the-published-version`, `release-next-minor-resets-the-patch` |
| only a publication is a boundary: an unpublished higher tag is not; an occupied tag for the number is reported, not skipped | port | `release-next-an-unpublished-higher-tag-is-not-a-boundary`, `release-next-an-occupied-tag-is-reported-and-not-skipped` |
| a publication whose tag is missing here, or outside this history, refused | port | `release-next-a-published-tag-missing-here-refuses`, `release-next-a-published-tag-outside-this-history-refuses` |
| a publication directory without its manifest, or whose manifest names another version, refused | port | `release-next-a-publication-without-its-manifest-refuses`, `release-next-a-manifest-naming-another-version-refuses` |
| without `--bump`, an unknown bump, a version argument, no `[release]` table, an invalid `version_pattern`: refused | port | `release-next-without-bump-refuses`, `release-next-unknown-bump-is-a-usage-error`, `release-next-takes-no-version`, `release-next-without-a-release-table-refuses`, `release-next-invalid-version-pattern-refuses` |
| the `github` publisher: releases listed by GitHub, tags read from the remote; a draft or a release GitHub marks as a prerelease is no boundary; a published tag missing here, or outside this history, refused | port | `release-next-reads-the-published-releases-on-github`, `release-next-on-github-only-a-stable-published-release-is-a-boundary`, `release-next-on-github-a-published-tag-missing-here-refuses`, `release-next-on-github-a-published-release-outside-this-history-refuses` |
| a local publication receipt: one whose release disappeared refused, another destination's ignored | port | `release-next-a-receipt-whose-release-disappeared-refuses`, `release-next-a-receipt-of-another-destination-is-not-this-history` |
| `--prerelease` | withdrawn | — |

## Release coordination (`release`)

The cases reach GitHub, the SSH remote and the project's commands through the
stand-ins every case has first on `PATH` (`gh`, `ssh`, `relkit-case-command`; see
`src/stand_in.rs`), and seed receipts as the reference wrote them. The other actions
and publishers are later slices.

| Behaviour | Status | Cases |
| --- | --- | --- |
| `release prepare`, `plan` and `run --publish --plan-hash` with `publisher = "github"`: the local candidate, the tag pushed over SSH, a draft, the upload, publication and its verification against the signed release statement, the receipt | port | `release-run-publishes-a-prepared-candidate-to-github` |
| `release status` reads a receipt: its plan's fingerprint over the canonical JSON, checked against the committed configuration and changelog | port | `release-status-reads-a-receipt-the-suite-wrote` |

## Release run on GitHub (`release plan`, `run`, `resume`, `verify`)

The cases publish to `stand-in-gh` with `publisher = "github"`, where relkit creates the
draft and publishes it, and with `publisher = "github-actions"` and
`release.candidate_jobs`, where a tagless run built the candidate and the run of the
tag's push publishes it: the stand-in shows that run and its release only once the tag
is in `${remote}`. The tag reaches `${remote}` over `stand-in-ssh`.

| Behaviour | Status | Cases |
| --- | --- | --- |
| `plan` is read-only, also with `--publish`; `run` without `--publish` writes nothing | port | `release-plan-is-read-only-even-with-publish`, `release-run-without-publish-refuses-before-any-service-file` |
| planning refuses before any tag: a dirty worktree, another committed version, an empty changelog entry, an undeclared first release, an unknown `[release]` key | port | `release-run-refuses-a-dirty-worktree-and-another-committed-version`, `release-run-refuses-an-empty-changelog-entry-before-the-tag`, `release-plan-of-a-first-release-needs-the-declared-first-version`, `release-plan-refuses-an-unknown-release-setting` |
| `release.require_guard`: refused without the owner guard before any check; planned with it installed | port | `release-run-without-the-required-guard-refuses-before-the-checks`, `release-plan-with-the-required-guard-installed-plans` |
| the remote must be `release.repository` on github.com | port | `release-plan-refuses-a-remote-of-another-repository`, `release-plan-refuses-a-remote-on-another-host` |
| tags: drift of a published tag, a published tag outside the ancestry, an existing release tag and a branch of its name refused; personal and pre-release tags ignored; loose and packed refs alike | port | `release-plan-refuses-a-published-tag-that-differs-locally`, `release-plan-refuses-a-published-tag-outside-the-release-ancestry`, `release-plan-refuses-a-planned-tag-that-already-exists`, `release-plan-refuses-a-branch-named-as-the-tag`, `release-plan-does-not-refuse-tags-outside-the-stable-line`, `release-plan-reads-loose-and-packed-tags-alike` |
| a draft of the release tag is never adopted; two of them are ambiguous | port | `release-plan-refuses-a-draft-of-the-planned-tag`, `release-plan-refuses-two-drafts-of-the-planned-tag` |
| the release heading compares the previous published release to this one | port | `release-plan-refuses-a-compare-link-from-another-boundary` |
| the project's own version file, commands with `{temp}`, asset names and checksum manifest | port | `release-run-follows-the-projects-own-version-file-commands-and-assets`, `release-prepare-refuses-a-checksum-manifest-that-does-not-match`, `release-run-publishes-a-checksum-manifest-that-matches` |
| `version_pattern` in multi-line mode on the committed version file, CRLF read as LF, with and without a final newline: a `VERSION` file, a Python module, a changelog heading, an MSBuild project | port | `release-plan-reads-the-version-of-a-version-file`, `release-plan-reads-the-version-of-a-python-module`, `release-plan-reads-the-version-of-a-changelog-heading`, `release-plan-reads-the-version-of-an-msbuild-project` |
| `{python}` names the interpreter on `PATH`; without one a release using it is refused before any command ([dx-python-1](DIFFERENCES.md#dx-python-1)) | port, simplified | `release-plan-refuses-the-python-placeholder-without-a-python-on-path` |
| a stale `--plan-hash` and a held lock refused; the refusal names the lock's recorded owner | port | `release-run-refuses-a-stale-plan-hash`, `release-run-refuses-while-another-release-holds-the-lock`, `release-run-names-the-recorded-owner-of-a-held-lock` |
| the push: exactly the planned branch and tag; a lost push response reconciled; a refusing pre-push hook never bypassed, and resume pushes after it; a push the remote accepted but does not show yet pending with exit 3 and `release_pending`, naming `release resume`, which publishes once the remote shows the tag | port | `release-run-pushes-only-the-planned-branch-and-tag`, `release-run-reconciles-a-push-whose-response-was-lost`, `release-run-stops-at-a-refusing-pre-push-hook-and-resumes`, `release-run-is-pending-while-the-remote-does-not-show-the-pushed-tag-and-resumes` |
| verification with `publisher = "github"`: the signed release statement and each asset's membership, before the smoke; smoke on the exact committed blobs; what gh printed when the statement could not be verified quoted with a credential in a URL replaced | port | `release-run-needs-the-signed-release-statement`, `release-run-keeps-the-credential-of-a-url-out-of-the-refusal-of-an-unverified-statement`, `release-run-with-an-unverifiable-asset-signature-does-not-smoke`, `release-run-smokes-the-exact-committed-blobs` |
| receipts: one of an unknown schema refused as it is; one whose plan adds a force push refused against the committed configuration; one older than `require_provenance` still requires provenance | port | `release-resume-refuses-an-unreadable-receipt-and-pushes-nothing`, `release-verify-refuses-a-receipt-that-adds-a-force-push`, `release-status-of-a-receipt-older-than-the-provenance-setting-requires-provenance` |
| `github-actions`: plan reads the workflow's jobs statically (matrix labels, literal names, optional jobs), reports what it cannot read, refuses an undeclared required job, and prints the asset set and caveats on standard error | port | `release-plan-on-actions-prints-the-asset-set-and-caveats-outside-the-json`, `release-plan-on-actions-reads-matrix-labels-names-and-optional-jobs`, `release-plan-on-actions-reports-workflow-jobs-it-cannot-read`, `release-plan-on-actions-reports-required-jobs-behind-expression-names`, `release-run-on-actions-refuses-a-required-job-the-workflow-does-not-declare` |
| `github-actions`: the run waits for the tag's run, needs every leg of a required job, refuses two matching runs, a missing job and a failed leg, waits out a run of another tag, and records a failed run apart from the publication | port | `release-run-on-actions-waits-for-the-tag-workflow-and-verifies-its-release`, `release-run-on-actions-needs-every-leg-of-a-required-matrix-job`, `release-run-on-actions-names-the-failed-leg-of-a-required-matrix-job`, `release-run-on-actions-refuses-two-matching-tag-runs`, `release-run-on-actions-refuses-a-run-without-a-required-job`, `release-run-on-actions-waits-out-a-run-of-another-tag`, `release-run-on-actions-records-a-failed-tag-workflow-apart-from-the-publication` |
| `github-actions`: verification of what CI published: immutable, the committed notes, the exact asset set, provenance the tag's run signed in the observed attempt, required by default and skipped only when `require_provenance = false` | port | `release-run-on-actions-refuses-a-mutable-release`, `release-run-on-actions-refuses-notes-that-differ-from-the-changelog`, `release-run-on-actions-refuses-an-asset-outside-the-plan`, `release-run-on-actions-refuses-provenance-of-another-attempt`, `release-run-on-actions-requires-build-provenance-by-default`, `release-run-on-actions-without-declared-provenance-verifies-only-the-release` |
| `github-actions`: a draft the tag's workflow leaves is checked against the candidate and published, or refused and left a draft ([dx-actions-1](DIFFERENCES.md#dx-actions-1)) | port, simplified | `release-run-on-actions-checks-and-publishes-a-draft-the-tag-workflow-left`, `release-run-on-actions-refuses-a-draft-with-an-asset-the-candidate-lacks` |
| `release.check_branch` with `check_jobs` ([dx-release-8](DIFFERENCES.md#dx-release-8)): the plan names the step; the release commit is pushed there and its checks pass before the tag and the publication branch, then the branch is removed; a failed, a cancelled and a never started check stop the run before the tag; checks that outlast `timeout` leave it pending with exit 3, and `resume` waits for the same run without a second push; checks the commit already passed count; a publication branch that moved meanwhile is refused before the tag; one setting without the other refused | port | `release-run-publishes-once-the-commit-passed-its-checks-on-the-check-branch`, `release-run-stops-before-the-tag-when-a-branch-check-failed`, `release-run-stops-when-a-branch-check-was-cancelled`, `release-run-stops-when-a-branch-check-does-not-start`, `release-run-is-pending-while-branch-checks-run-and-resume-publishes-the-same-commit`, `release-run-takes-the-checks-the-release-commit-already-passed`, `release-run-refuses-before-the-tag-when-the-branch-moved-during-the-checks`, `release-plan-refuses-a-check-branch-without-its-jobs`; each job conclusion, and a required job that passed beside others still running, by the unit tests of `release/branch_checks.rs` |
| `resume` of a verified release verifies again without pushing; a second `run` is refused | port | `release-run-on-actions-waits-for-the-tag-workflow-and-verifies-its-release` |
| `verify` of a `github-actions` release reads the tag's run again and verifies the release, its files and the provenance that run signed, changing nothing; a provenance attestation GitHub does not verify and an asset changed behind its digest fail it; after a failed tag workflow it verifies the artifacts and leaves the release unaccepted | port | `release-verify-on-actions-checks-the-release-again-and-publishes-nothing`, `release-run-on-actions-records-a-failed-tag-workflow-apart-from-the-publication` |
| `release abandon`: only once the remote tag is gone, never while a release or draft exists or after publication, with a reason kept in the receipt; a later run archives the abandoned receipt; the same with the Actions publisher after a failed tag workflow | port | `release-abandon-frees-the-version-once-the-remote-tag-is-gone`, `release-abandon-on-actions-frees-the-version-once-the-remote-tag-is-gone`, `release-abandon-refuses-a-published-release-and-reasons-elsewhere`, `release-abandon-refuses-while-a-draft-exists-without-its-tag` |
| a refused remote URL that carries a credential: the refusal masks its user information | port | `release-plan-refuses-a-remote-url-without-printing-its-credential` |
| `--accept-ci-attempt` | withdrawn | — |
| a new `github-actions` plan without `release.candidate_jobs` | withdrawn | — |

## One invocation, stage lines and failures (`release run --prepare`)

The Actions cases serve the tagless candidate run, its artifact and the run the tag's
push starts from `stand-in-gh` (`[[fixture.github.runs]]`); the release CI publishes
appears once the tag is on `${remote}`. `{ stages = [...] }` checks a log's stage
lines without their times.

| Behaviour | Status | Cases |
| --- | --- | --- |
| `run --publish --prepare --ci-run ID`: the gate runs once, the candidate is downloaded once and its bytes are what the publication is verified against; the receipt records the same-invocation preparation; `run.log` holds the preparation's stages before the tag's | port | `release-run-prepare-gates-once-and-publishes-the-verified-candidate` |
| a stage counts from an earlier invocation while its inputs are unchanged and runs again when one changed ([dx-release-6](DIFFERENCES.md#dx-release-6)); `[release] reuse` declares what `checks` read, and without it they run every time; the candidate is downloaded again | port | `release-run-and-resume-count-the-stages-that-passed-on-the-same-inputs`, `release-a-stage-runs-again-when-one-of-its-inputs-changed`, `release-a-stage-that-changed-its-own-inputs-leaves-no-receipt`, `release-checks-whose-probe-cannot-answer-run-every-time`, `release-reuse-turned-off-runs-every-stage-again`, `release-run-in-a-later-invocation-runs-the-gate-again` |
| the prepared files are opened before the tag: a private value or a secret the build put in an archive refuses them, and in `run` again once the owner policy changed ([dx-release-7](DIFFERENCES.md#dx-release-7)) | port | `release-prepare-refuses-a-private-value-or-a-secret-the-build-put-in-an-archive`, `release-run-judges-the-candidate-files-again-when-the-owner-policy-changed` |
| `resume` after one invocation verifies from the files GitHub serves and does not run the gate again | port | `release-resume-after-one-invocation-downloads-the-published-files` |
| published files other than the candidate, or a signed release statement naming other digests, fail verification | port | `release-run-prepare-refuses-published-files-other-than-the-candidate`, `release-run-prepare-refuses-a-signed-statement-that-disagrees` |
| `--prepare` without `--ci-run`, `--ci-run` without `--prepare`, a stale `--plan-hash`: refused before anything is prepared, recorded or tagged | port | `release-run-prepare-without-a-ci-run-creates-nothing`, `release-run-with-a-ci-run-but-without-prepare-is-refused`, `release-run-prepare-with-a-stale-plan-hash-prepares-nothing` |
| a failed candidate run leaves its stage line, no receipt and no lock, and the version is retried at once | port | `release-run-prepare-a-failed-candidate-run-leaves-its-stage-lines-and-allows-a-retry` |
| a failure after the tag still cleans the held candidate workspace; a failed check keeps only what it wrote and names it | port | `release-run-prepare-a-failure-after-the-tag-cleans-the-held-candidate`, `release-run-prepare-a-failed-check-keeps-only-what-it-does-not-own` |
| what a project command leaves in its copy of the source, such as `target` or `node_modules`, goes with a run that succeeds ([dx-release-4](DIFFERENCES.md#dx-release-4)) | port | `release-local-github-prepares-publishes-and-verifies-without-actions`, `release-local-rehearse-runs-only-the-build-and-smoke-and-records-nothing` |
| `release plan` names `prepare --ci-run ID` and the one-invocation command | port | `release-plan-names-the-one-invocation-command-for-actions` |
| `run.log` of a run: a start and a done line with its duration for every stage, in the order of the run, in the documented timestamped shape | port | `release-run-on-actions-logs-every-stage-with-its-duration` |
| a local preparation's attempt log and its publication's `run.log` carry their stages | port | `release-local-preparation-and-publication-log-their-stages` |
| a failed project command: its configured command, exit status and failing lines before the log, the same in the receipt, the JSON error and standard error; its stage logged as failed and no later stage started; a credential in a URL of the failing lines replaced there and in the receipt, the JSON and the log | port | `release-run-a-failed-check-names-the-failure-before-the-log`, `release-prepare-keeps-the-credential-of-a-url-a-failed-check-printed-out-of-the-refusal` |
| a failed publication audit: its scope, exit status and findings before the log; a credential in a URL an engine printed replaced in the log | port | `release-run-a-failed-audit-names-its-findings-before-the-log`, `release-run-keeps-the-credential-of-a-url-an-audit-engine-printed-out-of-the-release-log` |
| `--root` spelt with a lower-case drive or `\`: one spelling stored and compared, so `next` and `status` read what `prepare` and `run` wrote | port | `release-root-spelled-another-way-reads-the-same-receipts` |
| a receipt that records another checkout: refused, naming the receipt and both roots, while that checkout is there | port | `release-a-receipt-of-another-checkout-is-refused-naming-both` |
| a receipt that records a checkout which is gone: read as this one's for the same destination, with a line on stderr, and refused for another ([dx-release-5](DIFFERENCES.md#dx-release-5)) | port | `release-a-receipt-of-a-moved-checkout-still-counts`, `release-status-refuses-a-moved-checkout-that-publishes-elsewhere` |
| heartbeats of a long stage; selection of the failing lines; a held candidate file changed or a CI attempt renewed between preparation and tag; a termination that cannot be confirmed | not black-box | unit tests of `output::StageLog`, `release::failure`, `release::run` and `release::actions` |

## Local publishers and the release lock (`release run`, `release unlock`)

The `github` publisher runs the whole release on this machine: no workflow, no CI to
wait for and no provenance service; `stand-in-gh` serves GitHub, and its faults lose
answers. The `directory` publisher needs neither a remote nor GitHub: its cases
configure no `gh`, so any call would fail them. The release lock is seeded in the Git
directory (`fixture.git_dir`) with an owner that has ended (`${dead_pid}`) or the
suite's own running process (`${live_pid}`), and receipts dated before or after it
(`age_seconds`).

| Behaviour | Status | Cases |
| --- | --- | --- |
| `github` without Actions: prepare makes no tag and no GitHub change; run tags, pushes, creates the draft, uploads, publishes with `ci_verdict` `not-required`; verify changes nothing | port | `release-local-github-prepares-publishes-and-verifies-without-actions` |
| a draft the releases list does not show yet is read by its id and published once | port | `release-local-github-publishes-a-draft-the-releases-list-omits` |
| lost answers to creation, upload and publication: resume reconciles, each write happens once, the tag is pushed once | port | `release-local-github-resumes-lost-responses-without-duplicate-writes` |
| a draft renamed by someone else, or carrying a file whose bytes differ from the candidate: refused, nothing overwritten or published | port | `release-local-github-never-publishes-a-draft-someone-renamed`, `release-local-github-does-not-overwrite-a-changed-file-on-the-draft` |
| a candidate changed after preparation is refused before the tag | port | `release-local-github-refuses-a-modified-candidate-before-the-tag` |
| `github`: where a resume continues after an interruption at each write (no release yet, this plan's draft, this run's publication), each field that makes a draft this plan's, a file on the draft that differs, the order of the stages, and a release statement of another repository, release or tag object | not black-box | the Rust unit tests in `crates/relkit/src/release/local.rs` and `crates/relkit/src/release/publication.rs` |
| a failed build records a failed attempt and no tag; the version prepares again | port | `release-local-a-failed-build-leaves-no-tag-and-the-version-prepares-again` |
| `release rehearse`: the build and smoke from the selected commit and its configuration, even for an existing tag without a remote, with its placeholders, without the checks or audits; a pass leaves no receipt and cleans up owned files; invalid revisions and timeouts get local diagnostics; a failed smoke names its command and lines, records nothing and keeps the workspace with its log; publication flags refused; the reference has no such action ([dx-release-2](DIFFERENCES.md#dx-release-2)) | port | `release-local-rehearse-uses-the-tagged-source-and-config-without-a-remote`, `release-local-rehearse-runs-only-the-build-and-smoke-and-records-nothing`, `release-local-rehearse-a-failed-smoke-keeps-its-workspace-and-records-nothing` |
| a project check that leaves a short-lived process outside its group, holding its inherited descriptors, passes once that process ends within the cleanup grace | port | `release-local-a-check-that-leaves-a-short-lived-detached-process-passes` |
| plan refuses without immutable releases; a local publisher refuses `require_provenance` and `candidate_jobs` | port | `release-local-github-plan-refuses-without-immutable-releases`, `release-local-github-refuses-provenance`, `release-local-github-refuses-ci-candidate-jobs` |
| a release without files: no upload, published and verified; the plan says no files are published | port | `release-local-github-publishes-a-release-without-files`, `release-local-github-plan-says-that-no-files-are-published` |
| a failed `gh` call: the error names the release log, and `run.log` holds the call's exit under the program's name and its output, never its arguments | port | `release-local-github-a-failed-gh-call-leaves-its-output-in-the-release-log`; a credential in a logged URL replaced: `release-resume-keeps-the-credential-of-a-remote-url-out-of-the-release-log`, and every URL form by the unit tests of `release/repo.rs`; a download's bytes kept out of the log, by the unit tests of `release/repo.rs` |
| a published file added afterwards fails verification | not black-box | GitHub and `stand-in-gh` refuse a file added to an immutable release; the unit test of `release/local.rs` keeps it |
| `directory`: the export, its manifest and files, verify, `release next` after it; an unexpected or changed exported file fails verify | port | `release-local-directory-exports-verifies-and-proposes-the-next-version`, `release-local-directory-verify-refuses-a-changed-exported-file` |
| `directory` without files: no build or checksum file needed, the manifest with an empty file set, a stray file fails verify | port | `release-local-directory-exports-a-release-without-files` |
| `assets = []` with a build or a checksum file, and assets without a build, refused as configuration | port | `release-local-refuses-a-build-without-assets`, `release-local-refuses-a-checksum-file-without-assets`, `release-local-refuses-assets-without-a-build` |
| a release that failed after its local tag is abandoned without hosting; the tag stays | port | `release-local-directory-an-interrupted-export-can-be-abandoned` |
| `release prune`: the prepared files of every version with their size and status, nothing removed without `--remove`; with it, the files of a published version go after its publication is compared again, those of an unpublished, changed or damaged one stay | port | `release-prune-shows-prepared-files-and-removes-the-published-ones`, `release-verify-checks-the-signed-release-statement-each-time` |
| a GitLab commit link is checked against the local repository | port | `release-local-directory-gitlab-commit-links-are-checked-against-local-git` |
| `run --prepare` with a local candidate: one invocation prepares and publishes, the receipt records it, `run.log` the stages; a stale hash or `--ci-run` refused before preparing; `resume` goes through the gate again before the tag; `--prepare` only on `run`; plan names the command; the Actions adapter refuses it | port | `release-local-github-runs-prepare-and-publish-in-one-invocation`, `release-local-github-one-invocation-refuses-a-stale-plan-hash-before-preparing`, `release-local-github-one-invocation-takes-no-ci-run`, `release-local-github-resume-reruns-the-gate-before-the-tag`, `release-local-prepare-is-accepted-only-by-run`, `release-local-github-plan-names-the-one-invocation-command`, `release-actions-adapter-refuses-to-prepare-inside-run` |
| the lock a release takes names its PID, tag, root, host and time; another release is refused with the command that removes a stale one | port | `release-lock-a-run-takes-records-its-owner`, `release-unlock-removes-a-lock-whose-owner-is-gone-and-a-release-can-then-run` |
| `release unlock` removes a lock whose owner has ended, with its proof in `data.unlock`; without a version, whatever tag holds it; one without a host on its other evidence; no lock is reported | port | `release-unlock-removes-a-lock-whose-owner-is-gone-and-a-release-can-then-run`, `release-unlock-without-a-version-removes-the-lock-of-any-tag`, `release-unlock-judges-a-lock-without-a-host-on-the-evidence-it-has`, `release-unlock-reports-that-no-lock-exists` |
| refused, the lock left: a running PID, an unreadable owner record, another root, tag or host, a publication flag | port | `release-unlock-refuses-a-lock-whose-owner-pid-is-running`, `release-unlock-refuses-a-lock-whose-owner-record-is-not-json`, `release-unlock-refuses-a-lock-whose-owner-record-names-no-owner`, `release-unlock-refuses-a-lock-whose-owner-record-pid-is-not-a-number`, `release-unlock-refuses-a-lock-taken-for-another-root`, `release-unlock-refuses-a-lock-taken-for-another-tag`, `release-unlock-refuses-a-lock-taken-for-another-host`, `release-unlock-accepts-no-publication-flags` |
| receipts written under the lock: unconfirmed cleanup in a release receipt or a candidate attempt, or a receipt that cannot be read, refuses; an older receipt is not this lock's evidence | port | `release-unlock-refuses-while-a-receipt-records-unconfirmed-cleanup`, `release-unlock-refuses-while-a-candidate-attempt-records-unconfirmed-cleanup`, `release-unlock-refuses-while-a-receipt-cannot-be-read`, `release-unlock-ignores-a-receipt-older-than-the-lock` |
| in a tree on the zipapp layout, `release unlock`, `release abandon` and `release notes --publish` refuse, name `relkit update` and leave the lock as it was; the reference carried them out ([dx-release-1](DIFFERENCES.md#dx-release-1)) | port | `release-unlock-and-abandon-refuse-in-a-tree-on-the-zipapp-layout` |
| PID liveness (the caller itself, an unknown answer), a lock changed between two reads, a receipt left mid-stage by platform | not black-box | the unit tests of `release/lock.rs` |

## Receipts, republished notes and versions (`release status`, `release notes`)

The cases seed receipts as the reference wrote them, or publish through the `github`
publisher first and then verify or republish. The previous and next version are in
[Next release number](#next-release-number-release-next).

| Behaviour | Status | Cases |
| --- | --- | --- |
| `release notes VERSION`: the entry committed at HEAD against the hosted body, both fingerprints, whether a revision would be recorded; nothing edited, no revision, no lock | port | `release-notes-plan-shows-the-entry-and-changes-nothing` |
| `release notes --publish`: the body replaced through a request file that is removed, read back, one revision recorded in the receipt (source commit, both fingerprints, edited, time, version) | port | `release-notes-publish-replaces-the-body-and-records-a-revision` |
| a hosted body already equal to the entry: nothing edited, the revision recorded once, as not edited | port | `release-notes-a-rerun-edits-nothing-and-records-the-revision-once` |
| an edit GitHub accepts that the read-back does not show: exit 2, no revision | port | `release-notes-a-body-that-does-not-read-back-records-nothing` |
| refused, exit 2, with nothing edited: no receipt, a receipt that records no publication, a changelog with uncommitted or staged changes, HEAD not descending from the release commit, an entry the profile refuses, another release holding the lock, `--plan-hash`, `--no-download`, `--reason`, the `directory` publisher | port | `release-notes-refuses-without-a-receipt`, `release-notes-refuses-a-receipt-that-records-no-publication`, `release-notes-refuses-a-changelog-that-is-not-committed`, `release-notes-refuses-a-head-that-does-not-descend-from-the-tag`, `release-notes-refuses-an-entry-the-profile-refuses`, `release-notes-refuses-while-another-release-holds-the-lock`, `release-notes-refuses-the-flags-of-other-actions`, `release-notes-the-directory-publisher-refuses-to-rewrite-notes` |
| an edit that times out names `release notes --publish` again, not `release resume` | not black-box | the `gh` call would have to outlast its 120-second timeout; the Rust unit test `an_edit_that_timed_out_names_this_command_again_and_records_no_revision` in `crates/relkit/src/release/republish.rs` |
| `release verify` expects the plan's entry without a revision and, with one, the entry at the latest revision's commit, extracted again; a revision whose fingerprint is not that entry's, and a body changed by hand, refused | port | `release-verify-checks-a-recorded-notes-revision-against-git`, `release-verify-refuses-a-hosted-body-changed-without-release-notes` |
| `release verify` checks the publication again: a corrupt download, a moved local tag and an unavailable signed release statement fail it; a release never created is refused, and nothing is prepared or published | port | `release-verify-refuses-a-corrupt-download-and-a-moved-tag`, `release-verify-checks-the-signed-release-statement-each-time`, `release-verify-refuses-a-release-that-was-never-published` |
| `release verify` of a receipt an older version wrote, its settings lacking a later key: verified, the plan and its fingerprint kept, the current verifier version recorded | port | `release-verify-accepts-a-compatible-receipt-of-an-older-version` |
| an older receipt without `require_provenance` reads as provenance required | later slice | needs `gh attestation verify` in the stand-in, with the `github-actions` cases |
| `release status` shows a receipt's facts apart: a tag pushed without a release, failed CI beside verified artifacts, acceptance and the next action | port | `release-status-shows-a-pushed-tag-without-a-release-apart`, `release-status-shows-failed-ci-beside-verified-artifacts` |
| `release status` of a receipt without `ci_verdict` and without `publisher`: the Actions meaning, the CI verdict from its recorded CI stage | port | `release-status-reads-an-old-receipt-without-a-ci-verdict` |
| `release status` of a receipt with malformed notes revisions: refused, exit 2 | port | `release-status-refuses-a-malformed-notes-revision` |
| `release status` and `release verify` hold saved notes to the pinned changelog and its links, not to a markup rule added since the release was published ([dx-release-3](DIFFERENCES.md#dx-release-3)) | port | `release-status-reads-saved-notes-a-later-markup-rule-rejects`, `release-verify-accepts-saved-notes-a-later-markup-rule-rejects`, `release-status-refuses-saved-notes-the-pinned-changelog-does-not-carry`, `release-status-refuses-saved-notes-that-link-outside-the-release` |
| `release plan` with the `github` publisher: no previous release when only a higher unpublished tag exists; the text plan says no command ran and names the JSON plan's fingerprint | port | `release-plan-ignores-an-unpublished-higher-tag-and-explains-itself` |
| the changes of a skipped candidate are carried into the current entry | not black-box | a case would need a changelog naming fixture commit hashes; the Rust unit test `a_change_of_a_skipped_candidate_must_be_in_the_current_entry` in `crates/relkit/src/release/versions.rs` |

## CI candidates, cleanup and withdrawn release surfaces (`bundle`, `promote`, `draft`, `--ci-run`)

The Actions adapter with `publisher = "github-actions"` and `candidate_jobs`: a step's
`GITHUB_*` variables stand for the run `release bundle` runs in, and `stand-in-gh`
serves the workflow, the runs with their jobs and the `release-candidate` artifact, whose
files are what a step before wrote.

| Behaviour | Status | Cases |
| --- | --- | --- |
| `release bundle` in the tagless `workflow_dispatch` run writes `relkit-candidate.json` from the run's identity; `prepare --ci-run` downloads the run's artifact, checks it and records the candidate without a tag; `plan` carries its fingerprint; `promote` in the tag's run checks the artifact against the tag annotation and writes `promoted.json`; `draft` checks the draft's assets and notes | port, simplified | `release-candidate-is-bundled-prepared-promoted-and-its-draft-checked` |
| `release draft`: a draft whose assets differ from the promoted candidate refused | port, simplified | `release-draft-with-an-asset-the-candidate-lacks-is-refused` |
| `prepare --ci-run`: a run at another commit, of another event or of another attempt than the manifest names, a failed required job, an artifact with an extra file or a wrong checksum file: refused, no tag | port, simplified | `release-prepare-refuses-a-run-of-another-commit-event-or-attempt`, `release-prepare-refuses-a-failed-job-an-extra-file-or-a-wrong-checksum` |
| a failed candidate run: the attempt recorded as failed and kept; the same version prepared again from another run | port, simplified | `release-prepare-after-a-failed-candidate-run-keeps-every-attempt` |
| an unclean repository refused before preparation: untracked paths named with the fix, a staged rename counted once by its new path | port | `release-prepare-names-untracked-files-and-the-fix`, `release-prepare-counts-a-staged-rename-once-by-its-new-path` |
| `release run` with candidate jobs needs a candidate prepared for the plan's commit | port, simplified | `release-run-needs-a-candidate-prepared-at-this-commit` |
| assets colliding with the manifest's name, case folded: refused | port, simplified | `release-bundle-refuses-an-asset-named-like-the-candidate-manifest` |
| a failed preparation's workspace: removed when the check wrote nothing; what a check left kept, named and recorded; a file the tool did not create never swept (Actions and `github` publishers) | port | `release-prepare-a-failed-candidate-check-that-wrote-nothing-leaves-no-workspace`, `release-prepare-keeps-and-names-what-a-failed-candidate-check-left`, `release-prepare-never-sweeps-a-file-it-did-not-create`, `release-prepare-a-failed-local-check-that-wrote-nothing-leaves-no-workspace`, `release-prepare-keeps-and-names-what-a-failed-local-check-left` |
| an audit engine that ran and failed: `release_error`, the lock released | port | `release-prepare-a-failed-audit-engine-releases-the-lock` |
| `release status` reads a receipt of unconfirmed process cleanup, with no next action | port | `release-status-reads-a-receipt-of-unconfirmed-process-cleanup` |
| unconfirmed process cleanup: lock, receipt and scratch retained, `release_cleanup_unconfirmed`, `resume` refused while the lock stays | not black-box | only an injected cleanup failure reaches it; the unit tests of `release/run.rs`, `release/actions.rs`, `release/local.rs` and `storage.rs` keep it |
| `--prerelease` outside `release next` refused | port | `release-prerelease-flag-is-accepted-only-by-release-next` |
| a version that is not SemVer refused before the plan is read | port | `release-a-malformed-version-is-refused` |
| `release next`: publications of equal SemVer precedence (build metadata only) refused | port | `release-next-equal-precedence-publications-refuse` |
| prerelease versions, `release next --prerelease`, RC boundaries and prerelease drafts | withdrawn | — |
| the build of release-kit's own wheel and zipapp from committed inputs, and the Python modules they made importable, such as `releasekit.config` and `releasekit.exposure.rules` | withdrawn | — |

## Release-note drafts (`notes --draft`, `--from-tag`, `--write`)

`relkit notes VERSION --draft` asks the pinned git-cliff for an entry and holds it to the
`[changelog] profile`. Cases that check what a draft says run the real git-cliff 2.14.1
from the engine archives (`fixture.engines`) and state the draft byte for byte, its date
as `${today}`; cases that check what git-cliff is asked and how its failures are reported
run `stand-in-git-cliff` (`src/bin/stand-in-git-cliff.rs`), selected by
`RELKIT_GIT_CLIFF` and `RELKIT_GIT-CLIFF` at once.

| Behaviour | Status | Cases |
| --- | --- | --- |
| git-cliff asked for the unreleased changes under the version's tag, to standard output, with template commands off; the entry printed byte for byte, its text and inner CRLF kept | port | `notes-draft-asks-git-cliff-for-the-unreleased-entry-of-the-version`, `notes-draft-keeps-the-line-endings-and-text-of-the-git-cliff-output` |
| always offline, with the built-in template and with the project's own | port | `notes-draft-runs-git-cliff-offline-with-the-project-template`, `notes-draft-builds-offline-from-a-copy-of-release-kit-s-template` |
| without a `cliff.toml`, the `conventional-changelog` profile drafts with the built-in template linked to the GitHub `origin` (`examples/minimal` as it ships) | port | `notes-draft-minimal-example-uses-the-built-in-template`, `notes-draft-first-parent-lists-merges-and-direct-commits` |
| a project `cliff.toml` is the template; its `output` file, `GIT_CLIFF_PREPEND` and postprocessor commands have no effect | port | `notes-draft-commits-units-list-every-releasable-commit`, `notes-draft-keeps-the-draft-on-stdout-and-runs-no-template-command` |
| `RELKIT_GIT_CLIFF` names the operator's git-cliff; `RELKIT_GIT-CLIFF` is still read when it is not set | port | `notes-draft-reads-the-git-cliff-override-without-a-hyphen` |
| a failing git-cliff: exit 2, `generation_error` with its exit code and its diagnostic without colours, from standard output when standard error has no text, readable around bytes that are not UTF-8 | port | `notes-draft-failing-git-cliff-reports-its-diagnostic`, `notes-draft-failing-git-cliff-without-a-diagnostic-reports-its-stdout`, `notes-draft-silent-git-cliff-failure-reports-its-exit-status`, `notes-draft-git-cliff-diagnostic-that-is-not-utf8-keeps-its-cause` |
| an empty draft, or output that is not UTF-8, refused | port | `notes-draft-empty-git-cliff-output-is-refused`, `notes-draft-git-cliff-output-that-is-not-utf8-is-refused` |
| the diagnostic bounded to 4096 characters keeping both ends; git-cliff's process tree ended at the timeout; an unconfirmed cleanup | not black-box | the bound and the colours in `a_diagnostic_loses_its_colours_and_keeps_both_ends_within_its_bound` in `crates/relkit/src/notes/draft/tests.rs`; the timeout and the unconfirmed cleanup in `a_run_that_did_not_finish_is_no_draft_and_names_a_process_that_may_be_left` there and `a_draft_whose_process_may_be_left_has_its_own_error_code` in `crates/relkit/src/notes/tests.rs`; the end of the whole tree in `a_timeout_ends_the_whole_tree` in `crates/relkit/src/process.rs` |
| `[changelog.generator]`: no generator, no engine, an unknown engine or key refused; `[changelog] units` other than `commits` or `first-parent` refused | port | `notes-draft-without-a-generator-refuses`, `notes-draft-generator-without-an-engine-refuses`, `notes-draft-unknown-generator-engine-refuses`, `notes-draft-unknown-generator-key-refuses`, `notes-draft-unknown-units-refuse` |
| `--from-tag`: the range from that exact tag as one entry; a name that is no local tag, a tag outside the history of `HEAD` or one named like a branch refused before git-cliff runs | port | `notes-draft-from-tag-keeps-only-its-tag-as-the-boundary`, `notes-draft-from-tag-refuses-a-name-that-is-no-local-tag`, `notes-draft-from-tag-refuses-a-tag-outside-the-history-of-head`, `notes-draft-from-tag-refuses-a-tag-named-like-a-branch` |
| `units = "first-parent"`: one line per first-parent commit, with `--from-tag` and without it, with the built-in and the project's template; what the unit hides in `data.hidden_changes` and on standard error; refused when it hides every releasable commit | port | `notes-draft-first-parent-lists-merges-and-direct-commits`, `notes-draft-first-parent-without-from-tag-drafts-after-the-latest-tag`, `notes-draft-first-parent-renders-with-the-project-template`, `notes-draft-first-parent-does-not-flag-a-break-the-merge-carries`, `notes-draft-first-parent-names-the-merges-that-hide-every-releasable-commit` |
| `--output` with `--draft`: the draft in a separate file; the changelog, by its default name or `--changelog`, refused | port | `notes-draft-output-writes-the-draft-and-leaves-the-changelog-and-policy`, `notes-draft-output-may-not-replace-the-changelog` |
| `--write`: the entry after the title and Unreleased, before the newest entry or at the end, in the changelog's newline style; refused for an existing entry, a missing changelog or a result the profile would not find; without `--draft` refused | port | `notes-draft-write-puts-the-entry-after-the-title-and-unreleased`, `notes-draft-write-keeps-the-crlf-of-the-changelog`, `notes-draft-write-appends-to-a-changelog-without-entries`, `notes-draft-write-skips-headings-inside-code`, `notes-draft-write-takes-the-newlines-of-the-changelog-not-of-git-cliff`, `notes-draft-write-refuses-an-existing-entry-for-the-version`, `notes-draft-write-refuses-without-a-changelog`, `notes-draft-write-refuses-a-changelog-the-entry-would-be-lost-in`, `notes-write-without-draft-is-refused`, `notes-draft-without-write-leaves-the-changelog` |
| `[changelog.generator] command` | withdrawn | — ([D6](DIFFERENCES.md#d6)) |
