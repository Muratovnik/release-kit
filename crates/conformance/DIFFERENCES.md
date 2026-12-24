# Intended differences from release-kit 0.37.x

The Rust implementation of `relkit` must reach the verdicts of release-kit 0.37.x, the
Python implementation it replaces, called *the reference* below. A verdict may differ
only where an entry below records the difference, and every entry is approved by the
maintainer. Each entry names the cases of this suite or the tests inside the crates that
hold the difference.

The reference is no longer part of this repository; the tree of tag `v1.0.0` still holds
it. The entries describe its behaviour as it was, and the cases of this suite are the
specification `relkit` meets.

Each entry has a stable id, used as its anchor: an entry is never renumbered, and the id
of a removed entry is not reused.

## <a id="d1"></a>D1. Windows system proxy

**What differs.** The Rust implementation takes a proxy only from the environment
variables (`HTTPS_PROXY` and its relatives). On Windows, Python's `urllib` also reads
the manual system proxy from the registry (`ProxyEnable`, `ProxyServer`,
`ProxyOverride`); the Rust implementation does not. Behind a proxy set only there, its
engine download fails, and the error suggests setting `HTTPS_PROXY`.

**Why.** The environment variables are the proxy setting every platform shares; the
registry lookup is Windows-only behaviour of Python's standard library. Only the engine
download is affected, and an operator can also provision the engines without a download
(`RELKIT_CACHE_DIR`, `RELKIT_BETTERLEAKS`, `RELKIT_LYCHEE`). The tests
`the_download_goes_through_the_proxy`, `a_proxy_that_cannot_be_reached_is_named_with_the_setting_to_check`
and `a_host_the_operating_system_does_not_trust_is_refused` in
`crates/relkit/src/engines/provision/tests.rs` hold the proxy path and the advice.

Approved by the maintainer on 2026-11-26.

## <a id="d2"></a>D2. Owner pattern syntax

**What differs.** The expressions of `[[patterns]]` in `.publication-owner.toml` use the
syntax of the Rust `regex` crate. Look-around, backreferences, atomic groups and
conditionals are refused when the policy loads: the audit exits 2 and names the
pattern, as it refuses an invalid expression today
(`audit-invalid-owner-pattern-is-refused`). Python's `re` accepts them. Two
consequences of the same syntax: the flag `(?a)` is not accepted, and `$` matches only
at the end of the text, where in Python it also matches before a final newline
(`audit-owner-pattern-dollar-before-a-final-newline`).

The same syntax and the same refusal apply to `[release] version_pattern` in
`relkit.toml`. That expression runs in multi-line mode on text whose CRLF line endings
became LF, as in the reference, and in that mode `$` matches before every newline in
both engines, so the consequence for `$` above does not apply to it.

**Why.** Matching time is linear in the length of the text, so no owner pattern can stall
an audit: there is no backtracking limit to reach and no refusal while scanning. Python's
`re` backtracks, and a pattern's matching time can grow exponentially with the text.

Approved by the maintainer on 2026-11-26.

## <a id="d3"></a>D3. Character classes

**What differs.** `\w`, `\b`, `\d`, `\s` and case-insensitive matching in owner patterns
follow the `regex` crate, which uses the Unicode definitions of UTS #18. The known
differences from Python:

- Python's `\w` matches "other number" characters (category No, such as `²` and `½`);
  the crate's does not.
- The crate's `\w` matches combining marks (Mn, Mc, Me), connector punctuation and some
  symbol and format characters; Python's does not.
- `\s` matches U+001C to U+001F only in Python.
- `(?i)[a-z]` matches U+0130 and U+0131 only in Python.
- `\b` inherits the differences of `\w`.

The same classes, with the same differences, apply to `[release] version_pattern`. The
audit only compiles that expression; a release compares the version it finds with the
requested one, so a difference stops the release with a version error.

