//! The entry `entry_for` reads and the rules each profile holds it to. Every expected
//! value is what the reference's `changelog.entry_for` returned for the same text, with
//! `strict` or `conventional-changelog` as the profile.

use super::*;

use ChangelogProfile::{ConventionalChangelog, Strict};

type Outcome = Result<Option<String>, (usize, String)>;

fn read(text: &str, version: &str, profile: ChangelogProfile, first: Option<&str>) -> Outcome {
    entry_for(text, version, profile, first)
        .map(|entry| entry.map(str::to_owned))
        .map_err(|invalid| (invalid.line, invalid.message))
}

fn strict(text: &str, version: &str) -> Outcome {
    read(text, version, Strict, None)
}

fn conventional(text: &str, version: &str) -> Outcome {
    read(text, version, ConventionalChangelog, None)
}

fn found(entry: &str) -> Outcome {
    Ok(Some(entry.to_owned()))
}

fn refused(line: usize, message: &str) -> Outcome {
    Err((line, message.to_owned()))
}

#[test]
fn the_entry_runs_to_the_next_heading_and_keeps_its_own_line_endings() {
    let text = "# Changelog\r\n\r\n## [1.2.0] - 2026-01-05\r\n\r\nHand-written.  \r\nMore.\r\n\r\n## [1.1.0]\r\n\r\nOlder.\r\n";
    assert_eq!(
        strict(text, "v1.2.0"),
        found("## [1.2.0] - 2026-01-05\r\n\r\nHand-written.  \r\nMore.")
    );
    // The last entry runs to the end; a heading needs no brackets.
    assert_eq!(strict(text, "1.1.0"), found("## [1.1.0]\r\n\r\nOlder."));
    assert_eq!(
        strict("## 2.0.0 (2026-02-01)\nNotes.\n\n\n", "2.0.0"),
        found("## 2.0.0 (2026-02-01)\nNotes.")
    );
    // `Unreleased` and a version with no entry are not found; a third-level heading is
    // not an entry and does not end one.
    assert_eq!(strict("## [Unreleased]\n\nNext.\n", "1.0.0"), Ok(None));
    assert_eq!(
        strict("## [1.0.0]\n### Notes\nText.\n", "1.0.0"),
        found("## [1.0.0]\n### Notes\nText.")
    );
}

#[test]
fn a_tag_and_a_heading_differ_only_by_a_leading_v_before_a_digit() {
    let text = "## [v1.2.0]\nTagged.\n\n## [version]\nWord.\n";
    assert_eq!(strict(text, "1.2.0"), found("## [v1.2.0]\nTagged."));
    assert_eq!(strict(text, "V1.2.0"), found("## [v1.2.0]\nTagged."));
    assert_eq!(strict(text, "version"), found("## [version]\nWord."));
    assert_eq!(normalize("v1"), "1");
    assert_eq!(normalize("vx"), "vx");
    assert_eq!(normalize("v"), "v");
}

#[test]
fn strict_refuses_a_second_entry_at_its_heading_and_an_entry_with_nothing_in_it() {
    assert_eq!(
        strict("## [1.2.0]\nOne.\n## [v1.2.0]\nTwo.\n", "1.2.0"),
        refused(3, "duplicate entry for 1.2.0")
    );
    for empty in [
        "## [1.2.0]\n\n## [1.1.0]\nOlder.\n",
        "## [1.2.0]\n### Features\n- \n---\n[1.2.0]: https://example.invalid\n## [1.1.0]\nx\n",
        "## [1.2.0]\n   #\n***\n___\n",
        // Code alone says nothing either: it is blanked before the check.
        "## [1.2.0]\n```\ncode\n```\n",
    ] {
        assert_eq!(
            strict(empty, "1.2.0"),
            refused(1, "empty entry for 1.2.0"),
            "{empty:?}"
        );
    }
    // Seven hashes, a two-character or spaced rule and a bullet with text are content.
    for content in ["#######", "--", "_ _ _", "- x", "#x", "[]: x"] {
        let text = format!("## [1.2.0]\n{content}\n");
        assert!(matches!(strict(&text, "1.2.0"), Ok(Some(_))), "{content:?}");
    }
}

