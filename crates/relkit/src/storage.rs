//! Service directories relkit owns inside a repository, and the temporary workspaces a
//! run writes there and removes again.
//!
//! This is ownership checking, not a sandbox: a service path must not pass through a
//! link, junction or hard link, and must stay inside the project. A workspace removes
//! only what it recorded writing, exactly as it was recorded; anything added, replaced,
//! rewritten or linked since is kept, and a workspace that cannot be emptied is reported
//! and left in place.

use std::collections::btree_map::Entry as Slot;
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use crate::fault::Fault;
use crate::git::{self, Unfinished};
use crate::process::Cancel;

/// What a directory entry is, read without following it, in the classes the reference's
/// `lstat` gives: on Windows only a symlink reparse point is a symlink, and a junction or
/// another name-surrogate reparse point is a link of its own kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    Missing,
    File,
    Directory,
    Symlink,
    OtherLink,
    Other,
}

/// The entry at `path`, not followed.
pub fn entry(path: &Path) -> io::Result<Entry> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Entry::Missing),
        Err(error) => return Err(error),
    };
    let kind = metadata.file_type();
    Ok(if kind.is_symlink() {
        link_kind(path)?
    } else if kind.is_dir() {
        Entry::Directory
    } else if kind.is_file() {
        Entry::File
    } else {
        Entry::Other
    })
}

/// In a unit test, make `link` lead to the directory `target` as a host lets any user do
/// it: a symlink, or on Windows a junction, which needs no privilege where a symlink does.
#[cfg(all(test, unix))]
pub fn link_directory(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).expect("symlink");
}

#[cfg(all(test, windows))]
pub fn link_directory(target: &Path, link: &Path) {
    // mklink reads a part of a path after a forward slash as an option.
    let native = |path: &Path| path.to_string_lossy().replace('/', "\\");
    let status = std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(native(link))
        .arg(native(target))
        .stdout(std::process::Stdio::null())
        .status()
        .expect("cmd");
    assert!(status.success(), "mklink /J failed");
}

#[cfg(unix)]
fn link_kind(_path: &Path) -> io::Result<Entry> {
    Ok(Entry::Symlink)
}

#[cfg(windows)]
fn link_kind(path: &Path) -> io::Result<Entry> {
    Ok(
        if platform::reparse_tag(path)? == platform::IO_REPARSE_TAG_SYMLINK {
            Entry::Symlink
        } else {
            Entry::OtherLink
        },
    )
}

/// Whether two existing entries are one file, through a hard link too, as Python's
/// `os.path.samefile` compares them; a missing or unreadable entry is no file. A link is
/// not followed on Windows, so pass resolved paths.
pub fn same_file(first: &Path, second: &Path) -> bool {
    match (platform::identity(first), platform::identity(second)) {
        (Ok(first), Ok(second)) => first == second,
        _ => false,
    }
}

pub use platform::Identity;

/// The identity of the file at `path`, which a file put in its place does not share.
pub fn identity(path: &Path) -> io::Result<Identity> {
    platform::identity(path)
}

/// How often a rename Windows refuses for a moment is tried, and the first pause.
const REPLACE_ATTEMPTS: u32 = 6;
const REPLACE_BACKOFF: Duration = Duration::from_millis(50);

/// Write `bytes` to the service path `path` so that a reader finds its old contents or
/// all of the new: into a new file beside it named `prefix` and a random suffix, synced
/// to disk, then renamed over it. A scanner opening the new file is enough for Windows
/// to refuse the rename for a moment, so a refused rename is retried briefly. The new
/// file does not outlive a failure.
pub fn atomic_write(path: &Path, prefix: &str, bytes: &[u8]) -> Result<(), Fault> {
    use std::io::Write as _;
    let path = checked(path)?;
    let parent = path
        .parent()
        .ok_or_else(|| Fault::Failed(format!("{}: no parent directory", path.display())))?;
    std::fs::create_dir_all(parent).map_err(storage_error(parent))?;
    let (temporary, mut file) =
        make_unique_file(parent, prefix, "").map_err(storage_error(parent))?;
    let synced = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let outcome = synced
        .map_err(storage_error(&temporary))
        .and_then(|()| checked(&path).map(drop))
        .and_then(|()| replace(&temporary, &path).map_err(storage_error(&path)));
    if outcome.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    outcome
}

fn replace(temporary: &Path, path: &Path) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        match std::fs::rename(temporary, path) {
            Err(error)
                if error.kind() == io::ErrorKind::PermissionDenied
                    && attempt + 1 < REPLACE_ATTEMPTS =>
            {
                attempt += 1;
                std::thread::sleep(REPLACE_BACKOFF * attempt);
            }
            done => return done,
        }
    }
}

// Directories this process already inspected. A repository has a handful of ancestors
// and thousands of service paths beneath them; asking again about a directory already
// inspected tells nothing new. A missing path or a file is asked about every time: one
// may appear, the other may gain a hard link.
static VERIFIED: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

/// `path` made absolute and normalised as Python's `os.path.abspath` makes it.
pub fn abspath(path: &Path) -> io::Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    let mut normal = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if normal.parent().is_some() {
                    normal.pop();
                }
            }
            other => normal.push(other),
        }
    }
    Ok(normal)
}

