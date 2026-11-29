//! The one-time move of a tree on the zipapp layout to the native build, the mode
//! `move` of `relkit update`: its record, which keeps what a manual restore needs, and
//! its lists of what else still names the zipapp, which it only reports.
//!
//! The record lives in `<common>/relkit-pyz-layout/`, beside the hooks' directory of
//! every worktree. Its `record.json` holds, for each tree moved, the five tracked files
//! the move changes as `HEAD` had them (present or not, index mode, blob and SHA-256),
//! and, from the repository's first move, the pre-push and commit-msg hooks and the
//! zipapp guard's copy `relkit-commit-guard.pyz` as they were, with their directory,
//! the observed `core.hooksPath` and what the move wrote and removed outside the tree.
//! The hooks' earlier bytes are kept beside it in `hooks/`; the copy's only when Git
//! does not hold them, else its blob names them. It is written before the first change,
//! in the state `pending`, and says `moved` once the guard is written. A later move, such
//! as a release branch in another worktree, adds its tree and keeps the rest: the hooks
//! are native by then. `docs/updates.md` gives the order a restore follows.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::{Stop, Tree, hex_digest, path_in, read_optional, refused};
use crate::guard::{self, COMMIT_COPY, COMMIT_MARKER, MARKER};
use crate::output::VERSION;
use crate::pin;
use crate::storage;
use crate::wrappers;

/// The record's directory in the common Git directory.
pub const DIRECTORY: &str = "relkit-pyz-layout";
/// The record itself, in [`DIRECTORY`].
pub const RECORD: &str = "record.json";
/// Where the earlier bytes of the hooks are kept, in [`DIRECTORY`].
pub const SAVED: &str = "hooks";
pub const FORMAT: i64 = 1;
/// The tracked files a move changes, as the record keeps them for each tree.
pub const TREE_FILES: [&str; 5] = [
    pin::ZIPAPP_PATH,
    pin::PIN_PATH,
    wrappers::SH_WRAPPER.path,
    wrappers::PS1_WRAPPER.path,
    wrappers::GITATTRIBUTES,
];
/// The files of the hooks' directory the first move replaces or removes.
pub const HOOKS: [&str; 3] = ["pre-push", "commit-msg", COMMIT_COPY];
/// Files of the zipapp's Python update in the common Git directory.
const PYTHON_RECEIPT: &str = super::PYTHON_RECEIPT;
const PYTHON_BACKUP_PREFIX: &str = "relkit-update-";
/// A hook larger than this is not read for the lists.
const HOOK_READ_LIMIT: u64 = 1024 * 1024;

/// One tracked file of a tree as `HEAD` had it before the move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileState {
    pub path: String,
    pub present: bool,
    /// The index mode, such as `100644`.
    pub mode: Option<String>,
    pub blob: Option<String>,
    pub sha256: Option<String>,
}

impl FileState {
    fn json(&self) -> Value {
        let mut object = Map::new();
        object.insert("path".into(), self.path.clone().into());
        object.insert("present".into(), self.present.into());
        object.insert("mode".into(), self.mode.clone().into());
        object.insert("blob".into(), self.blob.clone().into());
        object.insert("sha256".into(), self.sha256.clone().into());
        Value::Object(object)
    }
}

/// One file of the hooks' directory before the first move, and what the record keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookState {
    pub name: String,
    pub present: bool,
    /// The permission bits, such as `755`; `None` where files have none.
    pub mode: Option<String>,
    pub sha256: Option<String>,
    /// The blob that holds the bytes, when Git holds them.
    pub blob: Option<String>,
    /// Where the record keeps the bytes, relative to its directory, when Git does not.
    pub saved: Option<String>,
    /// The bytes to keep there.
    pub bytes: Option<Vec<u8>>,
}

