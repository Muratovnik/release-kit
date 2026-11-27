//! Which executable runs each engine.
//!
//! An operator may name one by `RELKIT_BETTERLEAKS` or `RELKIT_LYCHEE`; it is used when
//! it reports the pinned version. Provisioning the pinned release itself, from the cache
//! or a verified download, is not carried by this implementation yet and is refused.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::{BETTERLEAKS, LYCHEE, Pin};
use crate::fault::Fault;
use crate::process::{self, Cancel, Options, RunError};
use crate::storage;

/// How long an engine may take to report its version.
pub const VERIFY_TIMEOUT: Duration = Duration::from_secs(30);

/// Executables the operator provided instead of the pinned releases.
#[derive(Debug, Clone, Default)]
pub struct Overrides {
    pub betterleaks: Option<OsString>,
    pub lychee: Option<OsString>,
}

impl Overrides {
    /// `RELKIT_BETTERLEAKS` and `RELKIT_LYCHEE`; an empty value is no override.
    pub fn from_env() -> Overrides {
        let read = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        Overrides {
            betterleaks: read("RELKIT_BETTERLEAKS"),
            lychee: read("RELKIT_LYCHEE"),
        }
    }

    fn of(&self, pin: &Pin) -> Option<&OsStr> {
        match pin.name {
            "betterleaks" => self.betterleaks.as_deref(),
            "lychee" => self.lychee.as_deref(),
            _ => None,
        }
    }
}

/// The verified executables of the engines an audit runs; an engine it does not run has
/// none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Engines {
    pub betterleaks: Option<PathBuf>,
    pub lychee: Option<PathBuf>,
}

/// Resolve the engines asked for at once: each verification is mostly waiting on its
/// own process, so they overlap. The first engine's failure is reported first.
pub fn prepare(
    betterleaks: bool,
    lychee: bool,
    overrides: &Overrides,
    cancel: &Cancel,
) -> Result<Engines, Fault> {
    let wanted = |wanted: bool, pin: &Pin| wanted.then(|| resolve(pin, overrides, cancel));
    let (betterleaks, lychee) = std::thread::scope(|scope| {
        let lychee = scope.spawn(|| wanted(lychee, &LYCHEE));
        let betterleaks = wanted(betterleaks, &BETTERLEAKS);
        (
            betterleaks,
            lychee.join().expect("the resolving thread does not panic"),
        )
    });
    Ok(Engines {
        betterleaks: betterleaks.transpose()?,
        lychee: lychee.transpose()?,
    })
}

/// The verified executable of `pin`.
pub fn resolve(pin: &Pin, overrides: &Overrides, cancel: &Cancel) -> Result<PathBuf, Fault> {
    let Some(value) = overrides.of(pin) else {
        return Err(Fault::NotImplemented(format!(
            "{} {}: provisioning the pinned engine is not available in this implementation \
             yet; set RELKIT_{} to an executable of that version",
            pin.name,
            pin.version,
            pin.name.to_uppercase()
        )));
    };
    let executable = located(value);
    verify(pin, &executable, cancel)?;
    Ok(executable)
}

/// The operator's path with `~` expanded, made absolute and resolved where it exists.
fn located(value: &OsStr) -> PathBuf {
    let path = expand_user(Path::new(value));
    dunce::canonicalize(&path)
        .or_else(|_| storage::abspath(&path))
        .unwrap_or(path)
}

/// `~` and `~/...` (and `~\...` on Windows) below the home directory, as Python's
/// `expanduser` expands them; any other path as given.
fn expand_user(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    let rest = match text.strip_prefix('~') {
        Some(rest)
            if rest.is_empty()
                || rest.starts_with('/')
                || (cfg!(windows) && rest.starts_with('\\')) =>
        {
            rest
        }
        _ => return path.to_path_buf(),
    };
    let home = if cfg!(windows) {
        std::env::var_os("USERPROFILE")
    } else {
        std::env::var_os("HOME")
    };
    match home {
        Some(home) => {
            let mut expanded = PathBuf::from(home);
            let rest = rest.trim_start_matches(['/', '\\']);
            if !rest.is_empty() {
                expanded.push(rest);
            }
            expanded
        }
        None => path.to_path_buf(),
    }
}

