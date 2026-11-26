//! The suite's own controls: it must fail a wrong relkit and refuse to run without one.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use conformance::{Tools, run_case, under_test};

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

    let problem = outcome.expect_err("the stub's passing answer must not satisfy the case");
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
