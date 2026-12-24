//! GitHub as `stand-in-gh` models it: the state a case seeds with `[fixture.github]`
//! (releases, and Actions workflows and runs with their jobs and artifacts), the calls
//! the stand-in answers ([`serve`]), and what `[expect.github]` checks.
//!
//! The suite writes the seeded state to `${scratch}/github/state.json`; the stand-in
//! reads it on every call, writes it back after a change and appends one line per call
//! to `${scratch}/github/calls.jsonl`, naming the operation, the arguments, the outcome
//! and the changes the call made. Asset bytes live in `${scratch}/github/assets/ID`.
//! Without the state file every call is refused: the case does not configure GitHub.

pub mod serve;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::sha256;

/// The directory of the model below the scratch directory.
pub const DIRECTORY: &str = "github";

/// `[fixture.github]`: the repository, its settings and its releases.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fixture {
    /// `OWNER/REPO`, as `release.repository` names it.
    pub repository: String,
    /// The numeric repository identity GitHub reports.
    pub repository_id: u64,
    /// Whether the repository makes a release immutable when it is published.
    #[serde(default = "yes")]
    pub immutable_releases: bool,
    /// Whether only its members see the repository.
    #[serde(default)]
    pub private: bool,
    /// What `gh --version` reports.
    #[serde(default = "gh_version")]
    pub gh_version: String,
    #[serde(default)]
    pub releases: Vec<ReleaseSeed>,
    /// Calls answered with a failure instead, by operation and count.
    #[serde(default)]
    pub faults: Vec<Fault>,
    /// The repository's Actions workflows.
    #[serde(default)]
    pub workflows: Vec<Workflow>,
    /// Actions runs, each with its jobs and artifacts.
    #[serde(default)]
    pub runs: Vec<RunSeed>,
    /// The releases list leaves drafts out, as GitHub's eventually consistent list did
    /// right after a draft was created; a release read by its id is still found.
    #[serde(default)]
    pub list_omits_drafts: bool,
}

/// An Actions workflow, found by its file name.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    pub id: u64,
    /// Its path in the repository, such as `.github/workflows/release.yml`.
    pub path: String,
    #[serde(default = "active")]
    pub state: String,
}

fn active() -> String {
    "active".to_owned()
}

/// One Actions run of the fixture, as it stands: its latest attempt, finished unless
/// it says otherwise. Text fields expand path and revision placeholders.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunSeed {
    pub id: u64,
    #[serde(default = "workflow_dispatch")]
    pub event: String,
    /// The commit it ran on, such as `${rev:HEAD}`.
    pub head_sha: String,
    /// The path of the workflow it ran.
    pub path: String,
    #[serde(default = "completed")]
    pub status: String,
    #[serde(default = "success")]
    pub conclusion: String,
    #[serde(default = "first")]
    pub run_attempt: u32,
    /// The jobs of its latest attempt.
    #[serde(default)]
    pub jobs: Vec<JobSeed>,
    #[serde(default)]
    pub artifacts: Vec<Artifact>,
    /// The run of this tag's push: invisible to every call until `refs/tags/TAG` is in
    /// `${remote}`, then created at the moment it is read, so a case needs no clock.
    pub tag: Option<String>,
    /// The run of a push of this branch: invisible to every call until the branch is at
    /// `head_sha` in `${remote}`.
    pub branch: Option<String>,
    /// How many readings of its commit's runs find it, and its jobs, still in progress.
    #[serde(default)]
    pub in_progress_for: usize,
    /// It and its jobs are in progress until this branch is in `${remote}`, where a step
    /// of the case pushes it: a run that outlasts a command, however fast that one reads.
    pub in_progress_until: Option<String>,
    /// The ref it reports: the tag, else the branch, else `main`, when absent.
    pub head_branch: Option<String>,
    /// Whether it signed build provenance for the assets of its tag's release; true for
    /// a run of a tag when absent.
    pub provenance: Option<bool>,
    /// The attempt the provenance certificate names, instead of `run_attempt`.
    pub provenance_attempt: Option<u32>,
}

/// One job of a run's latest attempt, at the run's commit.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct JobSeed {
    pub name: String,
    #[serde(default = "completed")]
    pub status: String,
    #[serde(default = "success")]
    pub conclusion: String,
}

/// An artifact a run uploaded. `gh run download` gives the files of `directory` as
/// they are when it is called (a directory a step before wrote, such as the output of
/// `release bundle`), then `files`, which add to or replace them.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub name: String,
    /// A path placeholder such as `${root}/.cache/bundle`; expanded when seeded.
    pub directory: Option<String>,
    /// File name to text.
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