/// The one spelling of a release root: [`abspath`], then on Windows without the `\\?\`
/// prefix and with an upper-case drive letter. No link is resolved. A release writes
/// this spelling into its plan, lock and receipts and compares a stored root after the
/// same step, so `c:/x`, `C:\x` and `\\?\C:\x` name one checkout. Off Windows the
/// absolute path is kept as it is.
pub fn root_spelling(path: &Path) -> io::Result<PathBuf> {
    let absolute = abspath(path)?;
    Ok(if cfg!(windows) {
        PathBuf::from(windows_root_spelling(
            &dunce::simplified(&absolute).to_string_lossy(),
        ))
    } else {
        absolute
    })
}

/// An absolute Windows path with its drive letter in upper case.
fn windows_root_spelling(path: &str) -> String {
    let mut characters = path.chars();
    match (characters.next(), characters.next()) {
        (Some(drive), Some(':')) if drive.is_ascii_alphabetic() => {
            format!("{}{}", drive.to_ascii_uppercase(), &path[1..])
        }
        _ => path.to_owned(),
    }
}

/// `path`, refused when it or an ancestor is a link or junction, or it is a hard-linked
/// file: a service path relkit writes or removes must be the one it names.
pub fn checked(path: &Path) -> Result<PathBuf, Fault> {
    let path =
        abspath(path).map_err(|error| Fault::Failed(format!("{}: {error}", path.display())))?;
    let mut ancestors: Vec<&Path> = path.ancestors().collect();
    ancestors.reverse();
    for item in ancestors {
        if VERIFIED
            .lock()
            .expect("the verified set")
            .as_ref()
            .is_some_and(|verified| verified.contains(item))
        {
            continue;
        }
        let found =
            entry(item).map_err(|error| Fault::Failed(format!("{}: {error}", item.display())))?;
        match found {
            Entry::Missing => {}
            Entry::Symlink | Entry::OtherLink => {
                return Err(Fault::Failed(format!(
                    "service path contains a link or junction: {}",
                    item.display()
                )));
            }
            Entry::File => {
                let links = platform::links(item)
                    .map_err(|error| Fault::Failed(format!("{}: {error}", item.display())))?;
                if links != 1 {
                    return Err(Fault::Failed(format!(
                        "service path is hard-linked: {}",
                        item.display()
                    )));
                }
            }
            Entry::Directory => {
                VERIFIED
                    .lock()
                    .expect("the verified set")
                    .get_or_insert_with(HashSet::new)
                    .insert(item.to_path_buf());
            }
            Entry::Other => {}
        }
    }
    Ok(path)
}

/// `path`, checked, refused unless it lies strictly inside `root`.
pub fn inside(root: &Path, path: &Path) -> Result<PathBuf, Fault> {
    let root = checked(root)?;
    let path = checked(path)?;
    if !path.starts_with(&root) || path == root {
        return Err(Fault::Failed(format!(
            "service path must stay inside the project: {}",
            path.display()
        )));
    }
    Ok(path)
}

/// The project-local cache when the project does not set another.
pub const LOCAL_CACHE: &str = ".cache/release-kit";

/// The directory relkit keeps its service files in for the repository at `root`:
/// `.git/relkit`, or in a linked worktree, whose `.git` is a file and whose Git
/// directory belongs to another checkout, the project's ignored `.cache/release-kit`.
pub fn service_root(root: &Path, cancel: &Cancel) -> Result<PathBuf, Fault> {
    let root = checked(root)?;
    let metadata = root.join(".git");
    if metadata.is_dir() {
        return inside(&root, &metadata.join("relkit"));
    }
    let local = inside(&root, &root.join(".cache").join("release-kit"))?;
    require_ignored(
        &root,
        &format!("{LOCAL_CACHE}/"),
        &format!("ignore {LOCAL_CACHE}/ in this project before using local storage"),
        cancel,
    )?;
    Ok(local)
}

/// Where the engine cache is and which outside location the operator approved.
#[derive(Debug, Clone, Default)]
pub struct CacheSettings {
    /// `RELKIT_CACHE_DIR`: the cache, relative to the project when not absolute.
    pub cache_dir: Option<PathBuf>,
    /// `RELKIT_APPROVED_EXTERNAL_CACHE`: the one absolute cache outside the project
    /// relkit may write to.
    pub approved_external: Option<PathBuf>,
}

impl CacheSettings {
    pub fn from_env() -> CacheSettings {
        CacheSettings {
            cache_dir: std::env::var_os("RELKIT_CACHE_DIR").map(PathBuf::from),
            approved_external: std::env::var_os("RELKIT_APPROVED_EXTERNAL_CACHE")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
        }
    }

    /// The engine cache of the project at `root`: `RELKIT_CACHE_DIR`, relative to the
    /// project when not absolute, else the project's `.cache/release-kit`.
    pub fn cache_root(&self, root: &Path) -> PathBuf {
        match &self.cache_dir {
            Some(configured) if configured.is_absolute() => configured.clone(),
            Some(configured) => root.join(configured),
            None => root.join(".cache").join("release-kit"),
        }
    }

    /// Whether the cache lies outside the project at `root` and the operator did not
    /// approve writing there by its exact absolute path.
    pub fn unapproved_external(&self, root: &Path) -> Result<bool, Fault> {
        let root = checked(root)?;
        let cache = checked(&self.cache_root(&root))?;
        if cache.starts_with(&root) {
            return Ok(false);
        }
        let approved = match &self.approved_external {
            Some(approved) if approved.is_absolute() => Some(checked(approved)?),
            _ => None,
        };
        Ok(approved.as_ref() != Some(&cache))
    }
}

