//! Which executable runs each engine.
//!
//! An operator may name one by `RELKIT_BETTERLEAKS`, `RELKIT_LYCHEE` or
//! `RELKIT_GIT_CLIFF`; it is used when it reports the pinned version. Otherwise the pinned release is provisioned into the
//! engine cache: its official archive, from the cache or downloaded from the release
//! host, is checked against the pinned digest, only the executable is unpacked, and the
//! executable's own pinned digest and reported version are checked before it is used.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use super::download::{self, ATTEMPTS, Network, Received};
use super::unpack::{self, Hashing};
use super::{Asset, BETTERLEAKS, GIT_CLIFF, LYCHEE, Pin};
use crate::fault::Fault;
use crate::process::{self, Cancel, Options, RunError};
use crate::storage::{self, CacheSettings};

/// How long an engine may take to report its version.
pub const VERIFY_TIMEOUT: Duration = Duration::from_secs(30);

/// Executables the operator provided instead of the pinned releases.
#[derive(Debug, Clone, Default)]
pub struct Overrides {
    pub betterleaks: Option<OsString>,
    pub lychee: Option<OsString>,
    pub git_cliff: Option<OsString>,
}

impl Overrides {
    /// The overrides the process environment names.
    pub fn from_env() -> Overrides {
        Overrides::from_lookup(|name| std::env::var_os(name))
    }

    /// The overrides `lookup` names: `RELKIT_` and the engine's name in capitals with
    /// `-` written as `_` (`RELKIT_GIT_CLIFF`), a name a POSIX shell and an ordinary
    /// PowerShell assignment can set. The hyphenated name earlier releases read
    /// (`RELKIT_GIT-CLIFF`) is still honoured when the new one is not set. An empty
    /// value is no override.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<OsString>) -> Overrides {
        let read = |engine: &str| {
            let upper = engine.to_ascii_uppercase();
            [upper.replace('-', "_"), upper]
                .into_iter()
                .find_map(|name| {
                    lookup(&format!("RELKIT_{name}")).filter(|value| !value.is_empty())
                })
        };
        Overrides {
            betterleaks: read(BETTERLEAKS.name),
            lychee: read(LYCHEE.name),
            git_cliff: read(GIT_CLIFF.name),
        }
    }

    fn of(&self, pin: &Pin) -> Option<&OsStr> {
        match pin.name {
            "betterleaks" => self.betterleaks.as_deref(),
            "lychee" => self.lychee.as_deref(),
            "git-cliff" => self.git_cliff.as_deref(),
            _ => None,
        }
    }
}

/// Where an audit's engines come from.
#[derive(Debug, Clone)]
pub struct Provisioning {
    pub overrides: Overrides,
    pub cache: CacheSettings,
    /// Whether a pinned archive missing from the cache may be downloaded.
    pub allow_download: bool,
    pub network: Network,
    /// Where a failed download attempt that another follows is reported.
    pub notices: Notices,
}

impl Provisioning {
    /// The operator's overrides, cache and proxy from the environment, reporting on
    /// standard error as `relkit <command>:`.
    pub fn from_env(allow_download: bool, command: &'static str) -> Provisioning {
        Provisioning {
            overrides: Overrides::from_env(),
            cache: CacheSettings::from_env(),
            allow_download,
            network: Network::from_env(),
            notices: Notices::stderr(command),
        }
    }
}

/// Lines provisioning reports while it goes on, such as a failed download attempt.
#[derive(Clone)]
pub struct Notices(Arc<dyn Fn(&str) + Send + Sync>);

impl Notices {
    /// Each line on standard error after `relkit <command>: `.
    pub fn stderr(command: &'static str) -> Notices {
        Notices::to(move |line| {
            use std::io::Write as _;
            let _ = writeln!(std::io::stderr(), "relkit {command}: {line}");
        })
    }

    /// Each line given to `sink`.
    pub fn to(sink: impl Fn(&str) + Send + Sync + 'static) -> Notices {
        Notices(Arc::new(sink))
    }

    fn say(&self, line: &str) {
        (self.0)(line);
    }
}

impl std::fmt::Debug for Notices {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Notices")
    }
}

/// The verified executables of the two engines an audit runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Engines {
    pub betterleaks: PathBuf,
    pub lychee: PathBuf,
}