#[test]
fn headings_inside_comments_and_code_neither_start_nor_end_an_entry() {
    let text = "## [1.2.0]\nReal.\n```md\n## [1.2.0]\n```\n<!--\n## [1.1.0]\n-->\n    ## [1.1.0]\n`## [1.1.0]`\n## [1.1.0]\nOlder.\n";
    assert_eq!(
        strict(text, "1.2.0"),
        found(
            "## [1.2.0]\nReal.\n```md\n## [1.2.0]\n```\n<!--\n## [1.1.0]\n-->\n    ## [1.1.0]\n`## [1.1.0]`"
        )
    );
    // A fence closes only with as many of its own markers, at most three spaces in.
    let fenced = "## [1.2.0]\nText.\n````\n```\n    ````\n## [0.9.0]\n  ````  \n## [1.1.0]\nx\n";
    assert_eq!(
        strict(fenced, "1.2.0"),
        found("## [1.2.0]\nText.\n````\n```\n    ````\n## [0.9.0]\n  ````  ")
    );
    // An unclosed fence or comment runs to the end of the changelog.
    assert_eq!(
        strict("## [1.2.0]\nx\n~~~\n## [1.1.0]\n", "1.2.0"),
        found("## [1.2.0]\nx\n~~~\n## [1.1.0]")
    );
    assert_eq!(strict("<!-- ## [1.2.0]\n", "1.2.0"), Ok(None));
}

#[test]
fn a_comment_marker_inside_code_does_not_hide_the_next_release() {
    let text = "## [1.2.0]\nExample: `<!--`\n```html\n<!--\n```\n## [1.1.0]\nOlder.\n";
    assert_eq!(
        strict(text, "1.2.0"),
        found("## [1.2.0]\nExample: `<!--`\n```html\n<!--\n```")
    );
    assert_eq!(strict(text, "1.1.0"), found("## [1.1.0]\nOlder."));
}

#[test]
fn a_code_span_closes_by_its_own_run_and_never_across_a_block() {
    // An unmatched run is text, so the heading after a blank line is an entry.
    let text = "## [1.2.0]\nA ``tick` here\n\n## [1.1.0]\nx\n";
    assert_eq!(strict(text, "1.1.0"), found("## [1.1.0]\nx"));
    // A span may wrap within a paragraph and blank what it holds.
    assert_eq!(
        strict("## [1.2.0]\n`a\nb`\n## [1.1.0]\nx\n", "1.2.0"),
        refused(1, "empty entry for 1.2.0")
    );
    assert_eq!(
        strict(
            "## [1.2.0]\nA `span\ncontinues` here\n## [1.1.0]\nx\n",
            "1.2.0"
        ),
        found("## [1.2.0]\nA `span\ncontinues` here")
    );
    // A heading line ends a span before it closes, so the backtick before it is text.
    for blocked in [
        "## [1.2.0]\nA `span\n## [1.1.0]\nx`\n",
        "## [1.2.0]\nA `span\n## [1.1.0]` end\n",
    ] {
        assert_eq!(strict(blocked, "1.2.0"), found("## [1.2.0]\nA `span"));
    }
}

#[test]
fn a_line_boundary_inside_a_comment_shifts_the_lines_as_in_the_reference() {
    // The blanked view loses the U+2028 inside the comment, so the changelog's own lines
    // run one ahead of the view's; the reference slices the changelog by the view's
    // numbers all the same.
    let text = "## [1.2.0]\n<!-- a\u{2028}b -->\nText.\n## [1.1.0]\nOlder.\n";
    assert_eq!(
        strict(text, "1.2.0"),
        found("## [1.2.0]\n<!-- a\u{2028}b -->")
    );
    assert_eq!(strict(text, "1.1.0"), found("Text.\n## [1.1.0]"));
}

const CHANGE: &str = "- a change ([abc1234](https://example.invalid/commit/abc1234567))";

fn release(heading: &str, body: &str) -> String {
    format!("# Changelog\n\n{heading}\n\n{body}\n")
}

#[test]
fn a_conventional_entry_keeps_highlights_details_and_breaking_explanations() {
    let body = format!(
        "### Highlights\n\nIntro.\n\n- no link needed\n\n### Features\n\n* **core:** x ([abc1234](https://example.invalid/commit/abc1234567))\n  continued\n  - nested detail\n  more detail\n\n### BREAKING CHANGES\n\nMove.\n\n### Bug Fixes\n\n{CHANGE}\n"
    );
    let heading = "## [1.2.0](https://example.invalid/compare/v1.1.0...v1.2.0) (2026-01-05)";
    let text = release(heading, &body);
    assert_eq!(
        conventional(&text, "v1.2.0"),
        found(&format!("{heading}\n\n{}", body.trim_end()))
    );
}

