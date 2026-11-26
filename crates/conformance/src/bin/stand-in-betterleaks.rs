//! A stand-in for Betterleaks, for `RELKIT_BETTERLEAKS`.
//!
//! `--version` prints `betterleaks version $STAND_IN_VERSION`, so the case states which
//! version the command under test expects. A directory scan (`... dir PATH`) reports
//! every file below PATH that contains `$STAND_IN_MARKER` on standard error and exits
//! with the value given to `--exit-code`, as Betterleaks does for a finding; with no
//! such file it exits 0. `STAND_IN_EXIT`, when set, is the exit code of every scan
//! instead, to model an engine that fails operationally. Any other invocation is not
//! modelled and exits 2.

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.iter().any(|argument| argument == "--version") {
        return match std::env::var("STAND_IN_VERSION") {
            Ok(version) => {
                println!("betterleaks version {version}");
                ExitCode::SUCCESS
            }
            Err(_) => {
                eprintln!("stand-in betterleaks: STAND_IN_VERSION is not set");
                ExitCode::from(2)
            }
        };
    }
    let findings_exit = arguments
        .iter()
        .position(|argument| argument == "--exit-code")
        .and_then(|index| arguments.get(index + 1))
        .and_then(|value| value.parse::<u8>().ok())
        .unwrap_or(1);
    let Some(directory) = arguments
        .iter()
        .position(|argument| argument == "dir")
        .and_then(|index| arguments.get(index + 1))
    else {
        eprintln!("stand-in betterleaks: only a directory scan is modelled: {arguments:?}");
        return ExitCode::from(2);
    };
    let marker = std::env::var("STAND_IN_MARKER").unwrap_or_default();
    let mut found = Vec::new();
    if !marker.is_empty() {
        scan(
            Path::new(directory),
            Path::new(directory),
            marker.as_bytes(),
            &mut found,
        );
    }
    found.sort();
    for path in &found {
        eprintln!("stand-in betterleaks: finding in {path}");
    }
    if let Some(code) = std::env::var("STAND_IN_EXIT")
        .ok()
        .and_then(|value| value.parse::<u8>().ok())
    {
        eprintln!("stand-in betterleaks: failing with exit {code} as STAND_IN_EXIT asks");
        return ExitCode::from(code);
    }
    if found.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(findings_exit)
    }
}

fn scan(base: &Path, directory: &Path, marker: &[u8], found: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            scan(base, &path, marker, found);
        } else if kind.is_file()
            && std::fs::read(&path)
                .is_ok_and(|bytes| bytes.windows(marker.len()).any(|window| window == marker))
        {
            let relative = path.strip_prefix(base).unwrap_or(&path);
            let components: Vec<_> = relative
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect();
            found.push(components.join("/"));
        }
    }
}
