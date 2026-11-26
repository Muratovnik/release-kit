//! A stand-in for Betterleaks, for `RELKIT_BETTERLEAKS`.
//!
//! `--version` prints `betterleaks version $STAND_IN_BETTERLEAKS_VERSION`, so the case
//! states which version the command under test expects. A directory scan
//! (`... dir PATH`) reports every file below PATH that contains
//! `$STAND_IN_BETTERLEAKS_MARKER` on standard error and exits with the value given to
//! `--exit-code`, as Betterleaks does for a finding; with no such file it exits 0. A Git
//! scan (`... git PATH`, of history or of the index) finds nothing and exits 0; it reads
//! no Git objects, so with a marker set it is not modelled. `STAND_IN_BETTERLEAKS_EXIT`,
//! when set, is the exit code of every scan instead, to model an engine that fails
//! operationally. Any other invocation is not modelled and exits 2.
//!
//! The variables name the engine because a case runs the Lychee stand-in in the same
//! environment.

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.iter().any(|argument| argument == "--version") {
        return match std::env::var("STAND_IN_BETTERLEAKS_VERSION") {
            Ok(version) => {
                println!("betterleaks version {version}");
                ExitCode::SUCCESS
            }
            Err(_) => {
                eprintln!("stand-in betterleaks: STAND_IN_BETTERLEAKS_VERSION is not set");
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
    let target = |mode: &str| {
        arguments
            .iter()
            .position(|argument| argument == mode)
            .and_then(|index| arguments.get(index + 1))
    };
    let marker = std::env::var("STAND_IN_BETTERLEAKS_MARKER").unwrap_or_default();
    let mut found = Vec::new();
    if let Some(directory) = target("dir") {
        if !marker.is_empty() {
            scan(
                Path::new(directory),
                Path::new(directory),
                marker.as_bytes(),
                &mut found,
            );
        }
    } else if target("git").is_some() {
        if !marker.is_empty() {
            eprintln!("stand-in betterleaks: a Git scan reads no Git objects, so finds no marker");
            return ExitCode::from(2);
        }
    } else {
        eprintln!("stand-in betterleaks: only a directory or Git scan is modelled: {arguments:?}");
        return ExitCode::from(2);
    }
    found.sort();
    for path in &found {
        eprintln!("stand-in betterleaks: finding in {path}");
    }
    if let Some(code) = std::env::var("STAND_IN_BETTERLEAKS_EXIT")
        .ok()
        .and_then(|value| value.parse::<u8>().ok())
    {
        eprintln!(
            "stand-in betterleaks: failing with exit {code} as STAND_IN_BETTERLEAKS_EXIT asks"
        );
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
