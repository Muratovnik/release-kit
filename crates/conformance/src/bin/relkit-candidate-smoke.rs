//! `relkit-candidate-smoke ASSETS VERSION`: the release candidate in the directory
//! ASSETS, checked as a user of this machine receives it; see `conformance::candidate`.
//!
//! Each step prints `<step>: pass` or `<step>: FAIL <reason>`. The exit code is 0 when
//! every step passed, 1 on the first failure and 2 on a usage error.

use std::path::Path;
use std::process::ExitCode;

use conformance::candidate;

const USAGE: &str = "usage: relkit-candidate-smoke ASSETS VERSION";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.as_slice() {
        [assets, version] if !version.is_empty() => {
            if candidate::smoke(Path::new(assets), version) {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        _ => {
            eprintln!("relkit-candidate-smoke: {USAGE}");
            ExitCode::from(2)
        }
    }
}