impl HookState {
    /// What the record keeps of the hook `name` with `bytes` and `mode`: the bytes of
    /// pre-push and commit-msg always; of the zipapp guard's copy only when they are not
    /// the blob `held` that Git holds for the tree's zipapp, whose id `copy_blob` names
    /// when Git hashed the copy.
    pub fn of(
        name: &str,
        bytes: Option<Vec<u8>>,
        mode: Option<String>,
        copy_blob: Option<&str>,
        held: Option<&str>,
    ) -> HookState {
        let Some(bytes) = bytes else {
            return HookState {
                name: name.to_owned(),
                present: false,
                mode: None,
                sha256: None,
                blob: None,
                saved: None,
                bytes: None,
            };
        };
        let blob = match (name == COMMIT_COPY, copy_blob, held) {
            (true, Some(copy), Some(held)) if copy == held => Some(held.to_owned()),
            _ => None,
        };
        let (saved, kept) = match blob {
            Some(_) => (None, None),
            None => (Some(format!("{SAVED}/{name}")), Some(bytes.clone())),
        };
        HookState {
            name: name.to_owned(),
            present: true,
            mode,
            sha256: Some(hex_digest(&bytes)),
            blob,
            saved,
            bytes: kept,
        }
    }

    fn json(&self) -> Value {
        let mut object = Map::new();
        object.insert("present".into(), self.present.into());
        object.insert("mode".into(), self.mode.clone().into());
        object.insert("sha256".into(), self.sha256.clone().into());
        object.insert("blob".into(), self.blob.clone().into());
        object.insert("saved".into(), self.saved.clone().into());
        Value::Object(object)
    }
}

/// The entry of one tree's move in the record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    pub worktree: String,
    pub time: String,
    pub head: String,
    pub files: Vec<FileState>,
    /// The tree's files the move writes and removes, relative to it.
    pub written: Vec<String>,
    pub removed: Vec<String>,
}

impl TreeEntry {
    fn json(&self, state: &str) -> Value {
        let mut object = Map::new();
        object.insert("worktree".into(), self.worktree.clone().into());
        object.insert("state".into(), state.into());
        object.insert("time".into(), self.time.clone().into());
        object.insert("tool_version".into(), VERSION.into());
        object.insert("head".into(), self.head.clone().into());
        object.insert(
            "files".into(),
            self.files
                .iter()
                .map(FileState::json)
                .collect::<Vec<_>>()
                .into(),
        );
        object.insert("written".into(), self.written.clone().into());
        object.insert("removed".into(), self.removed.clone().into());
        Value::Object(object)
    }
}

/// What the repository's first move records besides its tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub hooks: Vec<HookState>,
    /// The directory the hooks were read from and the guard is written to, the common
    /// Git directory's `hooks/`, by absolute path: where a restore puts them back.
    pub hooks_path: String,
    /// The `core.hooksPath` Git has, as written, when it has one: the directory of a
    /// dispatcher that runs the hooks of `hooks_path`, which the move leaves alone.
    pub core_hooks_path: Option<String>,
    /// What the move writes and removes outside the tree, by absolute path.
    pub written: Vec<String>,
    pub removed: Vec<String>,
}

/// The record of a repository's first move, `pending`.
pub fn first_record(time: &str, tree: &TreeEntry, repository: &Repository) -> Value {
    let mut object = Map::new();
    object.insert("format".into(), FORMAT.into());
    object.insert("state".into(), "pending".into());
    object.insert("time".into(), time.into());
    object.insert("tool_version".into(), VERSION.into());
    object.insert("hooks_path".into(), repository.hooks_path.clone().into());
    object.insert(
        "core_hooks_path".into(),
        repository.core_hooks_path.clone().into(),
    );
    let mut hooks = Map::new();
    for hook in &repository.hooks {
        hooks.insert(hook.name.clone(), hook.json());
    }
    object.insert("hooks".into(), Value::Object(hooks));
    object.insert("written".into(), repository.written.clone().into());
    object.insert("removed".into(), repository.removed.clone().into());
    object.insert("trees".into(), vec![tree.json("pending")].into());
    Value::Object(object)
}

/// `previous`, the record of an earlier move, with `tree` added, `pending`: in place of an
/// entry of the same worktree, one restored and now moved again.
pub fn with_tree(previous: &Value, tree: &TreeEntry) -> Result<Value, String> {
    let mut record = previous.clone();
    let Some(trees) = record.get_mut("trees").and_then(Value::as_array_mut) else {
        return Err("it has no list of trees".to_owned());
    };
    trees.retain(|entry| entry["worktree"] != tree.worktree.as_str());
    trees.push(tree.json("pending"));
    record["state"] = "pending".into();
    Ok(record)
}

