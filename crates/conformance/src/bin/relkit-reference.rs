//! The Python reference as one executable, for `RELKIT_UNDER_TEST`.
//!
//! Runs `python -B -m releasekit.cli ARGS` with this source tree's `src` as the import
//! path, or `python -B RELKIT_UNDER_TEST_PYZ ARGS` when that variable names a built
//! zipapp. `RELKIT_UNDER_TEST_PYTHON` names the interpreter; the default is `python` on
//! Windows and `python3` elsewhere. Standard streams are inherited and the exit code is
//! the interpreter's.

use std::path::Path;
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let python = std::env::var_os("RELKIT_UNDER_TEST_PYTHON")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| if cfg!(windows) { "python" } else { "python3" }.into());
    let mut command = Command::new(&python);
    command.arg("-B");
    match std::env::var_os("RELKIT_UNDER_TEST_PYZ").filter(|value| !value.is_empty()) {
        Some(zipapp) => {
            command.arg(zipapp).env_remove("PYTHONPATH");
        }
        None => {
            let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src");
            command
                .args(["-m", "releasekit.cli"])
                .env("PYTHONPATH", source);
        }
    }
    command.args(std::env::args_os().skip(1));
    match command.status() {
        Ok(status) => match status.code() {
            Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
            None => {
                eprintln!("relkit-reference: the interpreter ended without an exit code: {status}");
                ExitCode::from(1)
            }
        },
        Err(error) => {
            eprintln!(
                "relkit-reference: cannot start {}: {error}",
                python.to_string_lossy()
            );
            ExitCode::from(2)
        }
    }
}