fn workflow_dispatch() -> String {
    "workflow_dispatch".to_owned()
}

fn completed() -> String {
    "completed".to_owned()
}

fn success() -> String {
    "success".to_owned()
}

/// A run as the stand-in serves it.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub id: u64,
    pub event: String,
    pub head_sha: String,
    pub path: String,
    pub status: String,
    pub conclusion: String,
    pub run_attempt: u32,
    pub jobs: Vec<JobSeed>,
    pub artifacts: Vec<Artifact>,
    pub tag: Option<String>,
    pub branch: Option<String>,
    pub in_progress_for: usize,
    pub in_progress_until: Option<String>,
    pub head_branch: String,
    pub provenance: bool,
    pub provenance_attempt: u32,
}

fn yes() -> bool {
    true
}

fn gh_version() -> String {
    "2.98.0".to_owned()
}

/// One release of the fixture; text fields expand path and revision placeholders.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseSeed {
    pub tag_name: String,
    /// The title; the tag when absent.
    pub name: Option<String>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    /// Whether it is immutable; when absent, a published release of a repository with
    /// immutable releases is.
    pub immutable: Option<bool>,
    /// The commit it names; the tag's commit in the fixture repository when absent.
    pub target_commitish: Option<String>,
    #[serde(default)]
    pub assets: Vec<AssetSeed>,
    /// Published by CI in answer to the tag's push: invisible to every call until
    /// `refs/tags/TAG` is in `${remote}`, so a case needs no clock.
    #[serde(default)]
    pub on_tag_push: bool,
    /// The assets GitHub's signed release statement names, when it names others than
    /// the release has: a statement that disagrees with the REST answer.
    pub attested: Option<Vec<AssetSeed>>,
}

/// One asset of a seeded release, by name and text.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetSeed {
    pub name: String,
    pub text: String,
}

/// The N-th call of one operation answers with a failure.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Fault {
    /// The operation, as the journal names it: `create-draft`, `upload`, `publish`,
    /// `release-by-tag` and the others of [`serve`].
    pub call: String,
    /// Which call of that operation, counting from 1.
    #[serde(default = "first")]
    pub nth: u32,
    pub effect: Effect,
    /// How long a `timeout` waits before it fails.
    pub seconds: Option<u64>,
    /// What an `error` prints on standard error in place of the stand-in's own line,
    /// such as a failure that names a URL; it expands path and revision placeholders.
    pub stderr: Option<String>,
}

fn first() -> u32 {
    1
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Effect {
    /// Fail without applying anything.
    Error,
    /// Apply the call, then fail as if the answer was lost on the way back.
    LoseResponse,
    /// Wait `seconds`, then fail without applying anything.
    Timeout,
    /// Answer as if the call was applied, and keep none of its changes: a write GitHub
    /// accepted that a later read does not show.
    Ignore,
}

/// The state the stand-in serves and changes.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub repository: String,
    pub repository_id: u64,
    pub immutable_releases: bool,
    #[serde(default)]
    pub private: bool,
    pub gh_version: String,
    pub releases: Vec<Release>,
    pub faults: Vec<Fault>,
    #[serde(default)]
    pub list_omits_drafts: bool,
    /// The next release or asset identity.
    pub next_id: u64,
    #[serde(default)]
    pub workflows: Vec<Workflow>,
    #[serde(default)]
    pub runs: Vec<Run>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub id: u64,
    pub tag_name: String,
    pub name: Option<String>,
    pub body: String,
    pub draft: bool,
    pub prerelease: bool,
    pub immutable: bool,
    pub target_commitish: String,
    pub assets: Vec<Asset>,
    pub on_tag_push: bool,
    /// The assets the signed statement names instead of `assets`.
    #[serde(default)]
    pub attested: Option<Vec<Asset>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    pub id: u64,
    pub name: String,
    pub size: u64,
    /// `sha256:HEX`, as GitHub reports it.
    pub digest: String,
}

impl Release {
    /// The release as the REST API answers with it.
    pub fn json(&self, repository: &str) -> Value {
        json!({
            "id": self.id,
            "tag_name": self.tag_name,
            "target_commitish": self.target_commitish,
            "name": self.name,
            "body": self.body,
            "draft": self.draft,
            "prerelease": self.prerelease,
            "immutable": self.immutable,
            "html_url": format!("https://github.com/{repository}/releases/tag/{}", self.tag_name),
            "assets": self.assets.iter().map(|asset| asset.json(repository, &self.tag_name)).collect::<Vec<_>>(),
        })
    }
}

