//! `relkit release`: the optional release coordinator.
//!
//! This holds its store: receipts under `.git/relkit/releases/`, the release lock, the
//! repository's Git facts and what a publisher has published, and the actions that need
//! no release run. `release next` proposes the next version from the latest stable
//! publication; `release status` reads a saved receipt and checks it against the
//! committed inputs it pinned, contacting no host; `release unlock` removes a lock whose
//! owner is provably gone; `release abandon` records that an unpublished attempt ends.
//! `release plan` shows what a release of a version would do (`plan`), `release prepare`
//! builds and smokes its local candidate (`local`), `release rehearse` runs only that
//! build and smoke and records nothing, and `release run`, `resume` and
//! `verify` publish it with a local publisher and verify the publication
//! (`publication`). `release notes` republishes a published release's notes from a later
//! committed changelog entry (`republish`). `release prune` shows what the prepared files
//! of every version take and removes those of the published ones (`prune`).
//!
//! A tree on the zipapp layout runs its releases with the Python implementation, so the
//! actions that write release state refuse there; the reading ones stay available.
//!
//! Exit codes are the reference's: 2 for a refusal before a receipt is written (a usage
//! error, an invalid or missing receipt included), 3 for work still pending.

pub mod actions;
mod branch_checks;
pub mod candidate;
pub mod checks;
pub mod ci_verdicts;
pub mod directory;
pub mod draft;
pub mod feedback;
pub mod files_audit;
pub mod github;
pub mod local;
pub mod lock;
pub mod plan;
pub mod prune;
pub mod publication;
pub mod repo;
pub mod republish;
pub mod reuse;
pub mod saved;
pub mod scratch;
pub mod semver;
pub mod state;
pub mod versions;

use std::fmt;
use std::io::Write;
use std::path::Path;

use serde_json::Value;

use crate::config::{self, Publisher as Kind, Release};
use crate::fault::Fault;
use crate::output::{self, Report, VERSION};
use crate::pin::{self, Layout};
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
    /// The step is one this implementation does not carry yet: `not_implemented`.
    NotCarried(String),
}

const INTERRUPT_ADVICE: &str = "; resume to reconcile the actual remote state";

impl Error {
    fn interrupted() -> Error {
        Error::Pending(format!("interrupted{INTERRUPT_ADVICE}"))
    }

