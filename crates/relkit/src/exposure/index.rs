//! The indexed bytes of the paths an audit reads from the index
//! (`audit._IndexPayloads`): every path of the index audit, and the skip-worktree paths
//! of the worktree audit, absent from the worktree by design and published from the
//! index.
//!
//! The objects come from `git cat-file --batch` in pieces bounded by bytes, so memory
//! stays bounded however much the index holds; a scan with few such paths reads them all
//! with one process. A path without a stage-0 entry has no object to read.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::fault::Fault;
use crate::git;
use crate::inventory::{GitPath, Inventory};
use crate::process::Cancel;

/// Where the indexed bytes of the wanted paths are, and how they are read.
#[derive(Debug, Default)]
pub struct IndexPayloads {
    /// Each wanted path with a merged entry, and its object.
    objects: HashMap<GitPath, String>,
    /// The objects in the order the paths were asked for, each once, in pieces of at
    /// most the budget's bytes; a larger object is a piece alone.
    pieces: Vec<Vec<String>>,
}

impl IndexPayloads {
    /// Locate the objects of `wanted` in the index. Their sizes, read with one
    /// `git cat-file --batch-check`, bound each piece to `budget` bytes.
    pub fn new<'a>(
        root: &Path,
        inventory: &Inventory,
        wanted: impl IntoIterator<Item = &'a GitPath>,
        budget: u64,
        cancel: &Cancel,
    ) -> Result<IndexPayloads, Fault> {
        let merged: HashMap<&GitPath, &str> = inventory
            .index
            .iter()
            .filter(|entry| {
                entry.fields.len() == 3 && entry.fields[2] == "0" && entry.fields[0] != "160000"
            })
            .map(|entry| (&entry.path, entry.fields[1].as_str()))
            .collect();
        let mut objects = HashMap::new();
        let mut seen: HashSet<&str> = HashSet::new();
        let mut ordered: Vec<String> = Vec::new();
        for path in wanted {
            let Some(&object) = merged.get(path) else {
                continue;
            };
            objects.insert(path.clone(), object.to_owned());
            if seen.insert(object) {
                ordered.push(object.to_owned());
            }
        }
        if ordered.is_empty() {
            return Ok(IndexPayloads::default());
        }
        let sizes = sizes(root, &ordered, cancel)?;
        let sized = ordered.into_iter().map(|object| {
            let size = sizes.get(&object).copied().unwrap_or(0);
            (object, size)
        });
        Ok(IndexPayloads {
            objects,
            pieces: pieces(sized, budget),
        })
    }

    /// The object of `path` in the index, or `None` when it has no merged entry.
    pub fn object(&self, path: &GitPath) -> Option<&str> {
        self.objects.get(path).map(String::as_str)
    }

    /// The objects, piece by piece, to read with [`read`].
    pub fn pieces(&self) -> &[Vec<String>] {
        &self.pieces
    }
}

/// Objects with their sizes, in their order, in pieces of at most `budget` bytes each; a
/// larger object is a piece alone. A piece is bounded by bytes alone, not by a count of
/// objects: each piece costs a Git process, and starting one costs more than reading
/// thousands of small objects.
pub fn pieces(sized: impl IntoIterator<Item = (String, u64)>, budget: u64) -> Vec<Vec<String>> {
    let mut pieces: Vec<Vec<String>> = Vec::new();
    let mut held = 0;
    for (object, size) in sized {
        match pieces.last_mut() {
            Some(piece) if held + size <= budget => piece.push(object),
            _ => {
                held = 0;
                pieces.push(vec![object]);
            }
        }
        held += size;
    }
    pieces
}

/// The content of each object of one piece, read with one `git cat-file --batch`.
pub fn read(
    root: &Path,
    piece: &[String],
    cancel: &Cancel,
) -> Result<HashMap<String, Vec<u8>>, Fault> {
    Ok(git::batch_objects(root, piece, "blob", cancel)?
        .into_iter()
        .collect())
}

/// The size of each object `git cat-file --batch-check` describes; an object it does
/// not describe counts as empty, and its read reports what is wrong with it.
fn sizes(root: &Path, objects: &[String], cancel: &Cancel) -> Result<HashMap<String, u64>, Fault> {
    let mut input = objects.join("\n").into_bytes();
    input.push(b'\n');
    let output = git::run(
        root,
        &["cat-file", "--batch-check=%(objectname) %(objectsize)"],
        Some(input),
        cancel,
    )?;
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (object, size) = line.split_once(' ')?;
            Some((object.to_owned(), size.parse().ok()?))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(root: &Path, arguments: &[&str]) {
        let output = git::run(root, arguments, None, &Cancel::new()).expect("git");
        assert!(output.success(), "{}", output.message("git failed"));
    }

    #[test]
    fn objects_are_read_in_pieces_bounded_by_bytes_each_once() {
        let directory = tempfile::tempdir().expect("scratch");
        let root = directory.path();
        git(root, &["init", "-q"]);
        for (name, content) in [
            ("a.txt", "four"),
            ("b.txt", "four"),
            ("c.txt", "five!"),
            ("d.txt", "x"),
        ] {
            std::fs::write(root.join(name), content).expect("write");
        }
        git(root, &["add", "-A"]);
        let cancel = Cancel::new();
        let inventory = Inventory::take(root, &cancel).expect("inventory");
        let path = |name: &str| GitPath::new(name);
        let wanted = [path("a.txt"), path("b.txt"), path("c.txt"), path("d.txt")];

        // a and b share one object; 4 + 5 bytes exceed a budget of 8.
        let index = IndexPayloads::new(root, &inventory, &wanted, 8, &cancel).expect("index");

        let object = |name: &str| index.object(&path(name)).expect("object").to_owned();
        assert_eq!(object("a.txt"), object("b.txt"));
        assert_eq!(
            index.pieces(),
            [
                vec![object("a.txt")],
                vec![object("c.txt"), object("d.txt")]
            ]
        );
        let read = read(root, &index.pieces()[1], &cancel).expect("read");
        assert_eq!(read[&object("c.txt")], b"five!");
        assert_eq!(read[&object("d.txt")], b"x");
        assert!(index.object(&path("missing.txt")).is_none());
    }

    #[test]
    fn a_piece_is_bounded_by_bytes_not_by_a_count_of_objects() {
        let sized = (0..300).map(|index| (format!("o{index}"), 1));
        let split = pieces(sized, 200);
        assert_eq!(split.iter().map(Vec::len).collect::<Vec<_>>(), [200, 100]);
        assert_eq!(split[1][0], "o200");
        let large = pieces([("a".to_owned(), 5), ("b".to_owned(), 500)], 200);
        assert_eq!(large, [vec!["a".to_owned()], vec!["b".to_owned()]]);
    }

    #[test]
    fn nothing_wanted_runs_nothing() {
        // Not a repository: a Git command here would fail.
        let directory = tempfile::tempdir().expect("scratch");
        let index = IndexPayloads::new(
            directory.path(),
            &Inventory::default(),
            &[GitPath::new("a.txt")],
            8,
            &Cancel::new(),
        )
        .expect("nothing to read");
        assert!(index.pieces().is_empty());
    }
}
