//! A wrong relkit, for the suite's own controls of its stand-ins: it runs its arguments
//! as one command, found on `PATH`, with the standard streams passed through, and exits
//! with that command's code. `--unset NAME` before the command removes a variable from
//! its environment, as an implementation that drops it would.

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    let mut unset = Vec::new();
    while arguments
        .first()
        .is_some_and(|argument| argument == "--unset")
        && arguments.len() > 1
    {
        unset.push(arguments.remove(1));
        arguments.remove(0);
    }
    let Some((program, rest)) = arguments.split_first() else {
        eprintln!("relkit-calls: name a command to run");
        return ExitCode::from(2);
    };
    let mut command = Command::new(program);
    command.args(rest);
    // Set explicitly, so the program is looked up on this PATH and not first beside
    // this executable, where Windows would otherwise look.
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
    for name in &unset {
        command.env_remove(name);
    }
    match command.status() {
        Ok(status) => ExitCode::from(
            status
                .code()
                .and_then(|code| u8::try_from(code).ok())
                .unwrap_or(1),
        ),
        Err(error) => {
            eprintln!("relkit-calls: cannot start {program}: {error}");
            ExitCode::from(2)
        }
    }
}