    fn for_action(self, action: Action) -> Self {
        match (action, self) {
            (Action::Rehearse, Error::Pending(message)) => {
                let reason = message
                    .strip_suffix(repo::REMOTE_TIMEOUT_ADVICE)
                    .or_else(|| message.strip_suffix(INTERRUPT_ADVICE))
                    .unwrap_or(&message);
                Error::Pending(format!(
                    "{reason}; check the local build and retry release rehearse"
                ))
            }
            (_, error) => error,
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Error::Refused(_) => "release_error",
            Error::Pending(_) => "release_pending",
            Error::CleanupUnconfirmed(_) => "release_cleanup_unconfirmed",
            Error::NotCarried(_) => "not_implemented",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Refused(message)
            | Error::Pending(message)
            | Error::CleanupUnconfirmed(message)
            | Error::NotCarried(message) => formatter.write_str(message),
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
            Kind::Github | Kind::GithubActions => {
                Publisher::GitHub(GitHub::new(repo, release.repository.clone()))
            }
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

    /// The destination's identity and its name as it now gives it: a repository's
    /// `full_name`, which a redirect changes, and none for a directory.
    pub fn described(&self) -> Result<(Value, String)> {
        match self {
            Publisher::Directory(directory) => Ok((directory.identity(), String::new())),
            Publisher::GitHub(github) => github.described(),
        }
    }

    /// Refuse a destination that cannot take this release before anything is tagged.
    pub fn preflight(&self, repo: &Repo) -> Result<()> {
        match self {
            Publisher::Directory(directory) => directory.preflight(repo),
            Publisher::GitHub(github) => github.preflight(),
        }
    }

    /// The release with the id `identifier`, read by its id.
    pub fn release_by_id(&self, identifier: &Value) -> Result<Option<Published>> {
        match self {
            Publisher::Directory(directory) => directory.release_by_id(identifier),
            Publisher::GitHub(github) => match identifier.as_u64() {
                Some(identifier) => github.release_by_id(identifier),
                None => Err(refused("malformed saved release id")),
            },
        }
    }

    /// The files of the release `identifier`, each as an asset with its id and state.
    pub fn assets(&self, identifier: &Value) -> Result<Vec<Value>> {
        match self {
            Publisher::Directory(directory) => directory.assets(identifier),
            Publisher::GitHub(github) => github.assets(identifier),
        }
    }

    /// Copy the file `asset` of the publication of `tag` to `destination`.
    pub fn download(&self, tag: &str, asset: &Value, destination: &Path) -> Result<()> {
        match self {
            Publisher::Directory(directory) => {
                directory.download(tag, asset["name"].as_str().unwrap_or_default(), destination)
            }
            Publisher::GitHub(github) => github.download(asset, destination),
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
    Plan,
    Prepare,
    Rehearse,
    Bundle,
    Promote,
    Draft,
    Run,
    Resume,
    Verify,
    Notes,
    Status,
    Unlock,
    Abandon,
    Prune,
}

impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Action::Next => "next",
            Action::Plan => "plan",
            Action::Prepare => "prepare",
            Action::Rehearse => "rehearse",
            Action::Bundle => "bundle",
            Action::Promote => "promote",
            Action::Draft => "draft",
            Action::Run => "run",
            Action::Resume => "resume",
            Action::Verify => "verify",
            Action::Notes => "notes",
            Action::Status => "status",
            Action::Unlock => "unlock",
            Action::Abandon => "abandon",
            Action::Prune => "prune",
        }
    }
}

/// What one `relkit release` invocation asks for, every option it was given.
pub struct Request<'a> {
    pub root: &'a Path,
    pub action: Action,
    pub commit: Option<&'a str>,
    pub version: &'a str,
    pub bump: Option<Bump>,
    /// `--prerelease`, withdrawn: every action refuses it, with the reference's messages.
    pub prerelease: &'a str,
    pub publish: bool,
    pub plan_hash: &'a str,
    pub no_download: bool,
    pub ci_run: u64,
    pub assets: &'a str,
    pub prepare: bool,
    pub reason: &'a str,
    /// `--remove`: `prune` removes what it otherwise only shows.
    pub remove: bool,
    /// Progress lines go to standard error, so standard output stays the envelope.
    pub json: bool,
}

/// Run `request`, record its result in `report` and return the exit code.
pub fn run(request: &Request, report: &mut Report) -> u8 {
    let mut held = None;
    // Set once a failure was recorded in a receipt, which then reported it.
    let mut written = false;
    let outcome = act(
        request,
        report,
        process::interrupts(),
        &mut held,
        &mut written,
    );
    let outcome = outcome.map_err(|error| error.for_action(request.action));
    if let Err(error) = &outcome
        && !written
    {
        let _ = writeln!(std::io::stderr(), "relkit release: {error}");
        report.error(error.code(), error.to_string());
        if matches!(error, Error::CleanupUnconfirmed(_)) {
            report
                .data
                .insert("process_cleanup".into(), "unconfirmed".into());
            report.next_action = None;
        }
    }
    // Given back last, as the reference's `finally` does; owned commands that may still
    // run keep it held.
    if let Some(lock) = held {
        lock.release(matches!(outcome, Err(Error::CleanupUnconfirmed(_))), report);
    }
    match outcome {
        Ok(()) => 0,
        Err(Error::Pending(_)) => 3,
        Err(_) if written => 1,
        Err(_) => 2,
    }
}