/// `path`, when relkit may write it as part of the engine cache: inside the configured
/// cache, and either inside the project with the cache ignored by Git or in the one
/// outside location the operator approved by its exact path. An inherited cache
/// location is not by itself permission to write outside the project.
pub fn cache_write_path(
    root: &Path,
    path: &Path,
    settings: &CacheSettings,
    cancel: &Cancel,
) -> Result<PathBuf, Fault> {
    let root = checked(root)?;
    let path = checked(path)?;
    let cache = checked(&settings.cache_root(&root))?;
    if !path.starts_with(&cache) {
        return Err(Fault::failed("write escaped the configured cache"));
    }
    if path != root
        && path.starts_with(&root)
        && let Ok(relative) = cache.strip_prefix(&root)
    {
        if root.join(".git").exists() {
            let mut spelled = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            spelled.push('/');
            require_ignored(
                &root,
                &spelled,
                "ignore the project-local release-kit cache before provisioning engines",
                cancel,
            )?;
        }
        return Ok(path);
    }
    if settings.unapproved_external(&root)? {
        return Err(Fault::failed(
            "external cache writes need explicit approval of its exact absolute path via \
             RELKIT_APPROVED_EXTERNAL_CACHE, or unset RELKIT_CACHE_DIR to use project storage",
        ));
    }
    Ok(path)
}

/// How long `git check-ignore` may take.
const CHECK_IGNORE_TIMEOUT: Duration = Duration::from_secs(30);

/// Refuse unless Git ignores `relative` in the repository at `root`. Git's own failure is
/// named as such: telling the operator to ignore a path Git could not even look at sends
/// them to fix the wrong thing.
fn require_ignored(
    root: &Path,
    relative: &str,
    not_ignored: &str,
    cancel: &Cancel,
) -> Result<(), Fault> {
    let output = git::run_bounded(
        git::command(root, &["check-ignore", "-q", "--", relative]),
        None,
        CHECK_IGNORE_TIMEOUT,
        cancel,
        |error| match error {
            Unfinished::TimedOut => format!(
                "git check-ignore timed out after {}s in {}",
                CHECK_IGNORE_TIMEOUT.as_secs(),
                root.display()
            ),
            Unfinished::CouldNotRun(error) => format!("Git command could not run: {error}"),
        },
    )?;
    match output.code {
        0 => Ok(()),
        1 => Err(Fault::failed(not_ignored)),
        code => Err(Fault::Failed(format!(
            "Git could not check whether {relative} is ignored (git check-ignore exit {code}: {})",
            output.message("no message")
        ))),
    }
}

/// How old a workspace is before it counts as left by an earlier run: a younger one may
/// belong to a run still going on.
const LEFTOVER_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// The workspaces earlier runs left below a repository's service root.
#[derive(Debug, PartialEq, Eq)]
pub struct Leftovers {
    /// The directory that holds them.
    pub directory: PathBuf,
    pub count: usize,
    /// When the oldest was last changed.
    pub oldest: SystemTime,
}

/// What earlier runs left in the `tmp` of the service root of the repository at `root`,
/// at `now`, or None. Only read, and only that directory's own entries: what cannot be
/// read is no reason to fail the command that asks.
pub fn leftovers(root: &Path, now: SystemTime) -> Option<Leftovers> {
    let metadata = root.join(".git");
    let service = if metadata.is_dir() {
        metadata.join("relkit")
    } else {
        root.join(".cache").join("release-kit")
    };
    let directory = service.join("tmp");
    let old: Vec<SystemTime> = std::fs::read_dir(&directory)
        .ok()?
        .flatten()
        .filter_map(|child| child.metadata().ok())
        .filter(std::fs::Metadata::is_dir)
        .filter_map(|metadata| metadata.modified().ok())
        .filter(|modified| {
            now.duration_since(*modified)
                .is_ok_and(|age| age > LEFTOVER_AGE)
        })
        .collect();
    Some(Leftovers {
        directory,
        count: old.len(),
        oldest: old.into_iter().min()?,
    })
}

/// The variables that point every scratch and cache location a child may honour at
/// `path`, which relkit owns.
pub fn confinement(path: &Path) -> Result<Vec<(&'static str, OsString)>, Fault> {
    let local = checked(path)?.into_os_string();
    let mut variables: Vec<(&'static str, OsString)> = [
        "TMP",
        "TEMP",
        "TMPDIR",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
        "XDG_DATA_HOME",
    ]
    .into_iter()
    .map(|name| (name, local.clone()))
    .collect();
    variables.push(("PYTHONDONTWRITEBYTECODE", "1".into()));
    variables.push(("GH_NO_UPDATE_NOTIFIER", "1".into()));
    Ok(variables)
}

/// A temporary directory of one run, below the service root's `tmp`, and what the run
/// wrote into it. Only what was recorded before a consumer ran is eligible for removal.
#[derive(Debug)]
pub struct Workspace {
    path: PathBuf,
    identity: platform::Identity,
    /// Files this run wrote, by their path relative to the workspace, as recorded.
    written: BTreeMap<PathBuf, platform::State>,
    directories: BTreeMap<PathBuf, platform::Identity>,
    /// Directories made only to be a child's temporary directory.
    scratches: BTreeMap<PathBuf, platform::Identity>,
    retain_scratch: bool,
}

