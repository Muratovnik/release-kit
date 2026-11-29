//! A stand-in for Lychee, for `RELKIT_LYCHEE`.
//!
//! `--version` prints `lychee $STAND_IN_LYCHEE_VERSION`, so the case states which version
//! the command under test expects. An offline run over listed inputs (`--offline` with
//! `--files-from FILE` or inputs after `--`) finds no broken link: it prints how many
//! inputs it was given on standard output, as Lychee prints its summary there, and
//! exits 0. `STAND_IN_LYCHEE_BROKEN`, when set, is a link the run reports as broken
//! instead: it names it on standard output, as Lychee names a failed link, and exits 2,
//! Lychee's code for a link finding. Any other invocation, an online run included, is
//! not modelled and exits 1, Lychee's code for an operational error, so it is never read
//! as a link finding.

use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.iter().any(|argument| argument == "--version") {
        return match std::env::var("STAND_IN_LYCHEE_VERSION") {
            Ok(version) => {
                println!("lychee {version}");
                ExitCode::SUCCESS
            }
            Err(_) => {
                eprintln!("stand-in lychee: STAND_IN_LYCHEE_VERSION is not set");
                ExitCode::from(1)
            }
        };
    }
    let (options, positional) = match arguments.iter().position(|argument| argument == "--") {
        Some(index) => (&arguments[..index], &arguments[index + 1..]),
        None => (&arguments[..], &[][..]),
    };
    let listed = options
        .iter()
        .position(|argument| argument == "--files-from")
        .map(|index| options.get(index + 1));
    let mut inputs = positional.len();
    match listed {
        Some(Some(file)) => match std::fs::read_to_string(file) {
            Ok(text) => inputs += text.lines().filter(|line| !line.is_empty()).count(),
            Err(error) => {
                eprintln!("stand-in lychee: cannot read --files-from {file}: {error}");
                return ExitCode::from(1);
            }
        },
        Some(None) => {
            eprintln!("stand-in lychee: --files-from names no file");
            return ExitCode::from(1);
        }
        None => {}
    }
    if !options.iter().any(|argument| argument == "--offline") || inputs == 0 {
        eprintln!(
            "stand-in lychee: only an offline run over listed inputs is modelled: {arguments:?}"
        );
        return ExitCode::from(1);
    }
    if let Some(link) = std::env::var("STAND_IN_LYCHEE_BROKEN")
        .ok()
        .filter(|link| !link.is_empty())
    {
        println!("[ERROR] {link} | stand-in lychee: broken link");
        println!("stand-in lychee: {inputs} input(s), 1 broken link");
        return ExitCode::from(2);
    }
    println!("stand-in lychee: {inputs} input(s), no broken link");
    ExitCode::SUCCESS
}
