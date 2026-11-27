//! A stand-in for git-cliff, installed as `${scratch}/bin/stand-in-git-cliff` and named
//! by `${stand_in_git_cliff}`. A case selects it for both implementations by setting
//! `RELKIT_GIT_CLIFF` and `RELKIT_GIT-CLIFF` to that one value; a case setting only one
//! name is a case of a difference.
//!
//! `--version` prints `git-cliff $STAND_IN_GIT_CLIFF_VERSION`. Any other invocation
//! appends its arguments, as one JSON array per line, to
//! `${scratch}/git-cliff/calls.jsonl`, prints `$STAND_IN_GIT_CLIFF_OUTPUT` on standard
//! output and exits with `$STAND_IN_GIT_CLIFF_EXIT` (0 when unset). Without
//! `STAND_IN_GIT_CLIFF_VERSION` every invocation is refused: the case does not
//! configure the stand-in.

use std::io::Write;
use std::process::ExitCode;

use conformance::stand_in::{own_scratch, refuse};

const NAME: &str = "git-cliff";

/// Where the calls are recorded, relative to the scratch directory.
const CALLS: &str = "git-cliff/calls.jsonl";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let Ok(version) = std::env::var("STAND_IN_GIT_CLIFF_VERSION") else {
        return refuse(
            NAME,
            "STAND_IN_GIT_CLIFF_VERSION is not set, so the case does not configure git-cliff",
        );
    };
    if arguments == ["--version"] {
        println!("git-cliff {version}");
        return ExitCode::SUCCESS;
    }
    let code = match std::env::var("STAND_IN_GIT_CLIFF_EXIT") {
        Ok(value) => match value.parse::<u8>() {
            Ok(code) => code,
            Err(_) => return refuse(NAME, "STAND_IN_GIT_CLIFF_EXIT is not an exit code"),
        },
        Err(_) => 0,
    };
    let recorded = own_scratch().and_then(|scratch| {
        let path = scratch.join(CALLS);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|error| error.to_string())?;
        let line = serde_json::to_string(&arguments).map_err(|error| error.to_string())?;
        writeln!(file, "{line}").map_err(|error| error.to_string())
    });
    if let Err(problem) = recorded {
        eprintln!("stand-in git-cliff: cannot record the call: {problem}");
        return ExitCode::from(2);
    }
    print!(
        "{}",
        std::env::var("STAND_IN_GIT_CLIFF_OUTPUT").unwrap_or_default()
    );
    ExitCode::from(code)
}