#[test]
fn a_conventional_heading_needs_its_form_a_real_date_and_a_compare_link() {
    let shape = "expected ## [SemVer](compare URL) (YYYY-MM-DD)";
    let date = "release date must be a valid YYYY-MM-DD date";
    let compare = "compare link must join a different previous version to this version";
    let required = "a compare link is required unless this is the declared first_version";
    let link = "(https://example.invalid/compare/v1.1.0...v1.2.0)";
    for (heading, outcome) in [
        (format!("## [1.2.0]{link} (2026-01-05)  \t"), None),
        (format!("## [1.2.0]{link} (2024-02-29)"), None),
        (format!("## [1.2.0]{link}"), Some(shape)),
        (format!("## [1.2.0]{link}(2026-01-05)"), Some(shape)),
        (format!("##  [1.2.0]{link} (2026-01-05)"), Some(shape)),
        (format!("## [1.2.0]{link} (2026-1-05)"), Some(shape)),
        (format!("## [1.2.0]{link} (2026-01-05) x"), Some(shape)),
        (format!("## [1.2.0]{link} (2026-02-29)"), Some(date)),
        (format!("## [1.2.0]{link} (0000-01-01)"), Some(date)),
        (format!("## [1.2.0]{link} (2026-13-01)"), Some(date)),
        ("## [1.2.0] (2026-01-05)".to_owned(), Some(required)),
        (
            "## [1.2.0](https://example.invalid/compare/v1.2.0...v1.2.0) (2026-01-05)".into(),
            Some(compare),
        ),
        (
            "## [1.2.0](https://example.invalid/compare/v1.1.0...v1.3.0) (2026-01-05)".into(),
            Some(compare),
        ),
        (
            "## [1.2.0](https://example.invalid/compare/abc1234...v1.2.0) (2026-01-05)".into(),
            Some(compare),
        ),
        (
            "## [1.2.0](https://example.invalid/compare/v1.1.0...v1.2.0?x=1) (2026-01-05)".into(),
            Some(required),
        ),
        (
            "## [1.2.0](https://example.invalid/compare/v1.1.0%2E%2E%2Ev1.2.0) (2026-01-05)".into(),
            None,
        ),
        (
            "## [1.2.0](https://example.invalid/compare/v1.1.0....v1.2.0) (2026-01-05)".into(),
            Some(compare),
        ),
    ] {
        let text = release(&heading, &format!("### Features\n\n{CHANGE}"));
        let expected = match outcome {
            None => Ok(true),
            Some(message) => Err((3, message.to_owned())),
        };
        let actual = conventional(&text, "1.2.0").map(|entry| entry.is_some());
        assert_eq!(actual, expected, "{heading}");
    }
}

#[test]
fn only_the_declared_first_version_may_link_its_release_instead_of_a_comparison() {
    let body = format!("### Features\n\n{CHANGE}");
    let tag = "## [1.2.0](https://example.invalid/releases/tag/v1.2.0) (2026-01-05)";
    let other = "## [1.2.0](https://example.invalid/releases/tag/v1.1.0) (2026-01-05)";
    let bare = "## [1.2.0] (2026-01-05)";
    let first = "first release link must name this version's releases/tag URL";
    let required = "a compare link is required unless this is the declared first_version";
    for (heading, first_version, outcome) in [
        (tag, Some("v1.2.0"), None),
        (bare, Some("1.2.0"), None),
        (tag, Some("1.2.0+build.5"), None),
        (other, Some("1.2.0"), Some(first)),
        (tag, Some("1.1.0"), Some(required)),
        (tag, None, Some(required)),
    ] {
        let text = release(heading, &body);
        let expected = match outcome {
            None => Ok(true),
            Some(message) => Err((3, message.to_owned())),
        };
        let actual =
            read(&text, "1.2.0", ConventionalChangelog, first_version).map(|entry| entry.is_some());
        assert_eq!(actual, expected, "{heading} with {first_version:?}");
    }
}