/// Refuse `executable` unless `--version` succeeds and names the pinned version.
fn verify(pin: &Pin, executable: &Path, cancel: &Cancel) -> Result<(), Fault> {
    let mut command = Command::new(executable);
    command.arg("--version");
    let finished = match process::run(command, Options::capture(VERIFY_TIMEOUT, cancel)) {
        Ok(finished) => finished,
        Err(RunError::Spawn(error) | RunError::Io(error)) => {
            return Err(Fault::Failed(format!(
                "could not run {}: {error}",
                executable.display()
            )));
        }
        Err(RunError::TimedOut) => {
            return Err(Fault::Failed(format!(
                "could not run {}: timed out after {} seconds",
                executable.display(),
                VERIFY_TIMEOUT.as_secs()
            )));
        }
        Err(RunError::Interrupted) => return Err(Fault::Interrupted),
        Err(RunError::CleanupUnconfirmed(message)) => {
            return Err(Fault::CleanupUnconfirmed(message));
        }
    };
    let mut output = String::from_utf8_lossy(&finished.stdout).into_owned();
    output.push_str(&String::from_utf8_lossy(&finished.stderr));
    let output = output.replace("\r\n", "\n");
    let output = output.trim();
    if !finished.success() || !names_version(output, pin.version) {
        let shown = if output.is_empty() {
            "no version output"
        } else {
            output
        };
        return Err(Fault::Failed(format!(
            "unexpected {} executable at {}: {shown}",
            pin.name,
            executable.display()
        )));
    }
    Ok(())
}

/// Whether `output` names `version` on its own: not as part of a longer version, so
/// `1.8.1` is not found in `1.8.10` or `11.8.1`.
fn names_version(output: &str, version: &str) -> bool {
    let part_of_version = |character: Option<char>| {
        character.is_some_and(|character| character.is_ascii_digit() || character == '.')
    };
    output.match_indices(version).any(|(start, found)| {
        !part_of_version(output[..start].chars().next_back())
            && !part_of_version(output[start + found.len()..].chars().next())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_must_stand_on_its_own() {
        assert!(names_version("betterleaks version 1.8.1", "1.8.1"));
        assert!(names_version("lychee 0.24.2\n", "0.24.2"));
        assert!(names_version("v1.8.1-rc", "1.8.1"));
        assert!(!names_version("betterleaks version 1.8.10", "1.8.1"));
        assert!(!names_version("betterleaks version 11.8.1", "1.8.1"));
        assert!(!names_version("1.8.1.2", "1.8.1"));
        assert!(names_version("1.8.10 and 1.8.1", "1.8.1"));
        assert!(!names_version("", "1.8.1"));
    }

    #[test]
    fn a_missing_override_is_refused_as_not_carried_yet() {
        let refused =
            resolve(&BETTERLEAKS, &Overrides::default(), &Cancel::new()).expect_err("no override");
        match refused {
            Fault::NotImplemented(message) => {
                assert!(message.contains("RELKIT_BETTERLEAKS"), "{message}");
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn an_override_that_cannot_run_names_the_executable() {
        let overrides = Overrides {
            betterleaks: Some("relkit-no-such-engine-anywhere".into()),
            lychee: None,
        };
        let refused = resolve(&BETTERLEAKS, &overrides, &Cancel::new()).expect_err("missing");
        let message = refused.to_string();
        assert!(message.starts_with("could not run "), "{message}");
        assert!(
            message.contains("relkit-no-such-engine-anywhere"),
            "{message}"
        );
    }

    #[test]
    fn a_tilde_is_the_home_directory() {
        let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        let Some(home) = std::env::var_os(home) else {
            return;
        };
        assert_eq!(expand_user(Path::new("~")), PathBuf::from(&home));
        assert_eq!(
            expand_user(Path::new("~/bin/engine")),
            PathBuf::from(&home).join("bin/engine")
        );
        assert_eq!(
            expand_user(Path::new("~other/x")),
            PathBuf::from("~other/x")
        );
    }
}
