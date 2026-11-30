//! Whether a pin may decide an invocation, told by a walk up the filesystem before Git is
//! asked for the repository's top.
//!
//! Asking Git starts a process, which on Windows costs more than the rest of a short
//! command such as `relkit --version`, and the installed relkit would pay it on every
//! run in a repository without a pin. Git's top is the directory of a repository Git
//! finds on the way up from where it starts, unless the environment or the repository's
//! configuration names a working tree elsewhere. So when no directory on that way holds
//! `.github/relkit.pin`, and nothing on it could name a working tree elsewhere, the top
//! Git would give holds no pin either, and Git need not be asked.
//!
//! Every doubt asks Git: a needless question costs one Git call, a wrong answer would run
//! the installed relkit where the repository pins another build.

use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::pin;

/// The variables that hand Git a repository, a working tree or a common directory the
/// walk does not see. Any of them set, even empty, asks Git.
pub const VARIABLES: [&str; 3] = ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR"];

/// The key that moves a repository's working tree, `core.worktree`, as a configuration
/// file sets it: the name, case aside, then `=` after any whitespace.
const WORKTREE: &[u8] = b"worktree";
/// What may bring in a configuration the walk does not read, case aside: an `include`
/// or `includeIf` anywhere in the text.
const INCLUDE: &[u8] = b"include";

/// Whether a pin may decide an invocation that names `start` as its repository, so that
/// Git has to be asked for the top. `variable` reads the environment.
pub fn may_be_pinned(start: &Path, variable: &dyn Fn(&str) -> Option<OsString>) -> bool {
    walk(start, None, variable, names_another_tree)
}

/// [`may_be_pinned`] with `names` deciding whether a configuration's text may name a
/// working tree elsewhere. Given `within`, the walk stops at the first level outside it:
/// a test's fixture decides what lies inside its own directory, not what lies above it.
pub fn walk(
    start: &Path,
    within: Option<&Path>,
    variable: &dyn Fn(&str) -> Option<OsString>,
    names: fn(&[u8]) -> bool,
) -> bool {
    if VARIABLES.iter().any(|name| variable(name).is_some()) {
        return true;
    }
    let Some(chains) = chains(start) else {
        return true;
    };
    chains.iter().any(|chain| {
        chain
            .ancestors()
            .take_while(|directory| within.is_none_or(|within| directory.starts_with(within)))
            .any(|directory| level_may_be_pinned(directory, names))
    })
}

/// The directories whose ancestors are walked: `start` made absolute as written, and as
/// the filesystem resolves it when that differs. Git walks up the directory it runs in,
/// which a link may place elsewhere than the written path's parents, so both ways up
/// are walked. `None` when either cannot be told, such as for a directory that is not
/// there: Git then answers for it.
fn chains(start: &Path) -> Option<Vec<PathBuf>> {
    let written = std::path::absolute(start).ok()?;
    let resolved = dunce::canonicalize(start).ok()?;
    Some(if resolved == written {
        vec![written]
    } else {
        vec![written, resolved]
    })
}

/// Whether `directory`, one level of the walk, may lead to a pin: it holds one, or it
/// holds a repository whose configuration may name a working tree elsewhere, or what it
/// holds cannot be read.
///
/// Every level is examined, not only the nearest that holds a repository: Git passes a
/// `.git` it does not take for a repository, such as an empty directory, and goes on to
/// the next one up, whose configuration may then name the working tree.
pub fn level_may_be_pinned(directory: &Path, names: fn(&[u8]) -> bool) -> bool {
    if present(&directory.join(pin::PIN_PATH)) != Some(false) {
        return true;
    }
    let dot_git = directory.join(".git");
    let repository = match fs::metadata(&dot_git) {
        Ok(metadata) if metadata.is_dir() => repository_may_move(&dot_git, names),
        Ok(metadata) if metadata.is_file() => linked_may_move(&dot_git, directory, names),
        // Neither a file nor a directory: Git's reading of it is not repeated here.
        Ok(_) => true,
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        Err(_) => true,
    };
    if repository {
        return true;
    }
    // Git takes a directory it starts in or passes for a repository of its own, such as
    // a bare one, when it looks like one.
    match present(&directory.join("HEAD")) {
        Some(false) => false,
        None => true,
        Some(true) => match present(&directory.join("config")) {
            Some(false) => false,
            None => true,
            Some(true) => repository_may_move(directory, names),
        },
    }
}

