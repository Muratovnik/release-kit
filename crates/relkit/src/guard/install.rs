//! Installing the native guard, what `relkit protect install` does in a tree on the pin
//! layout: the hooks of [`native`], the guard's directory `hooks/relkit-guard/` with the
//! copy of the sh wrapper, the copy of the newest reviewed pin and the record, and the
//! tree's own wrappers with the `.gitattributes` lines that keep them LF.
//!
//! [`plan`] reads everything and writes nothing: the files it would write with their
//! digests before and after, the sets of the record built from every live worktree and
//! what they add to and drop from the record installed now, and the plan's fingerprint,
//! which `--plan-hash` binds. [`apply`] writes only the files whose bytes or mode differ,
//! hooks last, so a hook never runs a copy that is not there yet, and a second install
//! writes nothing. [`warm`] then places the build the copy runs in the binary cache, so
//! the first push downloads nothing.
//!
//! What the zipapp guard refuses, this refuses with the same words: a `core.hooksPath`
//! that is not a compatible dispatcher, a pre-push hook release-kit did not write; a
//! commit-msg hook of someone else's leaves the commit guard out with the reason. A hook
//! with the marker line of either guard, the zipapp templates and the native hooks
//! included, is replaced. A tree on the zipapp layout is refused: this implementation
//! writes no hook that starts Python.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{Map, Value};

use super::native::{self, COMMIT_MSG, PRE_PUSH};
use super::record::{self, Change, Record, Section, State};
use super::{
    COMMIT_COPY, COMMIT_MARKER, COMPATIBLE_DISPATCHER_MARKER, Located, MARKER, dispatcher_problem,
    executable, git_output, hex_digest, repository_path, same_path,
};
use crate::binary_cache;
use crate::canonical;
use crate::config;
use crate::pin::{self, Asset, Layout, Pin};
use crate::process::{self, Cancel, Options, RunError};
use crate::release::semver::Version;
use crate::storage;
use crate::wrappers::{self, Host};

/// How long placing the pinned build in the cache may take: a download of a few
/// megabytes, retried by the wrapper.
const WARM_TIMEOUT: Duration = Duration::from_secs(600);

/// The installation `relkit protect install` would make, read and not yet written.
#[derive(Debug)]
pub struct Plan {
    /// The tree it runs in, resolved.
    pub root: PathBuf,
    /// The repository's pre-push hook, in the common Git directory.
    pub hook: PathBuf,
    /// The guard's directory beside the hooks.
    pub guard: PathBuf,
    /// The repository's commit-msg hook and the copy it runs.
    pub commit: CommitGuard,
    /// The pin the copy in the guard's directory takes.
    pub pin: Chosen,
    /// The live worktrees whose inputs no set took, with why.
    pub skipped: Vec<(PathBuf, String)>,
    /// What the new record adds to and drops from the one installed now.
    pub changes: Vec<Change>,
    /// The zipapp guard's copy, which the native hooks no longer run: left in place.
    pub left_in_place: Vec<PathBuf>,
    files: Vec<Planned>,
    /// The plan as `--json` reports it, `plan_sha256` included.
    pub json: Value,
    /// The plan's fingerprint, which `--plan-hash` names.
    pub sha256: String,
}

/// What happens to the commit guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitGuard {
    pub path: PathBuf,
    /// The copy of the wrapper the native commit-msg hook runs.
    pub copy: PathBuf,
    /// Why it is left out, when the repository's commit-msg hook is someone else's.
    pub skipped: Option<String>,
}

/// The pin the guard's copy reads: the newest among the installed copy and the pins of
/// the live worktrees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    pub version: String,
    /// The file it was read from: a worktree's pin, or the installed copy.
    pub source: PathBuf,
    pub bytes: Vec<u8>,
    /// The archive it names for this system, which the copy runs.
    pub asset: Asset,
}

/// One file the installation writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// A file of the tree: a wrapper or `.gitattributes`.
    Tree,
    /// The copy of the sh wrapper in the guard's directory.
    Wrapper,
    /// The copy of the pin beside it.
    Pin,
    /// `guard.toml`.
    Record,
    PrePush,
    CommitMsg,
}