/// Resolve both engines at once: each verification is mostly hashing and waiting on its
/// own process or download, so they overlap. The first engine's failure is reported
/// first.
pub fn prepare(
    root: &Path,
    provisioning: &Provisioning,
    cancel: &Cancel,
) -> Result<Engines, Fault> {
    let (betterleaks, lychee) = std::thread::scope(|scope| {
        let lychee = scope.spawn(|| resolve(&LYCHEE, root, provisioning, cancel));
        let betterleaks = resolve(&BETTERLEAKS, root, provisioning, cancel);
        (
            betterleaks,
            lychee.join().expect("the resolving thread does not panic"),
        )
    });
    Ok(Engines {
        betterleaks: betterleaks?,
        lychee: lychee?,
    })
}

/// The verified executable of `pin` for the project at `root`.
pub fn resolve(
    pin: &Pin,
    root: &Path,
    provisioning: &Provisioning,
    cancel: &Cancel,
) -> Result<PathBuf, Fault> {
    let root = storage::checked(root)?;
    if let Some(value) = provisioning.overrides.of(pin) {
        let executable = located(value);
        verify(pin, &executable, cancel)?;
        return Ok(executable);
    }
    let platform = super::platform();
    let Some(asset) = pin.asset(platform) else {
        return Err(Fault::Failed(format!(
            "{} {} has no pinned asset for ('{}', '{}')",
            pin.name, pin.version, platform.0, platform.1
        )));
    };
    provision(pin, asset, &pin.executable(), &root, provisioning, cancel)
}

/// The cached executable of `pin`, unpacked from its verified archive, which is
/// downloaded first when the cache lacks it and downloads are allowed.
fn provision(
    pin: &Pin,
    asset: &Asset,
    executable: &str,
    root: &Path,
    provisioning: &Provisioning,
    cancel: &Cancel,
) -> Result<PathBuf, Fault> {
    let cache = provisioning.cache.cache_root(root);
    storage::checked(&cache)?;
    let directory = cache.join(pin.name).join(pin.version);
    let destination = directory.join(executable);
    let archive = directory.join(asset.filename);
    // A downloaded archive is hashed as it arrives, so it is not read again.
    let mut verified_archive = false;
    if !archive.is_file() {
        if !provisioning.allow_download {
            return Err(Fault::Failed(format!(
                "verified archive for {} {} is not cached at {}",
                pin.name,
                pin.version,
                archive.display()
            )));
        }
        download(pin, asset, root, &directory, &archive, provisioning, cancel)?;
        verified_archive = true;
    }
    // What every run must establish is that this executable is the pinned one, and the
    // pin states that directly; the archive matters only when the executable has to be
    // produced from it, which includes replacing a build the pin superseded.
    let current = if destination.is_file() {
        let observed = unpack::file_sha256(&destination)?;
        if observed != asset.executable_sha256 && !pin.superseded.contains(&observed.as_str()) {
            return Err(Fault::Failed(format!(
                "SHA-256 mismatch for cached executable at {}",
                destination.display()
            )));
        }
        observed == asset.executable_sha256
    } else {
        false
    };
    if !current {
        if !verified_archive {
            let observed = unpack::file_sha256(&archive)?;
            if observed != asset.sha256 {
                return Err(Fault::Failed(format!(
                    "SHA-256 mismatch for cached {}: expected {}, got {observed}",
                    asset.filename, asset.sha256
                )));
            }
        }
        storage::cache_write_path(root, &destination, &provisioning.cache, cancel)?;
        extract(&archive, executable, &destination, asset.executable_sha256)?;
    }
    verify(pin, &destination, cancel)?;
    Ok(destination)
}