/// `record` once the move of `worktree` is done: that tree `moved`, and the record with
/// it; for a first move, `written` and `removed` say what the guard's writing did.
pub fn finished(record: &Value, worktree: &str, outside: Option<(&[String], &[String])>) -> Value {
    let mut record = record.clone();
    if let Some(trees) = record.get_mut("trees").and_then(Value::as_array_mut) {
        for entry in trees.iter_mut() {
            if entry["worktree"] == worktree {
                entry["state"] = "moved".into();
            }
        }
    }
    if let Some((written, removed)) = outside {
        record["written"] = written.to_vec().into();
        record["removed"] = removed.to_vec().into();
    }
    record["state"] = "moved".into();
    record
}

/// The SHA-256 digest of the zipapp each tree the record in `common` lists had before
/// its move, with that tree, in the record's order: what a branch from before the move
/// still carries. No record lists none; a record that cannot be read refuses.
pub fn moved_zipapps(common: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let path = common.join(DIRECTORY).join(RECORD);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{} cannot be read: {error}", path.display())),
    };
    let record: Value = serde_json::from_slice(&bytes).map_err(|_| {
        format!(
            "{} is not a JSON record; inspect it before the guard is written",
            path.display()
        )
    })?;
    let mut found = Vec::new();
    for tree in record["trees"].as_array().into_iter().flatten() {
        let Some(worktree) = tree["worktree"].as_str() else {
            continue;
        };
        for file in tree["files"].as_array().into_iter().flatten() {
            if file["path"] == pin::ZIPAPP_PATH
                && file["present"] == true
                && let Some(digest) = file["sha256"]
                    .as_str()
                    .filter(|digest| guard::record::is_digest(digest))
            {
                found.push((digest.to_owned(), PathBuf::from(worktree)));
            }
        }
    }
    Ok(found)
}

/// The bytes of `record` as the file holds them: indented JSON and a newline.
pub fn text(record: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(record).expect("a JSON value serialises");
    bytes.push(b'\n');
    bytes
}

/// Each file of the zipapp's Python update in the common Git directory: its receipt and
/// its backups `relkit-update-*` with their sizes. The move changes none of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PythonUpdate {
    pub receipt: Option<PathBuf>,
    pub backups: Vec<(PathBuf, u64)>,
}

impl PythonUpdate {
    /// What the receipt and the backups take together, in bytes.
    pub fn size(&self) -> u64 {
        self.backups.iter().map(|(_, size)| size).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.receipt.is_none() && self.backups.is_empty()
    }
}

/// What still names the zipapp once the tree is moved, which the move lists and leaves.
/// A hook that calls it stops the move instead ([`refuse_callers`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lists {
    pub python: PythonUpdate,
    /// Tracked files of the tree that mention `relkit.pyz`, relative to it.
    pub mentions: Vec<String>,
}

impl Lists {
    pub fn json(&self) -> Value {
        fn shown(path: &Path) -> Value {
            Value::from(path.to_string_lossy().into_owned())
        }
        let mut python = Map::new();
        python.insert(
            "receipt".into(),
            self.python.receipt.as_deref().map_or(Value::Null, shown),
        );
        python.insert(
            "backups".into(),
            self.python
                .backups
                .iter()
                .map(|(path, size)| {
                    let mut object = Map::new();
                    object.insert("path".into(), shown(path));
                    object.insert("size".into(), (*size).into());
                    Value::Object(object)
                })
                .collect::<Vec<_>>()
                .into(),
        );
        python.insert("size".into(), self.python.size().into());
        let mut object = Map::new();
        object.insert("python_update".into(), Value::Object(python));
        object.insert("mentions".into(), self.mentions.clone().into());
        Value::Object(object)
    }

    /// The plan's lines about them, each naming what to look at.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if !self.python.is_empty() {
            let receipt = self
                .python
                .receipt
                .as_deref()
                .map(|path| format!("its receipt {} and ", path.display()))
                .unwrap_or_default();
            lines.push(format!(
                "  left as they are: what the Python update kept in the Git directory, \
                 {receipt}{} backup(s) relkit-update-* of {} bytes in total; remove them once \
                 no restore needs them",
                self.python.backups.len(),
                self.python.size()
            ));
        }
        if !self.mentions.is_empty() {
            lines.push(format!(
                "  left as they are: tracked files that mention relkit.pyz: {}",
                self.mentions.join(", ")
            ));
        }
        lines
    }
}

