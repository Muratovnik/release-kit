//! The suite's own controls: it must fail a wrong relkit, refuse to run without one,
//! and accept only ledgers that name real cases and real records.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use conformance::ledger::Ledger;
use conformance::{Tools, Verdict, case_files, case_name, run_case, under_test};

fn tools() -> Tools {
    Tools {
        stand_in_betterleaks: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-betterleaks")),
        stand_in_lychee: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-lychee")),
    }
}

fn case(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("cases")
        .join(format!("{name}.toml"))
}

#[test]
fn a_relkit_that_passes_everything_fails_the_owner_audit_case() {
    let stub = Path::new(env!("CARGO_BIN_EXE_relkit-stub"));

    let outcome = run_case(&case("audit-worktree-private-value"), stub, &tools());

    let Ok(Verdict::Misses(problem)) = outcome else {
        panic!("the stub's passing answer must not satisfy the case: {outcome:?}");
    };
    assert!(
        problem.contains("exit code: expected 1, got 0"),
        "{problem}"
    );
    assert!(
        problem.contains("$.errors: expected 1 item(s), got 0"),
        "{problem}"
    );
}

#[test]
fn a_relkit_that_writes_nothing_misses_the_output_and_file_expectations() {
    let stub = Path::new(env!("CARGO_BIN_EXE_relkit-stub"));

    let printed = run_case(
        &case("notes-prints-the-entry-byte-for-byte-and-reports-on-stderr"),
        stub,
        &tools(),
    );
    let Ok(Verdict::Misses(problem)) = printed else {
        panic!("the stub's answer is not the entry: {printed:?}");
    };
    assert!(problem.contains("stdout: expected exactly"), "{problem}");

    let written = run_case(
        &case("notes-output-writes-the-entry-and-reports-on-stdout"),
        stub,
        &tools(),
    );
    let Ok(Verdict::Misses(problem)) = written else {
        panic!("the stub writes no file: {written:?}");
    };
    assert!(
        problem.contains("file notes.md: cannot be read"),
        "{problem}"
    );

    // A file that is there when the case expects it gone: the fixture leaves it.
    let directory = tempfile::tempdir().expect("a directory for the case");
    let left = directory.path().join("left-file-is-reported.toml");
    std::fs::write(
        &left,
        "description = \"a file the command must not leave\"\n\
         [fixture.worktree.files]\n\"left.md\" = \"left\"\n\
         [run]\nargs = [\"notes\", \"v1.2.0\"]\n\
         [expect]\nexit = 0\nfiles_absent = [\"left.md\"]\n",
    )
    .expect("the case file");
    let absent = run_case(&left, stub, &tools());
    let Ok(Verdict::Misses(problem)) = absent else {
        panic!("a file left in place must be reported: {absent:?}");
    };
    assert!(problem.contains("file left.md: exists"), "{problem}");
}

#[test]
fn without_an_executable_under_test_the_suite_fails_with_a_reason() {
    for value in [None, Some(OsString::new())] {
        let problem = under_test(value).expect_err("an unset variable must fail");
        assert!(
            problem.contains("RELKIT_UNDER_TEST is not set"),
            "{problem}"
        );
    }
    let relative = under_test(Some("relkit".into())).expect_err("a relative path must fail");
    assert!(relative.contains("absolute"), "{relative}");
}

#[test]
fn a_command_that_cannot_run_is_a_harness_error_not_a_result() {
    let missing = Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such-relkit.exe");

    let outcome = run_case(&case("audit-usage-error-json"), &missing, &tools());

    // An error, not a verdict, so no ledger entry can turn it into a pass.
    let problem = outcome.expect_err("a relkit that does not start has no result");
    assert!(problem.contains("cannot start"), "{problem}");
}

#[test]
fn every_checked_in_ledger_names_only_cases_and_records_that_exist() {
    let names: Vec<String> = case_files()
        .expect("the cases")
        .iter()
        .map(|path| case_name(path))
        .collect();
    let mut loaded = Vec::new();
    for entry in std::fs::read_dir(conformance::ledger::directory()).expect("ledgers/") {
        let path = entry.expect("a ledger file").path();
        let name = case_name(&path);
        let ledger = Ledger::load(Some(name.clone().into()), &names)
            .unwrap_or_else(|problem| panic!("{problem}"));
        assert_eq!(ledger.name, name);
        loaded.push(name);
    }
    loaded.sort();
    assert_eq!(loaded, ["reference", "rust"]);
}