#[derive(Debug)]
struct Planned {
    role: Role,
    path: PathBuf,
    bytes: Vec<u8>,
    executable: bool,
    /// The digest of the file as the plan found it, `None` when it was not there.
    before: Option<String>,
    after: String,
}

impl Planned {
    fn new(role: Role, path: PathBuf, bytes: Vec<u8>, executable: bool) -> Result<Planned, String> {
        let before = read_optional(&path)?.map(|existing| hex_digest(&existing));
        let after = hex_digest(&bytes);
        Ok(Planned {
            role,
            path,
            bytes,
            executable,
            before,
            after,
        })
    }

    /// Whether writing it changes anything: other bytes, or a hook Git may not run.
    fn changes(&self) -> bool {
        self.before.as_deref() != Some(self.after.as_str())
            || (self.executable && !executable(&self.path))
    }

    fn json(&self) -> Value {
        let mut object = Map::new();
        object.insert("path".into(), shown(&self.path).into());
        object.insert("before_sha256".into(), self.before.clone().into());
        object.insert("after_sha256".into(), self.after.clone().into());
        Value::Object(object)
    }
}

/// What placing the pinned build in the cache found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warmed {
    /// The cache held it already.
    Present(PathBuf),
    /// The copy downloaded and published it.
    Placed(PathBuf),
    /// It is not in the cache, for this reason; the first push downloads it.
    Failed(String),
}

/// The refusal in a tree on the zipapp layout. Under the native guard, a branch from
/// before the move, the zipapp's own installation would replace the native guard of every
/// worktree, so only the commands that keep it are named: for a missing or damaged piece
/// of that guard, the installation from a worktree on the pin layout, which writes every
/// piece again and records this tree too.
fn zipapp_refusal(root: &Path, located: &Located) -> String {
    let tree = format!(
        "{} is on the zipapp layout ({} and no {})",
        root.display(),
        pin::ZIPAPP_PATH,
        pin::PIN_PATH
    );
    if let Some(damage) = located.native_damage(Layout::Zipapp) {
        return format!(
            "{tree}, and the installed guard is the native one; the native guard {damage}"
        );
    }
    if located.native_installed() {
        return format!(
            "{tree}, and the installed guard is the native one; move this tree to the native \
             build with `relkit update`, or re-pin the guard with {}, which re-pins this tree \
             too",
            native::REFRESH_ON_PIN
        );
    }
    format!(
        "{tree}, and this relkit writes only the native guard, whose hooks start no Python; \
         move the tree to the native build with `relkit update`, or install the zipapp guard \
         with `python {} protect install`",
        pin::ZIPAPP_PATH
    )
}

/// Read the installation for the tree at `root`, resolved, refusing what the guard
/// cannot be installed over. Nothing is written.
pub fn plan(root: &Path, cancel: &Cancel) -> Result<Plan, String> {
    let located = Located::find(root)?;
    let common = located.hooks.parent().unwrap_or(root);
    plan_with_pin(root, cancel, None, &project(root, common))
}

/// The worktree whose Git directory holds the hooks of the tree at `root`, whose common
/// Git directory is `common`: the main worktree when that directory is its `.git`, as for
/// a linked worktree, else the tree itself. The hooks and the guard stay inside it.
pub fn project(root: &Path, common: &Path) -> PathBuf {
    match (common.file_name(), common.parent()) {
        (Some(name), Some(parent)) if name == ".git" => parent.to_owned(),
        _ => root.to_owned(),
    }
}

/// Whether a guard is installed in the repository of the tree at `root`: its pre-push
/// hook or the native guard's record is there, whoever wrote the hook.
pub fn installed(root: &Path) -> Result<bool, String> {
    let located = Located::find(root)?;
    let record = located.hooks.join(native::DIRECTORY).join(native::RECORD);
    Ok(read_optional(&located.pre_push)?.is_some() || read_optional(&record)?.is_some())
}

/// Refuse the hooks the guard cannot be installed over, before anything else is read:
/// a `core.hooksPath` dispatcher that does not chain to it and a repository pre-push
/// hook release-kit did not write. `relkit update` calls it before it downloads.
/// The hooks and the guard must stay inside `project`, the worktree whose Git directory
/// holds them ([`project`]): for a linked worktree, the main worktree.
pub fn check_hooks(root: &Path, project: &Path) -> Result<(), String> {
    check_located(root, project).map(|_| ())
}

