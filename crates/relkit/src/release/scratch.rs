//! A release's temporary workspace with the reference's inventory (`storage.Workspace`
//! and `remember`): a file is recorded by its digest and identity, so it is removed
//! at cleanup only while it is still exactly those bytes, and stays writable meanwhile,
//! as a source snapshot a project's smoke runs in must.
//!
//! Directories and child scratch are the store's own [`Workspace`]'s; this adds the
//! files, which a release records after a consumer of its own wrote them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::candidate::digest;
use super::repo::Repo;
use super::{Error, Result, refused};
use crate::storage::{self, Entry, Identity, Workspace};

/// A workspace below `.git/relkit/tmp/` and the files recorded in it.
pub struct Scratch {
    workspace: Workspace,
    files: BTreeMap<PathBuf, (String, Identity)>,
}

impl Scratch {
    /// A new, empty workspace named `prefix` and a random suffix.
    pub fn create(repo: &Repo, prefix: &str) -> Result<Scratch> {
        Ok(Scratch {
            workspace: Workspace::create(&repo.root, prefix, repo.cancel)?,
            files: BTreeMap::new(),
        })
    }

    pub fn path(&self) -> &Path {
        self.workspace.path()
    }

    /// Record `path`, a file or a tree, as it is now: its directories, and each file by
    /// its digest. What is recorded once keeps its first record.
    pub fn remember(&mut self, path: &Path) -> Result<()> {
        let target = storage::inside(self.path(), path).map_err(Error::from)?;
        let mut pending = vec![target];
        while let Some(item) = pending.pop() {
            let item = storage::inside(self.path(), &item).map_err(Error::from)?;
            match storage::entry(&item).map_err(|error| unreadable(&item, error))? {
                Entry::Directory => {
                    self.workspace.remember_directory(&item)?;
                    for child in
                        std::fs::read_dir(&item).map_err(|error| unreadable(&item, error))?
                    {
                        pending.push(child.map_err(|error| unreadable(&item, error))?.path());
                    }
                }
                Entry::File => {
                    self.track_file(item, None)?;
                }
                Entry::Missing => {}
                _ => {
                    return Err(refused(format!(
                        "{} is a link or a special file; a release workspace holds neither",
                        item.display()
                    )));
                }
            }
        }
        Ok(())
    }

    pub fn record_file(&mut self, path: &Path, expected: Option<&str>) -> Result<()> {
        let item = storage::inside(self.path(), path)?;
        if storage::entry(&item).map_err(|error| unreadable(&item, error))? != Entry::File {
            return Err(refused(format!(
                "{} is not an ordinary file",
                item.display()
            )));
        }
        self.track_file(item, expected)
    }

    fn track_file(&mut self, item: PathBuf, expected: Option<&str>) -> Result<()> {
        if let Some(parent) = item.parent().filter(|parent| *parent != self.path()) {
            self.workspace.remember_directory(parent)?;
        }
        let relative = item
            .strip_prefix(self.path())
            .map(Path::to_path_buf)
            .unwrap_or_default();
        if let std::collections::btree_map::Entry::Vacant(slot) = self.files.entry(relative) {
            let identity = storage::identity(&item).map_err(|error| unreadable(&item, error))?;
            slot.insert((
                match expected {
                    Some(value) => value.to_owned(),
                    None => digest(&item)?,
                },
                identity,
            ));
        }
        Ok(())
    }

    pub fn remember_directory(&mut self, path: &Path) -> Result<()> {
        Ok(self.workspace.remember_directory(path)?)
    }

    /// Declare a directory made only to be a child's temporary directory.
    pub fn scratch(&mut self, path: &Path) -> Result<()> {
        Ok(self.workspace.scratch(path)?)
    }

    /// Remove what was recorded and is unchanged, then the workspace if that empties it;
    /// children's scratch only when `discard_scratch`. Returns whether it is gone.
    pub fn cleanup(&self, discard_scratch: bool) -> Result<bool> {
        storage::checked(self.path()).map_err(Error::from)?;
        for (relative, (recorded, identity)) in &self.files {
            let item =
                storage::inside(self.path(), &self.path().join(relative)).map_err(Error::from)?;
            let unchanged = storage::entry(&item).ok() == Some(Entry::File)
                && storage::identity(&item).ok().as_ref() == Some(identity)
                && digest(&item).ok().as_ref() == Some(recorded);
            if unchanged {
                std::fs::remove_file(&item).map_err(|error| unreadable(&item, error))?;
            }
        }
        Ok(self.workspace.cleanup(discard_scratch)?)
    }

    /// End the workspace after the work that used it: scratch discarded only after a
    /// success, nothing touched after an unconfirmed process cleanup, and whatever
    /// stays reported (`storage.temporary`).
    pub fn finish(&self, failed: bool, unconfirmed: bool) {
        let clean = !unconfirmed && self.cleanup(!failed).unwrap_or(false);
        if !clean {
            eprintln!(
                "relkit: retained unowned or changed temporary files: {}",
                self.path().display()
            );
        }
    }
}

fn unreadable(path: &Path, error: std::io::Error) -> super::Error {
    refused(format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::Cancel;

    fn repository() -> (tempfile::TempDir, PathBuf) {
        let directory = tempfile::tempdir().expect("scratch");
        let root = dunce::canonicalize(directory.path()).expect("root");
        std::fs::create_dir(root.join(".git")).expect(".git");
        (directory, root)
    }

    #[test]
    fn an_unchanged_recorded_file_is_removed_and_a_changed_one_kept() {
        let (_directory, root) = repository();
        let cancel = Cancel::new();
        let repo = Repo::new(root, &cancel);
        let mut scratch = Scratch::create(&repo, "release-").expect("workspace");
        let source = scratch.path().join("source");
        std::fs::create_dir_all(source.join("deep")).expect("source");
        std::fs::write(source.join("deep/kept.txt"), "one").expect("kept");
        std::fs::write(source.join("gone.txt"), "two").expect("gone");
        scratch.remember(&source).expect("remember");
        // Still writable after it is recorded: a smoke may rewrite a file of its source.
        std::fs::write(source.join("deep/kept.txt"), "changed").expect("rewrite");
        assert!(!scratch.cleanup(true).expect("cleanup"));
        assert!(source.join("deep/kept.txt").is_file());
        assert!(!source.join("gone.txt").exists());
        std::fs::remove_file(source.join("deep/kept.txt")).expect("remove");
        assert!(scratch.cleanup(true).expect("cleanup"));
        assert!(!scratch.path().exists());
    }
}
