//! The cache of pinned relkit builds, shared by the sh and PowerShell wrappers and by
//! relkit itself.
//!
//! An entry is `<cache>/<sha256>/relkit` (`relkit.exe` on Windows), named by the digest
//! of the release archive it was unpacked from, and it is valid only once that
//! executable exists: an empty `<sha256>/` left by a run killed before it published is
//! not an entry. The cache root is per user:
//!
//! - Linux and other Unix systems: `${XDG_CACHE_HOME:-$HOME/.cache}/relkit/bin`;
//! - macOS: `~/Library/Caches/relkit/bin`;
//! - Windows: `%LOCALAPPDATA%\relkit\bin`.
//!
//! A run downloads and unpacks into its own `<cache>/.partial/<unique>/` and publishes
//! by creating the entry's name as a hard link to the unpacked file. Creating a name
//! fails when the name exists, so nothing is ever written over an entry: a running
//! relkit keeps its file (Windows holds it, a Unix inode stays), and of two runs that
//! publish one entry at once the loser drops its copy and uses the winner's. An entry
//! never changes, because its name is the digest of what it came from.
//!
//! The archive is kept beside the executable ([`Staging::keep`]). A run whose own cache is
//! empty, such as one in an isolated profile, can name this cache in
//! `RELKIT_PINNED_CACHE` and gets the build without the network ([`shared_archive`]). It
//! takes the archive, never the executable: only the archive can be checked against the
//! pin.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io;
use std::path::{Path, PathBuf};

use crate::engines::provision::make_executable;
use crate::engines::unpack;
use crate::fault::Fault;
use crate::pin::Asset;
use crate::storage;

/// The directory runs stage in, below the cache root.
pub const PARTIAL: &str = ".partial";

/// The operating systems whose cache roots differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    /// Linux and every other Unix system but macOS: the XDG base directories.
    Linux,
    MacOs,
    Windows,
}

impl System {
    pub fn current() -> System {
        if cfg!(windows) {
            System::Windows
        } else if cfg!(target_os = "macos") {
            System::MacOs
        } else {
            System::Linux
        }
    }

    /// The name of relkit's executable on this system.
    pub fn executable(self) -> &'static str {
        match self {
            System::Windows => "relkit.exe",
            System::Linux | System::MacOs => "relkit",
        }
    }
}

/// The cache root on `system`, with `variable` reading the environment. An empty
/// variable counts as unset, as `${VAR:-default}` reads it in the sh wrapper; a
/// relative `XDG_CACHE_HOME` is ignored, as the XDG specification asks.
pub fn root_for(
    system: System,
    variable: impl Fn(&str) -> Option<OsString>,
) -> Result<PathBuf, Fault> {
    let set = |name: &str| variable(name).filter(|value| !value.is_empty());
    let required = |name: &str| {
        set(name).map(PathBuf::from).ok_or_else(|| {
            Fault::Failed(format!(
                "{name} is not set, so relkit has no cache for its pinned builds"
            ))
        })
    };
    Ok(match system {
        System::Windows => required("LOCALAPPDATA")?.join("relkit").join("bin"),
        System::MacOs => required("HOME")?
            .join("Library")
            .join("Caches")
            .join("relkit")
            .join("bin"),
        System::Linux => match set("XDG_CACHE_HOME").map(PathBuf::from) {
            Some(base) if base.is_absolute() => base.join("relkit").join("bin"),
            _ => required("HOME")?.join(".cache").join("relkit").join("bin"),
        },
    })
}

/// The cache root of this system and environment.
pub fn root() -> Result<PathBuf, Fault> {
    root_for(System::current(), |name| std::env::var_os(name))
}

/// The entry for the archive whose digest is `sha256`, below `root`.
pub fn entry(root: &Path, sha256: &str) -> PathBuf {
    root.join(sha256).join(System::current().executable())
}

/// Whether the entry for `sha256` below `root` is published.
pub fn is_published(root: &Path, sha256: &str) -> bool {
    entry(root, sha256).is_file()
}

/// Whether `executable` is an entry of the cache at `root`: its canonical path is
/// `<root>/<64 hex digits>/relkit[.exe]` with `root` canonical too, so a link or
/// junction on the way to either does not decide. A path that cannot be resolved is
/// not an entry.
pub fn is_entry(executable: &Path, root: &Path) -> bool {
    let (Ok(executable), Ok(root)) = (dunce::canonicalize(executable), dunce::canonicalize(root))
    else {
        return false;
    };
    let named = executable
        .file_name()
        .is_some_and(|name| name == System::current().executable());
    let Some(directory) = executable.parent() else {
        return false;
    };
    let digest = directory
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(is_digest);
    named && digest && directory.parent() == Some(root.as_path())
}

/// Whether this process runs a cache entry: a pinned build, which runs itself and
/// never hands its command to another relkit. The path decides, not an environment
/// variable, so the answer does not leak into the processes it starts.
pub fn running_from_cache() -> bool {
    match (std::env::current_exe(), root()) {
        (Ok(executable), Ok(root)) => is_entry(&executable, &root),
        _ => false,
    }
}

