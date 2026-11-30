# Release notes

`relkit notes v1.2.0 --output notes.md` extracts an entry from the project's changelog.
Review and commit it before publication: the release coordinator publishes the
committed entry, including those edits. Standalone extraction reads the working file
and does not verify its Git state. In a repository that pins its build in
`.github/relkit.pin`, an installed `relkit` runs the pinned build, and the wrapper
`.github/relkit` (`.github/relkit.ps1` in PowerShell) runs it without one.

`relkit notes v1.2.0 --draft` produces an entry with the project's configured generator
and holds it to the same profile a published entry must satisfy. With `--write` it also
inserts the validated entry into the changelog file; either way you review the entry,
edit it and commit it, and publication reads only the committed entry.

The command reads `[changelog]` from the root's `relkit.toml`. Relative `--changelog`
and `--output` paths are based on that root; `--root` selects another root.

## Validation profiles

| Profile | Guarantee |
| --- | --- |
| `strict` | Reject empty entries and duplicate headings for the requested version; leave layout to the project |
| `conventional-changelog` | Strict checks plus the bounded layout and visible commit-link rules below |

Without a profile, and without `relkit.toml`, `notes` reads the entry by the `strict`
rules. `notes --strict` never weakens an existing `conventional-changelog` profile. A
malformed policy is an error, not a fallback. Opt in explicitly; `cliff.toml` or generated-looking text does not enable a profile.

The `legacy` profile, the earlier default, and `vue-like`, the former name of
`conventional-changelog`, are no longer read: a `relkit.toml` that names either is
refused, and the error names it.

```toml
[changelog]
profile = "conventional-changelog"
first_version = "0.1.0"
```

