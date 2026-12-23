//! One inventory of what an audit publishes, taken once per run: what Git lists, what
//! its index holds and which of it the next `git add -A` would publish, or, in the
//! index scope, what the index alone holds.
//!
//! The three listings of the worktree run at the same time; the index takes one. Paths
//! stay the bytes Git printed, and are
//! ordered as the reference orders them: by code point, with each byte that is not
//! UTF-8 counted as the lone surrogate Python's `surrogateescape` decodes it to.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::fault::Fault;
use crate::git;
use crate::process::Cancel;
use crate::storage::{self, Entry};

/// A path relative to the repository root, `/`-separated, as Git prints it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GitPath(Vec<u8>);

impl GitPath {
    pub fn new(bytes: impl Into<Vec<u8>>) -> GitPath {
        GitPath(bytes.into())
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The path as text, when it is UTF-8.
    pub fn to_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.0).ok()
    }

    /// The path as text for a message, with any byte that is not UTF-8 replaced.
    pub fn lossy(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.0)
    }

    /// Where the path is below `root` on this machine.
    pub fn under(&self, root: &Path) -> PathBuf {
        let mut path = root.to_path_buf();
        for part in self.0.split(|byte| *byte == b'/') {
            #[cfg(unix)]
            path.push(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(part));
            #[cfg(not(unix))]
            path.push(&*String::from_utf8_lossy(part));
        }
        path
    }

    /// The suffix of the path's last component as Python's `PurePath.suffix` gives it:
    /// from its last dot, not counting the dots that start the name.
    pub fn suffix(&self) -> &[u8] {
        let name = match self.0.iter().rposition(|byte| *byte == b'/') {
            Some(slash) => &self.0[slash + 1..],
            None => &self.0[..],
        };
        let leading = name.iter().take_while(|byte| **byte == b'.').count();
        let name = &name[leading..];
        match name.iter().rposition(|byte| *byte == b'.') {
            Some(dot) => &name[dot..],
            None => b"",
        }
    }

    /// Its components before the last, each as the path up to and including it.
    fn parents(&self) -> impl Iterator<Item = &[u8]> {
        self.0
            .iter()
            .enumerate()
            .filter(|(_, byte)| **byte == b'/')
            .map(|(index, _)| &self.0[..index])
    }
}

impl Ord for GitPath {
    fn cmp(&self, other: &GitPath) -> Ordering {
        python_order(&self.0, &other.0)
    }
}

impl PartialOrd for GitPath {
    fn partial_cmp(&self, other: &GitPath) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The order of the two byte strings decoded as Python decodes a path, by code point.
fn python_order(left: &[u8], right: &[u8]) -> Ordering {
    match (std::str::from_utf8(left), std::str::from_utf8(right)) {
        // UTF-8 orders its bytes as their code points.
        (Ok(_), Ok(_)) => left.cmp(right),
        _ => code_points(left).cmp(code_points(right)),
    }
}

fn code_points(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    bytes.utf8_chunks().flat_map(|chunk| {
        chunk
            .valid()
            .chars()
            .map(u32::from)
            .chain(chunk.invalid().iter().map(|byte| 0xDC00 | u32::from(*byte)))
    })
}

/// One record of `git ls-files --stage`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub path: GitPath,
    /// The fields before the path: mode, object name and stage, when well formed.
    pub fields: Vec<String>,
}

impl IndexEntry {
    pub fn mode(&self) -> Option<&str> {
        self.fields.first().map(String::as_str)
    }
}

/// What an audit publishes: the next `git add -A` of the worktree, or the next commit,
/// which is what the index holds.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Worktree,
    Index,
}

impl Scope {
    /// `data.scope`.
    pub fn name(self) -> &'static str {
        match self {
            Scope::Worktree => "worktree",
            Scope::Index => "staged",
        }
    }
}

/// What an audit reads from Git about what it publishes.
#[derive(Debug, Default)]
pub struct Inventory {
    /// Whether the paths are published from the worktree or from the index. In the
    /// index scope every path is read from the index, and the worktree is not looked at.
    pub scope: Scope,
    /// Tracked paths and untracked ones Git does not ignore, in the reference's order;
    /// a path the index holds at several stages is listed once per stage.
    pub listed: Vec<GitPath>,
    /// The index, in its own order.
    pub index: Vec<IndexEntry>,
    /// Paths marked skip-worktree: absent from the worktree by design.
    pub skipped: HashSet<GitPath>,
    /// The listed paths the audit publishes. In the worktree scope, those present after
    /// the next `git add -A`: files, symlinks, skip-worktree paths and gitlink
    /// directories, never a path below a symlink; in the index scope, every listed path.
    pub worktree: Vec<GitPath>,
}