/// The receipt and the backups of the zipapp's Python update in `common`.
pub fn python_update(common: &Path) -> std::io::Result<PythonUpdate> {
    let mut found = PythonUpdate::default();
    let receipt = common.join(PYTHON_RECEIPT);
    if std::fs::symlink_metadata(&receipt).is_ok() {
        found.receipt = Some(receipt);
    }
    let mut backups = Vec::new();
    for entry in std::fs::read_dir(common)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(PYTHON_BACKUP_PREFIX) && entry.file_type()?.is_dir() {
            backups.push((entry.path(), size_of(&entry.path())?));
        }
    }
    backups.sort();
    found.backups = backups;
    Ok(found)
}

/// The bytes of every file below `path`, links neither followed nor counted.
fn size_of(path: &Path) -> std::io::Result<u64> {
    let metadata = std::fs::symlink_metadata(path)?;
    if metadata.is_file() {
        return Ok(metadata.len());
    }
    if !metadata.is_dir() {
        return Ok(0);
    }
    let mut total = 0;
    for entry in std::fs::read_dir(path)? {
        total += size_of(&entry?.path())?;
    }
    Ok(total)
}

/// Whether a hook's `bytes` call the zipapp or the zipapp guard's copy.
pub fn calls_zipapp(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    text.contains("relkit.pyz") || text.contains(COMMIT_COPY)
}

/// The hooks in `directories` that release-kit did not write and that call the zipapp:
/// every file but Git's samples, the zipapp guard's copy and a pre-push or commit-msg
/// hook with the marker line of release-kit's guard, which the guard replaces.
pub fn foreign_hooks(directories: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for directory in directories {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if !metadata.is_file()
                || metadata.len() > HOOK_READ_LIMIT
                || name.ends_with(".sample")
                || name == COMMIT_COPY
            {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes);
            let managed = (name == "pre-push" && text.contains(MARKER))
                || (name == "commit-msg" && text.contains(COMMIT_MARKER));
            if !managed
                && calls_zipapp(&bytes)
                && !found.iter().any(|known| guard::same_path(known, &path))
            {
                found.push(path);
            }
        }
    }
    found
}

/// Refuse the move of `tree`, before anything is downloaded or written, while a hook
/// release-kit does not manage calls the zipapp the move removes, which would then fail:
/// in the repository's hooks and in the directory `core.hooksPath` names.
pub fn refuse_callers(tree: &Tree) -> Result<(), Stop> {
    let mut directories = vec![tree.common.join("hooks")];
    if let Some(configured) = hooks_path(tree)? {
        directories.push(crate::owner::resolve(&tree.root.join(configured)));
    }
    let callers = foreign_hooks(&directories);
    if callers.is_empty() {
        return Ok(());
    }
    let named: Vec<String> = callers
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    Err(refused(format!(
        "hooks release-kit does not manage call the zipapp the move removes: {}; make them \
         run `.github/relkit` instead, or remove them, then move the tree",
        named.join(", ")
    )))
}

/// The `core.hooksPath` the repository sets, as written.
fn hooks_path(tree: &Tree) -> Result<Option<String>, Stop> {
    let printed = tree.git(&["config", "--default", "", "--get", "core.hooksPath"])?;
    Ok(Some(String::from_utf8_lossy(&printed).trim().to_owned()).filter(|value| !value.is_empty()))
}

/// The paths `git grep -l -z` printed, without `exclude`.
pub fn grep_paths(printed: &[u8], exclude: &[&str]) -> Vec<String> {
    printed
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| String::from_utf8_lossy(entry).into_owned())
        .filter(|path| !exclude.contains(&path.as_str()))
        .collect()
}

/// The record of the move about to be made, written once confirmed and before the first
/// change.
pub struct Planned {
    /// The record's directory.
    pub directory: PathBuf,
    /// The record an earlier move left, `moved`; `None` for the repository's first move.
    pub previous: Option<(Vec<u8>, Value)>,
    pub tree: TreeEntry,
    /// The rest of a first move's record.
    pub repository: Option<Repository>,
    pub lists: Lists,
}