fn storage_error(path: &Path) -> impl FnOnce(io::Error) -> Fault + '_ {
    move |error| Fault::Failed(format!("{}: {error}", path.display()))
}

impl Workspace {
    /// A new, empty workspace named `prefix` and a random suffix.
    pub fn create(root: &Path, prefix: &str, cancel: &Cancel) -> Result<Workspace, Fault> {
        let parent = service_root(root, cancel)?.join("tmp");
        let parent = checked(&parent)?;
        std::fs::create_dir_all(&parent).map_err(storage_error(&parent))?;
        let path = make_unique_directory(&parent, prefix).map_err(storage_error(&parent))?;
        let identity = platform::identity(&path).map_err(storage_error(&path))?;
        Ok(Workspace {
            path,
            identity,
            written: BTreeMap::new(),
            directories: BTreeMap::new(),
            scratches: BTreeMap::new(),
            retain_scratch: false,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `relative` below the workspace, refused if it would leave it.
    pub fn child(&self, relative: &str) -> Result<PathBuf, Fault> {
        inside(&self.path, &self.path.join(relative))
    }

    fn relative(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.path)
            .expect("checked inside the workspace")
            .to_path_buf()
    }

    fn remember_parents(&mut self, target: &Path) -> Result<(), Fault> {
        for parent in target.ancestors() {
            if parent == self.path {
                break;
            }
            if parent.is_dir()
                && let Slot::Vacant(slot) = self.directories.entry(self.relative(parent))
            {
                slot.insert(platform::identity(parent).map_err(storage_error(parent))?);
            }
        }
        Ok(())
    }

    /// Record a directory this run made, with its parents in the workspace.
    pub fn remember_directory(&mut self, path: &Path) -> Result<(), Fault> {
        let target = inside(&self.path, path)?;
        self.remember_parents(&target)
    }

    /// Record a file or a tree this run has just written, without reading a file back.
    /// Each file is made read-only and recorded by its own entry, so cleanup removes it
    /// only while it is still exactly that file: a rewrite first has to change its mode,
    /// a replacement is another file, and an added hard link raises its link count.
    pub fn remember_written(&mut self, path: &Path) -> Result<(), Fault> {
        let target = inside(&self.path, path)?;
        let parent = target.parent().unwrap_or(&self.path).to_path_buf();
        self.remember_parents(&parent)?;
        let mut pending = vec![target];
        while let Some(item) = pending.pop() {
            let item = inside(&self.path, &item)?;
            let relative = self.relative(&item);
            match entry(&item).map_err(storage_error(&item))? {
                Entry::Directory => {
                    if let Slot::Vacant(slot) = self.directories.entry(relative) {
                        slot.insert(platform::identity(&item).map_err(storage_error(&item))?);
                    }
                    for child in std::fs::read_dir(&item).map_err(storage_error(&item))? {
                        pending.push(child.map_err(storage_error(&item))?.path());
                    }
                }
                Entry::File => {
                    if let Slot::Vacant(slot) = self.written.entry(relative) {
                        platform::set_read_only(&item, true).map_err(storage_error(&item))?;
                        slot.insert(platform::state(&item).map_err(storage_error(&item))?);
                    }
                }
                _ => {
                    return Err(Fault::Failed(format!(
                        "written tree holds an entry that is not a file: {}",
                        item.display()
                    )));
                }
            }
        }
        Ok(())
    }

    /// Declare a directory this run made only to be a child's temporary directory:
    /// nothing in it is meant to outlive the run, so a successful run discards it whole.
    pub fn scratch(&mut self, path: &Path) -> Result<(), Fault> {
        let target = inside(&self.path, path)?;
        let identity = platform::identity(&target).map_err(storage_error(&target))?;
        let relative = self.relative(&target);
        self.scratches.insert(relative, identity);
        Ok(())
    }

    /// Keep the children's scratch as their diagnostic: a run reported incomplete.
    pub fn retain_scratch(&mut self) {
        self.retain_scratch = true;
    }

    /// Remove what this run recorded, and the workspace when that empties it. Returns
    /// whether the workspace is gone.
    pub fn cleanup(&self, discard_scratch: bool) -> Result<bool, Fault> {
        checked(&self.path)?;
        if platform::identity(&self.path).map_err(storage_error(&self.path))? != self.identity {
            return Err(Fault::failed(
                "temporary directory identity changed; refusing cleanup",
            ));
        }
        if discard_scratch && !self.retain_scratch {
            for (relative, expected) in &self.scratches {
                let item = inside(&self.path, &self.path.join(relative))?;
                // A replaced directory is another one; only what this run made is its own.
                if item.is_dir() && platform::identity(&item).ok().as_ref() == Some(expected) {
                    discard_contents(&item).map_err(storage_error(&item))?;
                    remove(&item, true).map_err(storage_error(&item))?;
                }
            }
        }
        for (relative, expected) in &self.written {
            let item = inside(&self.path, &self.path.join(relative))?;
            let observed = match platform::state(&item) {
                Ok(observed) => observed,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(storage_error(&item)(error)),
            };
            if &observed == expected {
                // Windows refuses to remove a read-only file; it was just confirmed to be
                // the recorded file and not a link.
                platform::set_read_only(&item, false).map_err(storage_error(&item))?;
                std::fs::remove_file(&item).map_err(storage_error(&item))?;
            }
        }
        let mut directories: Vec<_> = self.directories.iter().collect();
        directories.sort_by_key(|(relative, _)| std::cmp::Reverse(relative.components().count()));
        for (relative, expected) in directories {
            let item = inside(&self.path, &self.path.join(relative))?;
            if item.is_dir()
                && platform::identity(&item).ok().as_ref() == Some(expected)
                && is_empty(&item).map_err(storage_error(&item))?
            {
                std::fs::remove_dir(&item).map_err(storage_error(&item))?;
            }
        }
        if !is_empty(&self.path).map_err(storage_error(&self.path))? {
            return Ok(false);
        }
        std::fs::remove_dir(&self.path).map_err(storage_error(&self.path))?;
        Ok(true)
    }

    /// End the workspace after the work that used it ended with `failure`. Scratch is
    /// discarded only after a success: a failure keeps a child's temporary files as the
    /// diagnostic they are. After an unconfirmed process cleanup nothing is touched.
    /// Whatever stays is reported.
    pub fn finish(self, failure: Option<&Fault>) {
        let clean = match failure {
            Some(Fault::CleanupUnconfirmed(_)) => false,
            _ => self.cleanup(failure.is_none()).unwrap_or(false),
        };
        if !clean {
            eprintln!(
                "relkit: retained unowned or changed temporary files: {}",
                self.path.display()
            );
        }
    }
}

fn is_empty(path: &Path) -> io::Result<bool> {
    Ok(std::fs::read_dir(path)?.next().is_none())
}

/// A new directory below `parent` named `prefix` and eight random characters, readable
/// by its owner only.
pub fn make_unique_directory(parent: &Path, prefix: &str) -> io::Result<PathBuf> {
    unique(parent, prefix, "", |path| {
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(path)
    })
    .map(|(path, ())| path)
}

/// A new file below `parent` named `prefix`, eight random characters and `suffix`,
/// readable and writable by its owner only, open for writing.
pub fn make_unique_file(
    parent: &Path,
    prefix: &str,
    suffix: &str,
) -> io::Result<(PathBuf, std::fs::File)> {
    unique(parent, prefix, suffix, |path| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(path)
    })
}

/// Create an entry with `create` under the first unused random name.
fn unique<T>(
    parent: &Path,
    prefix: &str,
    suffix: &str,
    mut create: impl FnMut(&Path) -> io::Result<T>,
) -> io::Result<(PathBuf, T)> {
    const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_";
    let state = std::collections::hash_map::RandomState::new();
    for attempt in 0u32..100 {
        let mut hasher = state.build_hasher();
        hasher.write_u32(attempt);
        hasher.write_u32(std::process::id());
        let mut value = hasher.finish();
        let mut name = String::from(prefix);
        for _ in 0..8 {
            name.push(char::from(LETTERS[(value % LETTERS.len() as u64) as usize]));
            value /= LETTERS.len() as u64;
        }
        name.push_str(suffix);
        let path = parent.join(name);
        match create(&path) {
            Ok(created) => return Ok((path, created)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no unused temporary name",
    ))
}

/// Remove one entry, clearing the read-only bit Windows refuses to remove through. A
/// run that built a Git repository leaves its objects read-only, as Git writes them.
fn remove(path: &Path, directory: bool) -> io::Result<()> {
    let action = |path: &Path| {
        if directory {
            std::fs::remove_dir(path)
        } else {
            std::fs::remove_file(path)
        }
    };
    match action(path) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            platform::set_read_only(path, false)?;
            action(path)
        }
        other => other,
    }
}

