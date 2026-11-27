//! The stand-ins a command reaches by name: `gh`, `ssh` and the project command
//! `relkit-case-command`, found on `PATH`, and the git-cliff stand-in a case names.
//!
//! Every case gets them in `${scratch}/bin`, first on `PATH`, never beside the relkit
//! under test: Windows looks for a program in the caller's own directory before `PATH`.
//! A stand-in finds the case it serves from its own location (`${scratch}/bin/NAME`),
//! so it needs no variable the command under test might not pass on.
//!
//! A stand-in that is reached but not configured by the case, or asked for something it
//! does not model, records a refusal in `${scratch}/stand-ins/refusals.log` and exits
//! with [`REFUSED_EXIT`]. The suite turns any refusal into a harness error: the case
//! is wrong or the stand-in must learn the call first, and no ledger absorbs that.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The directory of stand-ins below the scratch directory.
pub const BIN: &str = "bin";

/// The refusals every stand-in appends to, relative to the scratch directory.
pub const REFUSALS: &str = "stand-ins/refusals.log";

/// The exit code of a refusal, distinct from any code a stand-in models.
pub const REFUSED_EXIT: u8 = 97;

/// Where `stand-in-ssh` reads the bare repository it serves, relative to the scratch
/// directory; written only when the case's `origin` is named by an SSH URL.
pub const SSH_REMOTE: &str = "ssh/remote";

/// The installed stand-ins of one case.
pub struct Installed {
    pub bin: PathBuf,
    /// The git-cliff stand-in, for `${stand_in_git_cliff}`.
    pub git_cliff: PathBuf,
    pub ssh: PathBuf,
}

/// Each stand-in: the crate executable and the name it is installed under.
pub fn install(scratch: &Path, sources: [(&Path, &str); 4]) -> Result<Installed, String> {
    let bin = scratch.join(BIN);
    std::fs::create_dir_all(&bin)
        .map_err(|error| format!("cannot create {}: {error}", bin.display()))?;
    for (source, name) in sources {
        let target = bin.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        // A hard link costs nothing and keeps the stand-in's own path in the scratch
        // directory, which is how it finds its case; a copy where links are refused.
        if std::fs::hard_link(source, &target).is_err() {
            std::fs::copy(source, &target).map_err(|error| {
                format!(
                    "cannot install {} as {}: {error}",
                    source.display(),
                    target.display()
                )
            })?;
        }
    }
    let named = |name: &str| bin.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    Ok(Installed {
        git_cliff: named("stand-in-git-cliff"),
        ssh: named("ssh"),
        bin,
    })
}

/// Put the stand-ins first on `PATH` and select `stand-in-ssh` through
/// `GIT_SSH_COMMAND`, so an implementation that drops one of the ways Git chooses its
/// transport still cannot reach a real host.
pub fn environment(environment: &mut Vec<(OsString, OsString)>, installed: &Installed) {
    let separator = if cfg!(windows) { ";" } else { ":" };
    let mut path = OsString::from(installed.bin.as_os_str());
    match environment
        .iter_mut()
        .find(|(name, _)| name.to_string_lossy().eq_ignore_ascii_case("PATH"))
    {
        Some((_, value)) => {
            path.push(separator);
            path.push(&*value);
            *value = path;
        }
        None => environment.push(("PATH".into(), path)),
    }
    environment.push(("GIT_SSH_COMMAND".into(), ssh_command(&installed.ssh).into()));
}

/// The value of `core.sshCommand` and `GIT_SSH_COMMAND`: Git runs it through a shell,
/// so the path is quoted and written with `/`, which Git's shell reads on Windows too.
pub fn ssh_command(ssh: &Path) -> String {
    format!("'{}'", ssh.to_string_lossy().replace('\\', "/"))
}

/// Whether Git reaches `url` through `ssh`.
pub fn is_ssh_url(url: &str) -> bool {
    url.starts_with("ssh://") || (url.contains('@') && url.contains(':') && !url.contains("://"))
}

/// The refusals stand-ins recorded in this case so far, as a harness error.
pub fn refusals(scratch: &Path) -> Result<(), String> {
    match std::fs::read_to_string(scratch.join(REFUSALS)) {
        Ok(text) if !text.trim().is_empty() => Err(format!(
            "a stand-in refused a call: the case does not configure it, or it does not model \
             the call yet. This is a harness error, which no ledger absorbs; configure the \
             stand-in in the case, or model the call first in a case the reference meets.\n{}",
            text.trim_end()
        )),
        _ => Ok(()),
    }
}

/// The scratch directory of the case a stand-in serves: the parent of its `bin`.
pub fn own_scratch() -> Result<PathBuf, String> {
    let executable =
        std::env::current_exe().map_err(|error| format!("cannot name this executable: {error}"))?;
    let bin = executable
        .parent()
        .filter(|directory| directory.file_name().is_some_and(|name| name == BIN))
        .ok_or_else(|| {
            format!(
                "{} does not run from a case's {BIN} directory",
                executable.display()
            )
        })?;
    bin.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| format!("{} has no parent", bin.display()))
}

/// Refuse the current invocation: print why, record it for the suite and exit with
/// [`REFUSED_EXIT`].
pub fn refuse(name: &str, reason: &str) -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let line = format!("stand-in {name}: {reason}: {arguments:?}");
    eprintln!("{line}");
    if let Ok(scratch) = own_scratch() {
        record_refusal(&scratch, &line);
    }
    ExitCode::from(REFUSED_EXIT)
}

/// Append one refusal to the case's record. A stand-in that cannot write it still
/// exits with [`REFUSED_EXIT`], which the command under test sees.
pub fn record_refusal(scratch: &Path, line: &str) {
    let path = scratch.join(REFUSALS);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_urls_are_told_from_other_remotes() {
        assert!(is_ssh_url("git@github.com:example/project.git"));
        assert!(is_ssh_url("ssh://git@github.com/example/project.git"));
        assert!(!is_ssh_url("https://example.invalid/project.git"));
        assert!(!is_ssh_url("C:/remote.git"));
        assert!(!is_ssh_url("/tmp/remote.git"));
    }

    #[test]
    fn the_stand_ins_come_first_on_path() {
        let installed = Installed {
            bin: PathBuf::from("first"),
            git_cliff: PathBuf::from("first/stand-in-git-cliff"),
            ssh: PathBuf::from("first/ssh"),
        };
        let mut environment = vec![("Path".into(), "machine".into())];
        super::environment(&mut environment, &installed);
        let separator = if cfg!(windows) { ";" } else { ":" };
        assert_eq!(
            environment[0].1,
            OsString::from(format!("first{separator}machine"))
        );
        assert_eq!(
            environment[1],
            ("GIT_SSH_COMMAND".into(), "'first/ssh'".into())
        );
    }
}
