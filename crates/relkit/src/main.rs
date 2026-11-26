//! The `relkit` executable.

use std::process::ExitCode;

fn main() -> ExitCode {
    ExitCode::from(relkit::cli::main(std::env::args_os()))
}