/// Empty a directory this run owns whole, never following a link or junction: every
/// entry is classified from its own entry, and a link is removed as the link it is.
fn discard_contents(path: &Path) -> io::Result<()> {
    for child in std::fs::read_dir(path)? {
        let child = child?.path();
        match entry(&child)? {
            Entry::Missing => {}
            Entry::Symlink | Entry::OtherLink => {
                remove(&child, platform::is_directory_link(&child)?)?
            }
            Entry::Directory => {
                discard_contents(&child)?;
                remove(&child, true)?;
            }
            Entry::File | Entry::Other => remove(&child, false)?,
        }
    }
    Ok(())
}

#[cfg(unix)]
mod platform {
    use std::io;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::Path;

    /// Device, inode and permission bits.
    pub type Identity = [u64; 3];
    /// What a written file's own entry says: device, inode, mode, size, modification and
    /// change times, link count.
    pub type State = [i128; 7];

    pub fn identity(path: &Path) -> io::Result<Identity> {
        let metadata = std::fs::metadata(path)?;
        Ok([
            metadata.dev(),
            metadata.ino(),
            u64::from(metadata.mode() & 0o7777),
        ])
    }

    pub fn state(path: &Path) -> io::Result<State> {
        let metadata = std::fs::symlink_metadata(path)?;
        let nanoseconds =
            |seconds: i64, nanos: i64| i128::from(seconds) * 1_000_000_000 + i128::from(nanos);
        Ok([
            i128::from(metadata.dev()),
            i128::from(metadata.ino()),
            i128::from(metadata.mode()),
            i128::from(metadata.size()),
            nanoseconds(metadata.mtime(), metadata.mtime_nsec()),
            nanoseconds(metadata.ctime(), metadata.ctime_nsec()),
            i128::from(metadata.nlink()),
        ])
    }