/// Download `asset` into the cache as `archive`, refusing one that does not match its
/// pin. Nothing but a verified archive takes the archive's name. A failed attempt is
/// tried again, up to [`ATTEMPTS`] in all; each failure another attempt follows is
/// reported with what it received, and the refusal after the last one says so too.
fn download(
    pin: &Pin,
    asset: &Asset,
    root: &Path,
    directory: &Path,
    archive: &Path,
    provisioning: &Provisioning,
    cancel: &Cancel,
) -> Result<(), Fault> {
    storage::cache_write_path(root, directory, &provisioning.cache, cancel)?;
    std::fs::create_dir_all(directory)
        .map_err(|error| Fault::Failed(format!("{}: {error}", directory.display())))?;
    storage::checked(archive)?;
    let url = provisioning.network.url(&pin.asset_path(asset));
    let fetched = download::retried(
        cancel,
        |_| fetch(pin, asset, directory, &url, provisioning, cancel),
        |number, (problem, received)| {
            provisioning.notices.say(&format!(
                "download of {}, attempt {number} of {ATTEMPTS}, failed: {problem} ({received}); \
                 trying again in {number}s",
                asset.filename
            ));
        },
    );
    let temporary = match fetched {
        Ok(temporary) => temporary,
        Err(None) => return Err(Fault::Interrupted),
        Err(Some((problem, received))) => {
            return Err(Fault::Failed(format!(
                "{problem} ({received}; the last of {ATTEMPTS} attempts)"
            )));
        }
    };
    std::fs::rename(&temporary, archive).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        Fault::Failed(format!("{}: {error}", archive.display()))
    })
}

/// One attempt of [`download`]: `url` into a temporary file of `directory`, checked
/// against the pinned digest as it arrives. The verified file's path, or the problem
/// and what was received; a failed attempt leaves no file. `Err(None)` is an
/// interruption.
fn fetch(
    pin: &Pin,
    asset: &Asset,
    directory: &Path,
    url: &str,
    provisioning: &Provisioning,
    cancel: &Cancel,
) -> Result<PathBuf, Option<(String, Received)>> {
    let mut received = Received::default();
    let suffix = Path::new(asset.filename)
        .extension()
        .map(|extension| format!(".{}", extension.to_string_lossy()))
        .unwrap_or_default();
    let (temporary, file) = temporary_file(directory, &format!("{}-", pin.name), &suffix)
        .map_err(|fault| Some((fault.to_string(), received.clone())))?;
    let stored = (|| {
        let mut hashing = Hashing::new(file);
        provisioning
            .network
            .fetch(url, &mut hashing, &mut received, cancel)?;
        let (file, observed) = hashing
            .finish()
            .map_err(|error| Fault::Failed(format!("{}: {error}", temporary.display())))?;
        drop(file);
        if observed != asset.sha256 {
            return Err(Fault::Failed(format!(
                "SHA-256 mismatch for {}: expected {}, got {observed}",
                asset.filename, asset.sha256
            )));
        }
        Ok(())
    })();
    match stored {
        Ok(()) => Ok(temporary),
        Err(fault) => {
            let _ = std::fs::remove_file(&temporary);
            match fault {
                Fault::Interrupted => Err(None),
                fault => Err(Some((fault.to_string(), received))),
            }
        }
    }
}

/// Unpack the executable of `archive` as `destination`, refusing one whose digest is
/// not `expected` before it takes the cached name.
fn extract(
    archive: &Path,
    executable: &str,
    destination: &Path,
    expected: &str,
) -> Result<(), Fault> {
    let directory = destination
        .parent()
        .expect("the cached executable has a directory");
    let (temporary, mut file) = temporary_file(directory, &format!(".{executable}-"), ".partial")?;
    let unpacked = (|| {
        let digest = unpack::executable(archive, executable, &mut file)?;
        drop(file);
        if digest != expected {
            return Err(Fault::Failed(format!(
                "SHA-256 mismatch for extracted executable at {}",
                destination.display()
            )));
        }
        make_executable(&temporary)?;
        std::fs::rename(&temporary, destination)
            .map_err(|error| Fault::Failed(format!("{}: {error}", destination.display())))
    })();
    if unpacked.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    unpacked
}

fn temporary_file(directory: &Path, prefix: &str, suffix: &str) -> Result<(PathBuf, File), Fault> {
    storage::make_unique_file(directory, prefix, suffix)
        .map_err(|error| Fault::Failed(format!("{}: {error}", directory.display())))
}

#[cfg(unix)]
pub(crate) fn make_executable(path: &Path) -> Result<(), Fault> {
    use std::os::unix::fs::PermissionsExt;
    let failed = |error: std::io::Error| Fault::Failed(format!("{}: {error}", path.display()));
    let mode = std::fs::metadata(path)
        .map_err(failed)?
        .permissions()
        .mode();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode | 0o111)).map_err(failed)
}

#[cfg(not(unix))]
pub(crate) fn make_executable(_path: &Path) -> Result<(), Fault> {
    Ok(())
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
mod tests;
