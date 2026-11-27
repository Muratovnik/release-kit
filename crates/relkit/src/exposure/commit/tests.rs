//! Unit tests of the commit audit's readers of Git output: the raw listing, the added
//! lines of a diff, quoted names and the message Git records. The conformance cases
//! `commit-*` hold the verdicts.

use super::*;

#[test]
fn a_raw_listing_names_each_change_by_its_destination() {
    let old = "a".repeat(40);
    let new = "b".repeat(40);
    let zero = "0".repeat(40);
    let listing = format!(
        ":000000 100644 {zero} {new} A\0added.md\0\
         :100644 100644 {old} {old} R100\0before.md\0after.md\0\
         :100644 100644 {old} {new} M\0dir with space/файл.md\0\
         :000000 160000 {zero} {new} A\0vendor/library\0"
    );
    let changes = parse_raw(listing.as_bytes()).expect("a valid listing");
    let summary: Vec<(&str, u8, &str)> = changes
        .iter()
        .map(|change| {
            (
                change.path.as_str(),
                change.status,
                change.new_mode.as_str(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("added.md", b'A', "100644"),
            ("after.md", b'R', "100644"),
            ("dir with space/файл.md", b'M', "100644"),
            ("vendor/library", b'A', GITLINK),
        ]
    );
    assert_eq!(changes[1].old_object, changes[1].new_object);
    assert!(parse_raw(b"").expect("nothing staged").is_empty());
}

#[test]
fn a_malformed_raw_record_is_an_error_not_a_pass() {
    for listing in [
        &b":100644 100644 M\0x\0"[..],
        b":000000 100644 a b R100\0only.md",
    ] {
        let error = parse_raw(listing).expect_err("refused");
        assert!(
            error
                .to_string()
                .starts_with("git diff --raw returned an unexpected record"),
            "{error}"
        );
    }
}

#[test]
fn added_lines_are_kept_by_hunk_and_by_file() {
    let diff = b"diff --git a/notes.md b/notes.md\n\
        index 1111111..2222222 100644\n\
        --- a/notes.md\n\
        +++ b/notes.md\n\
        @@ -1,0 +2,2 @@\n\
        +first added\r\n\
        +second added\n\
        @@ -5 +7 @@\n\
        -removed\n\
        +third added\n\
        diff --git a/kept.md b/kept.md\n\
        --- a/kept.md\n\
        +++ b/kept.md\n\
        @@ -2 +1,0 @@\n\
        -only removed\n\
        diff --git a/image.png b/image.png\n\
        new file mode 100644\n\
        Binary files /dev/null and b/image.png differ\n";
    let hunks = parse_hunks(diff);
    assert_eq!(
        hunks.get("notes.md").map(Vec::as_slice),
        Some(
            &[
                "first added\nsecond added".to_owned(),
                "third added".to_owned()
            ][..]
        )
    );
    // A change that only removes lines has an entry, with nothing to judge.
    assert_eq!(hunks.get("kept.md").map(Vec::len), Some(0));
    // A binary file has none, so its object is judged whole.
    assert!(!hunks.contains_key("image.png"));
    assert_eq!(hunks.len(), 2);
}

#[test]
fn the_deleted_side_of_a_type_change_adds_nothing() {
    let diff = b"diff --git a/link b/link\n\
        deleted file mode 120000\n\
        --- a/link\n\
        +++ /dev/null\n\
        @@ -1 +0,0 @@\n\
        -target\n\
        diff --git a/link b/link\n\
        new file mode 100644\n\
        --- /dev/null\n\
        +++ b/link\n\
        @@ -0,0 +1 @@\n\
        +a file now\n";
    let hunks = parse_hunks(diff);
    assert_eq!(hunks.len(), 1);
    assert_eq!(hunks["link"], ["a file now"]);
}

#[test]
fn a_quoted_name_is_matched_back_to_its_path() {
    let diff = "diff --git \"a/dir with space/q \\\"x\\\".md\" \"b/dir with space/q \\\"x\\\".md\"\n\
        --- \"a/dir with space/q \\\"x\\\".md\"\t\n\
        +++ \"b/dir with space/q \\\"x\\\".md\"\t\n\
        @@ -0,0 +1 @@\n\
        +added\n";
    let hunks = parse_hunks(diff.as_bytes());
    assert_eq!(hunks["dir with space/q \"x\".md"], ["added"]);
}

#[test]
fn quoted_bytes_are_unescaped_as_git_escapes_them() {
    assert_eq!(unquote(b"plain name"), b"plain name");
    assert_eq!(unquote(b"\""), b"\"");
    assert_eq!(unquote(br#""tab\there\\ \"q\"""#), b"tab\there\\ \"q\"");
    assert_eq!(
        unquote(br#""\a\b\f\n\r\v""#),
        [7, 8, 12, 10, 13, 11].as_slice()
    );
    // Octal escapes are bytes, so a name Git escaped as UTF-8 decodes to its letters.
    assert_eq!(unquote(br#""\321\204.md""#), "ф.md".as_bytes());
    // An unknown escape keeps the letter; a trailing backslash is kept as it is.
    assert_eq!(unquote(br#""\q\""#), b"q\\");
}

fn repository() -> (tempfile::TempDir, Cancel) {
    let directory = tempfile::tempdir().expect("scratch");
    let cancel = Cancel::new();
    let output = git::run(directory.path(), &["init", "-q"], None, &cancel).expect("git init");
    assert!(output.success(), "{}", output.message("git init failed"));
    (directory, cancel)
}

#[test]
fn the_message_drops_comments_and_the_verbose_diff() {
    let (directory, cancel) = repository();
    let message = directory.path().join("message.txt");
    std::fs::write(
        &message,
        "docs: a subject\r\n\r\n# a comment naming Someservice\r\n\
         # ------------------------ >8 ------------------------\r\n\
         -removed line naming Someservice\r\n",
    )
    .expect("message");
    let text = message_text(directory.path(), &message, &cancel).expect("message text");
    assert!(text.starts_with("docs: a subject"), "{text:?}");
    assert!(!text.contains("Someservice"), "{text:?}");

    let missing = directory.path().join("missing.txt");
    let error = message_text(directory.path(), &missing, &cancel).expect_err("unreadable");
    assert!(
        error
            .to_string()
            .starts_with("could not read the commit message "),
        "{error}"
    );
}

#[test]
fn the_cleanup_is_the_one_git_will_apply() {
    // `git help commit`, `--cleanup`: `default` is `strip` after an editor and
    // `whitespace` without one; `scissors` cuts only after an editor.
    for (configured, editor, cleanup) in [
        (None, true, Cleanup::Strip),
        (None, false, Cleanup::Whitespace),
        (Some("default"), true, Cleanup::Strip),
        (Some("default"), false, Cleanup::Whitespace),
        (Some("strip"), false, Cleanup::Strip),
        (Some("whitespace"), true, Cleanup::Whitespace),
        (Some("verbatim"), true, Cleanup::Verbatim),
        (Some("scissors"), true, Cleanup::Scissors),
        (Some("scissors"), false, Cleanup::Whitespace),
    ] {
        assert_eq!(
            Cleanup::chosen(configured, editor),
            cleanup,
            "{configured:?}, editor {editor}"
        );
    }
}

#[test]
fn each_cleanup_keeps_what_git_records() {
    let (directory, cancel) = repository();
    let dashes = "-".repeat(24);
    let raw = format!("subject\n\n# comment\n# {dashes} >8 {dashes}\nbelow\n");
    for (cleanup, kept, dropped) in [
        (
            Cleanup::Strip,
            &["subject"][..],
            &["# comment", "below"][..],
        ),
        (
            Cleanup::Scissors,
            &["subject", "# comment"][..],
            &["below"][..],
        ),
        (
            Cleanup::Whitespace,
            &["subject", "# comment", "below"][..],
            &[][..],
        ),
        (
            Cleanup::Verbatim,
            &["subject", "# comment", "below"][..],
            &[][..],
        ),
    ] {
        let text = recorded_message(directory.path(), raw.clone(), cleanup, &cancel)
            .expect("recorded message");
        let lines: Vec<&str> = text.lines().collect();
        for line in kept {
            assert!(lines.contains(line), "{cleanup:?} keeps {line:?}: {text:?}");
        }
        for line in dropped {
            assert!(
                !lines.contains(line),
                "{cleanup:?} drops {line:?}: {text:?}"
            );
        }
    }
    let verbatim = recorded_message(directory.path(), raw.clone(), Cleanup::Verbatim, &cancel);
    assert_eq!(verbatim.expect("verbatim"), raw);
}

#[test]
fn a_configuration_git_cannot_read_stops_the_message_check() {
    let (directory, cancel) = repository();
    std::fs::write(directory.path().join(".git").join("config"), "[broken\n").expect("config");
    let error = configured_cleanup(directory.path(), &cancel).expect_err("refused");
    assert!(matches!(error, Fault::Failed(_)), "{error}");
}

#[test]
fn the_scissors_line_is_recognised_only_whole() {
    let dashes = "-".repeat(24);
    assert!(SCISSORS.is_match(&format!("subject\n# {dashes} >8 {dashes}\ndiff\n")));
    assert!(SCISSORS.is_match(&format!("; {dashes} >8 {dashes}  \r\n")));
    assert!(!SCISSORS.is_match(&format!("# {dashes} >8 {dashes} trailing\n")));
    assert!(!SCISSORS.is_match(&format!("# {} >8 {dashes}\n", "-".repeat(23))));
}
