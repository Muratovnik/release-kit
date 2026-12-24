# Structured CLI contract

Available since release-kit 0.8.0. Run the build the project pins: in a repository
with `.github/relkit.pin`, the installed `relkit` hands every command except `update`
to the pinned build, and `.github/relkit` (POSIX sh) and `.github/relkit.ps1` run that
build without an installed relkit ([the pin and its
wrappers](updates.md#the-pin-and-its-wrappers)). `relkit update` runs the installed
build. This process interface needs no service registration.

```text
relkit --version --json
relkit audit --json
relkit notes v1.2.0 --json
relkit release plan v1.2.0 --json
relkit release status v1.2.0 --json
relkit update --dry-run --json
```

`--json` may appear before or after the command. Without it, `release plan`
prints a short human-readable plan and continuation command; use JSON for the
complete object. `--help` displays usage instead of a result envelope.

## Process boundary

Stdout contains one JSON object and a newline. It is UTF-8 compatible; non-ASCII
text may be escaped. Progress, native engine output and unexpected tracebacks go
to stderr; release project-command output remains in the owned run log. Do not
reconstruct semantic fields by parsing those diagnostics. Termination, a wrapper that
cannot run the pinned build or a broken pipe may prevent the final response:
missing/truncated JSON is an unknown result, never success. A wrapper, or the installed
relkit handing a command to the pinned build, that fails exits `3` with a message
starting `relkit wrapper:` on stderr and nothing on stdout: relkit has not run, and
there is no envelope.

After 0.32.0 this holds for every command, whatever writes. While a command runs,
the process's standard output descriptor itself points at stderr, so output from a
child process or a native library cannot join the object; the descriptor is restored
before the object is printed. `--help` is the one exception: it prints usage, not a
result.

### Summary line and stage lines

After 0.32.0 every command ends with one line on its own, additive to everything
above:

```text
relkit <command>: <status> (exit N, X.Xs)
```

`<command>` is the subcommand path (`audit`, `release run`, `protect install`,
`version`; `usage` when the arguments name no command). `<status>` is a closed set:
`pass` (exit `0`), `fail` (`1`), `refused` (`2`), `pending` (`3`) and `error` for bad
usage or an unexpected exception, whose exit code is the one actually returned (`2`
under `--json`, `1` otherwise). `N` is the exit code the process returns and `X.X`
its wall seconds.

Without `--json` it is the **last line of stdout**, written after stderr is flushed,
so `relkit audit | tail -n 1` keeps both the verdict and the exit code. With `--json`
it goes to **stderr** and stdout stays exactly the object. `notes` without `--output`
prints the entry itself to stdout and is often redirected into a file, so its line
goes to stderr in every mode; `notes --output FILE` reports on stdout like the others.
Parse the object, not this line, for semantics: it repeats the exit code and nothing
more.

Long stages write timestamped lines to stderr, never to the object:

```text
[2026-10-16T12:34:56+03:00] stage betterleaks: start
[2026-10-16T12:35:26+03:00] stage betterleaks: running (30s)
[2026-10-16T12:35:41+03:00] stage betterleaks: done (45.2s)
```

The time is local with its UTC offset, to the second; the outcome is `done` or
`failed`; a heartbeat appears at least every 30 seconds while a stage runs. `audit`
reports `policy-rules`, `history`, `provision`, `snapshot`, `betterleaks` and `lychee`
as they run; the policy stages run beside the engine stages, so their
lines interleave and their times overlap. Once a stage has run, the audit ends its own
output, before the summary line, with one line naming its elapsed time, each stage that
ran in turn and, after `at the same time:`, the stages that overlapped them (on stdout,
or stderr under `--json`):

```text
relkit audit: 14.1s elapsed; provision 0.5s, snapshot 3.9s, betterleaks 0.7s, lychee 0.6s; at the same time: policy-rules 7.7s
```

When the release coordinator audits, the same lines land in its run log,
and the coordinator writes its own [stage lines](release-coordinator.md#stage-lines-in-the-logs)
there. Names and wording are not stable identifiers.

| Field | Meaning |
| --- | --- |
| `schema_version` | Integer `1`, independent of package and receipt versions |
| `tool_version` | Running release-kit version |
| `command` | String array, such as `["release", "status"]` or `["version"]`; empty on argument errors |
| `root` | Absolute project path; `null` for version and argument errors |
| `status` | `ok`, `failed`, `refused` or `pending`, corresponding to the process exit |
| `exit_code` | Process exit: `0`, `1`, `2` or `3` |
| `data` | Command-specific object; may contain partial results after failure |
| `errors` | Objects with stable `code`, human `message`, optionally `path` and one-based `line` |
| `warnings` | Non-fatal objects with `code`, `message`, optionally `path` |
| `next_action` | Suggested argument array or `null`; not a shell string or permission |

Check the actual process exit, matching envelope `exit_code`, supported schema and
command-specific verdict. Tolerate additional fields and unknown error codes;
unknown status/schema must fail closed. Human messages, ordering and whitespace
are not stable identifiers. Exit `2` must not be read as proof of no side effects, and
an update that was tried and undone exits `1`.

Error codes include `invalid_arguments`, `configuration_error`, `io_error`,
`check_error`, `check_failed`, `engine_error`, `protection_error`, `invalid_notes`,
`missing_notes`, `write_refused`, `confirmation_required`, `update_error`, `release_error`,
`release_pending`, `engine_cleanup_unconfirmed`, `generation_cleanup_unconfirmed`,
`release_cleanup_unconfirmed`, `interrupted`, `not_implemented`,
`internal_error` and fallback `command_failed`.
`lock_retained`, `guards_not_checked`, `already_published`, `ci_verdict`, `guarded_input_changed`,
`history_stopped` and `candidate_files_retained` are warnings.

`release_cleanup_unconfirmed` retains the release lock and recovery evidence.
`data.process_cleanup` and, when available, `data.release.process_cleanup` are
`unconfirmed`; `next_action` is `null`. Verify the owned commands and descendants
have stopped before removing the exact retained lock by hand; `release unlock`
refuses it. A stopped parent PID is insufficient, and an unknown remote outcome
still needs reconciliation.

## Command payloads

### Version, checks and notes

`--version` returns `data.engines`, mapping engine names to version strings.

`audit` returns `data.exposure`: `new` and `baselined` findings with `path`,
`kind`, `detail`, plus `stale`, `unreadable` and `excluded` string arrays. The
`detail` of a `home-directory` finding names the line and the column of each path, up
to five, without the path; it stays empty for content without lines of its own, such as
binary. It adds
`scope` (`worktree`, `staged`, `history`, `push`, `commit`) and `engines`, mapping
engine names to native exit codes or `null` when not completed. Release-kit sets
Betterleaks' findings exit code to `10`; Lychee uses `2` for link findings.
Those codes produce audit exit `1`. Other nonzero engine codes mean an
operational failure and produce audit exit `2`, even if another check found
publication findings. History adds
`untracked_present`: untracked entries do not by themselves violate the clean
tracked-tree precondition; the worktree checks still judge them.
History also adds `already_published`: `null` when no history counted as published
(no owner policy, or a remote that is local, unconfigured or without remote-tracking
refs), otherwise `remote`, `commits` (how many it holds) and `findings`, objects with
`subject` (a path, `commit message` or `commit header`), `kind` and `count`. These
owner-policy findings are listed, not failures; when there are any, an
`already_published` warning gives their total.
Worktree, staged and history scope add `timing` once a stage has run:
`elapsed_seconds`, the audit's wall time, and `stages`, objects with `name`,
`seconds` and `concurrent` (`true` for a stage that ran beside the others, so the
stage times do not add up to `elapsed_seconds`). `--sandbox` adds `sandbox: true`
and a `guards_not_checked` warning; push and commit scope refuse it.
Native engine diagnostics are not invented structured findings. The top-level
exit also includes history and guard failures. Push scope adds `remote`,
`pushed_commits` (commits the push publishes) and `already_published`, as history does,
for the push's destination, and runs no link engine. Commit scope
(`commit`) runs no engine and adds `changed_paths` (staged paths judged),
`message_checked` and `owner_policy` (`false` when no policy was configured, so
nothing was judged); each finding is a `check_failed` error. Under `--owner` and the
native guard, which releases ship from 1.0.0 on, each guarded input the commit changes, and the guard does not accept as
the tree now holds it, adds a `guarded_input_changed` warning with its `path`: the push
will need `relkit update --refresh-guard`, or, for a required input the commit removes,
the file restored. It changes no exit code. Owner-mode audits report a commit guard
problem as a `commit_guard` warning.

`engine_cleanup_unconfirmed` is an exit `2` refusal: owned engine descendants
could not be confirmed stopped. The entire scanner workspace is retained. Verify
those processes and inspect the reported scratch before explicit cleanup.

`notes` returns validated `notes` including its final newline, requested `version`
and `output` (absolute export path or `null`). An export failure may still return
validated text, but is not success. Structural notes validation stays Git-free.
`written` is the absolute changelog path `--draft --write` inserted the entry into, or
`null`. A `write_refused` error (exit `2`, with `path` and, when known, `line`) means
the changelog was left untouched: it is missing, already has an entry for the version,
or would not pass the profile with the new entry.

`hidden_changes` is `null` unless the draft used `units = "first-parent"`; then it is a
list, empty when the entry hides nothing. Each item has `reason`, `merge` (`id`, the
full commit hash, and `subject`) and `commits`, a list of `id`, `subject` and
`breaking` (boolean). `reason` is `merge_skipped` when the merge's own subject was
skipped by the changelog parsers, so the entry has no line for these commits, or
`breaking_not_marked` when the merge is in the entry but does not carry the break these
commits declare. It is a review aid, not a failure, and is also printed to stderr. See
[one line per merge](notes.md#one-line-per-merge).
`generation_cleanup_unconfirmed` is an exit `2` refusal when a draft generator's
owned descendants could not be confirmed stopped. It does not export a draft;
inspect the command and its retained state before retrying.
See [notes validation and safe export](notes.md).

`protect` returns `guard` (`valid`, `invalid`, `installed`) and the installation
`path`. `install --dry-run` returns `data.plan` with exact before/after hook
hashes, guarded inputs, dispatcher identity and `plan_sha256`, without writing a
hook. Pass `install --plan-hash HASH` to reject drift.
`protect` also returns `commit_guard`: `valid` or `invalid` from `check`, `installed`
or `skipped` from `install`; an invalid or skipped commit guard adds a `commit_guard`
warning naming the reason and does not change the exit code. The plan's `commit_guard`
object holds its `status`, `reason`, hook and copy paths and their before/after hashes.
In a tree on the pin layout the native implementation, which releases ship from 1.0.0
on, writes the native guard; a tree
on the zipapp layout is refused (`protection_error`) with `relkit update` named. Its
plan adds `guard`: the `directory` beside the hooks, its `wrapper`, `pin` (with the
`version`, the `source` pin it was copied from, the `target` and `archive_sha256` the
copy runs) and `record` files with their before/after hashes, the record's `sets` by
section and input, the `changes` it makes to the installed record (`added` with the
`worktrees` that carry the digest, `dropped`), `skipped_worktrees` and `left_in_place`;
and `tree`, the tree's wrappers and `.gitattributes` with their hashes. There the
commit guard's copy is the wrapper copy, and `inputs` holds `""` for an absent optional
input. `install` then returns `written`, the files it wrote (empty when the guard was
already installed as planned), and `cache`: `state` `present`, `placed` or `failed` and
the cache `entry` (`null` when it failed); a failed one adds a `guard_cache` warning and does not change the
exit code, since the first push downloads the build instead.
Review project-required hook permission separately. [`relkit update`](updates.md#updating-a-project)
rewrites an installed guard with the pin and keeps no backup: Git holds the previous files.

### Release planning and execution

`release next` returns `data.next` with published `previous` identity, selected
`version`/`tag`, explicit `bump` and separate `tag_state` (available/occupied).

`release prepare` returns `data.candidate`: attempt, plan fingerprint, CI identity
where applicable, outcome and receipt/log paths. Passing preparation appears in
subsequent `data.plan.candidate`; it never creates a stable tag.

`release rehearse VERSION [--commit REV]` reports the resolved commit in `sha`
(default `HEAD`). It returns `data.rehearsal`: `status` (`passed`, `failed` or
`cleanup-unconfirmed`), `tag`, `sha` and `host`; a pass adds `files`, each with
`name`, `size` and `digest`, and a failure adds the kept `log` and `retained`, the
files its workspace kept. It writes no receipt, so nothing appears in a later plan.

`release plan` returns `data.plan`, including `plan_sha256`, pinned SHA,
predecessor, exact refspecs, assets, future actions, `workflow_jobs`
(declared/unverified/optional), planning `host` and operator `caveats`. Caveats
also print on stderr. Publisher determines whether planning queries a host.

Since 0.21.0, `settings.publisher` distinguishes `directory`, `github` and
`github-actions`. Local prepare records `candidate.kind = local`, attempt and
file digests. Directory plans have no remote pushes or workflow ID. Missing
publisher fields in older receipts retain their original Actions semantics.

A failed project command (a configured check, build or smoke) is reported in the
`release_error` message, which leads with the command as written in `relkit.toml`,
its exit code and up to ten lines of its output that name the failure (lines starting
with `FAIL`, `FAILED` or `ERROR` first, then other lines with common failure words,
else the last lines), and only then `full output:` with the run log path. A failed
release audit lists its first findings the same way. Selection is generic; it never
parses a particular tool.

`release run/resume` returns `data.release` once a run is recorded. It includes
`observation: "current-run"`, receipt/log paths, tag, SHA, plan hash, recorded
tool version, complete plan, CI identity, artifacts, stage/stages, publication,
verification, cleanup, verification time/platform, local-change flag, retained
scratch, `reused_stages` (the stages whose earlier pass on the same inputs counted, so
they did not run; `stages` still says `passed`), `branch_checks` (with `release.check_branch`:
the `branch`, the `verdict` `pending`, `passed` or `failed`, and whether the branch was
`removed`; after `failed`, `next_action` is `null`), `candidate_files` (`removed` or `retained` once a verified version's locally
prepared files were dealt with) and, when `run --prepare` made the candidate, `preparation`. Unknown fields
are `null`. A publication may exist while verification
fails; retained cleanup is independent of both.

`release abandon` records `outcome.status = "abandoned"`, reason and time in the
local receipt; `next_action` is `null`. Missing reason, existing remote tag or
release/draft, published release or publication flags refuse with exit `2`.
It changes no ref. A subsequent run reports `data.archived_receipt`.

`release unlock [VERSION]` removes a stale release lock after proving its owner is gone
(see [removing a stale lock](release-coordinator.md#removing-a-stale-lock)). It returns
`data.unlock` with `lock`, `removed` and, when removed, `owner` and `proof`; a lock it
cannot prove stale is a `release_error` with exit `2` that names the unmet condition and
the lock path, and the lock is left untouched.

`release prune [VERSION] [--remove]` shows the prepared files of every version, or
removes those of the published ones
(see [local releases](local-releases.md#commands)). `data.prune` has
`directory`, `removes`, `bytes`, `removable_bytes`, `removed_bytes` and `versions`, each
with `tag`, `attempts`, the same three sizes, `status` and `reasons`. Without `--remove`,
`next_action` is the removing command when something can go. A version whose publication
could not be compared or whose files could not be removed is a `release_error` with exit
`1`; the other versions are still handled.

### Release status: read a saved receipt

```text
relkit release status v1.2.0 --json
```

Returns the release view with `observation: "local-receipt"`. Independent fields
are `tag_state` (`absent`, `local`, `pushed`), `publication_state` (`absent`,
`draft`, `published`), `ci_verdict` (`unknown`, `pending`, `failed`, `passed`,
`not-required`) and `acceptance` (`incomplete`, `accepted`). Unknown CI in old
receipts is not inferred to have passed. Legacy `publication = not-pushed` means
no publication was observed, not that a tag is absent.

Status reads a bounded schema-1 receipt and checks its plan digest, checkout
identity and pinned committed inputs. For the receipt of a project
[since renamed or moved](release-coordinator.md#select-a-version-and-prepare-a-candidate)
it compares the repository by the name in the remote's URL, not by its id. It does
**not** contact GitHub, execute project commands, create a lock, append logs, clean
files or rerun verification.
Exit `0` means the receipt was read, even when its recorded verification failed.
Missing, unsafe, malformed or unsupported receipts return `2`. Local edits are
untouched; `local_changes` and recorded outcomes are historical, not a fresh scan.

`resume_version_matches` says whether the current tool matches the saved plan.
Reading an old schema-1 receipt neither migrates it nor enables cross-version
resume. A local receipt is not cryptographic evidence of current remote state.

### Release verify: perform verification again

```text
relkit release verify v1.2.0 --json
```

Verify re-observes an existing publication using its saved receipt. It creates
local verification state/locking and diagnostics, downloads assets for hosted
publishers, verifies the applicable signatures, and **executes the pinned smoke
commands**. Directory delivery verifies the saved local destination instead of
contacting GitHub. This is not a read-only receipt inspection.

It does not prepare/push a tag, create a release or authorize publication.
Compatible old plans retain their bytes/fingerprint; `verifier_version` records
the current verifier. `verification = passed` with failed required CI still
returns `1` and `acceptance = incomplete`; inspect `ci_problems`. Local publishers
report `ci_verdict = not-required`, not a fabricated passing CI run. Missing
publication, identity drift and invalid signatures remain failures.
`next_action` suggests `verify` for an unverified publication, without `--publish`.

### Release notes: republish published notes

```text
relkit release notes v1.2.0 --json
relkit release notes v1.2.0 --publish --json
```

Returns `data.notes` with `tag`, `release_id`, `source` (the `HEAD` commit the entry
was read from), `changelog` (its path), `notes` (the entry), `notes_sha256`,
`hosted_notes_sha256` (the published body before any edit), `differs`, `recorded`
(the receipt already expects this entry), `edited` (this invocation replaced the
body), `revision` (the revision this invocation recorded, else `null`) and
`receipt`. Without `--publish`, `edited` is `false` and `revision` is `null`: the
release and the receipt are unchanged. Refusals and a read-back that differs are a
`release_error` with exit `2`; a hosting timeout is `release_pending` with exit `3`.

The receipt keeps schema `1` and gains an optional `notes_revisions` list, oldest
first; `release status` and `release run/resume/verify` report it in
`data.release.notes_revisions`, `null` for a receipt without revisions. Each entry
holds `source`, `notes_sha256`, `previous_notes_sha256`, `edited`, `at` (UTC, ISO
8601) and `tool_version`. Both digests are computed like `artifacts.notes_sha256`:
the SHA-256 of the body as a canonical JSON string, with CRLF read as LF and
trailing line ends removed. A release-kit without this field verifies such a
receipt against the entry at the tag and therefore reports the republished notes
as different.

### Update

`update` runs the installed relkit, never the pinned build ([updating a
project](updates.md#updating-a-project)). It returns `data.mode`: `version`, `refresh`
or `current` in a tree on the pin layout, `move` in a tree on the zipapp layout, which
it moves to the pin once, and `init` with `--init` in a tree on neither layout, which
it pins for the first time ([pinning a new
repository](updates.md#pinning-a-new-repository)). `data.plan` and `data.plan_sha256`
hold the [reviewed plan](#reviewed-update-plans). `state` is `unchanged` in mode `current`, which writes
nothing; otherwise it is `planned` once the plan stands, `installed` when the update is
applied, and `restored` when, after the tree was written, the candidate check failed or
the guard's plan no longer held: the error says whether the tree is back as `HEAD` has
it. A guard
that no longer accepts the tree in mode `current` is a `guard_not_current` warning. A
guard the update writes beside a commit-msg hook release-kit did not write leaves the
commit guard out: the plan's `guard` says so in its `commit_guard`, and the result adds a
`commit_guard` warning naming the reason, as `protect install` does.

Once the tree is written, `written` lists the tree's paths the update wrote and staged;
a move adds `removed` (`.github/relkit.pyz`) and `record`, the path of the move's
record. An applied update returns `guard`, `null` when no guard is installed, which
never holds in mode `init`, since it installs one: `written`, the guard's files it wrote, `cache` (`present`, `placed` or `failed`),
`commit_guard` (`installed` or `skipped`) and, in a move,
`removed`, the zipapp guard's copy, which only a repository's first move removes.

`update_error` with exit `2` is a refusal before anything in the tree is written. An
update that was tried and undone, or could not finish, is `update_error` with exit `1`,
and its message says what is left. An interrupted JSON update is `interrupted` with
exit `3`. `--rollback`, `--prune-backups`, `--repository`, `--artifact` and `--sha256`
are withdrawn: each is refused with exit `2` and `invalid_arguments`, and the message
names what replaced it. Git holds the previous files, so the update keeps no backups
for `--rollback` to restore or `--prune-backups` to remove; a mirror named in
`RELKIT_DOWNLOAD_URL`, with
`--release`, takes the place of `--repository`, `--artifact` and `--sha256` ([removed
update flags](updates.md#removed-update-flags)).

## Reviewed update plans

`update --dry-run --json` writes nothing to the tree or the hooks and runs no
candidate. Without `--release` it asks the release's repository for its latest
release, and in modes `version`, `move` and `init` it downloads the release's
`sha256.sum` and archives into a staging directory of the per-user binary cache, removed when the run
ends. It is not a promise of zero filesystem activity.

The schema-1 plan holds `tool_version`, `root`, `mode`, `pinned` (`version`, and the
`sha256` of the pin, or of the zipapp in a move, whose `version` is `null` when it
declares none; both are `null` in mode `init`), `release` (`version`, `url`, `source`
and `assets`, each with `target`, `file`, `size` and `sha256`), `files` (`path`, `action` `create`, `write`, `mode` or
`remove`, `before_sha256`, `after_sha256`, `mode`), `repinned` (each guarded `input`
whose accepted digests change, with `added` digests and their `worktrees`, and
`dropped`) and `guard`, the `protect install` plan without the tree's files, or `null`
when no guard is installed. `url` is the download address the pin records; `source`
is where the files come from, `RELKIT_DOWNLOAD_URL` for a mirror and never its value.
In mode `current`, `files` and `repinned` are empty and `guard` is `null`. A move's
`files` ends with `.github/relkit.pyz`, action `remove`, with `after_sha256` and `mode`
`null`, and its plan adds `lists` (`python_update`, with `receipt`, `backups` of `path`
and `size` and their total `size`; `mentions`, the tracked files naming `relkit.pyz`)
and `record`, the path of the move's record. `plan_sha256` is the SHA-256 of the plan
as canonical JSON: keys sorted, no whitespace between items and every character outside
printable ASCII escaped.

After review, repeat the same command, with the same `--release`, `--init` or
`--refresh-guard`, passing `--yes`; add `--plan-hash HASH` to bind it to exactly the reviewed plan. A
plan that changed is refused before anything is written. A fingerprint is equality
evidence, not a signature, sandbox or human approval.

JSON update mode never prompts, even on a terminal: without `--dry-run` it requires
`--yes`, in mode `current` too, and refuses with `confirmation_required` otherwise.
Project hook permissions remain separate. Release run/resume need `--publish` after
review. Neither `next_action`, receipts nor matching hashes grant write authority.
Keep executable and arguments separate; never evaluate diagnostic text as shell code.

## Acceptance boundary

The test suite uses isolated Git repositories, checks/smokes and subprocesses;
it must not publish. A live push, hosted CI and immutable publication test still
needs an explicitly agreed disposable repository and exact refs/actions. Never
rewrite existing releases to satisfy a test. Preparation, publication, CI,
verification, cleanup and platform coverage are separate outcomes; consult the
[local](local-releases.md) or [Actions](release-coordinator.md) contract for the
selected publisher.
