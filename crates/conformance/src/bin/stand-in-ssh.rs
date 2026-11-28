//! A stand-in for `ssh`, installed as `${scratch}/bin/ssh`: the transport to the case's
//! bare repository when `origin` is named by an SSH URL such as
//! `git@github.com:example/project.git`.
//!
//! Git runs `ssh [OPTIONS] HOST COMMAND`; the command is `git-upload-pack 'PATH'` or
//! `git-receive-pack 'PATH'`. The stand-in ignores the host and the path and runs the
//! same service on the repository named in `${scratch}/ssh/remote`, which the suite
//! writes only for such a case, with the standard streams passed through. `-G`, which
//! Git may use to ask whether this is OpenSSH, answers yes. Anything else, or a case
//! that names no SSH remote, is refused.
//!
//! When `${scratch}/ssh/lose-push-response` exists, the next `git-receive-pack` that
//! succeeds removes it and exits 255 as a dropped connection does: the push reached
//! the remote, and its answer was lost on the way back.

use std::process::{Command, ExitCode};

use conformance::stand_in::{SSH_REMOTE, own_scratch, refuse};

const NAME: &str = "ssh";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.first().is_some_and(|argument| argument == "-G") {
        return ExitCode::SUCCESS;
    }
    let Some(command) = arguments.last() else {
        return refuse(NAME, "no remote command");
    };
    let service = match command.split_whitespace().next() {
        Some("git-upload-pack") => "upload-pack",
        Some("git-receive-pack") => "receive-pack",
        _ => {
            return refuse(
                NAME,
                "only git-upload-pack and git-receive-pack are modelled",
            );
        }
    };
    let remote = match own_scratch().and_then(|scratch| {
        std::fs::read_to_string(scratch.join(SSH_REMOTE)).map_err(|error| error.to_string())
    }) {
        Ok(remote) => remote,
        Err(_) => {
            return refuse(
                NAME,
                "this case names no SSH remote (fixture.remote_url), so no transport is configured",
            );
        }
    };
    match Command::new("git").args([service, remote.trim()]).status() {
        Ok(status) if status.success() && service == "receive-pack" && lose_response() => {
            eprintln!("stand-in ssh: the case loses this push's response: connection reset");
            ExitCode::from(255)
        }
        Ok(status) => ExitCode::from(
            status
                .code()
                .and_then(|code| u8::try_from(code).ok())
                .unwrap_or(1),
        ),
        Err(error) => {
            eprintln!("stand-in ssh: cannot start git {service}: {error}");
            ExitCode::from(1)
        }
    }
}

/// Whether the case asks to lose this push's response; asked once.
fn lose_response() -> bool {
    own_scratch()
        .map(|scratch| std::fs::remove_file(scratch.join(LOSE_PUSH_RESPONSE)).is_ok())
        .unwrap_or(false)
}

/// The marker of a push whose response is lost, below the case's scratch directory.
const LOSE_PUSH_RESPONSE: &str = "ssh/lose-push-response";
