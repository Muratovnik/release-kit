//! `relkit release`: the optional release coordinator.
//!
//! This holds its store and read side: receipts under `.git/relkit/releases/`, the
//! repository's Git facts and what a publisher has published, and the two actions that
//! only read them. `release next` proposes the next version from the latest stable
//! publication; `release status` reads a saved receipt and checks it against the
//! committed inputs it pinned, contacting no host.
//!
//! Exit codes are the reference's: 2 for a refusal before a receipt is written (a usage
//! error, an invalid or missing receipt included), 3 for work still pending.

pub mod directory;
pub mod feedback;
pub mod github;
pub mod plan;
pub mod repo;
pub mod saved;
pub mod semver;
pub mod state;
pub mod versions;

use std::fmt;
use std::io::Write;
use std::path::Path;

use serde_json::Value;

use crate::config::{self, Publisher as Kind, Release};
use crate::fault::Fault;
use crate::output::Report;
use crate::process::{self, Cancel};
use crate::storage;
use directory::Directory;
use github::GitHub;
use repo::Repo;

/// Why a release action stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// It cannot safely advance: `release_error`.
    Refused(String),
    /// Work it started has not finished, and observing it again may: `release_pending`.
    Pending(String),
    /// Processes it started may still run: `release_cleanup_unconfirmed`.
    CleanupUnconfirmed(String),
}

impl Error {
    fn interrupted() -> Error {
        Error::Pending("interrupted; resume to reconcile the actual remote state".into())
    }

    fn code(&self) -> &'static str {
        match self {
            Error::Refused(_) => "release_error",
            Error::Pending(_) => "release_pending",
            Error::CleanupUnconfirmed(_) => "release_cleanup_unconfirmed",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Refused(message)
            | Error::Pending(message)
            | Error::CleanupUnconfirmed(message) => formatter.write_str(message),
        }
    }
}

impl From<Fault> for Error {
    fn from(fault: Fault) -> Error {
        match fault {
            Fault::Interrupted => Error::interrupted(),
            Fault::CleanupUnconfirmed(message) => Error::CleanupUnconfirmed(message),
            Fault::Failed(message) | Fault::NotImplemented(message) => Error::Refused(message),
        }
    }
}

/// A refusal with `message`.
pub fn refused(message: impl Into<String>) -> Error {
    Error::Refused(message.into())
}

pub type Result<T> = std::result::Result<T, Error>;

/// A release as a publisher shows it, with the fields a release decision reads.
#[derive(Debug, Clone)]
pub struct Published {
    /// The publisher's id: GitHub's number, or a directory manifest's fingerprint.
    pub id: Value,
    pub tag_name: String,
    pub draft: bool,
    pub prerelease: bool,
    /// The whole record: the API's release, or the directory's manifest.
    pub record: Value,
}

/// Where a release is published.
pub enum Publisher<'a> {
    Directory(Directory),
    GitHub(GitHub<'a>),
}

impl<'a> Publisher<'a> {
    /// The publisher `release` selects for the checkout `repo` reads.
    pub fn new(repo: &'a Repo<'a>, release: &Release) -> Result<Publisher<'a>> {
        Ok(match release.publisher {
            Kind::Directory => {
                Publisher::Directory(Directory::new(&repo.root, &release.directory)?)
            }
            Kind::Github | Kind::GithubActions => Publisher::GitHub(GitHub {
                repo,
                repository: release.repository.clone(),
            }),
        })
    }

    /// The destination's identity, as a receipt records it in `repository_id`.
    pub fn identity(&self) -> Result<Value> {
        match self {
            Publisher::Directory(directory) => Ok(directory.identity()),
            Publisher::GitHub(github) => github.identity(),
        }
    }

    /// Every release the destination shows, drafts included.
    pub fn releases(&self) -> Result<Vec<Published>> {
        match self {
            Publisher::Directory(directory) => directory.releases(),
            Publisher::GitHub(github) => github.releases(),
        }
    }

    /// The release of `tag`, if there is one.
    pub fn release(&self, tag: &str) -> Result<Option<Published>> {
        match self {
            Publisher::Directory(directory) => directory.release(tag),
            Publisher::GitHub(github) => github.release(tag),
        }
    }
}

/// The part of the version `release next --bump` raises.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bump {
    Patch,
    Minor,
    Major,
}

impl Bump {
    pub fn name(self) -> &'static str {
        match self {
            Bump::Patch => "patch",
            Bump::Minor => "minor",
            Bump::Major => "major",
        }
    }

    /// The position in `[major, minor, patch]` the bump raises.
    fn index(self) -> usize {
        match self {
            Bump::Major => 0,
            Bump::Minor => 1,
            Bump::Patch => 2,
        }
    }
}

/// The release actions this implementation carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Next,
    Status,
}

