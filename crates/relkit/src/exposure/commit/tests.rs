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
        hunks.get(b"notes.md".as_slice()).map(Vec::as_slice),
        Some(
            &[
                "first added\nsecond added".to_owned(),
                "third added".to_owned()
            ][..]
        )
    );
    // A change that only removes lines has an entry, with nothing to judge.
    assert_eq!(hunks.get(b"kept.md".as_slice()).map(Vec::len), Some(0));
    // A binary file has none, so its object is judged whole.
    assert!(!hunks.contains_key(b"image.png".as_slice()));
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
    assert_eq!(hunks[b"link".as_slice()], ["a file now"]);
}

#[test]
fn a_quoted_name_is_matched_back_to_its_path() {
    let diff = "diff --git \"a/dir with space/q \\\"x\\\".md\" \"b/dir with space/q \\\"x\\\".md\"\n\
        --- \"a/dir with space/q \\\"x\\\".md\"\t\n\
        +++ \"b/dir with space/q \\\"x\\\".md\"\t\n\
        @@ -0,0 +1 @@\n\
        +added\n";
    let hunks = parse_hunks(diff.as_bytes());
    assert_eq!(hunks["dir with space/q \"x\".md".as_bytes()], ["added"]);
}

#[test]
fn two_paths_of_one_replaced_name_keep_their_own_hunks() {
    // `x\xff.txt` is text and `x\xfe.txt` binary; both read `x\u{FFFD}.txt` when each
    // undecodable byte is replaced. Git quotes both names as octal escapes.
    let diff = b"diff --git \"a/x\\377.txt\" \"b/x\\377.txt\"\n\
        --- \"a/x\\377.txt\"\n\
        +++ \"b/x\\377.txt\"\n\
        @@ -0,0 +1 @@\n\
        +text\n\
        diff --git \"a/x\\376.txt\" \"b/x\\376.txt\"\n\
        new file mode 100644\n\
        Binary files /dev/null and \"b/x\\376.txt\" differ\n";
    let hunks = parse_hunks(diff);
    assert_eq!(hunks.len(), 1);
    assert_eq!(hunks[b"x\xff.txt".as_slice()], ["text"]);
    assert!(!hunks.contains_key(b"x\xfe.txt".as_slice()));
}

#[test]
fn a_binary_change_beside_a_text_change_of_the_same_replaced_name_is_judged_whole() {
    let (directory, cancel) = repository();
    let root = directory.path();
    // The text file adds a clean line; the binary one holds the value in UTF-16, which
    // only the judgement of its whole object reads.
    let utf16: Vec<u8> = "\u{FEFF}names Someservice\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let objects: Vec<String> = [b"a clean line\n".to_vec(), utf16]
        .into_iter()
        .map(|content| {
            let output = git::run(
                root,
                &["hash-object", "-w", "--stdin"],
                Some(content),
                &cancel,
            )
            .expect("git hash-object");
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        })
        .collect();
    // The names go in as Git's own quoted octal escapes, so no file system has to hold
    // a name that is not UTF-8.
    let index = format!(
        "100644 {} 0\t\"x\\377.txt\"\n100644 {} 0\t\"x\\376.txt\"\n",
        objects[0], objects[1]
    );
    let output = git::run(
        root,
        &["update-index", "--index-info"],
        Some(index.into_bytes()),
        &cancel,
    )
    .expect("git update-index");
    assert!(
        output.success(),
        "{}",
        output.message("update-index failed")
    );
    let names = vec!["Someservice".to_owned()];
    let checks = OwnerChecks {
        names: &names,
        owner_workflows: &[],
        private_patterns: Vec::new(),
    };

    let verdict = judge(root, &checks, None, &cancel).expect("the verdict");

    assert_eq!(verdict.changed_paths, 2);
    let found: Vec<String> = verdict.findings.iter().map(ToString::to_string).collect();
    assert_eq!(found, ["x\u{FFFD}.txt: private-value"]);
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

#[test]
fn a_rename_touches_a_guarded_input_by_either_name() {
    use crate::guard::record::{self, Input, Section};
    use crate::pin::Layout;

    let old = "a".repeat(40);
    let new = "b".repeat(40);
    let zero = "0".repeat(40);
    // Into a guarded path, out of one, a deletion, and two changes that guard nothing.
    let listing = format!(
        ":100644 100644 {old} {old} R100\0drafts/relkit.toml\0relkit.toml\0\
         :100644 100644 {old} {old} R100\0.github/relkit.ps1\0attic/relkit.ps1\0\
         :100755 000000 {old} {zero} D\0.github/relkit\0\
         :100644 100644 {old} {new} M\0README.md\0\
         :100644 100644 {old} {old} R100\0docs/a.md\0docs/b.md\0"
    );
    let changes = parse_raw(listing.as_bytes()).expect("a valid listing");
    let paths = touched(&changes);
    assert_eq!(
        paths,
        [
            "drafts/relkit.toml",
            "relkit.toml",
            ".github/relkit.ps1",
            "attic/relkit.ps1",
            ".github/relkit",
            "README.md",
            "docs/a.md",
            "docs/b.md",
        ]
    );

    let directory = tempfile::tempdir().expect("directory");
    std::fs::write(
        directory.path().join("relkit.toml"),
        "[exposure]\nbetterleaks_config = \"ci/leaks.toml\"\n",
    )
    .expect("relkit.toml");
    let config = crate::config::load(directory.path()).expect("config");
    let guarded = |layout| {
        record::touched(record::inputs(&config, layout), &paths)
            .into_iter()
            .map(|input| input.path)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        guarded(Layout::Pin),
        ["relkit.toml", ".github/relkit", ".github/relkit.ps1"]
    );
    // A tree on the zipapp layout has no wrappers among its inputs.
    assert_eq!(guarded(Layout::Zipapp), ["relkit.toml"]);
    // A setting's spelling of a path is matched as Git names it, and only a whole name
    // matches: neither a directory nor a part of a path.
    let named = |path: &str| Input {
        path: path.to_owned(),
        section: Section::Accepted,
        optional: false,
    };
    let inputs = vec![named("./ci//leaks.toml"), named("relkit"), named("drafts")];
    let paths = ["ci/leaks.toml".to_owned(), "drafts/relkit.toml".to_owned()];
    let found: Vec<String> = record::touched(inputs, &paths)
        .into_iter()
        .map(|input| input.path)
        .collect();
    assert_eq!(found, ["./ci//leaks.toml"]);
}