/// [`check_hooks`], giving the located hooks to [`plan_with_pin`].
fn check_located(root: &Path, project: &Path) -> Result<Located, String> {
    let located = Located::find(root)?;
    let guard = located.hooks.join(native::DIRECTORY);
    let commit_copy = guard.join(native::WRAPPER);
    for path in [
        project.join(".git").join("hooks").join("pre-push"),
        located.pre_push.clone(),
        located.commit_msg.clone(),
        commit_copy.clone(),
        guard.join(native::PIN),
        guard.join(native::RECORD),
    ] {
        storage::inside(project, &path).map_err(|fault| fault.to_string())?;
    }
    let effective = &located.effective_pre_push;
    let dispatcher = !same_path(effective, &located.pre_push);
    if dispatcher
        && let Some(problem) =
            dispatcher_problem(effective, "pre-push", COMPATIBLE_DISPATCHER_MARKER)
    {
        return Err(problem);
    }
    if let Some(existing) = read_optional(&located.pre_push)?
        && foreign(&existing, MARKER, PRE_PUSH)
    {
        return Err(format!(
            "refusing to replace an unmanaged repository pre-push hook: {}; move it aside or \
             fold its checks into a compatible dispatcher, then retry",
            located.pre_push.display()
        ));
    }
    Ok(located)
}