/// What one `relkit release` invocation asks for, every option it was given.
pub struct Request<'a> {
    pub root: &'a Path,
    pub action: Action,
    pub version: &'a str,
    pub bump: Option<Bump>,
    pub publish: bool,
    pub plan_hash: &'a str,
    pub no_download: bool,
    pub ci_run: u64,
    pub assets: &'a str,
    pub prepare: bool,
    pub reason: &'a str,
    /// Progress lines go to standard error, so standard output stays the envelope.
    pub json: bool,
}

/// Run `request`, record its result in `report` and return the exit code.
pub fn run(request: &Request, report: &mut Report) -> u8 {
    match act(request, report, process::interrupts()) {
        Ok(()) => 0,
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "relkit release: {error}");
            report.error(error.code(), error.to_string());
            if matches!(error, Error::CleanupUnconfirmed(_)) {
                report
                    .data
                    .insert("process_cleanup".into(), "unconfirmed".into());
                report.next_action = None;
            }
            if matches!(error, Error::Pending(_)) {
                3
            } else {
                2
            }
        }
    }
}

fn act(request: &Request, report: &mut Report, cancel: &Cancel) -> Result<()> {
    let spelled = storage::root_spelling(request.root)
        .map_err(|error| refused(format!("{}: {error}", request.root.display())))?;
    let root = storage::checked(&spelled)?;
    let repo = Repo { root, cancel };
    repo.check()?;
    match request.action {
        Action::Next => next(request, &repo, report),
        Action::Status => status(request, &repo, report),
    }
}

/// One progress line: on standard output, or standard error under `--json`.
fn say(request: &Request, line: &str) {
    if request.json {
        let _ = writeln!(std::io::stderr(), "{line}");
    } else {
        let mut stdout = std::io::stdout().lock();
        let _ = writeln!(stdout, "{line}");
        let _ = stdout.flush();
    }
}

fn next(request: &Request, repo: &Repo, report: &mut Report) -> Result<()> {
    if !request.version.is_empty()
        || request.publish
        || !request.plan_hash.is_empty()
        || request.no_download
        || !request.reason.is_empty()
        || request.ci_run != 0
        || !request.assets.is_empty()
        || request.prepare
    {
        return Err(refused("release next accepts only --bump and --root"));
    }
    let policy = config::load(&repo.root)?;
    let Some(release) = &policy.release else {
        return Err(refused("configure the opt-in [release] contract first"));
    };
    if release.publisher != Kind::Directory {
        repo.remote_identity(&release.remote, &release.repository)?;
    }
    let publisher = Publisher::new(repo, release)?;
    let Some(bump) = request.bump else {
        return Err(refused("release next requires --bump patch|minor|major"));
    };
    let next = versions::next_version(
        repo,
        &publisher,
        release,
        policy.changelog.first_version.as_deref(),
        bump,
    )?;
    report.data.insert("next".into(), next.to_json());
    let previous = next
        .previous
        .as_ref()
        .and_then(|previous| previous["tag"].as_str())
        .unwrap_or("none");
    say(
        request,
        &format!(
            "relkit release: next {}; previous publication: {previous}; tag {}",
            next.tag,
            next.tag_state()
        ),
    );
    if next.occupied {
        say(
            request,
            "relkit release: the number is unchanged; inspect status/resume for the occupied \
             tag before proceeding",
        );
    }
    Ok(())
}

fn status(request: &Request, repo: &Repo, report: &mut Report) -> Result<()> {
    if request.bump.is_some() {
        return Err(refused("--bump is accepted only by release next"));
    }
    let (_, tag) = state::version_tag(request.version)?;
    if !request.reason.is_empty() {
        return Err(refused("--reason is accepted only by release abandon"));
    }
    if request.prepare {
        return Err(refused("--prepare is accepted only by release run"));
    }
    if !request.assets.is_empty() || request.ci_run != 0 {
        return Err(refused(
            "--assets is only for CI helpers; --ci-run is only for prepare and run --prepare",
        ));
    }
    if request.publish || !request.plan_hash.is_empty() || request.no_download {
        return Err(refused(
            "status only reads local state; mutation/verification flags are not accepted",
        ));
    }
    let path = state::receipt_path(repo, &tag)?;
    let saved = state::read_state(repo, &path, &tag, false)?;
    state::validate_saved_plan(repo, &saved["plan"])?;
    report
        .data
        .insert("release".into(), state::release_view(&saved, &path, true));
    report.next_action = feedback::next_action(&saved);
    say(
        request,
        &format!(
            "relkit release: recorded {tag}: {}; no remote check performed",
            feedback::summary(&saved)
        ),
    );
    say(
        request,
        &format!("relkit release: receipt: {}", path.display()),
    );
    Ok(())
}
