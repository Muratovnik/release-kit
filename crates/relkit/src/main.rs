//! The `relkit` executable.

use std::ffi::OsString;
use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().collect();
    // A repository that pins its relkit is judged by that build, not by this one.
    if let Some(code) = relkit::delegate::run(&arguments) {
        return code;
    }
    ExitCode::from(relkit::cli::main(arguments))
}
