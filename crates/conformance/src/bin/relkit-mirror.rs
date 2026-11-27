//! The suite's release packer and mirror as a command, for a pilot or a CI job that
//! needs a relkit release before one is published.
//!
//! `relkit-mirror pack DIRECTORY TARGET=EXECUTABLE...` packs each executable as the
//! release archive for its target into DIRECTORY, writes `sha256.sum` there and prints
//! the pin's `asset` line for each archive.
//!
//! `relkit-mirror serve DIRECTORY` serves DIRECTORY on a free port of 127.0.0.1, prints
//! the address to set `RELKIT_DOWNLOAD_URL` to as its first line, logs each request to
//! standard error and runs until it is stopped.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use conformance::mirror::Mirror;
use conformance::pack;

const USAGE: &str = "usage: relkit-mirror pack DIRECTORY TARGET=EXECUTABLE...\n       \
                     relkit-mirror serve DIRECTORY";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match arguments.split_first() {
        Some((command, rest)) if command == "pack" && rest.len() >= 2 => pack_all(rest),
        Some((command, [directory])) if command == "serve" => serve(Path::new(directory)),
        _ => Err(USAGE.to_owned()),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("relkit-mirror: {problem}");
            ExitCode::from(2)
        }
    }
}

fn pack_all(arguments: &[String]) -> Result<(), String> {
    let (directory, executables) = arguments.split_first().expect("checked by the caller");
    let directory = PathBuf::from(directory);
    let mut packed = Vec::new();
    for argument in executables {
        let (target, executable) = argument
            .split_once('=')
            .ok_or_else(|| format!("{argument:?} is not TARGET=EXECUTABLE\n{USAGE}"))?;
        packed.push(pack::pack(Path::new(executable), target, &directory)?);
    }
    pack::write_sums(&directory, &packed)?;
    for archive in &packed {
        println!("{}", archive.asset_line());
    }
    Ok(())
}

fn serve(directory: &Path) -> Result<(), String> {
    if !directory.is_dir() {
        return Err(format!("{} is not a directory", directory.display()));
    }
    let mirror = Mirror::serve(directory).map_err(|error| format!("cannot listen: {error}"))?;
    mirror.echo(true);
    println!("{}", mirror.url());
    std::io::stdout()
        .flush()
        .map_err(|error| format!("cannot write the address: {error}"))?;
    loop {
        std::thread::park();
    }
}
