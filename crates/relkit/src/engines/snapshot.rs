//! The snapshot the engines scan: the tree the next `git add -A` would publish, or the
//! index the next commit would, copied into the run's workspace, so an engine never
//! reads `.git`, caches, dependencies or ignored private mounts.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::exposure::index;
use crate::fault::Fault;
use crate::git;
use crate::inventory::{GitPath, Inventory, Scope, below_symlink};
use crate::process::Cancel;
use crate::storage::{self, Entry};

/// Suffixes of the files Lychee checks, compared in lower case.
pub const MARKDOWN_SUFFIXES: [&str; 5] = [".md", ".markdown", ".mdown", ".mkd", ".mdx"];

/// The worktree's Markdown files, in inventory order.
pub fn markdown_paths(inventory: &Inventory) -> Vec<&GitPath> {
    inventory
        .worktree
        .iter()
        .filter(|path| {
            let suffix = String::from_utf8_lossy(path.suffix()).to_lowercase();
            MARKDOWN_SUFFIXES.contains(&suffix.as_str())
        })
        .collect()
}

/// Build in `destination` what the inventory's scope publishes: the next-add boundary
/// of the worktree, or an export of the index.
pub fn materialize(
    root: &Path,
    destination: &Path,
    inventory: &Inventory,
    cancel: &Cancel,
) -> Result<(), Fault> {
    match inventory.scope {
        Scope::Worktree => materialize_worktree(root, destination, inventory, cancel),
        Scope::Index => checkout_index(root, destination, inventory, None, cancel),
    }
}

/// Build the next-add boundary in `destination`: each worktree path as the worktree has
/// it. A skip-worktree path is absent from the worktree by design, so its published bytes
/// are the indexed ones. A symlink is published as its link text, never followed into
/// what it points at, and a gitlink is an empty directory: its repository is not this
/// one's to read.
pub fn materialize_worktree(
    root: &Path,
    destination: &Path,
    inventory: &Inventory,
    cancel: &Cancel,
) -> Result<(), Fault> {
    for skipped in &inventory.skipped {
        if below_symlink(root, skipped)? {
            return Err(Fault::failed(
                "a worktree symlink conflicts with a sparse index path",
            ));
        }
    }
    let from_index: HashSet<&GitPath> = inventory
        .worktree
        .iter()
        .filter(|path| inventory.skipped.contains(*path))
        .collect();
    if !from_index.is_empty() {
        checkout_index(root, destination, inventory, Some(&from_index), cancel)?;
    }
    let modes = inventory.modes();
    let mut parents: HashSet<PathBuf> = HashSet::from([destination.to_path_buf()]);
    for relative in &inventory.worktree {
        if inventory.skipped.contains(relative) {
            continue;
        }
        let source = relative.under(root);
        let target = storage::inside(destination, &relative.under(destination))?;
        let written =
            |error: std::io::Error| Fault::Failed(format!("{}: {error}", target.display()));
        let kind = storage::entry(&source).map_err(written)?;
        let is_link = kind == Entry::Symlink;
        let is_file = match kind {
            Entry::File => true,
            Entry::OtherLink => std::fs::metadata(&source).is_ok_and(|target| target.is_file()),
            _ => false,
        };
        if is_link || is_file {
            if !from_index.is_empty() && std::fs::symlink_metadata(&target).is_ok() {
                clear_snapshot_path(destination, &target)?;
            }
            let parent = target.parent().expect("a path below the snapshot");
            if !parents.contains(parent) {
                std::fs::create_dir_all(parent).map_err(written)?;
                parents.insert(parent.to_path_buf());
            }
            if is_link {
                let link = std::fs::read_link(&source).map_err(written)?;
                std::fs::write(&target, link_text(&link)).map_err(written)?;
            } else {
                std::fs::copy(&source, &target).map_err(written)?;
            }
        } else if modes.get(relative) == Some(&"160000") && source.is_dir() {
            std::fs::create_dir_all(&target).map_err(written)?;
        }
    }
    Ok(())
}

/// A symlink's target as the bytes of its published text.
fn link_text(link: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        std::os::unix::ffi::OsStrExt::as_bytes(link.as_os_str()).to_vec()
    }
    #[cfg(not(unix))]
    {
        link.to_string_lossy().into_owned().into_bytes()
    }
}