impl Planned {
    pub fn record_path(&self) -> PathBuf {
        self.directory.join(RECORD)
    }

    pub fn first(&self) -> bool {
        self.previous.is_none()
    }
}

/// Read what the move of `tree` records and lists. `writes` and `removes` are what the
/// guard's writing will write and remove outside the tree.
pub fn plan(
    tree: &Tree,
    written: Vec<String>,
    removed: Vec<String>,
    writes: Vec<String>,
    removes: Vec<String>,
) -> Result<Planned, Stop> {
    let directory = tree.common.join(DIRECTORY);
    let previous = match read_optional(&directory.join(RECORD))? {
        Some(bytes) => {
            let value: Value = serde_json::from_slice(&bytes).map_err(|_| {
                refused(format!(
                    "{} is not a JSON record; inspect it before moving another tree",
                    directory.join(RECORD).display()
                ))
            })?;
            Some((bytes, value))
        }
        None => None,
    };
    let head = String::from_utf8_lossy(&tree.git(&["rev-parse", "--verify", "HEAD"])?)
        .trim()
        .to_owned();
    let mut arguments = vec!["ls-files", "-s", "-z", "--"];
    arguments.extend(TREE_FILES);
    let listed = tree.git(&arguments)?;
    let indexed = index_entries(&listed);
    let mut files = Vec::new();
    for path in TREE_FILES {
        let bytes = read_optional(&path_in(tree.root, path))?;
        let entry = indexed.iter().find(|(known, _, _)| known == path);
        files.push(FileState {
            path: path.to_owned(),
            present: entry.is_some(),
            mode: entry.map(|(_, mode, _)| mode.clone()),
            blob: entry.map(|(_, _, blob)| blob.clone()),
            sha256: entry.and(bytes.as_deref()).map(hex_digest),
        });
    }
    let entry = TreeEntry {
        worktree: tree.root.to_string_lossy().into_owned(),
        time: now(),
        head,
        files,
        written,
        removed,
    };

    // The guard lives in the common directory's hooks whatever `core.hooksPath` names: a
    // dispatcher there runs them, and the move never writes into its directory.
    let core_hooks_path = hooks_path(tree)?;
    let hooks_directory = tree.common.join("hooks");
    let repository = match &previous {
        Some(_) => None,
        None => {
            let zipapp_blob = entry_blob(&entry, pin::ZIPAPP_PATH);
            let mut hooks = Vec::new();
            for name in HOOKS {
                let path = hooks_directory.join(name);
                let bytes = read_optional(&path)?;
                let copy_blob = match (&bytes, name == COMMIT_COPY) {
                    (Some(_), true) => Some(hash_object(tree, &path)?),
                    _ => None,
                };
                hooks.push(HookState::of(
                    name,
                    bytes,
                    mode_of(&path),
                    copy_blob.as_deref(),
                    zipapp_blob.as_deref(),
                ));
            }
            Some(Repository {
                hooks,
                hooks_path: hooks_directory.to_string_lossy().into_owned(),
                core_hooks_path: core_hooks_path.clone(),
                written: writes,
                removed: removes,
            })
        }
    };

    let python = python_update(&tree.common)
        .map_err(|error| refused(format!("{}: {error}", tree.common.display())))?;
    let output = crate::git::run(
        tree.root,
        &[
            "grep",
            "-l",
            "-z",
            "-F",
            "-e",
            "relkit.pyz",
            "--",
            ".",
            ":(exclude).github/relkit.pyz",
        ],
        None,
        tree.cancel,
    )?;
    // `git grep` exits 1 when nothing matches.
    if !matches!(output.code, 0 | 1) {
        return Err(refused(format!(
            "git grep failed in {}: {}",
            tree.root.display(),
            output.message("no message")
        )));
    }
    let mentions = grep_paths(&output.stdout, &[pin::ZIPAPP_PATH]);
    let lists = Lists { python, mentions };
    Ok(Planned {
        directory,
        previous,
        tree: entry,
        repository,
        lists,
    })
}