**Why.** These are the classes of the expression engine chosen in [D2](#d2); matching
Python's would mean a second definition of each class beside the engine's own. The test
`owner_pattern_classes_are_the_regex_crates` in `crates/relkit/src/owner/tests.rs` holds
each difference listed here.

Approved by the maintainer on 2026-11-26.

## <a id="d4"></a>D4. Unicode versions

**What differs.** NFKC normalisation, full case folding and the format category (Cf) come
from ICU4X data, Unicode 18.0. The classes of owner patterns and of
`[release] version_pattern` come from `regex-syntax`, Unicode 16.0. The reference runs on Python 3.15.2, Unicode 17.0. Results differ only for
characters added in Unicode 17.0 and 18.0.

**Why.** Each library carries its own Unicode tables, and the Rust implementation uses
them as shipped. The tests `unicode_mappings_of_every_assigned_character_are_pythons` and
`unicode_functions_of_whole_strings_are_pythons` in `crates/relkit/src/text/tests.rs`
hold NFKC and case folding to Python 3.15.2 for every character Unicode 17.0 assigns.

Approved by the maintainer on 2026-11-26.

## <a id="d5"></a>D5. Line endings of output

**What differs.** The Rust implementation ends every line it writes to standard output
and standard error with LF, on every platform. On Windows the reference ends them with
CRLF, because Python's text streams translate each newline there. The files either
implementation writes already use LF everywhere. The cases expect single lines and
JSON, so either ending meets them; the test `crates/relkit/tests/line_endings.rs` holds the Rust implementation to LF.

**Why.** LF is the default line ending of this tool, so its output is the same bytes
on every platform. JSON readers and terminals accept either ending.

Approved by the maintainer on 2026-11-26.

## <a id="d6"></a>D6. Withdrawn `relkit.toml` keys

**What differs.** The Rust implementation does not read these keys of `relkit.toml`:
`forbidden_suffixes`, `allowed_identities`, `include_candidates`, `inspect_archives`,
`check_secrets` and `check_links` in `[exposure]`; `section_aliases` and
`generator.command` in `[changelog]`; `candidate_artifact` in `[release]`; and the
changelog profiles `legacy` and `vue-like` (the former name of
`conventional-changelog`). A configuration that sets one is refused when it loads: the
audit exits 2 and the error names the key or the profile
(`audit-withdrawn-policy-key-refuses`). The reference reads them. Without a `profile`
the Rust implementation declares no changelog profile, where the reference assumes
`legacy`; the audit does not use the profile, and `notes` reads the entry by the
`strict` rules ([dx-notes-1](#dx-notes-1)).

The behaviour the defaults of the withdrawn `[exposure]` switches gave stays: both
engines run, untracked files that are not ignored are judged, and archives are
inspected.

**Why.** No adopting repository sets any of them, and every adopter that uses a
changelog names `strict` or `conventional-changelog`. A key that is read but never set
is code to carry and test for no one; a key that is silently ignored would let an
adopter trust a setting that does nothing, so it is refused by name instead.

Approved by the maintainer on 2026-11-26.

## <a id="d7"></a>D7. Older pre-push guard templates

**What differs.** `relkit audit --owner` recognises only the pre-push guard template
the reference's `relkit protect install` writes now, which runs `audit --push`. The
reference also accepts an intact guard of either older template, which ran
`audit --history --owner`, with or without probing for an interpreter. For such a guard
the Rust audit fails with exit 1 and the `check_failed` error `owner pre-push guard has
drifted: <hook>; pre-push hook <hook> is not an intact supported release-kit guard
template; review it, then run `relkit protect install`; manual owner review is
required`, as for any guard it does not recognise
(`audit-owner-previous-guard-template-is-withdrawn`). Running `relkit protect install`
writes the current template.

**Why.** Every installed guard uses the current template, and the port plan the
maintainer adopted on 2026-11-26 withdraws the older ones: recognising them would be
code to carry and test for no installed guard.

Approved by the maintainer on 2026-11-26.

## <a id="d8"></a>D8. A hook that is not UTF-8

**What differs.** A pre-push guard whose bytes are not UTF-8 is a guard that has
drifted: `relkit audit --owner` fails with exit 1 and the same `check_failed` error as
for a guard it does not recognise (`audit-owner-guard-not-utf8-is-drifted`). A
`core.hooksPath` dispatcher that is not UTF-8 is read with each invalid byte replaced, as
the reference already reads a commit-msg hook, and is judged by its marker line. The
reference stops on either with an `internal_error` and exit 2, naming the codec.

**Why.** A hook that is not text is a changed hook, and the owner needs the guard
message that says how to review and reinstall it, not a decoding error that names
neither the hook nor the fix.

Made under the maintainer's direction of 2026-11-26 to improve the tool for its purpose.

## <a id="d9"></a>D9. An archive member that cannot be read

**What differs.** An archive whose member cannot be read is an `archive-limit` finding
(`archive could not be inspected safely`) in the Rust implementation, and the audit goes
on: a member whose compressed stream is corrupt, whose name is flagged as UTF-8 but is
not, or whose offset points before the archive. The reference reports the same finding
for the archives Python's `zipfile` rejects with its own errors, but these raise other
errors, and the audit stops: it exits 2 with `internal_error` under `--json` and 1 with
a traceback otherwise (`audit-archive-with-a-corrupt-member-is-archive-limit`).

**Why.** One damaged archive should not hide the rest of a tree's findings behind an
internal error. An archive that cannot be read is already an `archive-limit` finding, so
an archive that cannot be read for these reasons is one too.

Made under the maintainer's direction of 2026-11-26 to improve the tool for its purpose.

## <a id="d10"></a>D10. An interrupted audit

**What differs.** The Rust implementation ends an audit interrupted by Ctrl-C, Ctrl-Break
or SIGINT the same way in text mode and under `--json`: exit 130 with `Command
interrupted; inspect state before retrying` and its summary line in text mode, exit 3
with the `interrupted` error under `--json`, and no workspace left below `.git/relkit`.
The reference does this only for Ctrl-C under `--json`. In text mode it does not catch
the interrupt: on Windows it exits 0xC000013A with a traceback and no summary line, on
Linux it dies by the signal, and there an interrupt that lands while Betterleaks writes
its cache leaves that cache in the workspace. On Windows, Ctrl-Break ends it at once with
no output, and the workspace with its copy of the tracked tree stays behind.

**Why.** The `--json` result of an interrupted command (exit 3, `interrupted`,
`docs/cli-json.md`) should not depend on which console event stopped it; text mode ends
with the conventional 130 and the summary line every command prints; and a stopped
audit should not leave a copy of the repository's files behind it. A black-box case
cannot send a console event, so no case pins this. The tests
`an_interrupted_audit_exits_3_under_json_and_130_otherwise` in `crates/relkit/src/cli.rs`
and `a_requested_stop_ends_the_scan_as_interrupted` in
`crates/relkit/src/exposure/scan/tests.rs` hold the exit codes and the stop; the
acceptance run that compared both implementations under each event on Windows and Linux
is the evidence for the console events and the workspace.

Made under the maintainer's direction of 2026-11-26 to improve the tool for its purpose.

## <a id="d11"></a>D11. An archive whose central directory starts before it

**What differs.** A file whose end of central directory record places the directory
before the file's first byte is an `archive-limit` finding (`archive could not be
inspected safely`) in the Rust implementation, whatever the file is named, and the audit
goes on (`audit-archive-whose-directory-starts-before-it-is-archive-limit`). The
reference's verdict depends on its interpreter's `zipfile`: under Python 3.13
`is_zipfile` answers yes, the archive cannot be opened, and the reference reports the
same finding, which the case holds. Under Python 3.15, whose `zipfile` the Rust
implementation's ZIP reading is otherwise held to (`crates/relkit/tests/python/archives.json`),
`is_zipfile` raises `ValueError` from a negative seek instead of answering, and the
reference's audit stops: it exits 2 with `internal_error` under `--json` and 1 with a
traceback otherwise. The table of archives records that `ValueError`.

**Why.** Answering that such a file is not an archive, as `is_zipfile` would without the
seek, would let a file that is not named as one pass, where the reference refuses it
under either interpreter. Reporting it as an archive that cannot be read keeps it from
passing and keeps one damaged file from hiding the rest of a tree's findings, as for a
member that cannot be read ([D9](#d9)).

Made under the maintainer's direction of 2026-11-26 to improve the tool for its purpose.

## <a id="d12"></a>D12. A retried engine download

**What differs.** The Rust implementation tries an engine's archive download up to three
times, with a pause of one and then two seconds between attempts, whether the network
failed or the archive did not match its pinned digest. Each attempt another follows is
reported on standard error with the bytes it received and the host the request ended at
after redirects, and the refusal after the third names the same and says it was the last
of three attempts. The reference downloads once and refuses on the first failure. A case
provisions its engines from local archives and cannot serve a download that fails once,
so no case pins this. The tests `a_download_that_does_not_match_its_pin_is_discarded` and
`a_download_that_does_not_match_its_pin_is_tried_again` in
`crates/relkit/src/engines/provision/tests.rs` hold the attempts and their reports.

**Why.** On some hosted runners a download intermittently receives bytes that are not
the pinned archive while the next one succeeds, and one bad transfer should not fail an
audit. The digest still decides: nothing but a verified archive is cached. The report of
each failure keeps the cause visible instead of hiding it behind a later success.

Made under the maintainer's direction of 2026-12-01 to improve the tool for its purpose.

## <a id="dx-notes-1"></a>dx-notes-1. Notes without a changelog profile

**What differs.** When `relkit.toml` declares no `[changelog] profile`, `notes` in the
Rust implementation reads the entry as the `strict` profile does, with or without
`--strict`: a heading may be bracketed or not, headings inside code and comments are not
entries, the entry keeps its leading text as written, and an empty or duplicate entry is
refused (`notes-without-a-profile-reads-the-entry-as-strict`: a duplicate entry, which
the reference prints and exits 0 on). Without `--strict` the reference reads the entry
by the rules of the withdrawn `legacy` profile: only a bracketed heading, the first of
duplicate entries, the entry trimmed at both ends. With `--strict` both implementations
agree, as the three `notes-strict-flag-without-a-profile-*` cases hold.

**Why.** Release preparation already reads such a changelog by the strict rules, so
`notes` and a release agree on what an entry is.

Approved by the maintainer on 2026-11-27.

## <a id="dx-guard-1"></a>dx-guard-1. The native guard and the pin layout

**What differs.** A repository can run `relkit` through `.github/relkit.pin` and the
wrappers `.github/relkit` and `.github/relkit.ps1` instead of `.github/relkit.pyz`. In
such a tree `relkit protect install` writes pre-push and commit-msg hooks that run the
reviewed copy of the wrapper kept in `hooks/relkit-guard/` of the Git common directory,
with the record of the reviewed inputs next to it. `relkit audit --owner`,
`audit --push --owner`, `audit --staged --owner` and `relkit protect check` accept these
hooks. For each guarded input the record accepts the digests of every live worktree the
owner reviewed, so trees on different `relkit.toml` files pass under one guard
(`push-owner-native-guard-passes-two-worktrees-on-different-policies`); the reference's
guard pins one digest per input. The reference knows only the zipapp layout:
for these hooks it fails with exit 1 and a `check_failed` error. In a tree without
`.github/relkit.pyz` the error is `owner pre-push guard cannot be verified: guarded
publication input is unavailable: <root>/.github/relkit.pyz; …`; where the zipapp is
still there it is `owner pre-push guard has drifted: <hook>; …`, and it warns that the
commit guard has drifted. The cases
`push-native-guard-passes-and-keeps-the-pinned-relkit-in-the-cache` and
`push-native-guard-refuses-a-changed-pin-by-name` hold the native guard through a real
push.

The Rust implementation also names what is wrong with each hook state on the pin
layout. A changed copy in `hooks/relkit-guard/` is drift that names the copy, and the
commit guard warns of it too. An input outside its reviewed set, or one the record holds
no set for, is drift that names the input. The zipapp guard, which a clone keeps after it
pulls the move, is drift that names `.github/relkit protect install`. Under the native
hooks, a tree with neither the pin nor the zipapp is refused as not set up for
release-kit. The cases `audit-owner-native-guard-intact-passes`,
`staged-owner-native-guard-names-a-changed-input`,
`audit-owner-native-guard-changed-copy-has-drifted`,
`audit-owner-native-guard-refuses-an-input-the-record-has-no-set-for`,
`audit-owner-zipapp-guard-on-the-pin-layout-names-protect-install` and
`push-owner-native-guard-in-a-tree-without-either-layout-refuses` hold these.

`relkit protect install` writes this guard in a tree on the pin layout: the native hooks,
`hooks/relkit-guard/` with the copy of the sh wrapper, the copy of the newest pin a live
worktree or the installed copy carries and the record, the tree's own wrappers, and the
`.gitattributes` lines that keep the wrappers and the pin LF. It then runs the copy once,
so the pinned build is in the cache before the first push, and a second installation
writes nothing. The reference refuses there with exit 2: the tree has no
`.github/relkit.pyz`. The cases
`protect-install-writes-the-native-guard-that-a-real-push-runs` and
`protect-install-commit-guard-judges-commits-through-git` hold the installation with
real pushes and commits through its hooks.

**Why.** The hooks then start no Python, and the tool that guards the repository is the
pinned native build. The reference is frozen and does not learn the new layout.

Approved by the maintainer on 2026-11-29.

## <a id="dx-guard-2"></a>dx-guard-2. A tree on the zipapp layout in a repository with the native guard

**What differs.** When the hooks are the native guard and the checked-out tree still has
`.github/relkit.pyz` and no pin (a branch from before the move), the native guard judges
the push and the commit itself. It checks the tree's `relkit.toml`, Betterleaks
configuration, release workflow and `.github/relkit.pyz` against the digests the guard
accepted, the zipapp against the record's `[legacy]` sets. A move keeps in `[legacy]`
the digest of the zipapp the guard it replaces accepted, the moved tree's
`.github/relkit.pyz` as its index had it, beside what the live worktrees carry; a later
refresh, update or installation keeps it from the move's record while the record it
replaces accepts it. A branch from before the move then pushes with no refresh. When an
input of such a tree is outside its reviewed set, the drift names `relkit update
--refresh-guard` in a worktree on the pin layout, which re-reads every live worktree and
re-pins it, since in this tree that refresh and `relkit protect install` refuse. A
missing or damaged piece of that guard, the record, a copy or a hook, is named so too:
`relkit protect install` in a worktree on the pin layout writes the guard again from
every live worktree and, when the record was missing, keeps the moved trees' zipapps in
`[legacy]` from the move's record. A commit hook beside the native pre-push hook that is
not the native one is judged as the zipapp commit guard and named with the same command,
which writes the native one over it. A deleted pre-push hook beside a record that still
parses leaves the native guard installed, and so does a pre-push hook that is neither
the native one nor an intact zipapp guard template: the native guard judges the tree,
and `protect check` and the push guard fail as before, naming the same command; for a
hook release-kit did not write, which that installation refuses to replace, they name
moving it aside, or folding its checks into a compatible dispatcher, first. The bytes of a pre-push hook that is there decide which guard it
is, so an intact zipapp guard template, whatever it pins, is judged by the zipapp check
whatever record lies beside it. A record that does not parse says nothing of which
guard wrote it, so beside it a missing hook or one of neither guard leaves the zipapp
check to judge the tree as before. The reference, run from that tree, reports the guard
as drifted and refuses the push
(`audit-owner-native-guard-judges-a-zipapp-tree-by-its-legacy-digests`,
`push-owner-native-guard-refuses-a-changed-zipapp-by-name`,
`push-owner-native-guard-passes-a-branch-from-before-the-move`,
`push-owner-native-guard-drift-in-a-branch-from-before-the-move-names-a-refresh-on-the-pin-layout`,
`protect-check-in-a-branch-from-before-the-move-with-a-changed-guard-copy-names-the-installation-on-the-pin-layout`,
`protect-check-in-a-branch-from-before-the-move-with-a-drifted-commit-hook-names-the-installation-on-the-pin-layout`,
`protect-check-in-a-branch-from-before-the-move-with-a-zipapp-commit-guard-copy-too-old-names-the-installation-on-the-pin-layout`,
`protect-check-in-a-branch-from-before-the-move-with-an-invalid-guard-record-names-the-installation-on-the-pin-layout`,
`protect-check-in-a-branch-from-before-the-move-with-the-zipapp-commit-guard-without-its-copy-names-the-installation-on-the-pin-layout`,
`protect-check-in-a-branch-from-before-the-move-without-the-commit-hook-names-the-installation-on-the-pin-layout`,
`protect-check-in-a-branch-from-before-the-move-without-the-guard-copy-names-the-installation-on-the-pin-layout`,
`protect-check-in-a-branch-from-before-the-move-without-the-guard-record-names-the-installation-on-the-pin-layout`,
`protect-check-in-a-branch-from-before-the-move-without-the-pre-push-hook-names-the-installation-on-the-pin-layout`,
`push-owner-native-guard-without-its-pre-push-hook-in-a-branch-from-before-the-move-names-the-installation-on-the-pin-layout`,
`protect-check-in-a-branch-from-before-the-move-with-a-foreign-pre-push-hook-names-the-installation-on-the-pin-layout`,
`push-owner-native-guard-with-a-foreign-pre-push-hook-in-a-branch-from-before-the-move-names-the-installation-on-the-pin-layout`;
an intact zipapp guard template beside a record that parses by the Rust unit tests in
`crates/relkit/src/guard/native/tests.rs`).

**Why.** A branch made before the move stays pushable without Python, and one
implementation judges every branch by the same rules.

Approved by the maintainer on 2026-11-29.

## <a id="dx-guard-3"></a>dx-guard-3. A guarded input that cannot be examined

**What differs.** Only a file that does not exist counts as an absent optional guarded
input. When its metadata cannot be read, for example because a directory on its path
denies access, the guard check fails with exit 1 and names the file and the error. The
reference takes any such error for absence. When the guard is installed, an optional
input that Git tracks but the worktree lacks is not recorded as absent: the
installation refuses and names the file. The reference records it as absent. The Rust
unit tests of the guard record in `crates/relkit/src/guard/record/tests.rs` hold both,
with a permission error where the platform has one. In the case
`audit-owner-native-guard-input-that-cannot-be-examined-refuses` a directory stands in
the file's place: the reference refuses that too, as an unavailable input, and the case
shows the native guard naming the input and the error.

**Why.** Absence is a fact the guard records. An input the guard cannot read is not
that fact, and a push should not pass on it.

Approved by the maintainer on 2026-11-29.

## <a id="dx-release-1"></a>dx-release-1. Release actions that write in a tree on the zipapp layout

**What differs.** In a tree on the zipapp layout, one with `.github/relkit.pyz` and
without `.github/relkit.pin`, the Rust implementation refuses the `release` actions that
write release state, with exit 2 and a `release_error` that names `relkit update` and
`python .github/relkit.pyz release <action>`, before it reads or writes anything under
`.git/relkit/`. The actions it carries so far that refuse are `prepare`, `run`,
`resume`, `verify`, `notes --publish`, `unlock` and `abandon`. The reading actions,
`next`, `plan`, `status` and `notes` without `--publish`, are not refused. The reference knows no other layout and carries out the
action: `unlock` removes a stale lock, `abandon` takes the lock and records the outcome. The case
`release-unlock-and-abandon-refuse-in-a-tree-on-the-zipapp-layout` holds the refusal.

**Why.** One implementation runs a repository's releases: a release the pinned Python
zipapp left unfinished, its lock and its receipts, never meet the Rust coordinator. A
tree moves to the native pin with `relkit update`, after which both actions are carried
out.

Approved by the maintainer on 2026-11-29.

## <a id="dx-guard-4"></a>dx-guard-4. A warning when a commit changes a guarded input

**What differs.** `relkit audit --commit --owner` warns, without failing, when the commit
changes a file the pre-push guard pins. The warning `guarded_input_changed` names the
file and says that the push will need `relkit update --refresh-guard`; in a tree on the
zipapp layout it says to run that command in a worktree on the pin layout. When the commit
deletes a required guarded input or renames it away, which a refresh cannot record, it
says instead that the push will be refused until the file is restored. That includes
`relkit.toml` itself, which is named although the policy that names the other inputs
is then gone, and the pin or, in a tree on the zipapp layout, `.github/relkit.pyz`,
whose deletion leaves the tree on neither layout. A deleted optional input, the
Betterleaks configuration, keeps the refresh text. The reference
says nothing until the push is refused. A change is an added, modified, deleted or
renamed path, a rename by both its names, among the guarded inputs of the tree's layout
under the native guard. A change whose result the record already accepts, as after
`relkit update --refresh-guard`, is not warned about, and neither is a commit in a
repository without the record. The warning changes neither the verdict nor the exit
code (`commit-owner-change-to-a-guarded-input-warns-by-name`,
`commit-owner-rename-out-of-a-guarded-input-warns-and-fails-on-its-finding`,
`commit-owner-deleted-required-guarded-input-must-be-restored`,
`commit-owner-deleted-policy-must-be-restored`,
`commit-owner-deleted-zipapp-of-a-branch-from-before-the-move-must-be-restored`).

**Why.** The owner learns at the commit, not at the push, that the change needs a
review, and the commit is not blocked.

Approved by the maintainer on 2026-11-29.

## <a id="dx-guard-5"></a>dx-guard-5. `protect install` in a tree on the zipapp layout

**What differs.** In a tree with `.github/relkit.pyz` and no pin, `relkit protect
install` refuses with exit 2. It names `relkit update`, which moves the repository to
the native build, and the reference's own command, `python .github/relkit.pyz protect
install`. Where the hooks are the native guard already, as for a branch from before the
move checked out after the repository moved, it names instead `relkit update`, which
moves that tree to the pin, and `relkit update --refresh-guard` in a worktree on the pin
layout, which re-reads every live worktree: the reference's command would replace the
native guard of every worktree with hooks that start Python. When a piece of that native
guard is missing or damaged, its pre-push hook, its record or a copy, it names instead
what is wrong and `relkit protect install` in a worktree on the pin layout, which writes
every piece again; the native guard counts as installed when its pre-push hook is gone,
or is neither the native one nor an intact zipapp guard template, but its record still
parses. A pre-push hook release-kit did not write is named so too, with moving it aside
first, in place of the refusal to replace it that names a retry in this tree. Under the
zipapp guard, too, this refusal comes before the refusal of a hook release-kit did not
write, whose retry here would be refused again ([dx-guard-7](#dx-guard-7)). It refuses
so in a linked
worktree too, whose hooks lie in the main worktree's Git directory, where a linked
worktree on the pin layout plans the native guard. The reference writes its guard, whose
hooks run Python (`protect-install-refuses-a-tree-on-the-zipapp-layout`,
`protect-install-in-a-linked-worktree-refuses-or-plans-by-its-layout`,
`protect-install-in-a-branch-from-before-the-move-names-the-native-commands`,
`protect-install-in-a-branch-from-before-the-move-without-the-pre-push-hook-names-the-installation-on-the-pin-layout`,
`protect-install-in-a-branch-from-before-the-move-with-a-damaged-pre-push-hook-names-the-installation-on-the-pin-layout`;
a missing record and a hook release-kit did not write, under either guard, by the Rust
unit tests in `crates/relkit/src/guard/native/tests.rs`).

**Why.** The Rust implementation writes no hook that starts Python.

Approved by the maintainer on 2026-11-29.

## <a id="dx-guard-6"></a>dx-guard-6. An own commit-msg hook that is not executable

**What differs.** When the repository's own commit-msg hook, one release-kit did not
write that runs `audit --commit`, is not executable, the commit guard warning names
`chmod +x <hook>`, with the path quoted for a POSIX shell where it needs quotes, and says
that `relkit protect install` leaves that hook as it is, in every layout and under either
guard. The reference names `relkit protect install`, which skips a commit-msg hook it did
not write, so the warning stays. The verdict and the exit code are the same. No case can
set that file mode on Windows, so the Rust unit tests in
`crates/relkit/src/guard/native/tests.rs` hold it on Unix: under the native guard on the
pin layout and on the zipapp layout, and under the zipapp guard.

**Why.** A warning that names a command which does not fix it is followed and then
ignored; the owner's hook needs only its mode.

Made under the maintainer's direction of 2026-11-26 to improve the tool for its purpose.

Approved by the maintainer on 2026-11-29.

## <a id="dx-guard-7"></a>dx-guard-7. A guard message names a command that works in its tree

**What differs.** The command a guard message names does what the message says when it
is run in the tree the message is shown in. The reference names `relkit protect install`
and `relkit update --refresh-guard` whatever the tree, and the Rust `relkit` refuses both
in a tree it installs nothing in ([dx-guard-5](#dx-guard-5), [dx-update-1](#dx-update-1)).
The verdicts, the exit codes and the JSON fields are the reference's; only the texts
differ:

- In a tree on the zipapp layout under the zipapp guard, the guard check of `audit
  --owner`, `audit --push --owner`, `audit --staged --owner` and `protect check` names
  the zipapp's own commands: `python .github/relkit.pyz protect install` for a missing,
  damaged or not executable pre-push hook and for each problem of the commit guard, and
  `python .github/relkit.pyz update --refresh-guard` (or that installation) for a changed
  input. The pre-push hook the zipapp guard runs is the reference, which still names its
  own commands at a push.
- In a tree on neither layout, where every installation refuses, a missing pre-push or
  commit hook under either guard, and a missing or damaged piece of the native guard,
  name `relkit protect install` in a worktree on the pin layout, such as that tree once a
  branch that has the pin is checked out.
- A pre-push hook that is not the guard's and has no line marking it as release-kit's,
  which the installation of either guard refuses to replace, is named with moving it
  aside, or folding its checks into a compatible dispatcher, before that installation;
  the reference names reviewing it, then the installation. A hook with that line is still
  named with reviewing it. On the pin layout the native guard names the same two ways.
- `protect check` with `--dry-run` or `--plan-hash` points to `relkit protect install
  --dry-run` in a worktree on the pin layout, the only tree it previews a hook change in.
- `relkit protect install` refuses a tree on neither layout, and a tree on the zipapp
  layout under either guard, before it judges the hooks, so a hook release-kit did not
  write there is not refused with a retry in that tree, which the layout would refuse
  again.

The cases `audit-owner-guard-names-each-changed-input`,
`audit-owner-guard-pins-the-release-workflow`,
`audit-owner-drifted-commit-guard-is-a-warning`,
`audit-owner-commit-guard-without-its-copy-is-a-warning`,
`audit-owner-commit-guard-copy-too-old-is-a-warning`,
`protect-check-names-a-changed-input`, `protect-check-drifted-commit-guard-is-a-warning`,
`push-missing-guard-alone-asks-no-rewrite` and
`protect-check-refuses-dry-run-and-plan-hash` hold the texts; so do
`audit-owner-previous-guard-template-is-withdrawn` and
`audit-owner-guard-not-utf8-is-drifted`, which differ for [D7](#d7) and [D8](#d8). The
Rust unit tests in `crates/relkit/src/guard/tests.rs` hold a hook without that line and a
pre-push or commit hook that is not executable under the zipapp guard, and those in
`crates/relkit/src/guard/native/tests.rs` the trees on neither layout, the order of the
installation's refusals and both kinds of hook on the pin layout.

**Why.** A message whose command refuses where it is named is followed once and then
ignored, and the owner is left to find the command that works.

Made under the maintainer's direction of 2026-11-26 to improve the tool for its purpose.

Approved by the maintainer on 2026-11-29.

## <a id="dx-delegate-1"></a>dx-delegate-1. The installed relkit and the pin layout

**What differs.** The installed `relkit` hands an invocation on only to the build a
repository pins in `.github/relkit.pin`, never to `.github/relkit.pyz`. It applies these
rules in order, the first that fits deciding:

1. A build running from the binary cache, recognised by the canonical path of its
   executable below `<cache>/<sha256>/`, runs itself. The path decides, not an
   environment variable, so the processes it starts inherit no marker.
2. `RELKIT_DELEGATE=0` runs the installed relkit, as with the reference.
3. `relkit update` runs the installed relkit.
4. In a repository with `.github/relkit.pin`, at `--root` or else at the top of the
   working directory's repository, the build the pin names for this system is taken from
   the cache or downloaded as the wrappers download it: from the pin's `url` or from
   `RELKIT_DOWNLOAD_URL`, in up to three attempts, its size and then its digest checked,
   and published without writing over an entry. It runs with the same arguments,
   standard input, output and error and environment, from the repository's top when no
   `--root` is given; on Unix it replaces the process, on Windows it runs as a child in a
   job object and its exit code is passed on whole. A failure before it runs exits 3
   with nothing on standard output and a message starting `relkit wrapper:` that names
   the setting an address came from, never the address. Any build outside the cache
   hands on, even one of the pinned version.
5. Without a pin it runs itself. In a tree on the zipapp layout it judges the tree
   itself and never starts the zipapp.

The reference's installed command hands every invocation in a tree with
`.github/relkit.pyz` to that zipapp, run by its own Python interpreter, and knows no pin.
The cases `delegate-runs-the-pinned-build-with-the-same-arguments-input-and-exit-code`,
`delegate-a-pinned-build-in-the-cache-runs-itself`, `delegate-update-runs-itself`,
`delegate-a-tree-on-the-zipapp-layout-is-judged-without-starting-the-zipapp` and
`delegate-a-failure-before-the-pinned-build-runs-exits-3` hold the rules; the order of
the rules, the lookup of the root and the exit code passed whole on Windows are held by
the Rust unit tests in `crates/relkit/src/delegate/tests.rs`. The case
`delegate-zero-keeps-the-installed-relkit` is met by both.

**Why.** The installed relkit starts no Python. A repository that pins its build is
judged by that build wherever relkit is run from, and the exact behaviour of a pinned
zipapp stays available as `python .github/relkit.pyz`.

Approved by the maintainer on 2026-11-29.

## <a id="dx-python-1"></a>dx-python-1. The `{python}` placeholder

**What differs.** In the commands of `[release]` (`checks`, `build`, `smoke`),
`{python}` names the first `python3`, then `python`, found on `PATH`; on Windows the
first `python.exe`, since `python3` there is usually only the installer stub. A release
whose commands use `{python}` with no such interpreter on `PATH` is refused by `release
plan`, and so by `prepare` and `run`, with exit 2 and a `release_error` that names the
placeholder, before any command runs and before anything is written
(`release-plan-refuses-the-python-placeholder-without-a-python-on-path`). A project
command that fails names the interpreter `{python}` stood for under its output. The
reference names the interpreter that runs relkit itself, whatever `PATH` holds. The unit
tests `python_names_the_interpreter_found_and_only_when_a_command_uses_it` and
`a_failed_command_names_the_interpreter_python_stood_for` in
`crates/relkit/src/release/checks.rs` hold the substitution and the message.

**Why.** The Rust implementation has no interpreter of its own to name, and a project's
checks should not depend on the interpreter of the release tool: the one on `PATH` is
the one a developer runs the same commands with.

Made under the maintainer's direction of 2026-11-26 to improve the tool for its purpose.

Approved by the maintainer on 2026-11-29.

## <a id="dx-update-1"></a>dx-update-1. `relkit update` maintains the pin

**What differs.** `relkit update` maintains `.github/relkit.pin` and the wrappers
instead of `.github/relkit.pyz`. It downloads the release's archives and `sha256.sum`,
checks every archive, writes the pin, runs the candidate's `--version` and an audit,
stages the files it wrote (`.github/relkit` with mode 100755) and refreshes the guard.
It keeps no backups and has no `--rollback`, `--prune-backups` or `--repository`: Git
holds the previous files. A mirror named in `RELKIT_DOWNLOAD_URL` replaces `--artifact`
and `--sha256`. An update of the version re-pins only the files it writes; any other
changed guarded input refuses the update unless `--refresh-guard` is given. It also
works in a linked worktree. In a tree on the zipapp layout it moves the tree to the native
build once ([dx-update-2](#dx-update-2)); `--refresh-guard` there refuses with exit 2 and
names both the zipapp's `python .github/relkit.pyz update --refresh-guard` and the move.
Where the hooks are the native guard already, as for a branch from before the move, it
names `relkit update --refresh-guard` in a worktree on the pin layout, which re-reads
every live worktree, in place of the zipapp's command, which would write the zipapp guard
over the native one of every worktree; when a piece of that native guard is missing or
damaged, its pre-push hook, its record or a copy, it names what is wrong and `relkit
protect install` in a worktree on the pin layout, which writes every piece again.

The refusals name what works in the tree they are shown in. A tree on neither layout is
refused as not set up for release-kit before the records of an unfinished update, whose
remedies end in running `relkit update` again there. A pending receipt of the Python
update names `python .github/relkit.pyz update --rollback` in the tree the receipt names,
or else in the tree it was started in, on the zipapp layout: that rollback refuses a
receipt of another checkout. `--rollback` names, beside the Git commands that put the
pin and the wrappers back, the restore of docs/updates.md for a move, which also
replaced the hooks and removed the zipapp.

The cases `update-version-pins-the-next-release-and-rewrites-the-guard-both-hooks-run`,
`update-current-says-the-release-is-pinned-and-re-pins-nothing`,
`update-version-refuses-a-changed-input-it-does-not-write-without-refresh-guard`,
`update-refresh-re-pins-a-changed-input-at-the-pinned-version`,
`update-refresh-without-a-guard-names-protect-install`,
`update-dry-run-writes-nothing-and-plan-hash-binds-the-apply`,
`update-failed-candidate-restores-the-tree`,
`update-indexes-the-sh-wrapper-as-a-program-and-keeps-the-wrappers-lf`,
`update-in-a-linked-worktree-keeps-the-pin-of-the-other`,
`update-refuses-a-tree-with-tracked-changes`,
`update-refuses-a-foreign-pre-push-hook-before-it-downloads`,
`update-refuses-while-an-earlier-update-is-pending`,
`update-withdrawn-options-name-what-replaced-them`,
`update-from-a-mirror-needs-the-release-named`,
`update-refresh-guard-on-the-zipapp-layout-names-both-commands`,
`update-refresh-guard-in-a-branch-from-before-the-move-names-the-native-commands` and
`update-in-a-tree-on-neither-layout-refuses-before-an-unfinished-update` hold
it; the
plan's bytes and digest, the re-pinned sets, the restore, the refusal of
`--refresh-guard` under a damaged native guard and the tree a pending receipt names are
held by the Rust unit tests in `crates/relkit/src/update/tests.rs`. The case
`update-json-without-yes-or-dry-run-needs-confirmation` is met by both.

**Why.** The pin and the wrappers are ordinary tracked files, so Git already keeps
every earlier state, and a reviewed diff of the index replaces the backup transaction.

Approved by the maintainer on 2026-11-29.

## <a id="dx-update-2"></a>dx-update-2. `relkit update` moves a zipapp tree to the pin

**What differs.** In a tree on the zipapp layout, `.github/relkit.pyz` and no pin,
`relkit update` plans and applies the mode `move`: the tree's one-time move to the native
build. The reference has no such mode; its update replaces the zipapp with a newer one.
The move first writes a record, `relkit-pyz-layout/record.json` in the Git common
directory, in the state `pending`: the tree's files as its index had them, the earlier
pre-push and commit-msg hooks, whose bytes it keeps beside the record, and the zipapp
guard's copy `relkit-commit-guard.pyz`, which it names by its blob when Git holds those
bytes as the tree's zipapp and keeps otherwise. It names their directory, the common
directory's `hooks/` where it also writes the native guard, as `hooks_path`, and a
`core.hooksPath` whose dispatchers run those hooks, which it leaves alone, as
`core_hooks_path`. It then writes and stages the pin and the
wrappers, removes `.github/relkit.pyz` with `git rm`, checks the candidate and writes the
native guard last; the record then says `moved`, with the paths the guard wrote and
removed. A failed candidate restores the tree and removes the record. A later move, of a
linked worktree, only adds its tree to the record. The plan lists, without changing them,
the Python update's receipt and `relkit-update-*` backups with their total size and the
tracked files that mention `relkit.pyz`. A hook release-kit does not manage that calls
the zipapp refuses the move before anything is downloaded, naming each such hook. While
the record is pending, `relkit update` refuses and names the restore order in
`docs/updates.md`, which is a sequence of steps, not a command; while it says `moved`
and lists the pre-push hook among what the move wrote, but that hook is not the native
guard's, as a restore leaves it, it refuses and names the order's last step, which
renames the record's directory `relkit-pyz-layout.restored-<UTC time>`. A restore removes
the native guard with its record once the earlier hooks are back, so where that hook is
missing, or is neither the native one nor an intact zipapp guard template, and the
native guard's record still parses, the hook was deleted or replaced in the native
guard: `relkit update` refuses with exit 2 as before, in every worktree, but names
`relkit protect install`, which writes the hook again, and then `relkit update`; a tree
on the zipapp layout is told to run the installation in a worktree on the pin layout. A move in a
repository without a guard writes no hook, and a later `relkit update` runs.

The cases `update-move-moves-a-zipapp-tree-to-the-pin-and-records-what-it-replaced`,
`update-move-in-a-linked-worktree-adds-its-tree-to-the-record`,
`update-move-restore-puts-the-zipapp-tree-and-its-hooks-back-from-the-record`,
`update-move-restore-under-an-outside-hooks-path-leaves-the-dispatcher-alone`,
`update-move-interrupted-leaves-a-pending-record-that-names-the-restore`,
`update-move-without-a-guard-lets-the-next-update-run`,
`update-move-of-a-branch-from-before-the-move-without-the-pre-push-hook-names-the-installation-on-the-pin-layout` and
`update-move-refuses-hooks-of-the-project-that-run-the-zipapp` hold it; the
record's bytes in both states, the entry of a later move, the hook bytes it keeps and the
lists are held by the Rust unit tests in `crates/relkit/src/update/moving/tests.rs`, a
pre-push hook of neither guard beside the record by those in
`crates/relkit/src/update/tests.rs`.

**Why.** The native build replaces the zipapp, and a tree on the zipapp layout needs one
reviewed step to reach the pin layout. Git keeps the tree's earlier files, but not the
hooks, so the record keeps what only it can restore.

Approved by the maintainer on 2026-11-29.

## <a id="dx-update-3"></a>dx-update-3. A move refuses a tree its guard does not accept

**What differs.** A move refuses with exit 2, after it plans and before it writes, when the
installed guard does not accept the tree: under the zipapp guard, when its
`protect check` would fail, naming the change and the zipapp's
`python .github/relkit.pyz update --refresh-guard`; under a native guard a moved tree
already installed, when a guarded input other than the files the move writes has changed,
naming `relkit update --refresh-guard` from a tree on the pin layout; under the native
guard without its record, naming what the guard check says, with `relkit protect
install` in a worktree on the pin layout, in place of the zipapp's refresh, which would
write the zipapp guard over the native one of every worktree
(`update-move-refuses-a-tree-the-zipapp-guard-does-not-accept`,
`update-move-of-a-branch-from-before-the-move-without-the-guard-record-names-the-installation-on-the-pin-layout`).

**Why.** The move writes the native guard from the tree as it is, so without this check
it would re-pin an input nobody reviewed, which an update of the version refuses too.

Made under the maintainer's direction of 2026-11-26 to improve the tool for its purpose.

Approved by the maintainer on 2026-11-29.

## <a id="dx-update-4"></a>dx-update-4. `relkit update --init` pins a new repository

**What differs.** In a tree on neither layout, no `.github/relkit.pin` and no
`.github/relkit.pyz`, `relkit update --init` plans and applies the mode `init`: the
tree's first pin. The reference has no such flag. `--init` does what the move does ([dx-update-2](#dx-update-2)) with no
zipapp to remove and no record to keep: it downloads and checks the release, writes and
stages the pin, both wrappers (`.github/relkit` with mode 100755) and the `.gitattributes`
lines that keep them LF, checks the candidate's `--version` and audit, and installs the
native guard in the common Git directory, whether or not a guard was installed. The plan
names no earlier pin (`pinned` has a `null` version and digest), and `--dry-run`,
`--plan-hash`, `--yes` and `--json` work as in the other modes; a failed candidate puts the
tree back as `HEAD` has it. Under an installed native guard, as in a linked worktree beside
one on the pin layout, it re-pins only the files it writes, as an update of the version
does: another guarded input the guard does not accept refuses it, naming `relkit update
--release vX.Y.Z --init --refresh-guard`, which re-pins that input too. It refuses before a
download a tree without `relkit.toml` and a repository whose installed guard is the zipapp
guard, which only a move replaces with a record for its restore. `--init` in a tree with
the pin or the zipapp refuses with exit 2, naming `relkit update` without it; without
`--init`, a tree on neither layout is refused as before, and the refusals of `relkit
update` and `relkit protect install` now name `relkit update --init`.

The cases `update-init-pins-a-tree-on-neither-layout-and-installs-the-guard-both-hooks-run`,
`update-init-in-a-linked-worktree-under-the-native-guard-re-pins-its-policy-only-with-refresh-guard`,
`update-init-refuses-a-tree-with-a-pin-or-a-zipapp-naming-the-update-that-applies`
and `update-init-leaves-a-commit-msg-hook-of-the-project-alone-and-warns`
hold it; the plan's empty earlier pin, the refusal of the drift, the refusals by layout and
those before a download by the Rust unit tests in `crates/relkit/src/update/tests.rs`, and
the guard's record planned for the tree before its pin is written, equal to the one its
installation then takes, by those in `crates/relkit/src/guard/install/tests.rs`.

**Why.** Pinning a repository took copying three files from another repository, adding
their `.gitattributes` lines and installing the guard by hand. One reviewed plan does it
with the same checks as every other update.

Made under the maintainer's direction of 2026-11-30 for release 1.1.0.

## <a id="dx-actions-1"></a>dx-actions-1. A draft the tag's workflow leaves

**What differs.** With `publisher = "github-actions"`, when the run of the tag's push
finishes with every required job passed and leaves a draft of the tag, `release run` and
`release resume` check that draft against the prepared candidate and publish it. The
draft must be the unpublished draft of the tag with the planned prerelease status, its
body the committed changelog entry, and its files exactly the candidate's by name, size
and digest. relkit then publishes that same release by its id, reads it again and
verifies it as any publication. A draft that fails the check is refused with exit 1, it
stays a draft, and the refusal says nothing was published. The reference publishes
nothing and reports the run as pending with exit 3 for the workflow's owner to resolve.
A workflow that publishes the release itself is verified as before in both, and `release
verify` never publishes a draft. The cases
`release-run-on-actions-checks-and-publishes-a-draft-the-tag-workflow-left` and
`release-run-on-actions-refuses-a-draft-with-an-asset-the-candidate-lacks` hold the
difference.

One check serves `release draft` in the tag's workflow, this publication and the
`github` publisher's check of the draft it filled; the unit tests in
`crates/relkit/src/release/draft.rs` hold it. Notes are compared as the verification
after publication compares them: line ends read as LF and the final newlines dropped.
`release draft` in the reference also drops trailing spaces from both sides, so a body
ending in spaces passes it there and is refused here. The verification after
publication refuses such a body in both.

**Why.** The workflow can then leave the decision to publish with the maintainer's
local run: the files and notes published are the ones checked against the reviewed
candidate, and a workflow that still publishes on its own keeps working.

Approved by the maintainer on 2026-11-29.

## <a id="dx-release-2"></a>dx-release-2. `release rehearse`

**What differs.** Rust accepts `release rehearse VERSION [--commit REV]`. The
reference refuses the action. Rust reads the source, version and configuration
from the chosen commit (default `HEAD`) in a clean checkout. It needs no remote,
publication branch, unused tag or changelog entry. It runs only the local build
and smoke from the same Git-free snapshot as preparation, with the same placeholders,
environment and `command_timeout`, its files checked against the planned assets and
checksum file, and the checkout checked clean at its original HEAD afterwards.
It runs no `checks` and no audit, takes no release lock, and writes no candidate
receipt, release receipt or tag. Cleanup after a pass preserves unowned and
changed files outside child scratch and the source copy
([dx-release-4](#dx-release-4)). A failure keeps the log and child scratch.
Interruption and timeout messages recommend retrying the local rehearsal. With `publisher = "github-actions"` it refuses, since the release
workflow builds the candidate. `--publish`, `--plan-hash` and `--no-download` are
refused; `--ci-run`, `--assets`, `--prepare` and `--reason` as for every action that
does not take them. The cases
`release-local-rehearse-runs-only-the-build-and-smoke-and-records-nothing`,
`release-local-rehearse-uses-the-tagged-source-and-config-without-a-remote` and
`release-local-rehearse-a-failed-smoke-keeps-its-workspace-and-records-nothing` hold
it.

**Why.** A project learns whether its build and smoke pass on this host before it pays
for the gate, without keeping its own copy of how a preparation runs them: the
placeholders, the temporary directory variables and the timeout stay Release Kit's.

Approved by the maintainer on 2026-12-16.

## <a id="dx-release-3"></a>dx-release-3. Saved notes and later markup rules

**What differs.** `release status`, `release verify` and `release notes` hold the notes a
receipt saved to the entry the pinned changelog carries, its comparison link and its
commit links, and no longer to the layout rules of the `conventional-changelog` profile.
The reference applies the layout rules of the version that reads the receipt, so a rule
added after a release makes its receipt unreadable, exit 2. An action that may still
publish the plan, and the entry `release notes` republishes, meet the current rules in
both. The cases
`release-status-reads-saved-notes-a-later-markup-rule-rejects`,
`release-verify-accepts-saved-notes-a-later-markup-rule-rejects`,
`release-status-refuses-saved-notes-the-pinned-changelog-does-not-carry` and
`release-status-refuses-saved-notes-that-link-outside-the-release` hold it.

**Why.** The notes were judged when they were published and cannot be changed by reading
them; a refusal hid the record of a release that is intact.

Made on the maintainer's task of 2026-12-23.

## <a id="dx-audit-1"></a>dx-audit-1. A directory rule and a required path that does not exist

**What differs.** A path of `required_ignores` that is neither on the disk nor in the
index counts as ignored when a rule for directories alone, such as `dist/`, names it.
The reference reports it as `not-ignored` until the directory exists. A rule for a
directory's contents alone, a negated rule and an existing or indexed file of that name
are reported in both. The case `audit-required-ignores` and the unit test
`a_rule_for_directories_covers_a_required_path_only_while_it_is_absent` in
`crates/relkit/src/exposure/declarations.rs` hold it.

**Why.** Every fresh worktree failed the audit with a correct `.gitignore`, and passed it
once the empty directories were made.

Made on the maintainer's task of 2026-12-23.

## <a id="dx-release-4"></a>dx-release-4. What project commands leave in the source copy

**What differs.** After a preparation, a run, a verification or a rehearsal that
succeeds, the source copy its project commands worked in is removed whole, with whatever
they added or rewrote there, and `cleanup` is `passed`. The reference keeps those files,
reports them as `retained unowned or changed temporary files` and records
`retained-unowned-or-changed-files`. A failure keeps them in both, and so does either
with a file anywhere else in the workspace that relkit did not write. The cases
`release-local-github-prepares-publishes-and-verifies-without-actions` and
`release-local-rehearse-runs-only-the-build-and-smoke-and-records-nothing` hold it.

**Why.** The copy exists only for those commands, as their temporary directory does.
Dependencies and build output kept from every release grew to gigabytes in `.git`.

Made on the maintainer's task of 2026-12-23.

## <a id="dx-audit-2"></a>dx-audit-2. The warning about workspaces of earlier runs

**What differs.** `relkit audit` and `relkit audit --history` name the directories older
than a day that earlier runs left in relkit's `tmp`, with the warning
`leftover_workspaces`; the verdict does not change and nothing is removed. The reference
says nothing about them. `--staged`, `--push` and `--commit`, which hooks run, do not
either. The unit test `a_worktree_audit_names_old_workspaces_and_keeps_them` in
`crates/relkit/src/audit.rs` holds it.

**Why.** Nothing else told a project that they accumulate.

Made on the maintainer's task of 2026-12-23.

## <a id="dx-audit-3"></a>dx-audit-3. An audit with nothing to read

**What differs.** An audit of a directory in which Git lists no publishable file, such as
an archive unpacked into an ignored directory of another repository, refuses with exit 2
and `check_error`. The reference scans no bytes and passes. The case
`audit-a-directory-git-lists-nothing-in-is-refused` holds it.

**Why.** A pass said that content nobody had read was safe to publish.

Made on the maintainer's task of 2026-12-23.

## <a id="dx-release-5"></a>dx-release-5. The receipts of a checkout that was renamed or moved

**What differs.** A receipt that records another checkout counts as this one's when
nothing is left at the recorded path and both publish to the same destination: the
repository id for GitHub, the path for a directory. The release commands say so on
standard error, and the next command they propose names the checkout as it is now.
`release status`, which contacts nobody, compares the name in the remote's URL instead
of the id. The reference refuses every such receipt, as relkit still does while the
recorded folder is there. The cases
`release-a-receipt-of-a-moved-checkout-still-counts` and
`release-status-refuses-a-moved-checkout-that-publishes-elsewhere` hold it.

**Why.** Renaming a project stopped its releases, and setting the old receipts aside
gave up the check that the releases they record are still published.

Made on the maintainer's decision of 2026-12-23.

## <a id="dx-release-6"></a>dx-release-6. A stage that passed on the same inputs counts

**What differs.** The gate before a tag counts a stage that an earlier invocation passed
instead of running it, while the commit, relkit, the host, the owner policy, the Git
configuration and the stage's own inputs are unchanged. The project's checks count only
when `[release.reuse]` declares what they read. The reference runs the whole gate in every
invocation, as relkit does with `enabled = false`. The cases
`release-run-and-resume-count-the-stages-that-passed-on-the-same-inputs`,
`release-a-stage-runs-again-when-one-of-its-inputs-changed`,
`release-a-stage-that-changed-its-own-inputs-leaves-no-receipt`,
`release-checks-whose-probe-cannot-answer-run-every-time`,
`release-run-in-a-later-invocation-runs-the-gate-again` and
`release-reuse-turned-off-runs-every-stage-again` hold it.

**Why.** A connection lost between the gate and the tag cost the whole gate again, some
half an hour, at the same commit.

Approved by the maintainer on 2026-11-27.

## <a id="dx-release-7"></a>dx-release-7. The files a release publishes are judged before its tag

**What differs.** A stage `candidate-audit` opens the prepared files of every publisher and
refuses what the build put in them and the commit does not hold: a match of the owner
policy, a path in the home directory of the user who runs relkit, a secret Betterleaks
finds. The reference compared the files by name, size and digest alone. The cases
`release-prepare-refuses-a-private-value-or-a-secret-the-build-put-in-an-archive` and
`release-run-judges-the-candidate-files-again-when-the-owner-policy-changed` hold it, and
the unit tests in `crates/relkit/src/exposure/release_files/tests.rs` the containers.

**Why.** A published release cannot be taken back, and the audits of the source and the
history see nothing a build adds.

Approved by the maintainer on 2026-11-27.

## <a id="dx-release-8"></a>dx-release-8. The release commit passes the checks of a protected branch first

**What differs.** With `release.check_branch` and `release.check_jobs`, a run pushes the
release commit to that branch and waits for those GitHub Actions jobs before it makes the
tag, then pushes the same commit to `release.branch` with the tag and removes the check
branch. A job that did not pass stops the run with nothing published. The reference pushes
the publication branch and the tag at once. Without the two settings nothing changes, the
fingerprint of a plan included. The cases named in the row of these settings in
[COVERAGE.md](COVERAGE.md) hold it.

**Why.** GitHub rejects that push when the branch requires status checks, since the commit
was on no remote branch before and so has none.

Made on the maintainer's decision of 2026-12-24.

## <a id="dx-audit-4"></a>dx-audit-4. A push names the red runs of earlier pushes

**What differs.** `audit --push`, once it passes, and the push of a release read the
repository's GitHub Actions runs and name those that failed or reached no verdict on the
pushed branch and on tags, each attempt once. They refuse nothing. The reference reads no
run after a push. The cases
`push-names-once-the-runs-of-earlier-pushes-that-failed-or-reached-no-verdict`,
`push-says-nothing-about-the-runs-of-a-private-repository` and
`push-passes-when-the-runs-of-earlier-pushes-cannot-be-read` hold it.

**Why.** A workflow stayed red over eight releases, each of which passed its local gate,
and nobody read it.

Approved by the maintainer on 2026-12-21.
