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
    /// The command of a case of one command, with `expect`; [`Case::read`] makes it the
    /// only step.
    pub run: Option<Run>,
    pub expect: Option<Expect>,
    /// The commands of a case of several, run in order on the one fixture; a case has
    /// either these or `run` and `expect`.
    #[serde(default)]
    pub steps: Vec<Step>,
}

/// One command of a case and what it must give. `capture` names values of its JSON
/// envelope, by JSON Pointer, that later steps and expectations use as
/// `${captured:NAME}`: such as a plan's fingerprint, which includes the scratch path and
/// so differs from run to run.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    /// What runs, as in [`Run::program`].
    #[serde(default)]
    pub program: Program,
    pub args: Vec<String>,
    pub stdin: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub capture: BTreeMap<String, String>,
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
    /// Files written below the repository's Git directory after the commits, tags,
    /// refs and staged changes and before the worktree changes, by path relative to it:
    /// a hook as `relkit protect install` leaves it (`hooks/pre-push`), or `shallow` and
    /// `info/grafts`.
    #[serde(default)]
    pub git_dir: BTreeMap<String, GitFile>,
    /// Annotated tags made after the commits.
    #[serde(default)]
    pub tags: Vec<Tag>,
    /// Refs set after the commits and tags, each `[name, object]` in order with
    /// `git update-ref`: such as a fetched branch under `refs/remotes/origin/`, a
    /// lightweight tag or a replace ref; an empty object deletes the ref. Revision and
    /// path placeholders are expanded in both when the ref is set.
    #[serde(default)]
    pub refs: Vec<(String, String)>,
    /// The URL `origin` is named by once the fixture is built, as a hosted remote is
    /// named: what the pushes left under `refs/remotes/origin/` stays, and nothing the
    /// command does can reach it. Needs `remote`. An SSH URL such as
    /// `git@github.com:example/project.git` is the exception: `stand-in-ssh` carries it
    /// to `${remote}`, selected by `core.sshCommand`, `GIT_SSH_COMMAND` and `ssh` first
    /// on `PATH` at once. On Windows, Git for Windows puts its own `/usr/bin` before
    /// `PATH`, so there `core.sshCommand` and `GIT_SSH_COMMAND` select the stand-in and
    /// `ssh` on `PATH` does not.
    pub remote_url: Option<String>,
    /// Pack the relkit under test as its release archive for this host and serve it, with
    /// its `sha256.sum`, from a local mirror for the case's lifetime. In the run and
    /// expect sections `${mirror}` is the mirror's address, for `RELKIT_DOWNLOAD_URL`,
    /// and `${archive}`, `${archive_size}` and `${archive_sha256}` name the archive as a
    /// pin does.
    #[serde(default)]
    pub mirror: bool,
    /// With `mirror`, also pack the relkit under test as a second release, whose archive
    /// differs from the first by its README alone, and serve it with its own `sha256.sum`
    /// from a second mirror: `${next_mirror}` is its address, and `${next_archive}`,
    /// `${next_archive_size}` and `${next_archive_sha256}` name its archive. A case
    /// moves a tree to it with `relkit update`.
    #[serde(default)]
    pub next_release: bool,
    /// Run every step with a `PATH` on which no Python can be found, which the suite
    /// asserts before each step: Git, the system's tools and the case's stand-ins only.
    #[serde(default)]
    pub without_python: bool,
    /// Refspecs pushed to `origin` after the tags and refs, such as `refs/tags/v1.1.0`
    /// for a release already published. Needs `remote`.
    #[serde(default)]
    pub pushes: Vec<String>,
    /// GitHub as `stand-in-gh` serves it; without it every `gh` call fails the case.
    pub github: Option<crate::github::Fixture>,
    /// Release receipts by tag, written as the reference writes them; see
    /// [`crate::receipts`].
    #[serde(default)]
    pub receipts: BTreeMap<String, crate::receipts::Seed>,
    /// Give the tree the native implementation's pin layout before the first commit,
    /// which then carries it: `.github/relkit.pin` naming the mirror's archive and the
    /// wrappers `.github/relkit` and `.github/relkit.ps1` (see `pin_layout`). Needs
    /// `mirror`.
    #[serde(default)]
    pub pin_layout: bool,
    /// Give the tree the Python reference's zipapp, built from this source tree (see
    /// [`crate::zipapp`]), as `.github/relkit.pyz` before the first commit, which then
    /// carries it: a tree on the zipapp layout whose guard the reference's own zipapp
    /// checks.
    #[serde(default)]
    pub zipapp: bool,
}