/// The record a confirmed move keeps while it runs: [`Pending::finish`] says `moved`,
/// [`Pending::discard`] takes it back after the tree was restored.
pub struct Pending {
    path: PathBuf,
    /// The record an earlier move left, which a discard puts back.
    previous: Option<Vec<u8>>,
    /// The hooks' bytes the record keeps, which a first move's discard removes.
    saved: Vec<PathBuf>,
    pub record: Value,
    worktree: String,
}

/// Write the record of `planned`, `pending`: the hooks' bytes first, then the record.
pub fn write_pending(planned: &Planned) -> Result<Pending, Stop> {
    let record = match (&planned.previous, &planned.repository) {
        (Some((_, previous)), _) => with_tree(previous, &planned.tree).map_err(|problem| {
            refused(format!(
                "{} cannot take another tree: {problem}",
                planned.record_path().display()
            ))
        })?,
        (None, Some(repository)) => first_record(&planned.tree.time, &planned.tree, repository),
        (None, None) => unreachable!("a first move plans the repository's part"),
    };
    let failed = |fault: crate::fault::Fault| refused(fault.to_string());
    let mut saved = Vec::new();
    for hook in planned
        .repository
        .iter()
        .flat_map(|repository| &repository.hooks)
    {
        if let (Some(relative), Some(bytes)) = (&hook.saved, &hook.bytes) {
            let path = path_in(&planned.directory, relative);
            storage::atomic_write(&path, ".relkit-move-", bytes).map_err(failed)?;
            saved.push(path);
        }
    }
    let path = planned.record_path();
    storage::atomic_write(&path, ".relkit-move-", &text(&record)).map_err(failed)?;
    Ok(Pending {
        path,
        previous: planned.previous.as_ref().map(|(bytes, _)| bytes.clone()),
        saved,
        record,
        worktree: planned.tree.worktree.clone(),
    })
}

impl Pending {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Say `moved`, with what the guard's writing wrote and removed for a first move.
    pub fn finish(&self, outside: Option<(&[String], &[String])>) -> Result<(), String> {
        let record = finished(&self.record, &self.worktree, outside);
        storage::atomic_write(&self.path, ".relkit-move-", &text(&record))
            .map_err(|fault| fault.to_string())
    }

    /// Take the record back once the tree is as it was: the earlier record, or none.
    pub fn discard(&self) -> Result<(), String> {
        if let Some(previous) = &self.previous {
            return storage::atomic_write(&self.path, ".relkit-move-", previous)
                .map_err(|fault| fault.to_string());
        }
        for path in self.saved.iter().chain([&self.path]) {
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(format!("{}: {error}", path.display())),
            }
        }
        // Only the directories the record made, and only when nothing else is in them.
        if let Some(directory) = self.path.parent() {
            let _ = std::fs::remove_dir(directory.join(SAVED));
            let _ = std::fs::remove_dir(directory);
        }
        Ok(())
    }
}

/// Each `(path, mode, blob)` that `git ls-files -s -z` lists.
pub fn index_entries(listed: &[u8]) -> Vec<(String, String, String)> {
    listed
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let entry = String::from_utf8_lossy(entry);
            let (head, path) = entry.split_once('\t')?;
            let mut parts = head.split(' ');
            let mode = parts.next()?.to_owned();
            let blob = parts.next()?.to_owned();
            Some((path.to_owned(), mode, blob))
        })
        .collect()
}

fn entry_blob(entry: &TreeEntry, path: &str) -> Option<String> {
    entry
        .files
        .iter()
        .find(|file| file.path == path)
        .and_then(|file| file.blob.clone())
}

/// The blob id Git gives the bytes at `path`, as they are.
fn hash_object(tree: &Tree, path: &Path) -> Result<String, Stop> {
    let shown = path.to_string_lossy().into_owned();
    let printed = tree.git(&["hash-object", "--no-filters", "--", &shown])?;
    Ok(String::from_utf8_lossy(&printed).trim().to_owned())
}

/// The permission bits of the file at `path`, such as `755`, where files have them.
fn mode_of(path: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .ok()
            .map(|metadata| format!("{:o}", metadata.permissions().mode() & 0o777))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// The time now in UTC, to the second.
fn now() -> String {
    jiff::Timestamp::now()
        .strftime("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

#[cfg(test)]
mod tests;