impl Asset {
    pub fn json(&self, repository: &str, tag: &str) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "size": self.size,
            "digest": self.digest,
            "state": "uploaded",
            "content_type": "application/octet-stream",
            "browser_download_url": format!("https://github.com/{repository}/releases/download/{tag}/{}", self.name),
        })
    }
}

/// One line of the journal.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    /// The operation, or `unmodelled` for a call the stand-in does not know.
    pub operation: String,
    pub arguments: Vec<String>,
    /// `ok`, `http-404` and other answers, `fault-error`, `fault-lose-response`,
    /// `fault-timeout`, `fault-ignore`, `refused`.
    pub outcome: String,
    /// What the call changed, in the vocabulary `[expect.github]` names:
    /// `create-draft TAG`, `upload TAG NAME`, `publish TAG`, `edit-notes TAG`.
    pub changes: Vec<String>,
}

/// Paths of the model of one scratch directory.
pub struct Paths {
    pub directory: PathBuf,
}

impl Paths {
    pub fn new(scratch: &Path) -> Paths {
        Paths {
            directory: scratch.join(DIRECTORY),
        }
    }

    pub fn state(&self) -> PathBuf {
        self.directory.join("state.json")
    }

    pub fn journal(&self) -> PathBuf {
        self.directory.join("calls.jsonl")
    }

    pub fn asset(&self, id: u64) -> PathBuf {
        self.directory.join("assets").join(id.to_string())
    }
}

/// Write the seeded state. `expand` resolves the placeholders of text fields;
/// `tag_commit` names the commit of a tag in the fixture repository.
pub fn seed(
    fixture: &Fixture,
    paths: &Paths,
    expand: &mut dyn FnMut(&str) -> Result<String, String>,
    tag_commit: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Result<(), String> {
    std::fs::create_dir_all(paths.directory.join("assets"))
        .map_err(|error| format!("cannot create {}: {error}", paths.directory.display()))?;
    let mut next_id = 1;
    let mut releases = Vec::new();
    for seed in &fixture.releases {
        let id = next_id;
        next_id += 1;
        let mut assets = Vec::new();
        for asset in &seed.assets {
            let bytes = expand(&asset.text)?.into_bytes();
            let asset_id = next_id;
            next_id += 1;
            write(&paths.asset(asset_id), &bytes)?;
            assets.push(Asset {
                id: asset_id,
                name: asset.name.clone(),
                size: bytes.len() as u64,
                digest: format!("sha256:{}", sha256::hex_digest(&bytes)),
            });
        }
        releases.push(Release {
            id,
            tag_name: seed.tag_name.clone(),
            name: Some(match &seed.name {
                Some(name) => expand(name)?,
                None => seed.tag_name.clone(),
            }),
            body: expand(&seed.body)?,
            draft: seed.draft,
            prerelease: seed.prerelease,
            immutable: seed
                .immutable
                .unwrap_or(!seed.draft && fixture.immutable_releases),
            target_commitish: match &seed.target_commitish {
                Some(target) => expand(target)?,
                None => tag_commit(&seed.tag_name)?,
            },
            assets,
            on_tag_push: seed.on_tag_push,
            attested: match &seed.attested {
                Some(attested) => Some(
                    attested
                        .iter()
                        .map(|asset| {
                            let bytes = expand(&asset.text)?.into_bytes();
                            Ok(Asset {
                                id: 0,
                                name: asset.name.clone(),
                                size: bytes.len() as u64,
                                digest: format!("sha256:{}", sha256::hex_digest(&bytes)),
                            })
                        })
                        .collect::<Result<_, String>>()?,
                ),
                None => None,
            },
        });
    }
    let mut runs = Vec::new();
    for seed in &fixture.runs {
        let mut artifacts = Vec::new();
        for artifact in &seed.artifacts {
            let mut files = BTreeMap::new();
            for (name, text) in &artifact.files {
                files.insert(name.clone(), expand(text)?);
            }
            artifacts.push(Artifact {
                name: artifact.name.clone(),
                directory: artifact
                    .directory
                    .as_deref()
                    .map(&mut *expand)
                    .transpose()?,
                files,
            });
        }
        runs.push(Run {
            id: seed.id,
            event: seed.event.clone(),
            head_sha: expand(&seed.head_sha)?,
            path: seed.path.clone(),
            status: seed.status.clone(),
            conclusion: seed.conclusion.clone(),
            run_attempt: seed.run_attempt,
            jobs: seed.jobs.clone(),
            artifacts,
            tag: seed.tag.clone(),
            branch: seed.branch.clone(),
            in_progress_for: seed.in_progress_for,
            in_progress_until: seed.in_progress_until.clone(),
            head_branch: seed
                .head_branch
                .clone()
                .or_else(|| seed.tag.clone())
                .or_else(|| seed.branch.clone())
                .unwrap_or_else(|| "main".to_owned()),
            provenance: seed.provenance.unwrap_or(seed.tag.is_some()),
            provenance_attempt: seed.provenance_attempt.unwrap_or(seed.run_attempt),
        });
    }
    let state = State {
        repository: fixture.repository.clone(),
        repository_id: fixture.repository_id,
        immutable_releases: fixture.immutable_releases,
        private: fixture.private,
        gh_version: fixture.gh_version.clone(),
        releases,
        faults: fixture
            .faults
            .iter()
            .map(|fault| {
                Ok(Fault {
                    stderr: fault.stderr.as_deref().map(&mut *expand).transpose()?,
                    ..fault.clone()
                })
            })
            .collect::<Result<_, String>>()?,
        list_omits_drafts: fixture.list_omits_drafts,
        next_id,
        workflows: fixture.workflows.clone(),
        runs,
    };
    save(paths, &state)
}

pub fn load(paths: &Paths) -> Result<Option<State>, String> {
    let path = paths.state();
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|error| format!("{} is not the model's state: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("cannot read {}: {error}", path.display())),
    }
}

pub fn save(paths: &Paths, state: &State) -> Result<(), String> {
    let text = serde_json::to_string_pretty(state).map_err(|error| error.to_string())?;
    let path = paths.state();
    let temporary = path.with_extension("json.new");
    write(&temporary, text.as_bytes())?;
    std::fs::rename(&temporary, &path)
        .map_err(|error| format!("cannot replace {}: {error}", path.display()))
}

/// The journal as it stands.
pub fn journal(paths: &Paths) -> Result<Vec<Call>, String> {
    let path = paths.journal();
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str(line)
                .map_err(|error| format!("{} has a malformed line: {error}", path.display()))
        })
        .collect()
}

