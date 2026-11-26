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
    /// Engine archives copied into `${engine_cache}` before the run, by engine name.
    #[serde(default)]
    pub engines: BTreeMap<String, EngineSeed>,
    /// Commits made in order on the branch, without running any hook.
    #[serde(default)]
    pub commits: Vec<Commit>,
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
    /// Files removed before the commit.
    #[serde(default)]
    pub remove: Vec<String>,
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