/// Whether the repository directory `git_dir` may name a working tree elsewhere: its
/// `config` or `config.worktree` says so or cannot be read.
fn repository_may_move(git_dir: &Path, names: fn(&[u8]) -> bool) -> bool {
    mentions(&git_dir.join("config"), names) != Some(false)
        || mentions(&git_dir.join("config.worktree"), names) != Some(false)
}

/// Whether the `.git` file `dot_git` in `directory`, as a linked worktree or a submodule
/// has it, leads to a configuration that may name a working tree elsewhere: the
/// `config.worktree` of the directory its `gitdir:` names, and the `config` of that
/// directory's `commondir`, else its own. The file's own text names the directory and
/// is not searched: a linked worktree's always holds `worktrees`. A file that does not
/// parse asks Git.
fn linked_may_move(dot_git: &Path, directory: &Path, names: fn(&[u8]) -> bool) -> bool {
    let Some(git_dir) = fs::read(dot_git)
        .ok()
        .and_then(|bytes| bytes.strip_prefix(b"gitdir: ").map(<[u8]>::to_vec))
        .and_then(|bytes| path(&bytes))
    else {
        return true;
    };
    let git_dir = directory.join(git_dir);
    if mentions(&git_dir.join("config.worktree"), names) != Some(false) {
        return true;
    }
    let common = match fs::read(git_dir.join("commondir")) {
        Ok(bytes) => match path(&bytes) {
            Some(common) => git_dir.join(common),
            None => return true,
        },
        Err(error) if error.kind() == ErrorKind::NotFound => git_dir.clone(),
        Err(_) => return true,
    };
    mentions(&common.join("config"), names) != Some(false)
}

/// The path a Git metadata file holds, its line ends removed as Git removes them: none
/// when it is empty or, on Windows, not UTF-8.
fn path(bytes: &[u8]) -> Option<PathBuf> {
    let mut bytes = bytes;
    while let [rest @ .., b'\n' | b'\r'] = bytes {
        bytes = rest;
    }
    if bytes.is_empty() {
        return None;
    }
    #[cfg(unix)]
    let path = PathBuf::from(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(bytes));
    #[cfg(not(unix))]
    let path = PathBuf::from(std::str::from_utf8(bytes).ok()?);
    Some(path)
}

/// Whether something is at `path`, followed through links as Git follows them: none when
/// that cannot be told.
fn present(path: &Path) -> Option<bool> {
    match fs::metadata(path) {
        Ok(_) => Some(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

/// Whether the file at `path` holds text `names` takes for naming a working tree: false
/// when there is no file, none when it cannot be read.
fn mentions(path: &Path, names: fn(&[u8]) -> bool) -> Option<bool> {
    match fs::read(path) {
        Ok(bytes) => Some(names(&bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

/// Whether a configuration's `text` may name a working tree elsewhere: it sets
/// [`WORKTREE`] or holds [`INCLUDE`].
///
/// `extensions.worktreeConfig` is not matched, so that a repository setting it is still
/// decided without Git: it moves nothing itself, and the `config.worktree` it brings in
/// is read on its own. Text that only looks like the key, such as a value holding
/// `worktree=`, matches too and costs one Git call.
pub fn names_another_tree(text: &[u8]) -> bool {
    let text = text.to_ascii_lowercase();
    ends(&text, INCLUDE).next().is_some()
        || ends(&text, WORKTREE).any(|end| {
            text[end..]
                .iter()
                .find(|byte| !byte.is_ascii_whitespace())
                .is_some_and(|byte| *byte == b'=')
        })
}

/// Where each occurrence of `word` in `text` ends.
fn ends<'a>(text: &'a [u8], word: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
    text.windows(word.len())
        .enumerate()
        .filter(move |(_, window)| *window == word)
        .map(move |(start, _)| start + word.len())
}
