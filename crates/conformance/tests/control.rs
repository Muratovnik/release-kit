//! The suite's own controls: it must fail a wrong relkit, refuse to run without one,
//! accept only ledgers that name real cases and real records, and fail a case whose
//! command reaches a stand-in the case does not configure or asks it for a call it does
//! not model.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use conformance::ledger::Ledger;
use conformance::{Tools, Verdict, case_files, case_name, run_case, under_test};

fn tools() -> Tools {
    Tools {
        stand_in_betterleaks: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-betterleaks")),
        stand_in_lychee: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-lychee")),
        stand_in_gh: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-gh")),
        stand_in_ssh: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-ssh")),
        case_command: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-case-command")),
        stand_in_git_cliff: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-git-cliff")),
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
fn a_file_that_holds_a_forbidden_text_or_is_missing_misses_the_case() {
    let stub = Path::new(env!("CARGO_BIN_EXE_relkit-stub"));
    let directory = tempfile::tempdir().expect("a directory for the case");
    let path = directory.path().join("file-text-absent.toml");
    std::fs::write(
        &path,
        "description = \"files that must not hold a text\"\n\
         [fixture.worktree.files]\n\
         \"held.log\" = \"a line naming Someservice\\n\"\n\
         \"clean.log\" = \"a line naming nothing\\n\"\n\
         [run]\nargs = [\"notes\", \"v1.2.0\"]\n\
         [expect]\nexit = 0\n\
         [expect.files_text_absent]\n\
         \"held.log\" = [\"Someservice\"]\n\
         \"clean.log\" = [\"Someservice\"]\n\
         \"missing.log\" = [\"Someservice\"]\n",
    )
    .expect("the case file");

    let outcome = run_case(&path, stub, &tools());

    let Ok(Verdict::Misses(problem)) = outcome else {
        panic!("a forbidden text and a missing file must be reported: {outcome:?}");
    };
    assert!(
        problem.contains("file held.log: contains \"Someservice\""),
        "{problem}"
    );
    assert!(
        problem.contains("file missing.log: cannot be read"),
        "{problem}"
    );
    assert!(!problem.contains("file clean.log"), "{problem}");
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

/// Run a case written here with `relkit-calls`, a relkit that runs its arguments as one
/// command, so a case can reach each stand-in directly.
fn run_calls(text: &str) -> Result<Verdict, String> {
    let directory = tempfile::tempdir().expect("a directory for the case");
    let path = directory.path().join("stand-in-control.toml");
    std::fs::write(&path, text).expect("the case file");
    let calls = Path::new(env!("CARGO_BIN_EXE_relkit-calls"));
    run_case(&path, calls, &tools())
}

/// A draft release `v1.0.0` on GitHub, and a fixture repository with no commit.
const DRAFT: &str = r#"
[fixture.github]
repository = "example/project"
repository_id = 7

[[fixture.github.releases]]
tag_name = "v1.0.0"
name = "v1.0.0 draft"
draft = true
target_commitish = "main"
"#;

const PUBLISH: &str = r#"
[run]
args = ["gh", "release", "edit", "v1.0.0", "--repo", "example/project", "--draft=false", "--title", "v1.0.0"]
"#;

#[test]
fn a_stand_in_the_case_does_not_configure_fails_it_as_a_harness_error() {
    let cases = [
        (
            r#"args = ["gh", "--version"]"#,
            "stand-in gh: this case has no [fixture.github]",
        ),
        (
            r#"args = ["ssh", "git@github.com", "git-upload-pack 'example/project.git'"]"#,
            "stand-in ssh: this case names no SSH remote",
        ),
        (
            r#"args = ["relkit-case-command", "compile"]"#,
            "stand-in relkit-case-command: not a modelled command",
        ),
        (
            r#"args = ["${stand_in_git_cliff}", "--version"]"#,
            "stand-in git-cliff: STAND_IN_GIT_CLIFF_VERSION is not set",
        ),
    ];
    for (arguments, refusal) in cases {
        let text = format!(
            "description = \"a stand-in the case does not configure\"\n[run]\n{arguments}\n\
             [expect]\nexit = 0\n"
        );

        let outcome = run_calls(&text);

        // An error, not a verdict, so no ledger entry can turn it into a pass.
        let problem = outcome.expect_err(refusal);
        assert!(problem.contains(refusal), "{problem}");
        assert!(problem.contains("harness error"), "{problem}");
    }
}

#[test]
fn each_stand_in_answers_once_the_case_configures_it() {
    let ssh_remote = r#"
[fixture]
remote = true
remote_url = "git@github.com:example/project.git"

[[fixture.commits]]
message = "chore: start"
push = true
[fixture.commits.files]
"README.md" = "example\n"
"#;
    let mut cases = vec![
        format!(
            "description = \"gh\"\n{DRAFT}\n[run]\nargs = [\"gh\", \"--version\"]\n\
             [expect]\nexit = 0\nstdout = [\"gh version 2.98.0\"]\n"
        ),
        // The transport through GIT_SSH_COMMAND, then core.sshCommand alone: an
        // implementation that drops one still reaches the stand-in, never a real host.
        format!(
            "description = \"ssh\"\n{ssh_remote}\n[run]\nargs = [\"git\", \"ls-remote\", \"origin\"]\n\
             [expect]\nexit = 0\nstdout = [\"refs/heads/main\"]\n"
        ),
        format!(
            "description = \"ssh\"\n{ssh_remote}\n[run]\n\
             args = [\"--unset\", \"GIT_SSH_COMMAND\", \"git\", \"ls-remote\", \"origin\"]\n\
             [expect]\nexit = 0\nstdout = [\"refs/heads/main\"]\n"
        ),
        "description = \"project command\"\n[run]\n\
         args = [\"relkit-case-command\", \"write\", \"out/file.txt\", \"written\"]\n\
         [expect]\nexit = 0\n[expect.files]\n\"out/file.txt\" = \"written\"\n"
            .to_owned(),
        "description = \"git-cliff\"\n[run]\nargs = [\"${stand_in_git_cliff}\", \"--version\"]\n\
         [run.env]\nSTAND_IN_GIT_CLIFF_VERSION = \"2.14.1\"\n\
         [expect]\nexit = 0\nstdout = [\"git-cliff 2.14.1\"]\n"
            .to_owned(),
    ];
    // `ssh` on PATH alone. Git for Windows puts its own `usr/bin`, with its OpenSSH,
    // before PATH when it runs `ssh`, so there only the two settings above select the
    // stand-in.
    if !cfg!(windows) {
        cases.push(format!(
            "description = \"ssh\"\n{ssh_remote}\n[run]\n\
             args = [\"--unset\", \"GIT_SSH_COMMAND\", \"git\", \"-c\", \"core.sshCommand=ssh\", \"ls-remote\", \"origin\"]\n\
             [expect]\nexit = 0\nstdout = [\"refs/heads/main\"]\n"
        ));
    }
    for text in cases {
        let outcome = run_calls(&text);

        assert_eq!(outcome, Ok(Verdict::Meets), "{text}");
    }
}

#[test]
fn a_gh_call_the_stand_in_does_not_model_fails_the_case_as_a_harness_error() {
    let text = format!(
        "description = \"an unmodelled call\"\n{DRAFT}\n[run]\nargs = [\"gh\", \"auth\", \"status\"]\n\
         [expect]\nexit = 0\n"
    );

    let problem = run_calls(&text).expect_err("an unmodelled call has no result");

    assert!(
        problem.contains("stand-in gh: unmodelled call: not a modelled gh command"),
        "{problem}"
    );
}

#[test]
fn a_github_change_the_case_does_not_expect_fails_it() {
    let wrong = format!(
        "description = \"publishing is not creating\"\n{DRAFT}\n{PUBLISH}\n[expect]\nexit = 0\n\
         [expect.github]\nmutations = [\"create-draft v1.0.0\"]\n"
    );

    let outcome = run_calls(&wrong);

    let Ok(Verdict::Misses(problem)) = outcome else {
        panic!("a change the case does not expect must miss it: {outcome:?}");
    };
    assert!(
        problem.contains(
            "github: expected the changes [\"create-draft v1.0.0\"], the calls made [\"publish v1.0.0\"]"
        ),
        "{problem}"
    );

    // The same call meets the case that expects what it changed.
    let right = format!(
        "description = \"publishing\"\n{DRAFT}\n{PUBLISH}\n[expect]\nexit = 0\n\
         [expect.github]\nmutations = [\"publish v1.0.0\"]\n\
         releases = '[{{\"tag_name\": \"v1.0.0\", \"name\": \"v1.0.0\", \"draft\": false, \"immutable\": true}}]'\n"
    );
    assert_eq!(run_calls(&right), Ok(Verdict::Meets));
}

#[test]
fn a_release_ci_publishes_on_the_tag_push_is_seen_only_once_the_tag_is_pushed() {
    let release = r#"
[fixture]
remote = true

[[fixture.commits]]
message = "chore: start"
[fixture.commits.files]
"README.md" = "example\n"

[[fixture.tags]]
name = "v1.0.0"
message = "Release 1.0.0"

[fixture.github]
repository = "example/project"
repository_id = 7

[[fixture.github.releases]]
tag_name = "v1.0.0"
on_tag_push = true

[run]
args = ["gh", "api", "repos/example/project/releases/tags/v1.0.0"]
"#;
    let unpushed = format!(
        "description = \"not pushed\"\n{release}\n[expect]\nexit = 1\nstdout = [\"Not Found\"]\n"
    );
    let pushed = format!(
        "description = \"pushed\"\n{}\n[expect]\nexit = 0\nstdout = [\"\\\"tag_name\\\":\\\"v1.0.0\\\"\"]\n",
        release.replace(
            "remote = true\n",
            "remote = true\npushes = [\"refs/tags/v1.0.0\"]\n"
        )
    );

    assert_eq!(run_calls(&unpushed), Ok(Verdict::Meets));
    assert_eq!(run_calls(&pushed), Ok(Verdict::Meets));
}

#[test]
fn a_lost_response_still_applies_the_change() {
    let text = format!(
        "description = \"a lost answer\"\n{DRAFT}\n\
         [[fixture.github.faults]]\ncall = \"publish\"\neffect = \"lose-response\"\n\
         {PUBLISH}\n[expect]\nexit = 1\n\
         [expect.github]\nmutations = [\"publish v1.0.0\"]\n"
    );

    assert_eq!(run_calls(&text), Ok(Verdict::Meets));
}
