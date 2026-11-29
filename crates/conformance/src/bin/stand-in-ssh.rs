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
//!
//! When `${scratch}/ssh/stale-listing-after-push` exists, the next `git-receive-pack`
//! removes it and first copies the remote as it stands to `${scratch}/ssh/before-push`.
//! If that push succeeds, the next `git-upload-pack` is served from the copy: the first
//! listing after the push shows the refs from before it, as a server that accepted the
//! push but does not show it yet. Every later listing reads the remote itself.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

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
    let remote = remote.trim();
    let stale = if service == "receive-pack" {
        match copy_before_push(remote) {
            Ok(stale) => stale,
            // The case cannot stage what it asked for: a harness error, not a result.
            Err(error) => return refuse(NAME, &error),
        }
    } else {
        false
    };
    let served = match service {
        "upload-pack" => stale_listing().unwrap_or_else(|| PathBuf::from(remote)),
        _ => PathBuf::from(remote),
    };
    let outcome = Command::new("git").arg(service).arg(&served).status();
    // Only a push that succeeded leaves the remote ahead of the copy. Git waits for
    // this transport to exit before the push returns, so the next listing sees the mark.
    if stale
        && outcome.as_ref().is_ok_and(|status| status.success())
        && let Err(error) = serve_before_push_next()
    {
        return refuse(NAME, &error);
    }
    match outcome {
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

/// Copy `remote` to [`BEFORE_PUSH`] when the case asks that the listing after this push
/// not show it yet, asked once; whether it asked.
fn copy_before_push(remote: &str) -> Result<bool, String> {
    let scratch = own_scratch()?;
    if std::fs::remove_file(scratch.join(STALE_LISTING_AFTER_PUSH)).is_err() {
        return Ok(false);
    }
    let copy = scratch.join(BEFORE_PUSH);
    // The standard streams carry the push's protocol, so the copy must not touch them.
    let status = Command::new("git")
        .args(["clone", "--mirror", "--quiet"])
        .arg(Path::new(remote))
        .arg(&copy)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("cannot start git clone: {error}"))?;
    if !status.success() {
        return Err(format!(
            "cannot copy {remote} to {}: git clone {status}",
            copy.display()
        ));
    }
    Ok(true)
}

/// Have the next listing read the copy from before the push that just succeeded.
fn serve_before_push_next() -> Result<(), String> {
    let mark = own_scratch()?.join(SERVE_BEFORE_PUSH);
    std::fs::write(&mark, "").map_err(|error| format!("cannot write {}: {error}", mark.display()))
}

/// The copy from before the last push, when this listing is the first since that push
/// succeeded; asked once.
fn stale_listing() -> Option<PathBuf> {
    let scratch = own_scratch().ok()?;
    std::fs::remove_file(scratch.join(SERVE_BEFORE_PUSH)).ok()?;
    Some(scratch.join(BEFORE_PUSH))
}

/// The marker of a case whose next push the listing after it does not show yet.
const STALE_LISTING_AFTER_PUSH: &str = "ssh/stale-listing-after-push";

/// The copy of the remote from before that push, below the case's scratch directory.
const BEFORE_PUSH: &str = "ssh/before-push";

/// The marker of a push that succeeded while the copy was taken: the next listing reads
/// the copy.
const SERVE_BEFORE_PUSH: &str = "ssh/serve-before-push";
