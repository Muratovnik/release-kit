//! `relkit` ends every line it writes with LF on every platform, where the Python
//! reference writes CRLF on Windows (`crates/conformance/DIFFERENCES.md`, D5).

use std::process::{Command, Output};

fn relkit(arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_relkit"))
        .args(arguments)
        // This build, not the release the repository's pin names.
        .env("RELKIT_DELEGATE", "0")
        .output()
        .expect("relkit runs")
}

fn assert_lf_only(arguments: &[&str], stream: &str, bytes: &[u8]) {
    assert!(
        bytes.ends_with(b"\n"),
        "relkit {arguments:?} wrote no complete line to {stream}: {:?}",
        String::from_utf8_lossy(bytes)
    );
    assert!(
        !bytes.contains(&b'\r'),
        "relkit {arguments:?} wrote a carriage return to {stream}: {:?}",
        String::from_utf8_lossy(bytes)
    );
}

#[test]
fn text_and_json_on_stdout_end_lines_with_lf() {
    for arguments in [&["--version"][..], &["--json", "--version"][..]] {
        let output = relkit(arguments);
        assert!(output.status.success(), "relkit {arguments:?} failed");
        assert_lf_only(arguments, "stdout", &output.stdout);
    }
}

#[test]
fn a_usage_error_on_stderr_ends_lines_with_lf() {
    let arguments = ["--no-such-flag"];
    let output = relkit(&arguments);
    assert_eq!(output.status.code(), Some(2), "a usage error exits 2");
    assert_lf_only(&arguments, "stderr", &output.stderr);
}