    pub fn links(path: &Path) -> io::Result<u64> {
        Ok(std::fs::symlink_metadata(path)?.nlink())
    }

    /// Clear every write bit, or give the owner write access back.
    pub fn set_read_only(path: &Path, read_only: bool) -> io::Result<()> {
        let mode = std::fs::symlink_metadata(path)?.mode() & 0o7777;
        let mode = if read_only {
            mode & !0o222
        } else {
            mode | 0o200
        };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    }

    pub fn is_directory_link(_path: &Path) -> io::Result<bool> {
        Ok(false)
    }
}

#[cfg(windows)]
mod platform {
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;

    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FileAttributeTagInfo, GetFileInformationByHandle,
        GetFileInformationByHandleEx,
    };

    /// Volume, file index and the read-only attribute.
    pub type Identity = [u64; 3];
    /// What a written file's own entry says: volume, file index, attributes, size,
    /// last write and creation times, link count.
    pub type State = [i128; 7];

    /// The reparse tag of a symbolic link (winnt.h).
    pub const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;
    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    const FILE_SHARE_ALL: u32 = 0x7;
    const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

    /// The entry itself, never what it points at.
    fn open(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_ALL)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)
    }

    fn information(path: &Path) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
        let file = open(path)?;
        let mut information = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the handle is open for this call; `information` is writable.
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut information) }?;
        Ok(information)
    }

    pub fn reparse_tag(path: &Path) -> io::Result<u32> {
        let file = open(path)?;
        let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
        // SAFETY: the handle is open for this call; `tag` is a writable buffer of the size
        // given, of the type the information class fills.
        unsafe {
            GetFileInformationByHandleEx(
                HANDLE(file.as_raw_handle()),
                FileAttributeTagInfo,
                std::ptr::from_mut(&mut tag).cast(),
                std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )
        }?;
        Ok(tag.ReparseTag)
    }

    fn index(information: &BY_HANDLE_FILE_INFORMATION) -> u64 {
        (u64::from(information.nFileIndexHigh) << 32) | u64::from(information.nFileIndexLow)
    }

    pub fn identity(path: &Path) -> io::Result<Identity> {
        let information = information(path)?;
        Ok([
            u64::from(information.dwVolumeSerialNumber),
            index(&information),
            u64::from(information.dwFileAttributes & FILE_ATTRIBUTE_READONLY),
        ])
    }

    pub fn state(path: &Path) -> io::Result<State> {
        let information = information(path)?;
        let time = |time: windows::Win32::Foundation::FILETIME| {
            (i128::from(time.dwHighDateTime) << 32) | i128::from(time.dwLowDateTime)
        };
        Ok([
            i128::from(information.dwVolumeSerialNumber),
            i128::from(index(&information)),
            i128::from(information.dwFileAttributes),
            (i128::from(information.nFileSizeHigh) << 32) | i128::from(information.nFileSizeLow),
            time(information.ftLastWriteTime),
            time(information.ftCreationTime),
            i128::from(information.nNumberOfLinks),
        ])
    }

    pub fn links(path: &Path) -> io::Result<u64> {
        Ok(u64::from(information(path)?.nNumberOfLinks))
    }

    pub fn set_read_only(path: &Path, read_only: bool) -> io::Result<()> {
        let mut permissions = std::fs::symlink_metadata(path)?.permissions();
        permissions.set_readonly(read_only);
        std::fs::set_permissions(path, permissions)
    }

    /// Whether a link is a directory link, which is removed as a directory.
    pub fn is_directory_link(path: &Path) -> io::Result<bool> {
        Ok(information(path)?.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(root: &Path, arguments: &[&str]) {
        let output = git::run(root, arguments, None, &Cancel::new()).expect("git");
        assert!(output.success(), "{}", output.message("git failed"));
    }

    fn repository() -> (tempfile::TempDir, PathBuf) {
        let directory = tempfile::tempdir().expect("directory");
        let root = dunce::canonicalize(directory.path()).expect("canonical");
        git(&root, &["init", "-q"]);
        (directory, root)
    }

    #[test]
    fn abspath_drops_dot_and_resolves_dot_dot_without_reading_the_disk() {
        let base = std::env::current_dir().expect("working directory");
        assert_eq!(
            abspath(Path::new("a/./b/../c")).expect("path"),
            base.join("a").join("c")
        );
        assert_eq!(abspath(Path::new(".")).expect("path"), base);
    }

    #[cfg(windows)]
    #[test]
    fn a_release_root_has_one_spelling_on_windows() {
        for spelled in ["c:/x", r"C:\x", r"\\?\C:\x", r"c:\x\.\y\..", "C:/x/"] {
            assert_eq!(
                root_spelling(Path::new(spelled)).expect("absolute"),
                PathBuf::from(r"C:\x"),
                "{spelled}"
            );
        }
        let directory = std::env::current_dir().expect("working directory");
        let relative = root_spelling(Path::new("a/./b")).expect("absolute");
        let expected = windows_root_spelling(&directory.join("a").join("b").to_string_lossy());
        assert_eq!(relative, PathBuf::from(expected));
        assert!(relative.to_string_lossy().as_bytes()[0].is_ascii_uppercase());
    }

    #[cfg(not(windows))]
    #[test]
    fn a_release_root_keeps_its_spelling_off_windows() {
        for spelled in ["/srv/x", "/srv/X", "/c:/x", r"/srv/c:\x"] {
            assert_eq!(
                root_spelling(Path::new(spelled)).expect("absolute"),
                PathBuf::from(spelled)
            );
        }
        assert_eq!(
            root_spelling(Path::new("/srv/./x/../y")).expect("absolute"),
            PathBuf::from("/srv/y")
        );
        let directory = std::env::current_dir().expect("working directory");
        assert_eq!(
            root_spelling(Path::new("a/./b")).expect("absolute"),
            directory.join("a").join("b")
        );
    }

    #[test]
    fn only_a_drive_letter_is_raised() {
        assert_eq!(windows_root_spelling(r"c:\x\y"), r"C:\x\y");
        assert_eq!(windows_root_spelling(r"C:\x"), r"C:\x");
        assert_eq!(
            windows_root_spelling(r"\\server\share\x"),
            r"\\server\share\x"
        );
        assert_eq!(windows_root_spelling("/c:/x"), "/c:/x");
    }

    #[test]
    fn the_service_root_is_below_the_git_directory() {
        let (_directory, root) = repository();
        let service = service_root(&root, &Cancel::new()).expect("service root");
        assert_eq!(service, root.join(".git").join("relkit"));
    }

    #[test]
    fn a_linked_worktree_keeps_its_service_files_in_its_ignored_cache() {
        let (_directory, root) = repository();
        std::fs::write(root.join("README.md"), "a\n").expect("write");
        git(&root, &["add", "-A"]);
        git(
            &root,
            &[
                "-c",
                "user.name=Example",
                "-c",
                "user.email=e@example.invalid",
                "commit",
                "-qm",
                "start",
            ],
        );
        let worktree = root.join("linked");
        git(
            &root,
            &[
                "worktree",
                "add",
                "-q",
                worktree.to_str().expect("UTF-8"),
                "-b",
                "side",
            ],
        );
        let cancel = Cancel::new();
        let refused = service_root(&worktree, &cancel).expect_err("not ignored");
        assert_eq!(
            refused.to_string(),
            "ignore .cache/release-kit/ in this project before using local storage"
        );
        std::fs::write(worktree.join(".gitignore"), ".cache/\n").expect("ignore");
        assert_eq!(
            service_root(&worktree, &cancel).expect("service root"),
            worktree.join(".cache").join("release-kit")
        );
    }

    #[test]
    fn gits_own_failure_is_not_reported_as_a_missing_ignore_rule() {
        let directory = tempfile::tempdir().expect("directory");
        let root = dunce::canonicalize(directory.path()).expect("canonical");
        // A `.git` file pointing at no Git directory: Git cannot open the repository.
        std::fs::write(root.join(".git"), "gitdir: missing-git-directory\n").expect("write");
        let refused = service_root(&root, &Cancel::new()).expect_err("Git fails");
        let message = refused.to_string();
        assert!(
            message.starts_with(
                "Git could not check whether .cache/release-kit/ is ignored (git check-ignore exit 128: "
            ),
            "{message}"
        );
        assert!(!message.contains("before using local storage"), "{message}");
    }

    #[test]
    fn the_cache_inside_the_project_must_be_ignored_and_outside_approved() {
        let (_directory, root) = repository();
        let cancel = Cancel::new();
        let local = CacheSettings::default();
        let target = root.join(".cache").join("release-kit").join("engine");
        let refused = cache_write_path(&root, &target, &local, &cancel).expect_err("not ignored");
        assert_eq!(
            refused.to_string(),
            "ignore the project-local release-kit cache before provisioning engines"
        );
        std::fs::write(root.join(".gitignore"), ".cache/\n").expect("ignore");
        assert_eq!(
            cache_write_path(&root, &target, &local, &cancel).expect("allowed"),
            target
        );
        let escaped = cache_write_path(&root, &root.join("elsewhere"), &local, &cancel);
        assert_eq!(
            escaped.expect_err("escaped").to_string(),
            "write escaped the configured cache"
        );

        let outside = tempfile::tempdir().expect("outside");
        let outside = dunce::canonicalize(outside.path()).expect("canonical");
        let mut external = CacheSettings {
            cache_dir: Some(outside.clone()),
            approved_external: None,
        };
        let refused = cache_write_path(&root, &outside.join("engine"), &external, &cancel);
        assert!(
            refused
                .expect_err("unapproved")
                .to_string()
                .starts_with("external cache writes need")
        );
        external.approved_external = Some(outside.clone());
        assert!(cache_write_path(&root, &outside.join("engine"), &external, &cancel).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_a_service_path_is_refused() {
        let directory = tempfile::tempdir().expect("directory");
        let root = dunce::canonicalize(directory.path()).expect("canonical");
        std::fs::create_dir(root.join("real")).expect("directory");
        std::os::unix::fs::symlink(root.join("real"), root.join("link")).expect("link");
        let refused = checked(&root.join("link").join("file")).expect_err("link");
        assert!(
            refused
                .to_string()
                .starts_with("service path contains a link or junction: ")
        );
        std::fs::write(root.join("real").join("file"), "a").expect("write");
        std::fs::hard_link(
            root.join("real").join("file"),
            root.join("real").join("other"),
        )
        .expect("hard link");
        let refused = checked(&root.join("real").join("file")).expect_err("hard link");
        assert!(
            refused
                .to_string()
                .starts_with("service path is hard-linked: ")
        );
    }

    #[test]
    fn cleanup_removes_exactly_what_was_recorded() {
        let (_directory, root) = repository();
        let cancel = Cancel::new();
        let mut workspace = Workspace::create(&root, "test-", &cancel).expect("workspace");
        assert!(
            workspace
                .path()
                .starts_with(root.join(".git").join("relkit").join("tmp"))
        );
        let tree = workspace.child("source").expect("child");
        std::fs::create_dir_all(tree.join("dir")).expect("tree");
        std::fs::write(tree.join("dir").join("a.txt"), "a").expect("write");
        std::fs::write(tree.join("b.txt"), "b").expect("write");
        workspace.remember_written(&tree).expect("remember");
        assert!(
            std::fs::metadata(tree.join("b.txt"))
                .expect("b")
                .permissions()
                .readonly()
        );
        let runtime = workspace.child("runtime").expect("child");
        std::fs::create_dir(&runtime).expect("runtime");
        workspace.remember_directory(&runtime).expect("remember");
        workspace.scratch(&runtime).expect("scratch");
        std::fs::write(runtime.join("cache.bin"), "child output").expect("write");

        assert!(workspace.cleanup(true).expect("cleanup"));
        assert!(!workspace.path().exists());
    }

    #[test]
    fn cleanup_keeps_what_changed_and_what_it_did_not_write() {
        let (_directory, root) = repository();
        let cancel = Cancel::new();
        let mut workspace = Workspace::create(&root, "test-", &cancel).expect("workspace");
        let tree = workspace.child("source").expect("child");
        std::fs::create_dir(&tree).expect("tree");
        std::fs::write(tree.join("kept.txt"), "a").expect("write");
        std::fs::write(tree.join("removed.txt"), "b").expect("write");
        workspace.remember_written(&tree).expect("remember");
        // Rewritten after it was recorded: no longer the file this run wrote.
        platform::set_read_only(&tree.join("kept.txt"), false).expect("writable");
        std::fs::write(tree.join("kept.txt"), "changed").expect("rewrite");
        std::fs::write(tree.join("foreign.txt"), "c").expect("write");
        let runtime = workspace.child("runtime").expect("child");
        std::fs::create_dir(&runtime).expect("runtime");
        workspace.remember_directory(&runtime).expect("remember");
        workspace.scratch(&runtime).expect("scratch");
        std::fs::write(runtime.join("diagnostic.log"), "child output").expect("write");
        workspace.retain_scratch();

        assert!(!workspace.cleanup(true).expect("cleanup"));
        assert!(tree.join("kept.txt").exists());
        assert!(tree.join("foreign.txt").exists());
        assert!(!tree.join("removed.txt").exists());
        assert!(runtime.join("diagnostic.log").exists());
    }

    #[test]
    fn confinement_points_every_scratch_variable_at_the_owned_path() {
        let directory = tempfile::tempdir().expect("directory");
        let root = dunce::canonicalize(directory.path()).expect("canonical");
        let variables = confinement(&root).expect("confinement");
        for name in [
            "TMP",
            "TEMP",
            "TMPDIR",
            "XDG_CACHE_HOME",
            "XDG_STATE_HOME",
            "XDG_DATA_HOME",
        ] {
            let value = variables
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value);
            assert_eq!(value, Some(&root.clone().into_os_string()), "{name}");
        }
    }

    /// The file is replaced, not rewritten in place: a reader holding the old one keeps
    /// it whole, the name then holds a new file, and nothing else is left beside it.
    #[test]
    fn an_atomic_write_replaces_the_file_and_leaves_nothing_beside_it() {
        let directory = tempfile::tempdir().expect("directory");
        let root = dunce::canonicalize(directory.path()).expect("canonical");
        let path = root.join("releases").join("v1.0.0").join("state.json");
        atomic_write(&path, ".receipt-", b"{\"old\": true}\n").expect("first write");
        let before = identity(&path).expect("identity");
        let held = std::fs::read(&path).expect("read");
        atomic_write(&path, ".receipt-", b"{\"new\": true}\n").expect("second write");
        assert_eq!(held, b"{\"old\": true}\n");
        assert_eq!(std::fs::read(&path).expect("read"), b"{\"new\": true}\n");
        assert_ne!(identity(&path).expect("identity"), before);
        let names: Vec<_> = std::fs::read_dir(path.parent().expect("parent"))
            .expect("listing")
            .map(|item| item.expect("entry").file_name())
            .collect();
        assert_eq!(names, ["state.json"]);
    }

    /// A rename that cannot happen leaves the destination as it was and removes the new
    /// file: here the destination is a directory, which no file replaces.
    #[test]
    fn a_failed_atomic_write_keeps_the_destination_and_removes_its_new_file() {
        let directory = tempfile::tempdir().expect("directory");
        let root = dunce::canonicalize(directory.path()).expect("canonical");
        let path = root.join("state.json");
        std::fs::create_dir(&path).expect("directory in the file's place");
        std::fs::write(path.join("kept"), b"kept").expect("write");
        atomic_write(&path, ".receipt-", b"{}\n").expect_err("a directory is not replaced");
        assert_eq!(std::fs::read(path.join("kept")).expect("read"), b"kept");
        let names: Vec<_> = std::fs::read_dir(&root)
            .expect("listing")
            .map(|item| item.expect("entry").file_name())
            .collect();
        assert_eq!(names, ["state.json"]);
    }
}