#[test]
fn every_change_names_its_own_commit_on_its_top_level_line() {
    let heading = "## [1.2.0](https://example.invalid/compare/v1.1.0...v1.2.0) (2026-01-05)";
    let missing = "ordinary change needs a commit link with a matching hash label on its \
                   top-level bullet line";
    for (change, valid) in [
        (CHANGE, true),
        (
            "- x ([ABC1234](https://example.invalid/commit/abc1234567))",
            true,
        ),
        (
            "- x ([abc1234](http://example.invalid/commit/ABC1234))",
            true,
        ),
        (
            "- x ([abc1234](https://example.invalid/commit/abc1234%0A))",
            true,
        ),
        (
            "- x ([abc1234](https://example.invalid/commit/abd1234567))",
            false,
        ),
        (
            "- x ([abc123](https://example.invalid/commit/abc1234567))",
            false,
        ),
        (
            "- x ![abc1234](https://example.invalid/commit/abc1234567)",
            false,
        ),
        (
            "- x \\[abc1234](https://example.invalid/commit/abc1234567)",
            false,
        ),
        (
            "- x ([abc1234](https://example.invalid/commit/abc1234567?x))",
            false,
        ),
        (
            "- x ([abc1234](https://example.invalid/commit/abc1234567#x))",
            false,
        ),
        (
            "- x ([abc1234](https://example.invalid/commit/abc1234567?))",
            true,
        ),
        ("- x ([abc1234](https:///commit/abc1234567))", false),
        (
            "- x ([abc1234](ftp://example.invalid/commit/abc1234567))",
            false,
        ),
        (
            "- x ([abc1234](https://example.invalid/tree/abc1234567))",
            false,
        ),
        (
            "- x `[abc1234](https://example.invalid/commit/abc1234567)`",
            false,
        ),
        (
            "- x <!-- [abc1234](https://example.invalid/commit/abc1234567) -->",
            false,
        ),
        (
            "- [def5678](x) and [abc1234](https://example.invalid/commit/abc1234567)",
            true,
        ),
        ("- x ([abc1234](https://[::1]/commit/abc1234567))", true),
        (
            "- x ([abc1234](https://[1.2.3.4]/commit/abc1234567))",
            false,
        ),
        ("- x ([abc1234](https://h[x]/commit/abc1234567))", false),
        ("- x ([abc1234](https://[v1.x]/commit/abc1234567))", true),
    ] {
        let text = release(heading, &format!("### Features\n\n{change}"));
        let expected = if valid {
            Ok(true)
        } else {
            Err((7, missing.to_owned()))
        };
        let actual = conventional(&text, "1.2.0").map(|entry| entry.is_some());
        assert_eq!(actual, expected, "{change}");
    }
    // A link on a continuation line is not the change's own.
    let continued =
        "### Features\n\n- a change\n  ([abc1234](https://example.invalid/commit/abc1234567))";
    assert_eq!(
        conventional(&release(heading, continued), "1.2.0"),
        refused(7, missing)
    );
}

#[test]
fn conventional_sections_are_the_closed_set_and_hold_change_bullets() {
    let heading = "## [1.2.0](https://example.invalid/compare/v1.1.0...v1.2.0) (2026-01-05)";
    let bullets = "ordinary sections require top-level change bullets";
    for (body, outcome) in [
        (format!("### Reverts\n\n{CHANGE}"), None),
        (format!("### Performance Improvements\n{CHANGE}"), None),
        (
            format!("### Breaking Changes\n\nProse.\n\n### Features\n{CHANGE}"),
            None,
        ),
        (
            "### Docs\n\n- x".to_owned(),
            Some((5, "unsupported conventional-changelog section: Docs")),
        ),
        (
            "### Highlights\n\nIntro.\n\n### Features   ".to_owned(),
            Some((9, "empty section: Features")),
        ),
        (
            format!("### Highlights\n\n---\n\n### Features\n\n{CHANGE}"),
            Some((5, "empty section: Highlights")),
        ),
        (
            "Before any section.".to_owned(),
            Some((5, "release content must be under a supported ### section")),
        ),
        ("### Features\n\nProse.".to_owned(), Some((7, bullets))),
        (
            format!("### Features\n\n{CHANGE}\n#### Detail"),
            Some((8, bullets)),
        ),
        (
            "### Features\n\n  - only a nested detail".to_owned(),
            Some((5, bullets)),
        ),
    ] {
        let text = release(heading, &body);
        let expected = match outcome {
            None => Ok(true),
            Some((line, message)) => Err((line, message.to_owned())),
        };
        let actual = conventional(&text, "1.2.0").map(|entry| entry.is_some());
        assert_eq!(actual, expected, "{body:?}");
    }
    // An entry with no section at all, only a link reference, is empty first.
    let referenced = release(heading, "[1.2.0]: https://example.invalid");
    assert_eq!(
        conventional(&referenced, "1.2.0"),
        refused(3, "empty entry for 1.2.0")
    );
}

#[test]
fn a_url_path_needs_a_web_scheme_a_host_and_no_query_or_fragment() {
    for (url, path) in [
        ("https://example.invalid/a%20b/%E2%82%AC", "/a b/\u{20ac}"),
        ("HTTPS://example.invalid/x", "/x"),
        ("  https://exa\tmple.invalid/x\n", "/x"),
        ("https://example.invalid/x?", "/x"),
        ("https://example.invalid/x#", "/x"),
        ("https://user@example.invalid:8080/x", "/x"),
        ("https://example.invalid/%C3%28/%zz/%4", "/\u{fffd}(/%zz/%4"),
        ("https://example.invalid/\u{e9}%C3%A9", "/\u{e9}\u{e9}"),
        ("https://example.invalid/x?q", ""),
        ("https://example.invalid/x#f", ""),
        ("https://:8080/x", ""),
        ("https://[::1/x", ""),
        ("https://[::1]x/x", ""),
        ("https://[::1%]/x", ""),
        ("https://[fe80::1%eth0]/x", "/x"),
        ("https://exa\u{2100}mple/x", ""),
        ("mailto:someone@example.invalid", ""),
        ("", ""),
    ] {
        assert_eq!(url_path(url), path, "{url:?}");
    }
}
