//! A stand-in for git-cliff, installed as `${scratch}/bin/stand-in-git-cliff` and named
//! by `${stand_in_git_cliff}`. A case selects it for both implementations by setting
//! `RELKIT_GIT_CLIFF` and `RELKIT_GIT-CLIFF` to that one value; a case setting only one
//! name is a case of a difference.
//!
//! `--version` prints `git-cliff $STAND_IN_GIT_CLIFF_VERSION`. Any other invocation
//! appends its arguments, as one JSON array per line, to
//! `${scratch}/git-cliff/calls.jsonl`, prints `$STAND_IN_GIT_CLIFF_OUTPUT` on standard
//! output and `$STAND_IN_GIT_CLIFF_STDERR` on standard error, and exits with
//! `$STAND_IN_GIT_CLIFF_EXIT` (0 when unset). `STAND_IN_GIT_CLIFF_OUTPUT_HEX` and
//! `STAND_IN_GIT_CLIFF_STDERR_HEX` give either stream as hexadecimal bytes instead, for
//! output that is not UTF-8. Without `STAND_IN_GIT_CLIFF_VERSION` every invocation is
//! refused: the case does not configure the stand-in.
//!
//! What the command line must hold is the case's to say: `STAND_IN_GIT_CLIFF_REQUIRE` is
//! a JSON array of argument sequences, each of which must occur in it, in order and
//! next to each other, and `STAND_IN_GIT_CLIFF_FORBID` a JSON array of arguments none of
//! which may occur. A call that breaks either is still recorded, says why on standard
//! error and exits with [`UNMET_EXIT`] without printing its output, as git-cliff fails a
//! run it cannot serve: the case then sees how relkit handles a failed generator, which
//! is the command's result and not a harness error.

use std::io::Write;
use std::process::ExitCode;

use conformance::stand_in::{own_scratch, refuse};

const NAME: &str = "git-cliff";

/// Where the calls are recorded, relative to the scratch directory.
const CALLS: &str = "git-cliff/calls.jsonl";

/// The exit code of a call whose arguments the case's requirements refuse.
const UNMET_EXIT: u8 = 3;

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
    let (stdout, stderr, unmet) = match (
        stream("STAND_IN_GIT_CLIFF_OUTPUT"),
        stream("STAND_IN_GIT_CLIFF_STDERR"),
        unmet(&arguments),
    ) {
        (Ok(stdout), Ok(stderr), Ok(unmet)) => (stdout, stderr, unmet),
        (Err(problem), _, _) | (_, Err(problem), _) | (_, _, Err(problem)) => {
            return refuse(NAME, &problem);
        }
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
    if let Some(problem) = unmet {
        eprintln!("stand-in git-cliff: {problem}");
        return ExitCode::from(UNMET_EXIT);
    }
    let _ = std::io::stdout().write_all(&stdout);
    let _ = std::io::stderr().write_all(&stderr);
    ExitCode::from(code)
}

/// One output stream's bytes: the variable's text, or its `_HEX` form's bytes.
fn stream(name: &str) -> Result<Vec<u8>, String> {
    let hex_name = format!("{name}_HEX");
    let Ok(hex) = std::env::var(&hex_name) else {
        return Ok(std::env::var(name).unwrap_or_default().into_bytes());
    };
    let digits: Vec<u8> = hex
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if !digits.len().is_multiple_of(2) {
        return Err(format!("{hex_name} has an odd number of digits"));
    }
    digits
        .chunks(2)
        .map(|pair| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or_else(|| format!("{hex_name} is not hexadecimal"))
        })
        .collect()
}

/// Why the arguments break the case's requirements, if they do.
fn unmet(arguments: &[String]) -> Result<Option<String>, String> {
    let read = |name: &str| -> Result<Option<serde_json::Value>, String> {
        match std::env::var(name) {
            Ok(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|error| format!("{name} is not JSON: {error}")),
            Err(_) => Ok(None),
        }
    };
    let strings = |value: &serde_json::Value, name: &str| -> Result<Vec<String>, String> {
        value
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .map(|item| item.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
            })
            .ok_or_else(|| format!("{name} is not an array of strings"))
    };
    if let Some(required) = read("STAND_IN_GIT_CLIFF_REQUIRE")? {
        let sequences = required
            .as_array()
            .ok_or("STAND_IN_GIT_CLIFF_REQUIRE is not an array of argument sequences")?;
        for sequence in sequences {
            let sequence = strings(sequence, "a sequence of STAND_IN_GIT_CLIFF_REQUIRE")?;
            if sequence.is_empty() {
                return Err("STAND_IN_GIT_CLIFF_REQUIRE holds an empty sequence".to_owned());
            }
            if !arguments
                .windows(sequence.len())
                .any(|window| window == sequence.as_slice())
            {
                return Ok(Some(format!("the arguments lack {sequence:?}")));
            }
        }
    }
    if let Some(forbidden) = read("STAND_IN_GIT_CLIFF_FORBID")? {
        for argument in strings(&forbidden, "STAND_IN_GIT_CLIFF_FORBID")? {
            if arguments.contains(&argument) {
                return Ok(Some(format!("the arguments hold {argument:?}")));
            }
        }
    }
    Ok(None)
}
