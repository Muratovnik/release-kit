//! A stand-in for the GitHub CLI, installed as `${scratch}/bin/gh` in every case.
//!
//! It answers the calls `conformance::github::serve` models from the state a case
//! seeds with `[fixture.github]`, and records each call in the case's journal. Without
//! that table, or for a call it does not model, it refuses, and the suite fails the
//! case.

use std::io::Write;
use std::process::ExitCode;

use conformance::github::serve::serve;
use conformance::stand_in::{own_scratch, refuse};

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let scratch = match own_scratch() {
        Ok(scratch) => scratch,
        Err(problem) => return refuse("gh", &problem),
    };
    let reply = serve(&arguments, &scratch);
    let _ = std::io::stdout().write_all(&reply.stdout);
    let _ = std::io::stdout().flush();
    eprint!("{}", reply.stderr);
    ExitCode::from(reply.code)
}