/// Remove what an index checkout put at `destination` inside `snapshot`, and the
/// directories that leaves empty.
fn clear_snapshot_path(snapshot: &Path, destination: &Path) -> Result<(), Fault> {
    if !destination.starts_with(snapshot) {
        return Err(Fault::failed("snapshot path escaped its temporary root"));
    }
    storage::inside(snapshot, destination)?;
    let failed =
        |error: std::io::Error| Fault::Failed(format!("{}: {error}", destination.display()));
    match storage::entry(destination).map_err(failed)? {
        Entry::Directory => std::fs::remove_dir_all(destination).map_err(failed)?,
        Entry::Missing => {}
        _ => std::fs::remove_file(destination).map_err(failed)?,
    }
    let mut parent = destination.parent();
    while let Some(directory) = parent {
        if directory == snapshot
            || !directory.is_dir()
            || std::fs::read_dir(directory)
                .map_err(failed)?
                .next()
                .is_some()
        {
            break;
        }
        std::fs::remove_dir(directory).map_err(failed)?;
        parent = directory.parent();
    }
    Ok(())
}

/// Write the indexed bytes of the paths in `only`, or of every indexed path, into
/// `destination`, read as Git's blobs: no smudge filter or line-ending conversion runs,
/// and no external content, such as a Git LFS object, is fetched. A symlink is written
/// as the target it records and a gitlink as an empty directory. An unmerged index is
/// refused: it holds no one version to publish.
fn checkout_index(
    root: &Path,
    destination: &Path,
    inventory: &Inventory,
    only: Option<&HashSet<&GitPath>>,
    cancel: &Cancel,
) -> Result<(), Fault> {
    let mut order: Vec<String> = Vec::new();
    let mut blobs: HashMap<String, Vec<(&GitPath, &str)>> = HashMap::new();
    let mut gitlinks = Vec::new();
    for entry in &inventory.index {
        let [mode, object_id, stage] = entry.fields.as_slice() else {
            return Err(Fault::failed(
                "git ls-files returned a malformed index entry",
            ));
        };
        if stage != "0" {
            return Err(Fault::failed("cannot scan an unmerged index"));
        }
        if only.is_some_and(|only| !only.contains(&entry.path)) {
            continue;
        }
        match mode.as_str() {
            "160000" => gitlinks.push(&entry.path),
            "100644" | "100755" | "120000" => {
                let paths = blobs.entry(object_id.clone()).or_default();
                if paths.is_empty() {
                    order.push(object_id.clone());
                }
                paths.push((&entry.path, mode.as_str()));
            }
            _ => {
                return Err(Fault::failed(
                    "git ls-files returned an unsupported index mode",
                ));
            }
        }
    }
    if !order.is_empty() {
        let mut input = order.join("\n").into_bytes();
        input.push(b'\n');
        let sizes = git::run(
            root,
            &[
                "cat-file",
                "--batch-check=%(objectname) %(objecttype) %(objectsize)",
            ],
            Some(input),
            cancel,
        )?;
        if !sizes.success() {
            return Err(Fault::Failed(
                sizes.message("git cat-file --batch-check failed"),
            ));
        }
        let mut sized = Vec::new();
        for line in String::from_utf8_lossy(&sizes.stdout).lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let size = match fields.as_slice() {
                [object_id, "blob", size] if blobs.contains_key(*object_id) => {
                    size.parse::<u64>().ok()
                }
                _ => None,
            }
            .ok_or_else(|| Fault::failed("git cat-file returned an unexpected index object"))?;
            sized.push((fields[0].to_owned(), size));
        }
        let described: HashSet<&str> = sized.iter().map(|(id, _)| id.as_str()).collect();
        if described.len() != blobs.len() {
            return Err(Fault::failed(
                "git cat-file did not describe every indexed blob",
            ));
        }
        // One Git process per piece of bounded bytes: a process per few objects cost
        // more than reading the objects.
        for piece in index::pieces(sized, git::BATCH_BYTES) {
            for (object_id, payload) in git::batch_objects(root, &piece, "blob", cancel)? {
                for (relative, mode) in &blobs[&object_id] {
                    let target = storage::inside(destination, &relative.under(destination))?;
                    write_new(&target, &payload, *mode == "100755")?;
                }
            }
        }
    }
    for relative in gitlinks {
        let target = storage::inside(destination, &relative.under(destination))?;
        std::fs::create_dir_all(&target)
            .map_err(|error| Fault::Failed(format!("{}: {error}", target.display())))?;
    }
    Ok(())
}