impl Inventory {
    /// Take the inventory of the worktree at `root`.
    pub fn take(root: &Path, cancel: &Cancel) -> Result<Inventory, Fault> {
        let listing = |arguments: &'static [&'static str], fallback: &'static str| {
            move || -> Result<Vec<u8>, Fault> {
                let output = git::run(root, arguments, None, cancel)?;
                if !output.success() {
                    return Err(Fault::Failed(output.message(fallback)));
                }
                Ok(output.stdout)
            }
        };
        let (listed, staged, tagged) = std::thread::scope(|scope| {
            let listed = scope.spawn(listing(
                &[
                    "ls-files",
                    "-z",
                    "--cached",
                    "--others",
                    "--exclude-standard",
                ],
                "git ls-files failed",
            ));
            let tagged = scope.spawn(listing(
                &["ls-files", "-t", "-z"],
                "git ls-files sparse inventory failed",
            ));
            let staged = listing(
                &["ls-files", "-s", "-z"],
                "git ls-files mode inventory failed",
            )();
            (
                listed.join().expect("the listing thread does not panic"),
                staged,
                tagged.join().expect("the listing thread does not panic"),
            )
        });
        let mut inventory = Inventory {
            scope: Scope::Worktree,
            listed: records(&listed?).map(GitPath::new).collect(),
            index: records(&staged?).filter_map(index_entry).collect(),
            skipped: records(&tagged?)
                .filter(|record| record.len() >= 3 && record.starts_with(b"S "))
                .map(|record| GitPath::new(&record[2..]))
                .collect(),
            worktree: Vec::new(),
        };
        inventory.listed.sort();
        inventory.worktree = inventory.present(root)?;
        Ok(inventory)
    }

    /// Take the inventory of the index at `root`, which the next commit publishes: every
    /// indexed path, once per stage, from one listing. Untracked files are not in it,
    /// and what the worktree holds at a path does not matter.
    pub fn take_index(root: &Path, cancel: &Cancel) -> Result<Inventory, Fault> {
        let output = git::run(root, &["ls-files", "-s", "-z"], None, cancel)?;
        if !output.success() {
            return Err(Fault::Failed(
                output.message("git ls-files mode inventory failed"),
            ));
        }
        let index: Vec<IndexEntry> = records(&output.stdout).filter_map(index_entry).collect();
        let mut listed: Vec<GitPath> = index.iter().map(|entry| entry.path.clone()).collect();
        listed.sort();
        Ok(Inventory {
            scope: Scope::Index,
            worktree: listed.clone(),
            listed,
            index,
            skipped: HashSet::new(),
        })
    }

    /// Each indexed path's mode; for a path at several stages, the last one listed.
    pub fn modes(&self) -> HashMap<&GitPath, &str> {
        self.index
            .iter()
            .filter_map(|entry| Some((&entry.path, entry.mode()?)))
            .collect()
    }

    fn present(&self, root: &Path) -> Result<Vec<GitPath>, Fault> {
        let modes = self.modes();
        let mut parents = Parents::default();
        let mut present = Vec::new();
        for relative in &self.listed {
            if self.skipped.contains(relative) {
                present.push(relative.clone());
                continue;
            }
            if parents.has_symlink(root, relative)? {
                continue;
            }
            let path = relative.under(root);
            let gitlink = modes.get(relative) == Some(&"160000");
            let kept = match storage::entry(&path) {
                Ok(Entry::File | Entry::Symlink) => true,
                Ok(Entry::Directory) => gitlink,
                // A junction or other link that is not a symlink counts by its target.
                Ok(Entry::OtherLink) => match std::fs::metadata(&path) {
                    Ok(target) => target.is_file() || (gitlink && target.is_dir()),
                    Err(_) => false,
                },
                Ok(Entry::Missing | Entry::Other) | Err(_) => false,
            };
            if kept {
                present.push(relative.clone());
            }
        }
        Ok(present)
    }
}

/// The non-empty records of NUL-separated Git output.
fn records(output: &[u8]) -> impl Iterator<Item = &[u8]> {
    output
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
}

