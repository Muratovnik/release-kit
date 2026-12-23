//! What the conformance cases cannot reach: a hard link to the changelog, a replacement
//! that fails, and how paths are spelled.

use super::*;

fn directory() -> tempfile::TempDir {
    tempfile::tempdir().expect("a temporary directory")
}

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).expect("a fixture file");
}

#[test]
fn an_output_naming_the_changelog_or_the_policy_is_refused_by_any_name() {
    let root = directory();
    let root = crate::owner::resolve(root.path());
    let changelog = root.join("CHANGELOG.md");
    let policy = root.join(CONFIG_NAME);
    write(&changelog, "## [1.2.0]\nNotes.\n");
    std::fs::create_dir(root.join("docs")).expect("a directory");
    let alias = root.join("docs").join("alias.md");
    std::fs::hard_link(&changelog, &alias).expect("a hard link");
    write(&root.join("other.md"), "## [1.2.0]\nNotes.\n");

    let sources = [changelog.as_path(), policy.as_path()];
    // The policy is refused even while it does not exist, as the reference does.
    for refused in [
        changelog.clone(),
        alias,
        root.join("docs").join("..").join("CHANGELOG.md"),
        policy.clone(),
    ] {
        assert!(replaces(&refused, sources), "{}", refused.display());
    }
    for allowed in [root.join("other.md"), root.join("notes.md")] {
        assert!(!replaces(&allowed, sources), "{}", allowed.display());
    }
    // A file system that names files without case (Windows, and macOS by default)
    // reaches the changelog by this spelling too, and so it is refused there.
    let other_case = root.join("changelog.MD");
    assert_eq!(replaces(&other_case, sources), other_case.exists());
}

#[test]
fn a_failed_replacement_keeps_what_was_there_and_leaves_no_temporary_file() {
    let root = directory();
    let target = root.path().join("notes.md");
    std::fs::create_dir(&target).expect("a directory where the file would go");
    write(&target.join("kept.txt"), "kept");

    assert!(replace_text(&target, "entry\n").is_err());
    assert_eq!(
        std::fs::read_to_string(target.join("kept.txt")).expect("kept"),
        "kept"
    );
    let names: Vec<_> = std::fs::read_dir(root.path())
        .expect("the directory")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(names, ["notes.md"]);

    // A replacement that succeeds writes the bytes as they are.
    let written = root.path().join("written.md");
    write(&written, "previous release\r\n");
    replace_text(&written, "## [1.2.0]\r\n\r\ncaf\u{e9}\n").expect("replaced");
    assert_eq!(
        std::fs::read(&written).expect("written"),
        "## [1.2.0]\r\n\r\ncaf\u{e9}\n".as_bytes()
    );
}

#[test]
fn a_path_is_joined_to_the_root_as_the_reference_spells_it() {
    let root = Path::new("repository");
    assert_eq!(
        join(root, Path::new("./docs//HISTORY.md")),
        root.join("docs").join("HISTORY.md")
    );
    assert_eq!(join(root, Path::new("")), root);
    assert_eq!(
        join(root, Path::new("../x.md")),
        root.join("..").join("x.md")
    );
    let elsewhere = std::env::current_dir().expect("a working directory");
    assert_eq!(join(root, &elsewhere.join("x.md")), elsewhere.join("x.md"));
}

#[test]
fn the_payload_and_its_errors_are_the_reference_s() {
    let root = directory();
    let request = |output: Option<&'static str>| Request {
        root: root.path(),
        version: "v1.2.0",
        changelog: Path::new("CHANGELOG.md"),
        output: output.map(Path::new),
        json: true,
        draft: false,
        write: false,
        from_tag: "",
    };
    let resolved = crate::owner::resolve(root.path());
    let source = resolved.join("CHANGELOG.md").display().to_string();

    // No relkit.toml reads as the defaults; no changelog is an io_error naming it.
    let mut report = Report::default();
    assert_eq!(run(&request(None), &mut report), 2);
    assert_eq!(report.errors[0]["code"], "io_error");
    assert_eq!(report.errors[0]["path"], source.as_str());
    let keys: Vec<_> = report.data.keys().collect();
    assert_eq!(keys, ["hidden_changes", "written"]);

    // Without a profile a duplicate entry is refused at its second heading.
    write(
        &root.path().join("CHANGELOG.md"),
        "## [1.2.0]\nOne.\n## [1.2.0]\nTwo.\n",
    );
    let mut report = Report::default();
    assert_eq!(run(&request(Some("notes.md")), &mut report), 1);
    let error: Vec<_> = report.errors[0]
        .as_object()
        .expect("an error")
        .iter()
        .map(|(name, value)| (name.as_str(), value.clone()))
        .collect();
    assert_eq!(
        error,
        [
            ("code", "invalid_notes".into()),
            ("message", "duplicate entry for 1.2.0".into()),
            ("path", source.as_str().into()),
            ("line", 3.into()),
        ]
    );
    assert!(!root.path().join("notes.md").exists());

    write(
        &root.path().join("CHANGELOG.md"),
        "## [1.2.0]\r\nOne.\r\n\r\n",
    );
    let mut report = Report::default();
    assert_eq!(run(&request(Some("notes.md")), &mut report), 0);
    let keys: Vec<_> = report.data.keys().collect();
    assert_eq!(
        keys,
        ["hidden_changes", "written", "version", "notes", "output"]
    );
    assert_eq!(report.data["version"], "v1.2.0");
    assert_eq!(report.data["notes"], "## [1.2.0]\r\nOne.\n");
    let output = resolved.join("notes.md");
    assert_eq!(report.data["output"], output.display().to_string().as_str());
    assert_eq!(
        std::fs::read(&output).expect("the export"),
        b"## [1.2.0]\r\nOne.\n"
    );
}

#[test]
fn a_draft_whose_process_may_be_left_has_its_own_error_code() {
    for (fault, code) in [
        (
            Fault::CleanupUnconfirmed("a process is left".into()),
            "generation_cleanup_unconfirmed",
        ),
        (Fault::failed("it timed out"), "generation_error"),
    ] {
        let message = fault.to_string();
        let failure = Failure::draft(fault, true);
        assert_eq!((failure.exit, failure.code), (2, code));
        assert_eq!(failure.message, message);
    }
}