/// Check the archive at `archive` against `asset`: its size before its digest, so a
/// download cut short reads as one.
pub fn verify(archive: &Path, asset: &Asset) -> Result<(), Fault> {
    let size = std::fs::metadata(archive)
        .map_err(|error| Fault::Failed(format!("{}: {error}", archive.display())))?
        .len();
    if size != asset.size {
        return Err(Fault::Failed(format!(
            "{} is {size} bytes where the pin names {}: the download was cut short or \
             is not the pinned archive",
            asset.file, asset.size
        )));
    }
    let observed = unpack::file_sha256(archive)?;
    if observed != asset.sha256 {
        return Err(Fault::Failed(format!(
            "SHA-256 mismatch for {}: the pin names {}, the archive has {observed}",
            asset.file, asset.sha256
        )));
    }
    Ok(())
}

/// Another binary cache, only read, whose archive of the pinned build stands in for a
/// download.
pub const PINNED_CACHE: &str = "RELKIT_PINNED_CACHE";

/// The archive of `asset` that the cache `named`, the value of [`PINNED_CACHE`], keeps.
/// Nothing vouches for it until [`verify`] has.
pub fn shared_archive(named: Option<OsString>, asset: &Asset) -> Option<PathBuf> {
    let root = named.filter(|value| !value.is_empty())?;
    let archive = Path::new(&root).join(&asset.sha256).join(&asset.file);
    archive.is_file().then_some(archive)
}

/// Remove what runs killed more than `age` ago left below `<root>/.partial/`: a live
/// run's directory is younger. A link is never followed or removed, and what cannot be
/// removed, such as a directory Windows still holds, is left for a later run.
pub fn sweep_stale(root: &Path, age: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(root.join(PARTIAL)) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let Ok(metadata) = entry.path().symlink_metadata() else {
            continue;
        };
        let stale = metadata
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|elapsed| elapsed > age);
        if !stale || metadata.file_type().is_symlink() {
            continue;
        }
        let _ = if metadata.is_dir() {
            std::fs::remove_dir_all(entry.path())
        } else {
            std::fs::remove_file(entry.path())
        };
    }
}

fn is_digest(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// What publishing found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Published {
    /// This run created the entry.
    Created(PathBuf),
    /// Another run had published it first; this run's copy was not used.
    Existing(PathBuf),
}

impl Published {
    pub fn path(&self) -> &Path {
        match self {
            Published::Created(path) | Published::Existing(path) => path,
        }
    }
}

/// One run's private directory below `<cache>/.partial/`, removed when dropped.
#[derive(Debug)]
pub struct Staging {
    directory: PathBuf,
}

impl Staging {
    /// A new directory of its own below `<root>/.partial/`.
    pub fn create(root: &Path) -> Result<Staging, Fault> {
        let partial = root.join(PARTIAL);
        std::fs::create_dir_all(&partial)
            .map_err(|error| Fault::Failed(format!("{}: {error}", partial.display())))?;
        let directory = storage::make_unique_directory(&partial, "run-")
            .map_err(|error| Fault::Failed(format!("{}: {error}", partial.display())))?;
        Ok(Staging { directory })
    }

    pub fn path(&self) -> &Path {
        &self.directory
    }

    /// Check the archive at `archive` against `asset` ([`verify`]) and unpack its
    /// executable from where the release puts it into this directory ([`Self::extract`]).
    /// Returns the unpacked executable.
    pub fn unpack(&self, archive: &Path, asset: &Asset) -> Result<PathBuf, Fault> {
        verify(archive, asset)?;
        self.extract(archive, asset)
    }

    /// Unpack the executable of the archive at `archive`, already checked against
    /// `asset`, from where the release puts it into this directory.
    pub fn extract(&self, archive: &Path, asset: &Asset) -> Result<PathBuf, Fault> {
        let executable = System::current().executable();
        let member = asset.member(executable);
        let staged = self.directory.join(executable);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o644);
        let mut file = options
            .open(&staged)
            .map_err(|error| Fault::Failed(format!("{}: {error}", staged.display())))?;
        unpack::member(archive, &member, |name| name == member, &mut file)?;
        drop(file);
        make_executable(&staged)?;
        Ok(staged)
    }

    /// Keep `archive`, checked against `asset` and in this directory, beside the entry it
    /// is about to be published as. The entry works without it, so a failure is no error.
    pub fn keep(&self, archive: &Path, root: &Path, asset: &Asset) {
        let kept = root.join(&asset.sha256).join(&asset.file);
        if let Some(directory) = kept.parent()
            && std::fs::create_dir_all(directory).is_ok()
        {
            let _ = std::fs::hard_link(archive, &kept);
        }
    }

    /// Publish `staged`, a file of this directory, as the entry for `sha256` below
    /// `root`, and remove this directory. The entry's name is only ever created; when it
    /// exists already, it is left exactly as it is and returned.
    pub fn publish(self, staged: &Path, root: &Path, sha256: &str) -> Result<Published, Fault> {
        if !is_digest(sha256) {
            return Err(Fault::Failed(format!(
                "`{sha256}` is not a SHA-256 digest in lowercase hexadecimal"
            )));
        }
        let entry = entry(root, sha256);
        let directory = entry.parent().expect("an entry has a directory");
        std::fs::create_dir_all(directory)
            .map_err(|error| Fault::Failed(format!("{}: {error}", directory.display())))?;
        match std::fs::hard_link(staged, &entry) {
            Ok(()) => Ok(Published::Created(entry)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                Ok(Published::Existing(entry))
            }
            Err(error) => Err(Fault::Failed(format!(
                "could not publish {}: {error}",
                entry.display()
            ))),
        }
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        // What cannot be removed, such as a file another process still holds open on
        // Windows, stays behind as a stale `.partial` entry; it is never an entry.
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

#[cfg(test)]
mod tests;