/// One file of [`Fixture::git_dir`]: exactly one of `text`, `guard`, `hex` and `copy`.
///
/// In `text` and a `guard` of the Python reference, `${sha256:PATH}` is the SHA-256
/// digest of the repository file PATH as it is when the file is written, in lowercase
/// hexadecimal, and the path and revision placeholders are expanded.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitFile {
    pub text: Option<String>,
    /// A file of `guards/` by name: a hook as the Python reference writes it, generated
    /// by `guards/regenerate.py`, or a native hook (`native-pre-push`,
    /// `native-commit-msg`), which is written as it is, without expanding anything.
    pub guard: Option<String>,
    /// Hexadecimal bytes, written as they are.
    pub hex: Option<String>,
    /// The bytes of this repository file as it is when the file is written, such as the
    /// reviewed copy of the wrapper an installed native guard runs.
    pub copy: Option<String>,
    /// Mode 0755 where files have a mode; Windows has no executable bit to set.
    #[serde(default)]
    pub executable: bool,
    /// Date the file's modification this many seconds before it is written: for a file
    /// that must be older than another, such as a release lock older than a receipt.
    pub age_seconds: Option<u64>,
}

/// An annotated tag.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tag {
    pub name: String,
    pub message: String,
    /// The object tagged, by revision; `HEAD` when absent.
    pub target: Option<String>,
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
    /// Paths left unmerged, as a conflicted merge leaves them: each path's text at
    /// stages 1, 2 and 3 (the common base, ours and theirs), with no stage-0 entry.
    #[serde(default)]
    pub conflicts: BTreeMap<String, [String; 3]>,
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
    /// Symbolic links committed through the index alone (mode 120000), path to target,
    /// so no file system has to make one.
    #[serde(default)]
    pub symlinks: BTreeMap<String, String>,
    /// The branch this commit is made on, switched to first; one that does not exist
    /// yet starts at `start`, else at the current commit. Later commits stay on it.
    pub branch: Option<String>,
    /// Where a new `branch` starts, by revision.
    pub start: Option<String>,
    /// Further parents by revision, making this commit a merge of them. Its tree is
    /// still the index, so the case writes what the merge brings.
    #[serde(default)]
    pub merge: Vec<String>,
    /// `Name <email>` of the author and committer, instead of the fixture's identity.
    pub author: Option<String>,
    /// Push the current branch to `origin` after this commit.
    #[serde(default)]
    pub push: bool,
}