fn index_entry(record: &[u8]) -> Option<IndexEntry> {
    let tab = record.iter().position(|byte| *byte == b'\t')?;
    Some(IndexEntry {
        path: GitPath::new(&record[tab + 1..]),
        fields: String::from_utf8_lossy(&record[..tab])
            .split_whitespace()
            .map(str::to_owned)
            .collect(),
    })
}

/// Whether a component above `relative` is a symlink. A junction or another directory
/// reparse point there is refused.
pub fn below_symlink(root: &Path, relative: &GitPath) -> Result<bool, Fault> {
    Parents::default().has_symlink(root, relative)
}

/// What each parent directory of the listed paths is, looked at once per run.
#[derive(Default)]
struct Parents(HashMap<Vec<u8>, Parent>);

#[derive(Clone, Copy)]
enum Parent {
    Missing,
    Symlink,
    Directory,
}

impl Parents {
    /// Whether a component above `relative` is a symlink. A junction or another
    /// directory reparse point there is refused: what it points at is not the
    /// repository's.
    fn has_symlink(&mut self, root: &Path, relative: &GitPath) -> Result<bool, Fault> {
        for parent in relative.parents() {
            let kind = match self.0.get(parent) {
                Some(kind) => *kind,
                None => {
                    let path = GitPath::new(parent).under(root);
                    let kind = match storage::entry(&path) {
                        Ok(Entry::Missing) => Parent::Missing,
                        Ok(Entry::Symlink) => Parent::Symlink,
                        Ok(Entry::OtherLink) => {
                            return Err(Fault::Failed(format!(
                                "publication path {} traverses a junction or directory reparse \
                                 point at {}; remove the junction or replace it with a real \
                                 directory",
                                relative.lossy(),
                                path.display()
                            )));
                        }
                        Ok(Entry::File | Entry::Directory | Entry::Other) => Parent::Directory,
                        Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => {
                            Parent::Missing
                        }
                        Err(error) => {
                            return Err(Fault::Failed(format!("{}: {error}", path.display())));
                        }
                    };
                    self.0.insert(parent.to_vec(), kind);
                    kind
                }
            };
            match kind {
                Parent::Missing => return Ok(false),
                Parent::Symlink => return Ok(true),
                Parent::Directory => {}
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &[u8]) -> GitPath {
        GitPath::new(text)
    }

    #[test]
    fn paths_sort_by_code_point_with_undecodable_bytes_as_lone_surrogates() {
        // Expected order from CPython 3.15.2: sorted() of the surrogateescape decodings.
        // U+E000 sorts after the lone surrogate U+DCFF the byte 0xFF decodes to, while
        // its UTF-8 bytes (EE 80 80) sort before 0xFF.
        let mut paths = vec![
            path(b"b"),
            path("\u{e000}".as_bytes()),
            path(b"a\xff"),
            path(b"\xff"),
            path(b"a"),
            path("\u{d7ff}".as_bytes()),
            path("é".as_bytes()),
        ];
        paths.sort();
        let expected = vec![
            path(b"a"),
            path(b"a\xff"),
            path(b"b"),
            path("é".as_bytes()),
            path("\u{d7ff}".as_bytes()),
            path(b"\xff"),
            path("\u{e000}".as_bytes()),
        ];
        assert_eq!(paths, expected);
    }

    #[test]
    fn the_suffix_is_pythons() {
        // PurePath(name).suffix in CPython 3.15.2 for each name.
        for (name, suffix) in [
            (&b"docs/README.md"[..], &b".md"[..]),
            (b"a.b.MD", b".MD"),
            (b".md", b""),
            (b"dir.d/file", b""),
            (b"name.", b"."),
            (b"..a", b""),
            (b".a.", b"."),
            (b"x", b""),
        ] {
            assert_eq!(
                path(name).suffix(),
                suffix,
                "{}",
                String::from_utf8_lossy(name)
            );
        }
    }

    #[test]
    fn a_path_is_placed_below_the_root_component_by_component() {
        let root = Path::new("root");
        assert_eq!(
            path(b"a/b/c.txt").under(root),
            root.join("a").join("b").join("c.txt")
        );
    }

    #[test]
    fn index_records_keep_their_fields_and_path() {
        let entry = index_entry(b"100644 0123abcd 0\tdir/name with\ttab").expect("entry");
        assert_eq!(entry.path, path(b"dir/name with\ttab"));
        assert_eq!(entry.fields, ["100644", "0123abcd", "0"]);
        assert_eq!(entry.mode(), Some("100644"));
        assert!(index_entry(b"no tab here").is_none());
    }

    fn git(root: &Path, arguments: &[&str]) {
        let output = git::run(root, arguments, None, &Cancel::new()).expect("git");
        assert!(output.success(), "{}", output.message("git failed"));
    }

    fn write(root: &Path, relative: &str, text: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("directories");
        std::fs::write(path, text).expect("write");
    }

    fn names(paths: &[GitPath]) -> Vec<String> {
        paths.iter().map(|path| path.lossy().into_owned()).collect()
    }

    #[test]
    fn the_worktree_is_what_the_next_add_publishes() {
        let directory = tempfile::tempdir().expect("directory");
        let root = directory.path();
        git(root, &["init", "-q"]);
        write(root, ".gitignore", "ignored.txt\n");
        write(root, "tracked.txt", "a\n");
        write(root, "deleted.txt", "b\n");
        write(root, "sparse.txt", "c\n");
        write(root, "dir/nested.txt", "d\n");
        git(root, &["add", "-A"]);
        std::fs::remove_file(root.join("deleted.txt")).expect("delete");
        git(root, &["update-index", "--skip-worktree", "sparse.txt"]);
        std::fs::remove_file(root.join("sparse.txt")).expect("sparse");
        write(root, "untracked.txt", "e\n");
        write(root, "ignored.txt", "f\n");

        let inventory = Inventory::take(root, &Cancel::new()).expect("inventory");
        assert_eq!(
            names(&inventory.listed),
            [
                ".gitignore",
                "deleted.txt",
                "dir/nested.txt",
                "sparse.txt",
                "tracked.txt",
                "untracked.txt"
            ]
        );
        // The deleted file is gone; the sparse one is published from the index.
        assert_eq!(
            names(&inventory.worktree),
            [
                ".gitignore",
                "dir/nested.txt",
                "sparse.txt",
                "tracked.txt",
                "untracked.txt"
            ]
        );
        assert_eq!(
            names(&inventory.skipped.iter().cloned().collect::<Vec<_>>()),
            ["sparse.txt"]
        );
        assert_eq!(inventory.index.len(), 5);
        assert_eq!(
            inventory.modes().get(&path(b"tracked.txt")),
            Some(&"100644")
        );
    }

    #[test]
    fn the_index_scope_is_what_the_index_holds_each_stage_once() {
        let directory = tempfile::tempdir().expect("directory");
        let root = directory.path();
        git(root, &["init", "-q"]);
        write(root, "tracked.txt", "a\n");
        write(root, "deleted.txt", "b\n");
        write(root, "conflict.txt", "c\n");
        git(root, &["add", "-A"]);
        std::fs::remove_file(root.join("deleted.txt")).expect("delete");
        write(root, "untracked.txt", "d\n");
        let output = git::run(
            root,
            &["hash-object", "-w", "conflict.txt"],
            None,
            &Cancel::new(),
        )
        .expect("hash");
        let blob = String::from_utf8(output.stdout).expect("object");
        let blob = blob.trim();
        let stages: String = (1..=3)
            .map(|stage| format!("100644 {blob} {stage}\tconflict.txt\n"))
            .collect();
        let entries = format!("0 {}\tconflict.txt\n{stages}", "0".repeat(40));
        let output = git::run(
            root,
            &["update-index", "--index-info"],
            Some(entries.into_bytes()),
            &Cancel::new(),
        )
        .expect("git");
        assert!(output.success(), "{}", output.message("unmerge failed"));

        let inventory = Inventory::take_index(root, &Cancel::new()).expect("inventory");
        assert_eq!(inventory.scope, Scope::Index);
        // The deleted file is still published; the untracked one is not.
        let expected = [
            "conflict.txt",
            "conflict.txt",
            "conflict.txt",
            "deleted.txt",
            "tracked.txt",
        ];
        assert_eq!(names(&inventory.listed), expected);
        assert_eq!(names(&inventory.worktree), expected);
        assert_eq!(inventory.index.len(), 5);
        assert!(inventory.skipped.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_path_below_a_symlink_is_not_in_the_worktree_but_the_symlink_is() {
        let directory = tempfile::tempdir().expect("directory");
        let root = directory.path();
        git(root, &["init", "-q"]);
        write(root, "real/file.txt", "a\n");
        git(root, &["add", "-A"]);
        std::fs::rename(root.join("real"), root.join("moved")).expect("move");
        std::os::unix::fs::symlink("moved", root.join("real")).expect("link");
        write(root, "link-target.txt", "b\n");
        std::os::unix::fs::symlink("link-target.txt", root.join("pointer")).expect("link");

        let inventory = Inventory::take(root, &Cancel::new()).expect("inventory");
        let worktree = names(&inventory.worktree);
        assert!(
            !worktree.contains(&"real/file.txt".to_owned()),
            "{worktree:?}"
        );
        assert!(worktree.contains(&"pointer".to_owned()), "{worktree:?}");
        assert!(worktree.contains(&"real".to_owned()), "{worktree:?}");
    }

    /// A repository whose tracked directory `docs` became a link to a directory outside
    /// it that holds a file of the same name: a junction on Windows, a symlink elsewhere.
    fn a_directory_replaced_by_a_link() -> (tempfile::TempDir, std::path::PathBuf) {
        let directory = tempfile::tempdir().expect("directory");
        let base = dunce::canonicalize(directory.path()).expect("canonical");
        let root = base.join("repository");
        write(&root, "docs/example.md", "public\n");
        write(&root, "README.md", "# Example\n");
        write(&base, "elsewhere/example.md", "private\n");
        git(&root, &["init", "-q"]);
        git(&root, &["add", "-A"]);
        std::fs::remove_dir_all(root.join("docs")).expect("delete");
        storage::link_directory(&base.join("elsewhere"), &root.join("docs"));
        assert_eq!(
            std::fs::read(root.join("docs").join("example.md")).expect("through the link"),
            b"private\n"
        );
        (directory, root)
    }

    #[test]
    fn a_directory_replaced_by_a_link_does_not_change_the_index_scope() {
        let (_directory, root) = a_directory_replaced_by_a_link();
        let inventory = Inventory::take_index(&root, &Cancel::new()).expect("inventory");
        assert_eq!(names(&inventory.worktree), ["README.md", "docs/example.md"]);
    }

    #[cfg(windows)]
    #[test]
    fn a_tracked_path_below_a_junction_refuses_the_worktree_and_names_the_junction() {
        let (_directory, root) = a_directory_replaced_by_a_link();
        let expected = format!(
            "publication path docs/example.md traverses a junction or directory reparse point \
             at {}; remove the junction or replace it with a real directory",
            root.join("docs").display()
        );
        let taken = Inventory::take(&root, &Cancel::new()).expect_err("refused");
        assert_eq!(taken.to_string(), expected);
        // The snapshot asks about each sparse path by itself.
        let asked = below_symlink(&root, &path(b"docs/example.md")).expect_err("refused");
        assert_eq!(asked.to_string(), expected);
    }

    #[cfg(windows)]
    #[test]
    fn an_untracked_junction_is_refused_rather_than_read_as_the_repositorys() {
        let directory = tempfile::tempdir().expect("directory");
        let base = dunce::canonicalize(directory.path()).expect("canonical");
        let root = base.join("repository");
        write(&root, "README.md", "# Example\n");
        write(&base, "elsewhere/example.md", "private\n");
        git(&root, &["init", "-q"]);
        storage::link_directory(&base.join("elsewhere"), &root.join("linked"));

        // Git lists what a junction leads to as files of the repository.
        let refusal = Inventory::take(&root, &Cancel::new()).expect_err("refused");
        assert!(
            refusal.to_string().starts_with(&format!(
                "publication path linked/example.md traverses a junction or directory reparse \
                 point at {}; ",
                root.join("linked").display()
            )),
            "{refusal}"
        );
    }

    #[test]
    fn a_listing_that_fails_names_gits_message() {
        // A `.git` file naming no repository stops Git here, so that no repository
        // above the temporary directory can answer.
        let directory = tempfile::tempdir().expect("directory");
        std::fs::write(
            directory.path().join(".git"),
            "gitdir: missing-repository\n",
        )
        .expect("gitfile");
        let error = Inventory::take(directory.path(), &Cancel::new()).expect_err("no repository");
        // Git's own words, whatever its version: 2.52 on Linux says the repository is not
        // one, Git for Windows that the gitfile points to no valid repository.
        assert!(error.to_string().starts_with("fatal: "), "{error}");
    }
}