/// [`plan`] for the tree as it will be once its pin holds `pin`, such as the pin `relkit
/// update` is about to write: the record takes that pin's digest for the tree, and the
/// guard's copy may take that pin. `None` reads the pin the tree holds. A tree on the
/// zipapp layout is planned so only with a `pin`, as `relkit update` moves it: as on the
/// pin layout, with its zipapp kept in `[legacy]` for the branches from before the move
/// ([`keep_moved_zipapps`]). A tree on neither layout is planned so only with a `pin`
/// too, as `relkit update --init` pins it: its other inputs taken as the pin layout
/// reads them ([`record::Built::take_unpinned`]). The hooks stay inside `project`, as
/// [`check_hooks`] says.
pub fn plan_with_pin(
    root: &Path,
    cancel: &Cancel,
    pin: Option<&[u8]>,
    project: &Path,
) -> Result<Plan, String> {
    let layout = pin::layout(root).map_err(|fault| fault.to_string())?;
    // A tree this relkit installs nothing in is refused before its hooks are judged, so
    // that a pre-push hook the installation would not replace is named with what works
    // from this tree, not with a retry here that refuses again.
    match layout {
        Layout::Pin => {}
        // A tree about to get the pin `relkit update` writes: moved from the zipapp, or
        // pinned for the first time.
        Layout::Zipapp | Layout::Neither if pin.is_some() => {}
        Layout::Zipapp => return Err(zipapp_refusal(root, &Located::find(root)?)),
        Layout::Neither => {
            return Err(format!(
                "{}; pin relkit in it with {}, which installs the guard too, or check out a \
                 branch that has the pin",
                native::not_set_up(root),
                native::INIT
            ));
        }
    }
    let located = check_located(root, project)?;
    let guard = located.hooks.join(native::DIRECTORY);
    let commit_copy = guard.join(native::WRAPPER);
    let effective = &located.effective_pre_push;
    let dispatcher = !same_path(effective, &located.pre_push);
    let config = config::load(root).map_err(|error| error.to_string())?;

    let skipped_commit = read_optional(&located.commit_msg)?
        .filter(|existing| foreign(existing, COMMIT_MARKER, COMMIT_MSG))
        .map(|_| {
            format!(
                "{} is a commit-msg hook release-kit did not write; call `relkit audit --commit \
                 --owner --message \"$1\"` from it, or move it aside and run `relkit protect \
                 install` again",
                located.commit_msg.display()
            )
        });

    let mut built = record::build(root, cancel)?;
    if layout == Layout::Neither {
        built.take_unpinned(root, &config, cancel)?;
    }
    let mut sets = built.sets;
    let previous =
        read_optional(&guard.join(native::RECORD))?.and_then(|bytes| record::parse(&bytes).ok());
    keep_moved_zipapps(&mut sets, root, &located, layout, previous.as_ref())?;
    let mut files = Vec::new();
    // The tree's wrappers become this relkit's, so the record takes their new digests.
    for wrapper in wrappers::ALL {
        sets.replace(
            Section::Accepted,
            wrapper.path,
            root,
            &hex_digest(wrapper.text.as_bytes()),
        );
        files.push(Planned::new(
            Role::Tree,
            repository_path(root, wrapper.path),
            wrapper.text.as_bytes().to_vec(),
            wrapper.executable,
        )?);
    }
    if let Some(bytes) = pin {
        sets.replace(Section::Accepted, pin::PIN_PATH, root, &hex_digest(bytes));
    }
    let attributes = root.join(wrappers::GITATTRIBUTES);
    let existing = match read_optional(&attributes)? {
        Some(bytes) => String::from_utf8(bytes)
            .map_err(|_| format!("{} is not UTF-8 text", wrappers::GITATTRIBUTES))?,
        None => String::new(),
    };
    if let Some(text) = wrappers::with_attributes(&existing) {
        files.push(Planned::new(
            Role::Tree,
            attributes,
            text.into_bytes(),
            false,
        )?);
    }
    let inputs = current_inputs(root, &config, pin)?;

    let installed_record = native::reviewed(&guard, layout).ok();
    let chosen = choose_pin(root, &guard, installed_record.is_some(), &sets, pin)?;
    let record = sets.record(
        &hex_digest(wrappers::SH.as_bytes()),
        &hex_digest(&chosen.bytes),
    );
    let changes = sets.changes(previous.as_ref());

    files.push(Planned::new(
        Role::Wrapper,
        commit_copy.clone(),
        wrappers::SH.as_bytes().to_vec(),
        true,
    )?);
    files.push(Planned::new(
        Role::Pin,
        guard.join(native::PIN),
        chosen.bytes.clone(),
        false,
    )?);
    files.push(Planned::new(
        Role::Record,
        guard.join(native::RECORD),
        record.to_text().into_bytes(),
        false,
    )?);
    files.push(Planned::new(
        Role::PrePush,
        located.pre_push.clone(),
        PRE_PUSH.as_bytes().to_vec(),
        true,
    )?);
    let commit_planned = Planned::new(
        Role::CommitMsg,
        located.commit_msg.clone(),
        COMMIT_MSG.as_bytes().to_vec(),
        true,
    )?;
    let commit = CommitGuard {
        path: located.commit_msg.clone(),
        copy: commit_copy,
        skipped: skipped_commit,
    };
    let left_in_place: Vec<PathBuf> = [located.hooks.join(COMMIT_COPY)]
        .into_iter()
        .filter(|path| path.exists())
        .collect();

    let dispatcher_sha256 = if dispatcher {
        read_optional(effective)?.map(|bytes| hex_digest(&bytes))
    } else {
        None
    };
    let pre_push = files
        .iter()
        .find(|file| file.role == Role::PrePush)
        .expect("the pre-push hook is planned");
    let mut json = Map::new();
    json.insert("root".into(), shown(root).into());
    json.insert("path".into(), shown(&located.pre_push).into());
    json.insert("before_sha256".into(), pre_push.before.clone().into());
    json.insert("after_sha256".into(), pre_push.after.clone().into());
    json.insert("inputs".into(), inputs);
    json.insert("effective_hook".into(), shown(effective).into());
    json.insert("dispatcher_sha256".into(), dispatcher_sha256.into());
    json.insert(
        "commit_guard".into(),
        commit_json(&commit, &commit_planned, &files),
    );
    json.insert(
        "guard".into(),
        guard_json(
            &guard,
            &chosen,
            &record,
            &changes,
            &built.skipped,
            &files,
            &left_in_place,
        ),
    );
    json.insert(
        "tree".into(),
        Value::Array(
            files
                .iter()
                .filter(|file| file.role == Role::Tree)
                .map(Planned::json)
                .collect(),
        ),
    );
    let mut json = Value::Object(json);
    let sha256 = canonical::fingerprint(&json);
    json["plan_sha256"] = sha256.clone().into();
    if commit.skipped.is_none() {
        files.push(commit_planned);
    }
    Ok(Plan {
        root: root.to_path_buf(),
        hook: located.pre_push,
        guard,
        commit,
        pin: chosen,
        skipped: built.skipped,
        changes,
        left_in_place,
        files,
        json,
        sha256,
    })
}