/// Run the action; a lock it takes is left in `held` for [`run`] to give back.
fn act(
    request: &Request,
    report: &mut Report,
    cancel: &Cancel,
    held: &mut Option<lock::Lock>,
    written: &mut bool,
) -> Result<()> {
    if request.commit.is_some() && request.action != Action::Rehearse {
        return Err(refused("--commit is accepted only by release rehearse"));
    }
    if request.remove && request.action != Action::Prune {
        return Err(refused("--remove is accepted only by release prune"));
    }
    let spelled = storage::root_spelling(request.root)
        .map_err(|error| refused(format!("{}: {error}", request.root.display())))?;
    let root = storage::checked(&spelled)?;
    let repo = Repo::new(root, cancel);
    repo.check()?;
    match request.action {
        Action::Next => next(request, &repo, report),
        Action::Plan => show(request, &repo, report),
        Action::Prepare => prepare(request, &repo, report, held),
        Action::Rehearse => rehearse(request, &repo, report),
        Action::Bundle | Action::Promote | Action::Draft => {
            tagged(request)?;
            actions::helper(request, &repo, report)
        }
        Action::Run | Action::Resume | Action::Verify => {
            tagged(request)?;
            require_native_layout(request, &repo)?;
            publication::run(request, &repo, report, held, written)
        }
        Action::Notes => republish::run(request, &repo, report, held),
        Action::Status => status(request, &repo, report),
        Action::Unlock => unlock(request, &repo, report),
        Action::Abandon => abandon(request, &repo, report, held),
        Action::Prune => {
            if other_options(request) {
                return Err(refused(
                    "release prune accepts only an optional VERSION, --remove and --root",
                ));
            }
            prune::run(request, &repo, report, written)
        }
    }
}

/// Refuse an action that writes release state in a tree on the zipapp layout: there
/// the pinned Python implementation runs the repository's releases, and a release it
/// left unfinished must not meet this implementation.
fn require_native_layout(request: &Request, repo: &Repo) -> Result<()> {
    if pin::layout(&repo.root)? == Layout::Zipapp {
        let action = request.action.name();
        let zipapp = pin::ZIPAPP_PATH;
        return Err(refused(format!(
            "release {action} writes release state, and this tree runs its releases with the \
             pinned Python zipapp {zipapp}; run `relkit update` to move the tree to the native \
             pin, or `python {zipapp} release {action}` to stay on the zipapp"
        )));
    }
    Ok(())
}

/// A JSON value as Python's `str` shows it in a message: a string as it is.
fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        other => output::dumps(other),
    }
}

