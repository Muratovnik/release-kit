//! Expectations about what a command left in the repository beyond file bytes: the
//! index entries and their modes, the exact set of staged paths, and file modes.

use std::collections::BTreeMap;
use std::path::Path;

use crate::fixture::Scratch;

/// Each `path = mode` must be an index entry with that mode, as `git ls-files -s` shows
/// it (`100644`, `100755`, `120000`, `160000`).
pub fn index(
    scratch: &Scratch,
    expected: &BTreeMap<String, String>,
    differences: &mut Vec<String>,
) -> Result<(), String> {
    if expected.is_empty() {
        return Ok(());
    }
    let listing = scratch.git(&scratch.root, &["ls-files", "-s", "-z"], None)?;
    let mut entries: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for record in listing.split('\0').filter(|record| !record.is_empty()) {
        // `<mode> <object> <stage>\t<path>`
        if let Some((head, path)) = record.split_once('\t') {
            let mode = head.split(' ').next().unwrap_or_default();
            entries.entry(path).or_default().push(mode);
        }
    }
    for (path, mode) in expected {
        match entries.get(path.as_str()).map(Vec::as_slice) {
            None => differences.push(format!("index {path}: not in the index")),
            Some([found]) if found == mode => {}
            Some(found) => differences.push(format!(
                "index {path}: expected mode {mode}, got {}",
                found.join(", ")
            )),
        }
    }
    Ok(())
}

/// The paths whose staged state differs from `HEAD` (or from nothing, before the first
/// commit) must be exactly `expected`, in any order.
pub fn staged(
    scratch: &Scratch,
    expected: &[String],
    differences: &mut Vec<String>,
) -> Result<(), String> {
    let has_head = scratch
        .git(
            &scratch.root,
            &["rev-parse", "--verify", "-q", "HEAD"],
            None,
        )
        .is_ok();
    // The empty tree's object name, for a repository without a commit.
    let base = if has_head {
        "HEAD"
    } else {
        "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
    };
    let listing = scratch.git(
        &scratch.root,
        &[
            "diff",
            "--cached",
            "--name-only",
            "--no-renames",
            "-z",
            base,
        ],
        None,
    )?;
    let mut actual: Vec<&str> = listing
        .split('\0')
        .filter(|path| !path.is_empty())
        .collect();
    actual.sort_unstable();
    let mut wanted: Vec<&str> = expected.iter().map(String::as_str).collect();
    wanted.sort_unstable();
    if actual != wanted {
        differences.push(format!("staged: expected {wanted:?}, got {actual:?}"));
    }
    Ok(())
}

/// Each `path = mode` (`755`, `644`) must be a regular file with those permission bits.
/// Windows has no such bits, so there only the file's existence is checked.
pub fn modes(root: &Path, expected: &BTreeMap<String, String>, differences: &mut Vec<String>) {
    for (path, mode) in expected {
        let metadata = match std::fs::symlink_metadata(root.join(path)) {
            Ok(metadata) if metadata.is_file() => metadata,
            Ok(_) => {
                differences.push(format!("mode {path}: not a regular file"));
                continue;
            }
            Err(error) => {
                differences.push(format!("mode {path}: cannot be read: {error}"));
                continue;
            }
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let found = format!("{:o}", metadata.permissions().mode() & 0o777);
            if &found != mode {
                differences.push(format!("mode {path}: expected {mode}, got {found}"));
            }
        }
        #[cfg(not(unix))]
        let _ = (metadata, mode);
    }
}