/// Keep in `[legacy]` the zipapp of every tree moved to the native build, so a branch from
/// before the move stays pushable without Python: the zipapp of `root` when this plan is
/// its move, and the zipapp each tree the move's record lists had, as far as the guard the
/// move replaced accepted it. A zipapp guard accepted the tree it is replaced in, which the
/// move checks first; a native guard accepted what its record `previous` holds in
/// `[legacy]`. A zipapp no guard accepted leaves the set, as one no live worktree carries.
fn keep_moved_zipapps(
    sets: &mut record::Sets,
    root: &Path,
    located: &Located,
    layout: Layout,
    previous: Option<&Record>,
) -> Result<(), String> {
    let guard = located.hooks.join(native::DIRECTORY);
    let native_replaced = guard.join(native::RECORD).is_file();
    let accepted = |digest: &str| {
        !native_replaced
            || previous
                .and_then(|record| record.set(Section::Legacy, pin::ZIPAPP_PATH))
                .is_some_and(|set| set.iter().any(|known| known == digest))
    };
    let common = located.hooks.parent().unwrap_or(&located.hooks);
    let mut moved = crate::update::moved_zipapps(common)?;
    if layout == Layout::Zipapp {
        let own = read_optional(&repository_path(root, pin::ZIPAPP_PATH))?;
        sets.forget(Section::Legacy, pin::ZIPAPP_PATH, root);
        moved.extend(own.map(|bytes| (hex_digest(&bytes), root.to_path_buf())));
    }
    for (digest, worktree) in moved {
        if accepted(&digest) {
            sets.add(Section::Legacy, pin::ZIPAPP_PATH, &digest, &worktree);
        }
    }
    Ok(())
}

impl Plan {
    /// The files writing the plan changes, in the order it writes them.
    pub fn writes(&self) -> Vec<&Path> {
        self.files
            .iter()
            .filter(|file| file.changes())
            .map(|file| file.path.as_path())
            .collect()
    }

    /// Whether writing the plan changes the hook at `path`.
    pub fn changes(&self, path: &Path) -> bool {
        self.files
            .iter()
            .any(|file| file.path == path && file.changes())
    }
}

/// Write what `plan` changes: the tree's files first, whose line ends Git is then asked
/// about, then the copies and the record, and the hooks last. A file that changed since
/// the plan read it is not written over: the installation stops and names it. Returns
/// the files written.
pub fn apply(plan: &Plan, cancel: &Cancel) -> Result<Vec<PathBuf>, String> {
    for file in &plan.files {
        let now = read_optional(&file.path)?.map(|bytes| hex_digest(&bytes));
        if now != file.before {
            return Err(format!(
                "{} changed while the guard was being installed; review it and run `relkit \
                 protect install` again",
                file.path.display()
            ));
        }
    }
    let mut written = Vec::new();
    let tree: Vec<&Planned> = plan
        .files
        .iter()
        .filter(|file| file.role == Role::Tree && file.changes())
        .collect();
    if !tree.is_empty() {
        wrappers::write_tree(&plan.root).map_err(|fault| fault.to_string())?;
        written.extend(tree.iter().map(|file| file.path.clone()));
    }
    wrappers::check_attributes(&plan.root, cancel).map_err(|fault| fault.to_string())?;
    for file in plan
        .files
        .iter()
        .filter(|file| file.role != Role::Tree && file.changes())
    {
        match file.role {
            Role::Wrapper => wrappers::SH_WRAPPER
                .write(&file.path)
                .map_err(|fault| fault.to_string())?,
            _ => write_file(&file.path, &file.bytes, file.executable)?,
        }
        written.push(file.path.clone());
    }
    Ok(written)
}