/// The command under test. It runs in the repository root.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    /// What runs: the relkit under test, or Git, for a command whose hooks run relkit.
    #[serde(default)]
    pub program: Program,
    pub args: Vec<String>,
    /// Standard input; absent means an empty, closed input.
    pub stdin: Option<String>,
    /// Variables added to the isolated environment.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// The program a case runs.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Program {
    #[default]
    Relkit,
    /// `git`, found on the case's `PATH`.
    Git,
    /// The case's `gh` stand-in, as someone else changing GitHub between two commands,
    /// such as renaming a draft the command made.
    Gh,
    /// The case's `relkit-case-command`, as someone else changing a file between two
    /// commands, such as a prepared candidate.
    #[serde(rename = "relkit-case-command")]
    CaseCommand,
    /// The first of `python`, `python3` and `py` on the case's `PATH` that runs, found
    /// as the reference's hooks find it: for a step that runs a zipapp itself.
    Python,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    pub exit: i32,
    /// Text each of which must occur in the normalised standard output.
    #[serde(default)]
    pub stdout: Vec<String>,
    /// Text none of which may occur in the normalised standard output: such as a
    /// credential the JSON must not carry.
    #[serde(default)]
    pub stdout_absent: Vec<String>,
    /// Text the last line of the normalised standard output must contain: what a
    /// command promises to write after everything else it writes there.
    pub last_stdout_line: Option<String>,
    /// The whole normalised standard output, exactly: for a command whose standard
    /// output is its result, such as the notes it prints, where anything else written
    /// there would corrupt that result.
    pub stdout_exact: Option<String>,
    /// Files the command must leave, byte for byte, by path relative to the repository
    /// or starting with a path placeholder (`${scratch}/...`): such as a file written by
    /// `--output`, or one the command must leave as it was. `{ json = "PATTERN" }`
    /// matches the file's JSON, normalised as the output is, against a pattern instead.
    /// A `*` in the path matches any part of one name, such as an attempt's UUID: at
    /// least one path must match and every one that does must meet the expectation.
    #[serde(default)]
    pub files: BTreeMap<String, FileExpectation>,
    /// Paths, named as in `files` and with the same patterns, that must not exist once
    /// the command has run.
    #[serde(default)]
    pub files_absent: Vec<String>,
    /// Files, named as in `files` and with the same patterns, each of which must exist and
    /// hold none of its texts: such as a Git trace log that must not carry a private value.
    #[serde(default)]
    pub files_text_absent: BTreeMap<String, Vec<String>>,
    /// Text each of which must occur in the normalised standard error.
    #[serde(default)]
    pub stderr: Vec<String>,
    /// Text none of which may occur in the normalised standard error.
    #[serde(default)]
    pub stderr_absent: Vec<String>,
    /// A JSON pattern standard output must match; see `matching::json`.
    pub json: Option<String>,
    /// Index entries the command must leave, path to mode as `git ls-files -s` shows it
    /// (`100755`).
    #[serde(default)]
    pub index: BTreeMap<String, String>,
    /// Exactly the paths whose staged state differs from `HEAD` once the command has run.
    pub staged: Option<Vec<String>>,
    /// Files and their permission bits (`755`) by repository-relative path; on Windows,
    /// which has no such bits, only that each is a regular file.
    #[serde(default)]
    pub modes: BTreeMap<String, String>,
    /// Exactly the requests the mirror of `fixture.mirror` has answered by the end of the
    /// step, in order and counting earlier steps, each as `<method> <file> <status>`
    /// (`GET ${archive} 200`): how often a client downloaded.
    pub mirror_requests: Option<Vec<String>>,
    /// What the command changed on GitHub, as `stand-in-gh` recorded it.
    pub github: Option<crate::github::Expect>,
    /// The refs `${remote}` must hold once the command has run.
    pub remote: Option<ExpectRemote>,
}

/// One file of [`Expect::files`]: its exact text, a JSON pattern, text it contains or
/// its stage lines.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum FileExpectation {
    Text(String),
    Json(JsonFile),
    Contains(ContainsFile),
    Stages(StageFile),
}

/// `{ contains = ["TEXT", ...] }`: text each of which must occur in the file, normalised
/// as the output is: for a log whose lines carry times.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContainsFile {
    pub contains: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JsonFile {
    pub json: String,
}

/// `{ stages = ["NAME EVENT", ...] }`: the stage lines of a log such as a release's
/// `run.log`, `[TIME] stage NAME: EVENT`. Each is reduced to `NAME start`, `NAME done` or
/// `NAME failed`; those of the stages the list names must be the list, in order. A
/// heartbeat (`running (Ns)`) is left out, since how many there are depends on time.
/// Every stage line of the file, named or not, must have the documented shape: a
/// timestamp to the second with its UTC offset, and an end with its duration in seconds
/// to a tenth. `stages_absent` names stages that must have no line at all.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageFile {
    pub stages: Vec<String>,
    #[serde(default)]
    pub stages_absent: Vec<String>,
}

/// `[expect.remote]`: refs of the bare `origin`, as `git ls-remote` names them: a ref,
/// or `REF^{}` for the commit an annotated tag peels to.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectRemote {
    /// Each ref and the object it must name; revision placeholders are expanded in the
    /// fixture repository.
    #[serde(default)]
    pub refs: BTreeMap<String, String>,
    /// Refs that must not exist.
    #[serde(default)]
    pub absent: Vec<String>,
}

impl Case {
    /// Read a case; a case of one command becomes a case of that one step.
    pub fn read(path: &Path) -> Result<Case, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("cannot read case {}: {error}", path.display()))?;
        let mut case: Case = toml::from_str(&text)
            .map_err(|error| format!("case {} is invalid: {error}", path.display()))?;
        match (case.run.take(), case.expect.take(), case.steps.is_empty()) {
            (Some(run), Some(expect), true) => case.steps.push(Step {
                program: run.program,
                args: run.args,
                stdin: run.stdin,
                env: run.env,
                capture: BTreeMap::new(),
                expect,
            }),
            (None, None, false) => {}
            _ => {
                return Err(format!(
                    "case {} is invalid: it has either [run] and [expect] or [[steps]]",
                    path.display()
                ));
            }
        }
        Ok(case)
    }
}