/// `[expect.github]`: what the step changed, in order, and the releases left.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    /// Every change the step's calls made, in order, in the journal's vocabulary.
    /// Reads are not listed, so an implementation may read in any order.
    pub mutations: Option<Vec<String>>,
    /// A JSON pattern (see `matching::json`) the visible releases must match once the
    /// step has run, oldest first, each as the REST API answers with it.
    pub releases: Option<String>,
}

/// The changes the calls made, in order.
pub fn changes(calls: &[Call]) -> Vec<String> {
    calls.iter().flat_map(|call| call.changes.clone()).collect()
}

/// The visible releases, oldest first, as the REST API answers with them.
pub fn visible_releases(state: &State, tags: &BTreeMap<String, String>) -> Value {
    Value::Array(
        state
            .releases
            .iter()
            .filter(|release| visible(release, tags))
            .map(|release| release.json(&state.repository))
            .collect(),
    )
}

/// Whether a release can be seen, given the remote's tags (name to object).
pub fn visible(release: &Release, tags: &BTreeMap<String, String>) -> bool {
    !release.on_tag_push || tags.contains_key(&release.tag_name)
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, bytes).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// The tags of the bare repository, name to object and its type; none when there is
/// no repository.
pub fn remote_tags(remote: &Path) -> BTreeMap<String, (String, String)> {
    remote_refs(remote, "refs/tags")
}

/// The refs below `namespace` of the bare repository, as [`remote_tags`] gives its tags.
pub fn remote_refs(remote: &Path, namespace: &str) -> BTreeMap<String, (String, String)> {
    let mut refs = BTreeMap::new();
    if !remote.is_dir() {
        return refs;
    }
    let output = Command::new("git")
        .arg("--git-dir")
        .arg(remote)
        .args([
            "for-each-ref",
            "--format=%(refname:strip=2) %(objectname) %(objecttype)",
            namespace,
        ])
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_COMMON_DIR")
        .output();
    if let Ok(output) = output {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let mut fields = line.split(' ');
            if let (Some(name), Some(object), Some(kind)) =
                (fields.next(), fields.next(), fields.next())
            {
                refs.insert(name.to_owned(), (object.to_owned(), kind.to_owned()));
            }
        }
    }
    refs
}