/// Place the build the guard's copy runs in the binary cache, unless it is there: the
/// copy is run once with `--version` by the shell Git runs hooks with, so it downloads,
/// checks and publishes exactly as a push through the hook would.
pub fn warm(plan: &Plan, cancel: &Cancel) -> Warmed {
    let cache = match binary_cache::root() {
        Ok(cache) => cache,
        Err(fault) => return Warmed::Failed(fault.to_string()),
    };
    let entry = binary_cache::entry(&cache, &plan.pin.asset.sha256);
    if entry.is_file() {
        return Warmed::Present(entry);
    }
    let shell = git_output(&plan.root, &["var", "GIT_SHELL_PATH"], "no shell path")
        .ok()
        .map(|printed| printed.trim().to_owned())
        .filter(|printed| !printed.is_empty())
        .unwrap_or_else(|| "sh".to_owned());
    let mut command = Command::new(&shell);
    command
        .arg(plan.guard.join(native::WRAPPER))
        .arg("--version")
        .current_dir(&plan.root);
    // Git for Windows adds its POSIX tools to its own children's PATH. This call
    // starts the shell directly, so give it access to the tools beside it as well.
    #[cfg(windows)]
    if let Some(directory) = Path::new(&shell).parent().filter(|path| path.is_absolute()) {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let directories =
            std::iter::once(directory.to_path_buf()).chain(std::env::split_paths(&path));
        if let Ok(path) = std::env::join_paths(directories) {
            command.env("PATH", path);
        }
    }
    let reason = match process::run(command, Options::capture(WARM_TIMEOUT, cancel)) {
        Ok(finished) if finished.success() => None,
        Ok(finished) => Some(
            String::from_utf8_lossy(&finished.stderr)
                .lines()
                .rev()
                .find(|line| line.starts_with("relkit wrapper:"))
                .map(str::to_owned)
                .unwrap_or_else(|| format!("the copy exited with {}", finished.returncode())),
        ),
        Err(RunError::Spawn(error) | RunError::Io(error)) => {
            Some(format!("{shell} could not run the copy: {error}"))
        }
        Err(RunError::TimedOut) => Some(format!(
            "the download took longer than {}s",
            WARM_TIMEOUT.as_secs()
        )),
        Err(RunError::Interrupted) => Some("interrupted".to_owned()),
        Err(RunError::CleanupUnconfirmed(message)) => Some(message),
    };
    match reason {
        _ if entry.is_file() => Warmed::Placed(entry),
        Some(reason) => Warmed::Failed(without_credentials(&reason)),
        None => Warmed::Failed(format!(
            "the copy ran, and {} is still not in the cache",
            entry.display()
        )),
    }
}

/// A candidate for the guard's copy of the pin.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub source: PathBuf,
    pub bytes: Vec<u8>,
    pub pin: Pin,
}

/// The candidate with the newest version. `candidates` come in the order of preference
/// among equal versions: the installed copy, then the tree the command runs in, then the
/// other worktrees. A version that is not SemVer ranks below every one that is.
pub fn newest(candidates: Vec<Candidate>) -> Option<Candidate> {
    let mut best: Option<Candidate> = None;
    for candidate in candidates {
        let replace = match &best {
            None => true,
            Some(best) => newer(&candidate.pin.version, &best.pin.version),
        };
        if replace {
            best = Some(candidate);
        }
    }
    best
}

/// Whether `version` comes strictly after `than`.
fn newer(version: &str, than: &str) -> bool {
    match (Version::parse(version), Version::parse(than)) {
        (Ok(version), Ok(than)) => version.precedence(&than).is_gt(),
        (Ok(_), Err(_)) => true,
        (Err(_), _) => false,
    }
}

/// The pin the guard's copy takes: the newest of the installed copy, when the installed
/// guard's copies are the ones its record names, the tree's own pin and the pins the
/// other live worktrees carry. A copy is never moved to an older version, and the pin
/// must name a build for this system, which the copy runs.
fn choose_pin(
    root: &Path,
    guard: &Path,
    installed: bool,
    sets: &record::Sets,
    pending: Option<&[u8]>,
) -> Result<Chosen, String> {
    let mut candidates = Vec::new();
    if installed {
        let source = guard.join(native::PIN);
        if let Ok(bytes) = std::fs::read(&source)
            && let Ok(pin) = pin::parse(&bytes)
        {
            candidates.push(Candidate { source, bytes, pin });
        }
    }
    let own = repository_path(root, pin::PIN_PATH);
    let bytes = match pending {
        Some(bytes) => bytes.to_vec(),
        None => std::fs::read(&own).map_err(|error| format!("{}: {error}", own.display()))?,
    };
    let pin = pin::parse(&bytes)
        .map_err(|error| format!("{} is not a pin relkit reads: {error}", own.display()))?;
    candidates.push(Candidate {
        source: own,
        bytes,
        pin,
    });
    for (digest, worktrees) in sets.carriers(Section::Accepted, pin::PIN_PATH) {
        if worktrees.iter().any(|worktree| same_path(worktree, root)) {
            continue;
        }
        let Some(worktree) = worktrees.first() else {
            continue;
        };
        // A pin that changed since the sets were built, or that does not parse, cannot
        // be the copy; its digest is still accepted for that worktree.
        let source = repository_path(worktree, pin::PIN_PATH);
        if let Ok(bytes) = std::fs::read(&source)
            && hex_digest(&bytes) == digest
            && let Ok(pin) = pin::parse(&bytes)
        {
            candidates.push(Candidate { source, bytes, pin });
        }
    }
    let chosen = newest(candidates).expect("the tree's own pin is a candidate");
    let asset = wrappers::select(&chosen.pin, &Host::current())
        .map_err(|problem| {
            format!(
                "the guard would run the relkit {} pins, and {problem}",
                chosen.source.display()
            )
        })?
        .clone();
    Ok(Chosen {
        version: chosen.pin.version.clone(),
        source: chosen.source,
        bytes: chosen.bytes,
        asset,
    })
}