The profile defines a bounded commit-linked layout, based on
[conventional-changelog](https://github.com/conventional-changelog/conventional-changelog).
Its heading and section rules are listed below. The starter template emits this
layout; an existing generator may need its own writer configuration.

## Generators

```toml
[changelog.generator]
engine = "git-cliff"
```

| Form | Meaning |
| --- | --- |
| `engine` | A tool release-kit provisions and verifies, exactly like the scanners: one official archive, its pinned SHA-256, one executable checked against its own pinned digest. Supported: `git-cliff`. |

The git-cliff adapter sends its output to stdout even when `cliff.toml` or the
environment names an output file. It disables external commands in template
preprocessors and postprocessors, and ignores `GIT_CLIFF_PREPEND`. It stops ordinary
descendant processes when git-cliff exits or times out. The `command` form of
`[changelog.generator]`, a project's own generator argv, is withdrawn: a
`relkit.toml` that sets it is refused.

With the `conventional-changelog` profile, `cliff.toml` is optional. Without a
`cliff.toml`, `.cliff.toml` or `.config/cliff.toml` in the project, and without
`GIT_CLIFF_CONFIG` set, release-kit passes git-cliff a built-in template that produces
this profile's layout. Entries link to the GitHub repository named by `[release]
repository` when it is set, otherwise by the `origin` remote; if neither names a GitHub
repository the draft stops and asks for one of them or for your own template.

To change the template, copy the starter in
[examples/changelog](../examples/changelog/cliff.toml) to the project root. From then on
release-kit passes that file to `git-cliff` and the template is yours; the built-in one
is not merged with it. Other profiles never use the built-in template. Whatever the generator emits,
`--draft` refuses it unless it satisfies the configured profile.

By default, git-cliff drafts the changes after the latest local tag. To select the
release's actual predecessor, pass `--from-tag` with `--draft`:

```text
relkit notes 1.2.0 --draft --from-tag v1.1.0
```

Use the predecessor reported by `release next` or the release plan. Release-kit verifies
that the exact local tag exists, has an unambiguous name and is reachable from `HEAD`,
then asks git-cliff to
treat the whole range as one entry. This overrides tag-selection, skip-tag and
ignore-tag settings for that invocation; commit filters and the template still belong
to the project. It does not establish which tags were published.

### One line per merge

By default every releasable commit in the range is one line of the draft. A project
whose changes reach the main branch through branches and `--no-ff` merges can make the
merge the unit instead, the way a pull request title stands for its commits:

```toml
[changelog]
profile = "conventional-changelog"
units = "first-parent"   # default: "commits"
```

With `first-parent`, the draft lists only the commits on the first-parent line of
`HEAD` within the range: a merge stands for its whole branch and its own subject is the
line, a commit made directly on the main branch is its own line, and the commits inside
a merged branch never appear, including merges of other branches into it. So the merge
subject is the release note: write it as `feat(api): accept widget sizes`, not as
`Merge branch 'widgets'`.

git-cliff has no such mode, so release-kit asks it for its context (the range after the
project's commit parsers and filters), keeps the first-parent commits and renders that
context with the same template. Range selection, `--from-tag`, your `cliff.toml` or the
built-in template all behave as with `commits`.

A merge unit can hide a change. The draft reports two cases on stderr, and in
`data.hidden_changes` of the [JSON result](cli-json.md#version-checks-and-notes):

- a releasable or breaking commit that reached the main line only through a merge whose
  own subject the parsers skip, such as `chore: tidy the build` or `Merge branch 'x'`.
  The entry has no line for it. Reword such merges before merging, or write what readers
  need into the entry;
- a breaking commit behind a merge that is in the entry but not marked breaking. Describe
  the break in the entry, for example in a `BREAKING CHANGES` section.

For example:

```text
relkit notes: review: 1 releasable commit(s) are not in this entry: they reached the main line only through a merge whose subject the changelog parsers skip. Give the merge a releasable subject, or say what readers need in the entry before committing it:
relkit notes:   4f2a9c1 chore: tidy the build
relkit notes:     7d03be8 feat(ui): dark mode
```

The report does not fail the draft. If no commit is left on the first-parent line, the
draft fails and names that cause, with the number of releasable commits and merges
involved and the same list by merge, instead of reporting that there is nothing to
release.

### Compose the entry into the changelog

```text
relkit notes 1.2.0 --draft --write
```

`--write` inserts the validated draft into the changelog (`--changelog`, by default
`CHANGELOG.md`): after the title and any `## [Unreleased]` section, before the first
existing version entry, or at the end when there is none. The entry takes the file's
newline style; the rest of the file is unchanged. The command prints where it wrote.
Then review the entry, add a `Highlights` paragraph when readers need context the
commit subjects do not give, and commit the file.

`--write` refuses with exit `2` and leaves the file untouched when the file does not
exist, when it already has an entry for that version (edit that entry instead), or when
the changelog with the new entry would not pass the configured profile for that
version. `--write` without `--draft` is refused.

A generated bullet is a commit subject, which is written for a reviewer rather than for
a reader of the release. Put what a reader needs in a `Highlights` section: it is
exempt from the per-bullet commit link, so hand-written context sits above the
generated list without breaking the layout.

Curate the entry for the people who use the released product. Leave out the adopter's
internal release machinery, tool names and versions and process-only changes unless
they materially change installation, updating, compatibility or use of the product;
this does not hide release-kit's own name when release-kit is the product.

### Drafting without remote metadata

git-cliff can fetch remote metadata when a template configures a remote. A draft never
does: release-kit runs git-cliff in its
[offline mode](https://git-cliff.org/docs/configuration/remote/#offline) with the
built-in template and with your own, so a draft is built from the local Git history and
a private or unpublished repository drafts as well as a public one.

The starter still renders compare and commit URLs from its configured owner and
repository and the local history. Pull-request titles, labels and other remote
metadata are unavailable to a template, and a template that depends on that enrichment
renders without it. See git-cliff's [offline limitations](https://git-cliff.org/docs/tips-and-tricks/#handling-remote-git-service-api-rate-limits).

Release-kit may still provision the pinned git-cliff executable if it is missing.
For a fully offline run, the verified executable must already be in release-kit's
cache.

## conventional-changelog layout

Use a level-two version/date heading, for example:

```markdown
## [1.2.0](https://example.invalid/compare/v1.1.0...v1.2.0) (2026-01-05)

### Bug Fixes

- Correct the example output ([abc1234](https://example.invalid/commit/abc1234567)).
```

The version is SemVer, including prereleases/build metadata; a leading `v` is
optional. The date must be real. The HTTP(S) compare URL ends in
`/compare/<previous>...<current>`, naming a different predecessor and the requested
version. A version with the same major, minor and patch numbers as the explicitly
declared `first_version` may omit comparison: its heading may be unlinked or point
to `/releases/tag/<current>`. This covers initial release candidates and the stable
final in either order: `first_version = "0.1.0"` permits `0.1.0-rc.1`, and
`first_version = "0.1.0-rc.1"` permits `0.1.0`. Another version core still requires a
comparison. A truncated changelog is not proof of a first release; Git and the
coordinator establish the actual publication boundary.

Allowed third-level sections are `Highlights`, `Features`, `Bug Fixes`,
`Performance Improvements`, `Reverts`, `BREAKING CHANGES` and `Breaking Changes`.
Empty or unknown sections fail. `[changelog.section_aliases]`, which mapped headings
in other languages to these sections, is withdrawn: a `relkit.toml` that sets it is
refused.

### Change content

Ordinary sections contain top-level `-`, `*` or `+` bullets. Each needs an inline
Markdown commit link on its opening source line: a 7–64 hexadecimal label matching
the beginning of the hash in an HTTP(S) `/commit/<hash>` URL. Scope and PR links are
optional; a PR link alone is insufficient. Related commits may share a bullet.
A continuation-line link or nested detail does not supply its parent's evidence.

Highlights and breaking-change sections permit prose, migration examples and
bullets without commit links. Comments, code blocks and inline code do not count.
This is a bounded layout, not a general Markdown parser: use inline links,
top-level sections/bullets and at most three spaces for wrapped prose. Arbitrary
HTML and reference-style links are not substitutes for the supported syntax.

Only the requested entry is validated. An empty `Unreleased` section or older
entries do not prevent incremental adoption. These checks establish structure and
visible traceability, **not completeness, factual accuracy, commit existence or
release membership**. Maintainer review and coordinator Git checks own those.

## Export safely

```bash
.github/relkit notes "$TAG" --output release-notes.md &&
  gh release create "$TAG" --notes-file release-notes.md
```

The second command publishes and requires separate publication authorization.
Validation/extraction alone does not authorize it. Commit the reviewed opt-in
configuration and curated entry, then replace any duplicate consumer notes parser.
Keep consumer tag/source checks and the publication audit. `audit` cannot implicitly
validate notes because it has no exact requested release version. Protected
consumers also need the [guard refresh](updates.md#already-updated-files-and-guard-drift)
for reviewed policy/artifact changes.

Exit `0` means successful export; `1` means absent/invalid entry, with file, line and
reason; `2` means configuration/I/O failure or a refused `--write`. Validation failure
creates/overwrites no file. `--output` writes a temporary file before replacement, refuses the source
changelog/policy, and does not create parent directories. Prefer it to shell
redirection, which truncates an existing destination before validation can fail.

Output is UTF-8. Strict profiles preserve entry content and internal line endings,
trim trailing blank line endings and append one final LF. Publication never
regenerates or reformats human edits.

## Republish the notes of a published release

A release coordinated by `relkit release` publishes the entry committed at its tag.
To correct or rewrite that entry afterwards, edit it in the changelog, commit it, then:

```bash
relkit release notes v1.2.0            # compare the committed entry with the published notes
relkit release notes v1.2.0 --publish  # replace the published notes and record it
```

The entry is validated as it was at publication, read from the changelog committed
at `HEAD`, and the published body is read back after the edit. The receipt records
which commit the published notes came from, so `relkit release verify` keeps passing
for the new text and still fails for a hand edit on the hosting side. Only the GitHub
adapters can edit notes; the directory publisher refuses. See
[republish the notes of a published release](release-coordinator.md#republish-the-notes-of-a-published-release)
for the preconditions and exit codes.
