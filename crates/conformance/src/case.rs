//! The case file: one TOML document per case, read into these types.
//!
//! Unknown keys are refused, so a misspelt expectation fails the case instead of
//! silently checking nothing.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    /// What the case establishes, for a reader of a failure.
    pub description: String,
    #[serde(default)]
    pub fixture: Fixture,
    pub run: Run,
    pub expect: Expect,
}

/// The repository the command runs in, and what surrounds it.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fixture {
    /// The branch `HEAD` names; `main` when absent.
    pub branch: Option<String>,
    /// Create a bare repository at `${remote}` and register it as `origin`.
    #[serde(default)]
    pub remote: bool,
    /// Files of an owner-policy directory, written below `${private}`.
    #[serde(default)]
    pub private: BTreeMap<String, String>,
    /// Files of the owner-policy directory given as hexadecimal bytes, for content that
    /// is not text, such as a file that is not UTF-8.
    #[serde(default)]
    pub private_hex: BTreeMap<String, String>,
    /// Engine archives copied into `${engine_cache}` before the run, by engine name.
    #[serde(default)]
    pub engines: BTreeMap<String, EngineSeed>,
    /// Commits made in order on the branch, without running any hook.
    #[serde(default)]
    pub commits: Vec<Commit>,
    /// Repository-local Git settings, each `[key, value]` added in order with
    /// `git config --local --add` right after `git init`, so a key may repeat.
    /// Path placeholders in the value are expanded.
    #[serde(default)]
    pub config: Vec<(String, String)>,
    /// Changes staged in the index after the last commit, never committed: what the
    /// next commit would add.
    #[serde(default)]
    pub staged: Staged,
    /// Changes left in the worktree after the last commit, never committed.
    #[serde(default)]
    pub worktree: Worktree,
    /// Files written below `${scratch}`, outside the repository, by scratch-relative
    /// path: such as a sibling owner-policy directory `repository-private/...`.
    #[serde(default)]
    pub outside: BTreeMap<String, String>,
    /// Files written below the repository's Git directory after the last commit and
    /// before the worktree changes, as `relkit protect install` leaves its hooks there:
    /// by Git-directory-relative path, such as `hooks/pre-push`.
    #[serde(default)]
    pub git_dir: BTreeMap<String, GitFile>,
}

/// One file of [`Fixture::git_dir`]: exactly one of `text`, `guard` and `hex`.
///
/// In `text` and `guard`, `${sha256:PATH}` is the SHA-256 digest of the repository file
/// PATH as it is when the file is written, in lowercase hexadecimal, and the path
/// placeholders are expanded.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitFile {
    pub text: Option<String>,
    /// A file of `guards/` by name: a hook as the Python reference writes it, generated
    /// by `guards/regenerate.py`.
    pub guard: Option<String>,
    /// Hexadecimal bytes, written as they are.
    pub hex: Option<String>,
    /// Mode 0755 where files have a mode; Windows has no executable bit to set.
    #[serde(default)]
    pub executable: bool,
}

/// Uncommitted changes to the worktree: written, written as bytes, or removed.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Worktree {
    /// Tracked paths marked skip-worktree, as a sparse checkout marks them, before the
    /// changes below are made: Git then keeps their indexed bytes whatever the worktree
    /// holds.
    #[serde(default)]
    pub skip_worktree: Vec<String>,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    /// Files given as hexadecimal bytes, for content that is not text.
    #[serde(default)]
    pub hex: BTreeMap<String, String>,
    #[serde(default)]
    pub remove: Vec<String>,
}

/// Changes staged after the last commit: files written or removed and then staged by
/// path, then entries added to the index alone. Nothing else in the worktree is staged.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Staged {
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    /// Files given as hexadecimal bytes, for content that is not text.
    #[serde(default)]
    pub hex: BTreeMap<String, String>,
    /// Files removed, and their removal staged.
    #[serde(default)]
    pub remove: Vec<String>,
    /// Text staged under a path through the index alone, never written to the
    /// worktree: for a name the file system may refuse.
    #[serde(default)]
    pub index: BTreeMap<String, String>,
    /// Submodule entries (mode 160000) staged by path, naming a commit by its full
    /// object name; the commit need not exist here.
    #[serde(default)]
    pub gitlinks: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineSeed {
    pub version: String,
    pub archives: ArchiveSeed,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveSeed {
    /// The official archives, byte for byte.
    Official,
    /// The official archives with one byte appended, so no digest can match.
    Tampered,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Commit {
    pub message: String,
    /// Files written before the commit, by repository-relative path, byte for byte.
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    /// Files written before the commit as hexadecimal bytes, for content that is not
    /// text, such as an archive or an image.
    #[serde(default)]
    pub hex: BTreeMap<String, String>,
    /// Files removed before the commit.
    #[serde(default)]
    pub remove: Vec<String>,
    /// Submodule entries (mode 160000) added to the index, by path, naming a commit
    /// by its full object name; the commit need not exist here.
    #[serde(default)]
    pub gitlinks: BTreeMap<String, String>,
    /// Text committed under a path through the index alone, never written to the
    /// worktree: for a name the file system may refuse.
    #[serde(default)]
    pub index: BTreeMap<String, String>,
    /// Push the branch to `origin` after this commit.
    #[serde(default)]
    pub push: bool,
}

/// The command under test. It runs in the repository root.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub args: Vec<String>,
    /// Standard input; absent means an empty, closed input.
    pub stdin: Option<String>,
    /// Variables added to the isolated environment.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    pub exit: i32,
    /// Text each of which must occur in the normalised standard output.
    #[serde(default)]
    pub stdout: Vec<String>,
    /// Text the last line of the normalised standard output must contain: what a
    /// command promises to write after everything else it writes there.
    pub last_stdout_line: Option<String>,
    /// Text each of which must occur in the normalised standard error.
    #[serde(default)]
    pub stderr: Vec<String>,
    /// A JSON pattern standard output must match; see `matching::json`.
    pub json: Option<String>,
}

impl Case {
    pub fn read(path: &Path) -> Result<Case, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("cannot read case {}: {error}", path.display()))?;
        toml::from_str(&text)
            .map_err(|error| format!("case {} is invalid: {error}", path.display()))
    }
}