/// The digest of every guarded input of the tree at `root` once its wrappers are this
/// relkit's, and its pin `pin` when one is given, as the zipapp guard's plan reports
/// them: an absent optional input as `""`.
fn current_inputs(
    root: &Path,
    config: &config::Config,
    pin: Option<&[u8]>,
) -> Result<Value, String> {
    let mut inputs = Map::new();
    for (input, state) in record::observe(root, config, Layout::Pin) {
        let digest = match (wrappers::ALL.iter().find(|w| w.path == input.path), state) {
            (Some(wrapper), _) => hex_digest(wrapper.text.as_bytes()),
            (None, _) if input.path == pin::PIN_PATH && pin.is_some() => {
                hex_digest(pin.unwrap_or_default())
            }
            (None, State::Entry(entry)) if entry == record::ABSENT => String::new(),
            (None, State::Entry(entry)) => entry,
            (None, State::Missing) => {
                return Err(format!(
                    "{} is missing from {}; a required guarded input cannot be recorded",
                    input.path,
                    root.display()
                ));
            }
            (None, State::Unexaminable(error)) => {
                return Err(format!(
                    "{} in {} cannot be examined: {error}",
                    input.path,
                    root.display()
                ));
            }
        };
        inputs.insert(input.path, digest.into());
    }
    Ok(Value::Object(inputs))
}

fn commit_json(commit: &CommitGuard, planned: &Planned, files: &[Planned]) -> Value {
    let copy = files
        .iter()
        .find(|file| file.role == Role::Wrapper)
        .expect("the copy is planned");
    let mut object = Map::new();
    object.insert("path".into(), shown(&commit.path).into());
    object.insert("copy_path".into(), shown(&commit.copy).into());
    object.insert(
        "status".into(),
        if commit.skipped.is_some() {
            "skipped"
        } else {
            "install"
        }
        .into(),
    );
    object.insert("reason".into(), commit.skipped.clone().into());
    object.insert("before_sha256".into(), planned.before.clone().into());
    object.insert("after_sha256".into(), planned.after.clone().into());
    object.insert("copy_before_sha256".into(), copy.before.clone().into());
    object.insert(
        "copy_after_sha256".into(),
        if commit.skipped.is_some() {
            Value::Null
        } else {
            copy.after.clone().into()
        },
    );
    Value::Object(object)
}