/// Create `target` with `payload`, refusing to overwrite anything.
fn write_new(target: &Path, payload: &[u8], executable: bool) -> Result<(), Fault> {
    use std::io::Write;
    let failed = |error: std::io::Error| Fault::Failed(format!("{}: {error}", target.display()));
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(failed)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(failed)?;
    file.write_all(payload).map_err(failed)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if executable { 0o755 } else { 0o644 };
        file.set_permissions(std::fs::Permissions::from_mode(mode))
            .map_err(failed)?;
    }
    #[cfg(not(unix))]
    let _ = executable;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(root: &Path, arguments: &[&str]) {
        let output = git::run(root, arguments, None, &Cancel::new()).expect("git");
        assert!(output.success(), "{}", output.message("git failed"));
    }

    fn write(root: &Path, relative: &str, bytes: &[u8]) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("directories");
        std::fs::write(path, bytes).expect("write");
    }

    fn files(root: &Path) -> Vec<(String, Vec<u8>)> {
        let mut found = Vec::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(directory) = pending.pop() {
            for entry in std::fs::read_dir(&directory).expect("read") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    let relative = path.strip_prefix(root).expect("below").to_string_lossy();
                    found.push((
                        relative.replace('\\', "/"),
                        std::fs::read(&path).expect("bytes"),
                    ));
                }
            }
        }
        found.sort();
        found
    }

    #[test]
    fn the_snapshot_is_the_next_add_with_sparse_paths_from_the_index() {
        let directory = tempfile::tempdir().expect("directory");
        let root = dunce::canonicalize(directory.path()).expect("canonical");
        let repository = root.join("repository");
        std::fs::create_dir(&repository).expect("repository");
        git(&repository, &["init", "-q"]);
        git(&repository, &["config", "core.autocrlf", "false"]);
        write(&repository, ".gitignore", b"ignored.txt\n");
        write(&repository, "tracked.txt", b"worktree bytes\r\n");
        write(&repository, "docs/sparse.md", b"indexed bytes\n");
        git(&repository, &["add", "-A"]);
        git(
            &repository,
            &["update-index", "--skip-worktree", "docs/sparse.md"],
        );
        std::fs::remove_file(repository.join("docs/sparse.md")).expect("sparse");
        write(&repository, "tracked.txt", b"changed in the worktree\n");
        write(&repository, "untracked.txt", b"new\n");
        write(&repository, "ignored.txt", b"private\n");

        let cancel = Cancel::new();
        let inventory = Inventory::take(&repository, &cancel).expect("inventory");
        let snapshot = root.join("snapshot");
        std::fs::create_dir(&snapshot).expect("snapshot");
        materialize_worktree(&repository, &snapshot, &inventory, &cancel).expect("snapshot");
        assert_eq!(
            files(&snapshot),
            vec![
                (".gitignore".to_owned(), b"ignored.txt\n".to_vec()),
                ("docs/sparse.md".to_owned(), b"indexed bytes\n".to_vec()),
                (
                    "tracked.txt".to_owned(),
                    b"changed in the worktree\n".to_vec()
                ),
                ("untracked.txt".to_owned(), b"new\n".to_vec()),
            ]
        );
        let markdown: Vec<_> = markdown_paths(&inventory)
            .iter()
            .map(|path| path.lossy().into_owned())
            .collect();
        assert_eq!(markdown, ["docs/sparse.md"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_is_published_as_its_link_text() {
        let directory = tempfile::tempdir().expect("directory");
        let root = dunce::canonicalize(directory.path()).expect("canonical");
        let repository = root.join("repository");
        std::fs::create_dir(&repository).expect("repository");
        git(&repository, &["init", "-q"]);
        write(&root, "outside-secret.txt", b"private\n");
        std::os::unix::fs::symlink("../outside-secret.txt", repository.join("pointer"))
            .expect("link");
        let cancel = Cancel::new();
        let inventory = Inventory::take(&repository, &cancel).expect("inventory");
        let snapshot = root.join("snapshot");
        std::fs::create_dir(&snapshot).expect("snapshot");
        materialize_worktree(&repository, &snapshot, &inventory, &cancel).expect("snapshot");
        assert_eq!(
            files(&snapshot),
            vec![("pointer".to_owned(), b"../outside-secret.txt".to_vec())]
        );
    }
}