/// The current time in UTC as Python's `datetime.now(UTC).isoformat()` writes it:
/// microseconds when there are any, and `+00:00`.
fn utc_now() -> String {
    let now = jiff::Timestamp::now();
    let format = if now.subsec_microsecond() == 0 {
        "%Y-%m-%dT%H:%M:%S%:z"
    } else {
        "%Y-%m-%dT%H:%M:%S%.6f%:z"
    };
    now.strftime(format).to_string()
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
        || !request.prerelease.is_empty()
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

/// The tag a release action names, after the refusals of options that action does not
/// take, which the reference makes in this order for every action but `next` and
/// `unlock`.
fn tagged(request: &Request) -> Result<String> {
    if request.bump.is_some() {
        return Err(refused("--bump is accepted only by release next"));
    }
    if !request.prerelease.is_empty() {
        return Err(refused(
            "--prerelease is accepted only by release next; other actions take an explicit \
             version",
        ));
    }
    let (_, tag) = state::version_tag(request.version)?;
    let abandon = request.action == Action::Abandon;
    if !request.reason.is_empty() && !abandon {
        return Err(refused("--reason is accepted only by release abandon"));
    }
    let run = request.action == Action::Run;
    if request.prepare && !run {
        return Err(refused("--prepare is accepted only by release run"));
    }
    if request.action == Action::Verify && (request.publish || request.no_download) {
        return Err(refused(
            "verify never publishes; --publish/--no-download are not accepted",
        ));
    }
    if abandon {
        if request.reason.trim().is_empty() {
            return Err(refused(
                "abandon requires a non-empty --reason that is kept in the receipt",
            ));
        }
        if request.publish || !request.plan_hash.is_empty() || request.no_download {
            return Err(refused(
                "abandon records a local outcome; publication flags are not accepted",
            ));
        }
    }
    if matches!(
        request.action,
        Action::Bundle | Action::Promote | Action::Draft
    ) {
        if request.assets.is_empty()
            || request.publish
            || request.ci_run != 0
            || !request.plan_hash.is_empty()
            || request.no_download
        {
            return Err(refused(
                "CI helper requires --assets and accepts no publication flags",
            ));
        }
        return Ok(tag);
    }
    let takes_ci_run = request.action == Action::Prepare || (run && request.prepare);
    if !request.assets.is_empty() || (request.ci_run != 0 && !takes_ci_run) {
        return Err(refused(
            "--assets is only for CI helpers; --ci-run is only for prepare and run --prepare",
        ));
    }
    Ok(tag)
}

/// `release plan`: the plan of the version, shown, with nothing written.
fn show(request: &Request, repo: &Repo, report: &mut Report) -> Result<()> {
    tagged(request)?;
    let runner = checks::Runner::new(repo, request.json);
    let value = plan::plan(&runner, request.version, true)?;
    report
        .data
        .insert("plan".into(), state::described_plan(&value));
    plan::show_plan(&runner, &value);
    Ok(())
}

/// `release prepare`: the local candidate of the version, built and smoked, under the
/// release lock.
fn prepare(
    request: &Request,
    repo: &Repo,
    report: &mut Report,
    held: &mut Option<lock::Lock>,
) -> Result<()> {
    let tag = tagged(request)?;
    if request.publish || !request.plan_hash.is_empty() {
        return Err(refused(
            "prepare never publishes; review the resulting plan afterwards",
        ));
    }
    require_native_layout(request, repo)?;
    *held = Some(lock::acquire(repo, &tag)?);
    let runner = checks::Runner::new(repo, request.json);
    let value = plan::plan(&runner, request.version, false)?;
    if saved::hosted(&value["settings"]) {
        let github = GitHub::new(
            repo,
            saved::from_plan(&value["settings"])?.release.repository,
        );
        return actions::prepare(
            &runner,
            &github,
            &value,
            request.ci_run,
            request.no_download,
            report,
            None,
        )
        .map(|_| ());
    }
    if request.ci_run != 0 {
        return Err(refused("local preparation needs no --ci-run"));
    }
    local::prepare(&runner, &value, request.no_download, report)
}

/// `release rehearse`: the build and smoke of the local candidate of the version, as
/// `release prepare` runs them, without the gate before them, the release lock or any
/// record after them.
fn rehearse(request: &Request, repo: &Repo, report: &mut Report) -> Result<()> {
    tagged(request)?;
    if request.publish || !request.plan_hash.is_empty() || request.no_download {
        return Err(refused(
            "rehearse runs only the build and smoke and records nothing; --publish, \
             --plan-hash and --no-download are not accepted",
        ));
    }
    let runner = checks::Runner::new(repo, request.json);
    let head = repo.git(&["rev-parse", "HEAD"])?;
    checks::clean(repo, None)?;
    let value = plan::rehearsal(repo, request.version, request.commit.unwrap_or(&head))?;
    local::rehearse(&runner, &value, &head, report)
}

fn status(request: &Request, repo: &Repo, report: &mut Report) -> Result<()> {
    let tag = tagged(request)?;
    if request.publish || !request.plan_hash.is_empty() || request.no_download {
        return Err(refused(
            "status only reads local state; mutation/verification flags are not accepted",
        ));
    }
    let path = state::receipt_path(repo, &tag)?;
    let saved = state::read_state(repo, &path, &tag, false)?;
    state::validate_saved_plan(repo, &saved["plan"], state::Layout::AsRecorded)?;
    report
        .data
        .insert("release".into(), state::release_view(&saved, &path, true));
    report.next_action = feedback::next_action(&saved, &repo.root);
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

/// Whether `request` carries an option of a release run, which the actions on local
/// files alone do not take.
fn other_options(request: &Request) -> bool {
    request.publish
        || request.bump.is_some()
        || !request.plan_hash.is_empty()
        || request.no_download
        || !request.reason.is_empty()
        || request.ci_run != 0
        || !request.assets.is_empty()
        || request.prepare
        || !request.prerelease.is_empty()
}

fn unlock(request: &Request, repo: &Repo, report: &mut Report) -> Result<()> {
    if other_options(request) {
        return Err(refused(
            "release unlock accepts only an optional VERSION and --root",
        ));
    }
    let tag = if request.version.is_empty() {
        String::new()
    } else {
        state::version_tag(request.version)?.1
    };
    require_native_layout(request, repo)?;
    let outcome = lock::unlock(repo, &tag)?;
    let text = |value: &Value| shown(value);
    let line = if outcome["removed"] == Value::Bool(true) {
        format!(
            "relkit release: removed the release lock {}: its owner (pid {}, {}) is not \
             running and no receipt written under it records unconfirmed cleanup",
            text(&outcome["lock"]),
            text(&outcome["owner"]["pid"]),
            text(&outcome["owner"]["tag"])
        )
    } else {
        format!(
            "relkit release: {}: {}",
            text(&outcome["reason"]),
            text(&outcome["lock"])
        )
    };
    report.data.insert("unlock".into(), outcome);
    say(request, &line);
    Ok(())
}

fn abandon(
    request: &Request,
    repo: &Repo,
    report: &mut Report,
    held: &mut Option<lock::Lock>,
) -> Result<()> {
    let tag = tagged(request)?;
    require_native_layout(request, repo)?;
    *held = Some(lock::acquire(repo, &tag)?);
    let path = storage::checked(&state::receipt_path(repo, &tag)?)?;
    let mut saved = state::read_state(repo, &path, &tag, false)?;
    record_abandoned(repo, &mut saved, &path, request.reason.trim())?;
    report
        .data
        .insert("release".into(), state::release_view(&saved, &path, true));
    report.next_action = feedback::next_action(&saved, &repo.root);
    say(
        request,
        &format!(
            "relkit release: recorded {tag} as abandoned; a new run may reuse the version once \
             its local tag is gone; receipt: {}",
            path.display()
        ),
    );
    Ok(())
}

/// Record in the receipt at `path` that its unpublished attempt ends here, touching no
/// ref: only once its remote tag is gone and the destination shows no release or draft
/// of it.
fn record_abandoned(repo: &Repo, receipt: &mut Value, path: &Path, reason: &str) -> Result<()> {
    let tag = shown(&receipt["plan"]["tag"]);
    if let Some(outcome) = receipt
        .get("outcome")
        .filter(|outcome| versions::truthy(outcome))
    {
        return Err(refused(format!(
            "{tag} was already recorded as {} at {}",
            shown(outcome.get("status").unwrap_or(&Value::Null)),
            shown(outcome.get("at").unwrap_or(&Value::Null))
        )));
    }
    if receipt["publication"] == "published" || receipt["verification"] == "passed" {
        return Err(refused(
            "a published release cannot be abandoned; its version is taken",
        ));
    }
    let settings = saved::from_plan(&receipt["plan"]["settings"])?;
    let release = &settings.release;
    let hosted = release.publisher != Kind::Directory;
    if hosted {
        repo.remote_identity(&release.remote, &release.repository)?;
    }
    let publisher = Publisher::new(repo, release)?;
    let reference = format!("refs/tags/{tag}");
    if hosted && repo.remote_refs(&release.remote)?.contains_key(&reference) {
        return Err(refused(format!(
            "{tag} still exists on {}; abandon records only an attempt whose remote tag is \
             gone, and release-kit never deletes refs",
            release.remote
        )));
    }
    if publisher.release(&tag)?.is_some() {
        return Err(refused(format!(
            "a release or draft exists for {tag}; its owner must resolve it before the \
             attempt can be abandoned"
        )));
    }
    let fields = receipt
        .as_object_mut()
        .ok_or_else(|| refused("malformed saved release state"))?;
    fields.insert(
        "outcome".into(),
        serde_json::json!({
            "status": "abandoned",
            "reason": reason,
            "at": utc_now(),
            "tool_version": VERSION,
            "remote_tag": "absent",
            "release": "absent",
        }),
    );
    fields.insert("stage".into(), "abandoned".into());
    let stages = fields
        .entry("stages")
        .or_insert_with(|| Value::Object(serde_json::Map::new()))
        .as_object_mut()
        .ok_or_else(|| refused("malformed saved release state"))?;
    stages.insert("abandoned".into(), "recorded".into());
    state::save(path, receipt)?;
    if repo.local_tags()?.contains_key(&reference) {
        let _ = writeln!(
            std::io::stderr(),
            "relkit release: local tag {tag} still exists; delete it explicitly (git tag -d \
             {tag}) before a new run, release-kit never deletes refs"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rehearsal_interruption_never_suggests_resuming_publication() {
        let interrupted = Error::interrupted();
        let error = interrupted.clone().for_action(Action::Rehearse);
        assert!(matches!(error, Error::Pending(_)));
        assert!(
            error
                .to_string()
                .contains("interrupted; check the local build and retry release rehearse")
        );
        assert_eq!(interrupted.clone().for_action(Action::Run), interrupted);
        let cleanup = Error::CleanupUnconfirmed("still running".into());
        assert_eq!(cleanup.clone().for_action(Action::Rehearse), cleanup);
    }
}