fn guard_json(
    guard: &Path,
    chosen: &Chosen,
    record: &Record,
    changes: &[Change],
    skipped: &[(PathBuf, String)],
    files: &[Planned],
    left_in_place: &[PathBuf],
) -> Value {
    let file = |role: Role| {
        files
            .iter()
            .find(|file| file.role == role)
            .map(Planned::json)
            .expect("the guard's files are planned")
    };
    let mut pin = file(Role::Pin);
    pin["version"] = chosen.version.clone().into();
    pin["source"] = shown(&chosen.source).into();
    pin["target"] = chosen.asset.target.clone().into();
    pin["archive_sha256"] = chosen.asset.sha256.clone().into();
    let mut sections = Map::new();
    for section in [Section::Accepted, Section::Legacy] {
        let mut sets = Map::new();
        for (_, input) in record.inputs().filter(|(found, _)| *found == section) {
            let digests = record.set(section, input).unwrap_or_default();
            sets.insert(input.to_owned(), digests.to_vec().into());
        }
        sections.insert(section.name().into(), Value::Object(sets));
    }
    let changes: Vec<Value> = changes
        .iter()
        .map(|change| {
            let mut object = Map::new();
            match change {
                Change::Added {
                    section,
                    input,
                    digest,
                    worktrees,
                } => {
                    object.insert("change".into(), "added".into());
                    object.insert("section".into(), section.name().into());
                    object.insert("input".into(), input.clone().into());
                    object.insert("digest".into(), digest.clone().into());
                    object.insert(
                        "worktrees".into(),
                        worktrees
                            .iter()
                            .map(|path| shown(path))
                            .collect::<Vec<_>>()
                            .into(),
                    );
                }
                Change::Dropped {
                    section,
                    input,
                    digest,
                } => {
                    object.insert("change".into(), "dropped".into());
                    object.insert("section".into(), section.name().into());
                    object.insert("input".into(), input.clone().into());
                    object.insert("digest".into(), digest.clone().into());
                }
            }
            Value::Object(object)
        })
        .collect();
    let mut object = Map::new();
    object.insert("directory".into(), shown(guard).into());
    object.insert("wrapper".into(), file(Role::Wrapper));
    object.insert("pin".into(), pin);
    object.insert("record".into(), file(Role::Record));
    object.insert("sets".into(), Value::Object(sections));
    object.insert("changes".into(), Value::Array(changes));
    object.insert(
        "skipped_worktrees".into(),
        skipped
            .iter()
            .map(|(path, reason)| {
                let mut object = Map::new();
                object.insert("path".into(), shown(path).into());
                object.insert("reason".into(), reason.clone().into());
                Value::Object(object)
            })
            .collect::<Vec<_>>()
            .into(),
    );
    object.insert(
        "left_in_place".into(),
        left_in_place
            .iter()
            .map(|path| shown(path))
            .collect::<Vec<_>>()
            .into(),
    );
    Value::Object(object)
}

/// Whether `existing`, a hook at the path of one the installation writes, belongs to
/// someone else: it lacks `marker` and is not `content`, as the reference judges it.
pub(super) fn foreign(existing: &[u8], marker: &str, content: &str) -> bool {
    let text = String::from_utf8_lossy(existing);
    !text.contains(marker) && text.replace("\r\n", "\n") != content
}

/// The bytes at `path`, or `None` when nothing is there.
fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{} cannot be read: {error}", path.display())),
    }
}

/// Write `bytes` to `path` whole or not at all, with mode 0755 for a program where files
/// have a mode: they go to a new file beside it that then takes the name.
fn write_file(path: &Path, bytes: &[u8], program: bool) -> Result<(), String> {
    use std::io::Write as _;
    let failed = |error: std::io::Error| format!("{}: {error}", path.display());
    let directory = path.parent().expect("a written file has a directory");
    std::fs::create_dir_all(directory).map_err(failed)?;
    let (staged, mut file) =
        storage::make_unique_file(directory, ".relkit-guard-", ".tmp").map_err(failed)?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            drop(file);
            set_mode(&staged, program)
        })
        .and_then(|()| std::fs::rename(&staged, path));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&staged);
        return Err(failed(error));
    }
    Ok(())
}

#[cfg(unix)]
fn set_mode(path: &Path, program: bool) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = if program { 0o755 } else { 0o644 };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _program: bool) -> std::io::Result<()> {
    Ok(())
}

fn shown(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `text` without the user name and password a URL in it may carry, such as a mirror's
/// address in a wrapper's message: what relkit reports ends up in logs others read.
pub fn without_credentials(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("://") {
        let (head, tail) = rest.split_at(start + 3);
        result.push_str(head);
        let authority_end = tail
            .find(|c: char| c == '/' || c.is_whitespace())
            .unwrap_or(tail.len());
        let authority = &tail[..authority_end];
        match authority.rfind('@') {
            Some(at) => result.push_str(&authority[at + 1..]),
            None => result.push_str(authority),
        }
        rest = &tail[authority_end..];
    }
    result.push_str(rest);
    result
}

#[cfg(test)]
mod tests;
