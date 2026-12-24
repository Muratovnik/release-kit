//! The Actions adapter of the `github-actions` publisher (`release/candidate.py` and
//! the CI wait of `coordinator._ci`).
//!
//! A tagless `workflow_dispatch` run builds the candidate: its job runs `release bundle
//! VERSION --assets DIR`, which describes the built files and the run in
//! `relkit-candidate.json`, and uploads the directory as the artifact
//! `release-candidate`. `release prepare VERSION --ci-run ID` downloads that artifact
//! of the finished run, checks the run, its jobs and the manifest, runs the local gate
//! and smoke on those bytes and records the candidate; the plan made afterwards carries
//! its proof, and the annotated tag names it. The run of the tag's push promotes it:
//! `release promote` downloads the artifact again and holds it to the tag's annotation,
//! `release draft` holds the draft the workflow created to the promoted files and the
//! committed notes.
//!
//! `release run` waits for that tag's run, holds its required jobs to the plan, and
//! verifies what it published. A draft the workflow leaves complete is checked against
//! the candidate and published here, then verified as any publication.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::candidate::{self, inventory, inventory_beside, receipt_path, report_retained};
use super::checks::{Phase, Runner, clean, commands, local_checks};
use super::draft::{self, Mismatch};
use super::github::GitHub;
use super::plan::{self as planning, found_versions, platform, text_sha256};
use super::publication::{self, reconcile, stage};
use super::repo::Repo;
use super::scratch::Scratch;
use super::state::{save, version_tag};
use super::{
    Error, Published, Publisher, Request, Result, files_audit, local, refused, shown, utc_now,
};
use crate::canonical;
use crate::config::release::{filename, fill_template};
use crate::config::{self, ChangelogProfile, Publisher as Kind, Release};
use crate::output::Report;
use crate::storage;
use crate::text::unicode::casefold;

/// The manifest a candidate's artifact carries beside its files.
pub const MANIFEST: &str = "relkit-candidate.json";
/// The name of the artifact the tagless run uploads.
pub const ARTIFACT: &str = "release-candidate";
/// The first wait between two polls of the tag's run, the longest, and how often the
/// whole release state is reconciled while the run goes on.
const POLL: Duration = Duration::from_secs(5);
const POLL_CEILING: Duration = Duration::from_secs(30);
const RECONCILE: Duration = Duration::from_secs(60);

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// What the manifest of a candidate of `version` must say, from the committed tree at
/// HEAD of a clean checkout, and the release contract it was read from.
pub fn inputs(repo: &Repo, version: &str) -> Result<(Value, Release)> {
    let (version, tag) = version_tag(version)?;
    let release = config::load(&repo.root)?
        .release
        .filter(|release| !release.candidate_jobs.is_empty())
        .ok_or_else(|| {
            refused("configure release.candidate_jobs and a tagless release workflow first")
        })?;
    let sha = repo.git(&["rev-parse", "HEAD"])?;
    clean(repo, Some(&sha))?;
    let found = found_versions(
        &release.version_regex,
        &repo.source(&sha, &release.version_file)?,
    );
    if found != [version.as_str()] && found != [tag.as_str()] {
        return Err(refused(
            "candidate version differs from the committed version_file",
        ));
    }
    let mut assets = Vec::new();
    for template in &release.assets {
        let name = fill_template(template, &version, &tag)?;
        filename(&name)?;
        assets.push(name);
    }
    let mut folded: Vec<String> = assets
        .iter()
        .map(|name| casefold(name).into_owned())
        .collect();
    let manifest = folded.contains(&casefold(MANIFEST).into_owned());
    folded.sort();
    folded.dedup();
    if manifest || folded.len() != assets.len() {
        return Err(refused(
            "candidate assets collide with each other or the candidate manifest",
        ));
    }
    let expected = json!({
        "schema": 1,
        "sha": sha,
        "version": version,
        "tag": tag,
        "repository": release.repository,
        "workflow": release.workflow,
        "workflow_sha256": text_sha256(&repo.source(&sha, &release.workflow)?),
        "assets": assets,
        "checksum_file": fill_template(&release.checksum_file, &version, &tag)?,
    });
    Ok((expected, release))
}

/// The run and attempt `GITHUB_RUN_ID` and `GITHUB_RUN_ATTEMPT` name, each a positive
/// number.
fn running_ci(variable: impl Fn(&str) -> Option<String>) -> Result<Value> {
    let number = |name: &str| {
        variable(name)
            .and_then(|value| value.trim().parse::<u64>().ok())
            .filter(|number| *number >= 1)
    };
    match (number("GITHUB_RUN_ID"), number("GITHUB_RUN_ATTEMPT")) {
        (Some(id), Some(attempt)) => Ok(json!({"id": id, "attempt": attempt})),
        _ => Err(refused("invalid candidate CI identity")),
    }
}

/// The manifest of the candidate in `directory`, for the workflow run the `GITHUB_*`
/// variables of `variable` describe: refused outside this commit's `workflow_dispatch`
/// run of the repository.
fn manifest(
    expected: &Value,
    directory: &Path,
    variable: impl Fn(&str) -> Option<String>,
) -> Result<Value> {
    let repository = variable("GITHUB_REPOSITORY").unwrap_or_default();
    if variable("GITHUB_EVENT_NAME").as_deref() != Some("workflow_dispatch")
        || variable("GITHUB_SHA").as_deref() != expected["sha"].as_str()
        || casefold(&repository) != casefold(text(&expected["repository"]))
    {
        return Err(refused(
            "bundle runs only in this commit's workflow_dispatch CI",
        ));
    }
    let ci = running_ci(&variable)?;
    let mut record = expected.clone();
    record["ci"] = ci;
    record["files"] = Value::from(inventory(expected, directory)?);
    Ok(record)
}

/// `release bundle`: write `relkit-candidate.json` beside the built files in
/// `directory`, describing them and the workflow run this step runs in.
fn bundle(repo: &Repo, version: &str, directory: &Path) -> Result<Value> {
    let (expected, _) = inputs(repo, version)?;
    let record = manifest(&expected, directory, |name| std::env::var(name).ok())?;
    let path = storage::inside(&repo.root, &directory.join(MANIFEST)).map_err(Error::from)?;
    if path.exists() {
        return Err(refused(
            "candidate manifest already exists; use a fresh output directory",
        ));
    }
    save(&path, &record)?;
    Ok(record)
}

/// Whether a job GitHub displays as `displayed` is the required job `required`, the
/// legs of a matrix job, displayed as `name (values)`, included.
pub fn job_matches(displayed: &str, required: &str) -> bool {
    displayed == required || displayed.starts_with(&format!("{required} ("))
}

/// The run `run_id` as the CI of the candidate `expected`: refused unless it is the
/// configured workflow's `workflow_dispatch` run in this repository at the candidate's
/// commit, finished successfully with every candidate job passed at that commit.
fn ci_identity(github: &GitHub, expected: &Value, release: &Release, run_id: u64) -> Result<Value> {
    let run = github.run(run_id)?;
    let (repository_id, full_name) = github.described()?;
    if run["id"].as_u64() != Some(run_id)
        || run["event"] != "workflow_dispatch"
        || run["head_sha"] != expected["sha"]
        || run["path"] != release.workflow.as_str()
        || run["repository"]["id"] != repository_id
        || casefold(&full_name) != casefold(&release.repository)
    {
        return Err(refused(
            "candidate CI must be the configured workflow_dispatch in this repository at the \
             exact source SHA",
        ));
    }
    if run["status"] != "completed" {
        return Err(Error::Pending(
            "candidate CI is still running; repeat prepare with the same --ci-run".into(),
        ));
    }
    if run["conclusion"] != "success" {
        return Err(refused(
            "candidate CI failed; repair and retry the same version before creating a tag",
        ));
    }
    let jobs = github.jobs(&json!(run_id), &run["run_attempt"])?;
    for required in &release.candidate_jobs {
        let found: Vec<&Value> = jobs
            .iter()
            .filter(|job| job_matches(text(&job["name"]), required))
            .collect();
        let passed = |job: &&Value| {
            job["head_sha"] == expected["sha"]
                && job["status"] == "completed"
                && job["conclusion"] == "success"
        };
        if found.is_empty() || !found.iter().all(passed) {
            return Err(refused(format!(
                "candidate required job did not pass: {required}"
            )));
        }
    }
    Ok(json!({"id": run_id, "attempt": run["run_attempt"]}))
}

/// Download the artifact of the run `run_id` into `directory`, which must be empty, and
/// confirm it is the candidate `expected` that run built.
fn download(
    runner: &Runner,
    github: &GitHub,
    expected: &Value,
    release: &Release,
    run_id: u64,
    directory: &Path,
) -> Result<Value> {
    let ci = ci_identity(github, expected, release, run_id)?;
    let directory = storage::inside(&runner.repo.root, directory).map_err(Error::from)?;
    let occupied = std::fs::read_dir(&directory)
        .map(|mut entries| entries.next().is_some())
        .unwrap_or(false);
    if occupied {
        return Err(refused("candidate download directory must be empty"));
    }
    std::fs::create_dir_all(&directory)
        .map_err(|error| refused(format!("{}: {error}", directory.display())))?;
    let timeout = Duration::from_secs(u64::from(release.command_timeout));
    runner.stage("candidate-download", || {
        github.download_artifact(run_id, ARTIFACT, &directory, timeout)
    })?;
    confirm(github, expected, release, run_id, &directory, &ci)
}

/// The manifest in `directory`, refused unless it describes exactly the candidate
/// `expected` built by the attempt `ci` of the run `run_id` and the files beside it, and
/// unless that run has no newer attempt now.
fn confirm(
    github: &GitHub,
    expected: &Value,
    release: &Release,
    run_id: u64,
    directory: &Path,
    ci: &Value,
) -> Result<Value> {
    let path = storage::inside(directory, &directory.join(MANIFEST)).map_err(Error::from)?;
    let record = candidate::read(&path, || "candidate manifest exceeds the read limit".into())?;
    let mut described = expected.clone();
    described["ci"] = ci.clone();
    described["files"] = Value::from(inventory_beside(expected, directory, MANIFEST)?);
    if record != described {
        return Err(refused(
            "candidate manifest differs from source, version, workflow, CI attempt or asset \
             digests",
        ));
    }
    if ci_identity(github, expected, release, run_id)? != *ci {
        return Err(refused("candidate CI attempt changed during download"));
    }
    Ok(record)
}

/// The candidate workspace of a preparation that a run of the same invocation goes on
/// to publish: kept until that run closes it, so the files downloaded and checked once
/// are the files it verifies against.
#[derive(Default)]
pub struct Hold {
    workspace: Option<Scratch>,
    /// Where the workspace was, once one was made; it stays named after it is closed.
    pub path: Option<PathBuf>,
}

impl Hold {
    /// End the held workspace as a preparation of its own would have: scratch kept after
    /// a failure, nothing touched while processes may still run. Closing twice does
    /// nothing.
    pub fn close(&mut self, failed: bool, unconfirmed: bool) {
        if let Some(workspace) = self.workspace.take() {
            workspace.finish(failed, unconfirmed);
        }
    }
}

/// `release prepare --ci-run ID` for `plan`, a plan made without a candidate: the run
/// checked, the local gate, the artifact downloaded and checked, the smoke of its files
/// and the plan made again, all recorded in the attempt's receipt. With `hold`, the
/// workspace outlives this call and the directory of the checked files is returned.
pub fn prepare(
    runner: &Runner,
    github: &GitHub,
    plan: &Value,
    run_id: u64,
    no_download: bool,
    report: &mut Report,
    hold: Option<&mut Hold>,
) -> Result<Option<PathBuf>> {
    let repo = runner.repo;
    let (expected, release) = inputs(repo, text(&plan["version"]))?;
    if run_id < 1 {
        return Err(refused(
            "prepare requires --ci-run ID from the tagless release workflow; run gh workflow \
             run with version input first",
        ));
    }
    let tag = text(&plan["tag"]).to_owned();
    let attempt = local::attempt_id();
    let ready = receipt_path(repo, &tag)?;
    let parent = ready.parent().map(Path::to_path_buf).unwrap_or_default();
    let path = storage::inside(&repo.root, &parent.join(format!("{attempt}.json")))
        .map_err(Error::from)?;
    let log = path.with_extension("log");
    let mut fields = Map::new();
    fields.insert("schema".into(), 1.into());
    fields.insert("attempt".into(), attempt.clone().into());
    fields.insert("plan".into(), plan.clone());
    fields.insert("plan_sha256".into(), canonical::fingerprint(plan).into());
    fields.insert("status".into(), "running".into());
    fields.insert("log".into(), log.to_string_lossy().into_owned().into());
    fields.insert("ci_run".into(), run_id.into());
    fields.insert("started_at".into(), utc_now().into());
    let mut state = Value::Object(fields);
    save(&path, &state)?;
    let previous_log = runner.set_log(Some(log.clone()));
    let held = hold.is_some();
    let mut kept = None;
    let outcome = (|| {
        let mut workspace = Scratch::create(repo, "candidate-")?;
        let location = workspace.path().to_path_buf();
        state["temporary"] = location.to_string_lossy().into_owned().into();
        let built = check(
            runner,
            github,
            plan,
            &expected,
            &release,
            run_id,
            no_download,
            &mut workspace,
        );
        let unconfirmed = matches!(built, Err(Error::CleanupUnconfirmed(_)));
        if unconfirmed {
            state["process_cleanup"] = "unconfirmed".into();
        } else {
            let _ = workspace.remember(&location.join("runtime"));
        }
        match hold {
            Some(hold) => {
                hold.path = Some(location.clone());
                hold.workspace = Some(workspace);
            }
            None => workspace.finish(built.is_err(), unconfirmed),
        }
        let record = built?;
        state["status"] = "passed".into();
        state["candidate_sha256"] = canonical::fingerprint(&record).into();
        state["candidate"] = record;
        state["host"] = platform().into();
        if held {
            kept = Some(location.join("assets"));
        }
        save(&path, &state)?;
        save(&ready, &state)
    })();
    let mut data = state.as_object().cloned().unwrap_or_default();
    data.insert("receipt".into(), path.to_string_lossy().into_owned().into());
    match &outcome {
        Ok(()) => {
            report.data.insert("candidate".into(), Value::Object(data));
            runner.say(&format!(
                "relkit release: candidate {tag} prepared at {}; no tag created; receipt: {}",
                text(&plan["sha"]),
                path.display()
            ));
        }
        Err(error) => {
            state["status"] = match error {
                Error::CleanupUnconfirmed(_) => "cleanup-unconfirmed",
                Error::Pending(_) => "pending",
                _ => "failed",
            }
            .into();
            state["error"] = error.to_string().into();
            if matches!(error, Error::CleanupUnconfirmed(_)) {
                state["process_cleanup"] = "unconfirmed".into();
            }
            if !held {
                let temporary = state
                    .get("temporary")
                    .and_then(Value::as_str)
                    .map(PathBuf::from);
                let retained = report_retained(temporary.as_deref());
                if !retained.is_empty() {
                    state["retained"] = json!(retained);
                }
            }
            let _ = save(&path, &state);
            let mut data = state.as_object().cloned().unwrap_or_default();
            data.insert("receipt".into(), path.to_string_lossy().into_owned().into());
            report.data.insert("candidate".into(), Value::Object(data));
            eprintln!(
                "relkit release: candidate {tag} {}; receipt: {}; log: {}",
                text(&state["status"]),
                path.display(),
                log.display()
            );
        }
    }
    runner.set_log(previous_log);
    outcome.map(|()| kept)
}

/// The work of one candidate preparation inside its workspace; the candidate's manifest.
#[allow(clippy::too_many_arguments)]
fn check(
    runner: &Runner,
    github: &GitHub,
    plan: &Value,
    expected: &Value,
    release: &Release,
    run_id: u64,
    no_download: bool,
    workspace: &mut Scratch,
) -> Result<Value> {
    let repo = runner.repo;
    let created = |path: &Path| {
        std::fs::create_dir(path).map_err(|error| refused(format!("{}: {error}", path.display())))
    };
    created(&workspace.path().join("runtime"))?;
    let temporary = workspace.path().join("project-temp");
    created(&temporary)?;
    // Recorded before anything runs in it: an untouched scratch directory must not keep
    // a failed workspace alive.
    workspace.remember(&temporary)?;
    workspace.scratch(&temporary)?;
    runner.stage("preflight", || {
        ci_identity(github, expected, release, run_id)
    })?;
    local_checks(runner, plan, workspace.path(), no_download, &mut |_, _| {
        Ok(())
    })?;
    let directory = workspace.path().join("assets");
    let downloaded = download(runner, github, expected, release, run_id, &directory);
    // A download this tool started into a directory it created empty is its own,
    // including what a refused manifest left behind.
    let _ = workspace.remember(&directory);
    let record = downloaded?;
    workspace.remember(&directory)?;
    let snapshot = publication::snapshot(runner, plan, workspace)?;
    let smoke: Vec<Vec<String>> =
        serde_json::from_value(plan["settings"]["smoke"].clone()).unwrap_or_default();
    commands(
        runner,
        plan,
        &Phase {
            commands: &smoke,
            source: &snapshot,
            assets: &directory,
            temporary: &temporary,
            stage: "candidate-smoke",
        },
    )?;
    if Value::from(inventory_beside(expected, &directory, MANIFEST)?) != record["files"] {
        return Err(refused("candidate assets changed during smoke"));
    }
    let files = record["files"].as_array().cloned().unwrap_or_default();
    files_audit::audit(
        runner,
        plan,
        &directory,
        &files,
        no_download,
        &mut |_, _| Ok(()),
    )?;
    clean(repo, plan["sha"].as_str())?;
    let version = text(&plan["version"]).to_owned();
    let replanned = runner.stage("preflight", || planning::plan(runner, &version, false))?;
    if &replanned != plan {
        return Err(refused("release plan changed during candidate preparation"));
    }
    Ok(record)
}

/// Before the tag of the run `state` records: the candidate its plan names checked
/// again against the run that built it, its files in `held` when the same invocation
/// prepared them, else downloaded into `workspace`. The gate runs here unless the same
/// invocation already ran it; `stage` records the stages in the receipt. Returns the
/// directory of the checked files, which the verification takes the published files
/// from.
pub fn revalidate(
    runner: &Runner,
    github: &GitHub,
    plan: &Value,
    held: Option<&Path>,
    workspace: &mut Scratch,
    gate: &mut dyn FnMut(&mut Scratch) -> Result<()>,
) -> Result<PathBuf> {
    let proof = plan
        .get("candidate")
        .filter(|proof| super::versions::truthy(proof))
        .ok_or_else(|| {
            refused(
                "no matching prepared candidate; run release prepare VERSION --ci-run ID, then \
                 review plan again",
            )
        })?;
    let (expected, release) = inputs(runner.repo, text(&plan["version"]))?;
    let run_id = proof["ci"]["id"]
        .as_u64()
        .ok_or_else(|| refused("malformed candidate proof"))?;
    let (record, directory) = match held {
        Some(held) => {
            gate(workspace)?;
            let ci = ci_identity(github, &expected, &release, run_id)?;
            let directory = storage::checked(held).map_err(Error::from)?;
            (
                confirm(github, &expected, &release, run_id, &directory, &ci)?,
                directory,
            )
        }
        None => {
            gate(workspace)?;
            let directory = workspace.path().join("candidate-assets");
            let downloaded = download(runner, github, &expected, &release, run_id, &directory);
            let _ = workspace.remember(&directory);
            let record = downloaded?;
            workspace.remember(&directory)?;
            (record, directory)
        }
    };
    if canonical::fingerprint(&record) != text(&proof["sha256"])
        || record["ci"] != proof["ci"]
        || record["files"] != proof["files"]
    {
        return Err(refused(
            "prepared candidate changed; prepare and review again before tagging",
        ));
    }
    Ok(directory)
}

/// The run, its attempt and the candidate's fingerprint the annotated release tag of
/// `expected` names, refused unless the tag is that annotated tag at its commit and
/// names exactly one candidate.
fn tag_proof(repo: &Repo, expected: &Value) -> Result<(u64, u64, String)> {
    static IDENTITY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?m)^Release candidate: ([1-9]\d*)/([1-9]\d*) ([a-f0-9]{64})$")
            .expect("the candidate identity")
    });
    let reference = format!("refs/tags/{}", text(&expected["tag"]));
    if repo.git(&["cat-file", "-t", &reference])? != "tag"
        || repo.git(&["rev-parse", &format!("{reference}^{{commit}}")])? != text(&expected["sha"])
    {
        return Err(refused(
            "promotion requires the annotated release tag at this source SHA",
        ));
    }
    let message = repo.git(&["for-each-ref", "--format=%(contents)", &reference])?;
    let found: Vec<_> = IDENTITY.captures_iter(&message).collect();
    let identity = match found.as_slice() {
        [only] => only[1]
            .parse::<u64>()
            .ok()
            .zip(only[2].parse::<u64>().ok())
            .map(|(run, attempt)| (run, attempt, only[3].to_owned())),
        _ => None,
    };
    identity.ok_or_else(|| refused("tag has no unique prepared candidate identity"))
}

/// Where the tag's run records the candidate it promoted.
fn promoted_path(repo: &Repo, tag: &str) -> Result<PathBuf> {
    let ready = receipt_path(repo, tag)?;
    let promoted = ready.with_file_name("promoted.json");
    storage::inside(&repo.root, &promoted).map_err(Error::from)
}

/// `release promote`: in the run of the tag's push, download the candidate the tag
/// names into `directory`, hold it to the annotation, record it as promoted and leave
/// only its files in `directory`.
fn promote(runner: &Runner, github: &GitHub, version: &str, directory: &Path) -> Result<Value> {
    let repo = runner.repo;
    let (expected, release) = inputs(repo, version)?;
    let (run_id, attempt, fingerprint) = tag_proof(repo, &expected)?;
    let record = download(runner, github, &expected, &release, run_id, directory)?;
    if record["ci"]["attempt"].as_u64() != Some(attempt)
        || canonical::fingerprint(&record) != fingerprint
    {
        return Err(refused(
            "candidate no longer matches the reviewed tag annotation",
        ));
    }
    save(&promoted_path(repo, text(&expected["tag"]))?, &record)?;
    let manifest = storage::checked(&directory.join(MANIFEST)).map_err(Error::from)?;
    std::fs::remove_file(&manifest)
        .map_err(|error| refused(format!("{}: {error}", manifest.display())))?;
    Ok(record)
}

/// The entry of `version` the changelog committed at `sha` carries, as a draft's body
/// must hold it: LF line ends, no final newline; empty when there is none.
fn committed_notes(repo: &Repo, release: &Release, version: &str, sha: &str) -> Result<String> {
    let policy = config::load(&repo.root)?;
    let text = repo.source(sha, &release.changelog)?;
    let entry = crate::changelog::entry_for(
        &text,
        version,
        policy.changelog.profile.unwrap_or(ChangelogProfile::Strict),
        policy.changelog.first_version.as_deref(),
    )
    .map_err(|error| refused(error.message))?
    .unwrap_or_default();
    Ok(entry
        .replace("\r\n", "\n")
        .trim_end_matches('\n')
        .to_owned())
}

/// `release draft`: hold the draft the tag's workflow created to the files in
/// `directory`, the candidate it promoted and the committed notes, before it publishes.
fn draft_check(runner: &Runner, github: &GitHub, version: &str, directory: &Path) -> Result<Value> {
    let repo = runner.repo;
    let (expected, release) = inputs(repo, version)?;
    let files = Value::from(inventory(&expected, directory)?);
    let tag = text(&expected["tag"]).to_owned();
    let record = candidate::read(&promoted_path(repo, &tag)?, || {
        "promoted candidate exceeds the read limit".into()
    })?;
    let (run_id, attempt, fingerprint) = tag_proof(repo, &expected)?;
    if record.get("ci") != Some(&json!({"id": run_id, "attempt": attempt}))
        || canonical::fingerprint(&record) != fingerprint
    {
        return Err(refused(
            "promoted candidate differs from the release tag annotation",
        ));
    }
    let unchanged = expected
        .as_object()
        .into_iter()
        .flatten()
        .all(|(key, value)| record.get(key) == Some(value));
    if record.get("files") != Some(&files) || !unchanged {
        return Err(refused("draft files differ from the promoted candidate"));
    }
    let notes = committed_notes(
        repo,
        &release,
        text(&expected["version"]),
        text(&expected["sha"]),
    )?;
    let state = || refused("expected an unpublished draft with the planned prerelease status");
    let published = github.release(&tag)?.ok_or_else(state)?;
    let checked = draft::check(
        &published,
        &github.assets(&published.id)?,
        &draft::Expected {
            tag: &tag,
            version: text(&expected["version"]),
            names: &expected["assets"],
            files: &files,
            notes: &notes,
        },
    )?;
    match checked {
        Ok(_) => Ok(json!({
            "release_id": published.id,
            "files": files,
            "publication": "draft",
            "verification": "passed",
        })),
        Err(Mismatch::State) => Err(state()),
        Err(Mismatch::Notes) => Err(refused(
            "draft notes differ from the committed curated entry",
        )),
        Err(Mismatch::Files) => Err(refused(
            "draft assets differ from the exact local set, sizes or digests",
        )),
    }
}

/// `release bundle`, `promote` or `draft` in a CI step: the files of `--assets`, for the
/// `github-actions` publisher only.
pub fn helper(request: &Request, repo: &Repo, report: &mut Report) -> Result<()> {
    let action = request.action.name();
    let (_, tag) = version_tag(request.version)?;
    let directory =
        storage::inside(&repo.root, &repo.root.join(request.assets)).map_err(Error::from)?;
    let release = config::load(&repo.root)?
        .release
        .ok_or_else(|| refused("configure release first"))?;
    if release.publisher != Kind::GithubActions {
        return Err(refused("CI helpers require publisher = github-actions"));
    }
    let github = GitHub::new(repo, release.repository.clone());
    let runner = Runner::new(repo, request.json);
    let data = match request.action {
        super::Action::Bundle => bundle(repo, request.version, &directory)?,
        super::Action::Promote => promote(&runner, &github, request.version, &directory)?,
        _ => draft_check(&runner, &github, request.version, &directory)?,
    };
    report.data.insert(action.into(), data);
    runner.say(&format!("relkit release: {action} {tag} passed"));
    Ok(())
}

/// The runs among `runs` that the push of the tag of `plan` started: its commit and
/// tag, the push event, the plan's workflow and repository, created no earlier than the
/// second the push of the run `push_started` records began.
pub fn tag_runs(runs: &[Value], plan: &Value, push_started: &str) -> Result<Vec<Value>> {
    let started = timestamp(push_started)?;
    let started = jiff::Timestamp::from_second(started.as_second())
        .map_err(|error| refused(format!("malformed push time: {error}")))?;
    let mut matching = Vec::new();
    for run in runs {
        let same = run["head_sha"] == plan["sha"]
            && run["head_branch"] == plan["tag"]
            && run["event"] == "push"
            && run["workflow_id"] == plan["workflow_id"]
            && run["path"] == plan["settings"]["workflow"]
            && run["repository"]["id"] == plan["repository_id"];
        if same && timestamp(text(&run["created_at"]))? >= started {
            matching.push(run.clone());
        }
    }
    Ok(matching)
}

/// An ISO 8601 time as GitHub or a receipt writes it.
fn timestamp(value: &str) -> Result<jiff::Timestamp> {
    value
        .parse::<jiff::Timestamp>()
        .map_err(|error| refused(format!("malformed time {value:?}: {error}")))
}

/// What keeps the finished tag run `run`, whose jobs are `jobs`, from accepting the
/// release of `plan`, whose publication stands at `publication`: a failed run, a
/// required job that never ran, every leg of a required job that did not pass at the
/// plan's commit.
pub fn problems(run: &Value, jobs: &[Value], plan: &Value, publication: &str) -> Vec<String> {
    let mut problems = Vec::new();
    if run["conclusion"] != "success" {
        problems.push(format!(
            "CI failed ({}); release publication is {publication}",
            shown(&run["conclusion"])
        ));
    }
    for required in plan["settings"]["required_jobs"]
        .as_array()
        .into_iter()
        .flatten()
        .map(text)
    {
        let selected: Vec<&Value> = jobs
            .iter()
            .filter(|job| job_matches(text(&job["name"]), required))
            .collect();
        if selected.is_empty() {
            problems.push(format!("required CI job never ran in this run: {required}"));
        }
        // Every matched leg, not the first: a matrix gates publication only when all of
        // its legs passed at this exact commit.
        let mut failed: Vec<String> = selected
            .iter()
            .filter(|job| {
                job["status"] != "completed"
                    || job["conclusion"] != "success"
                    || job["head_sha"] != plan["sha"]
            })
            .map(|job| shown(&job["name"]))
            .collect();
        failed.sort();
        if !failed.is_empty() {
            problems.push(format!(
                "required CI job did not pass for this exact commit: {}",
                failed.join(", ")
            ));
        }
    }
    problems
}

/// Wait until `deadline` for the run of the tag's push of the run `state` records, hold
/// it to the plan's required jobs and return the release it published. A draft it left
/// complete is checked against the candidate and published; for `verify_only` it stays
/// a draft. The request for the publication is written in `directory`.
#[allow(clippy::too_many_arguments)]
pub fn wait(
    runner: &Runner,
    store: &Publisher,
    github: &GitHub,
    state: &mut Value,
    path: &Path,
    deadline: Instant,
    verify_only: bool,
    directory: &Path,
) -> Result<Published> {
    let plan = state["plan"].clone();
    runner.say("relkit release: waiting for the planned tag workflow");
    stage(runner, path, state, "ci", "running")?;
    state["ci_verdict"] = "pending".into();
    state["ci_problems"] = json!([]);
    // A whole reconciliation costs about a dozen Git and GitHub calls: right on entry, on
    // completion and periodically, a waste on every poll of a run still going.
    let (mut pushed, _) = reconcile(runner, store, state)?;
    let mut reconciled = Instant::now();
    let mut delay = POLL;
    loop {
        if !pushed {
            return Err(refused("tag disappeared while waiting for CI"));
        }
        let runs = github.runs(&plan["workflow_id"], text(&plan["sha"]))?;
        let matching = tag_runs(&runs, &plan, text(&state["push_started"]))?;
        if matching.len() > 1 {
            return Err(refused(
                "multiple matching tag workflow runs; CI identity is ambiguous",
            ));
        }
        if let Some(run) = matching.first() {
            let identity = json!({"id": run["id"], "attempt": run["run_attempt"]});
            if state
                .get("ci")
                .is_some_and(|ci| super::versions::truthy(ci) && *ci != identity)
            {
                return Err(refused(
                    "the tag's CI run or attempt changed since it was observed; a rerun is not \
                     accepted, so review it and release a new version",
                ));
            }
            state["ci"] = identity;
            save(path, state)?;
            if run["status"] == "completed" {
                let published;
                (pushed, published) = reconcile(runner, store, state)?;
                reconciled = Instant::now();
                if !pushed {
                    return Err(refused("tag disappeared while waiting for CI"));
                }
                let jobs = github.jobs(&run["id"], &run["run_attempt"])?;
                let publication = text(&state["publication"]).to_owned();
                let found = problems(run, &jobs, &plan, &publication);
                state["ci_problems"] = json!(found);
                state["ci_verdict"] = if found.is_empty() { "passed" } else { "failed" }.into();
                if !found.is_empty() {
                    stage(runner, path, state, "ci", "failed")?;
                    if !verify_only {
                        return Err(refused(found.join("; ")));
                    }
                }
                match published {
                    Some(release) if !release.draft => {
                        let verdict = text(&state["ci_verdict"]).to_owned();
                        stage(runner, path, state, "ci", &verdict)?;
                        return Ok(release);
                    }
                    Some(_) if verify_only => {
                        return Err(Error::Pending(
                            "CI finished but left a draft; the CI owner must resolve it, no \
                             duplicate release will be created"
                                .into(),
                        ));
                    }
                    Some(release) => {
                        let release = publish_left_draft(
                            runner, store, github, state, path, &release, directory,
                        )?;
                        let verdict = text(&state["ci_verdict"]).to_owned();
                        stage(runner, path, state, "ci", &verdict)?;
                        return Ok(release);
                    }
                    None => {}
                }
            }
        }
        save(path, state)?;
        let now = Instant::now();
        if now >= deadline {
            return Err(Error::Pending("tag CI/publication is still pending".into()));
        }
        pause(runner.repo, delay.min(deadline - now))?;
        delay = POLL_CEILING.min(delay.mul_f64(1.5));
        if reconciled.elapsed() >= RECONCILE {
            (pushed, _) = reconcile(runner, store, state)?;
            reconciled = Instant::now();
        }
    }
}

/// Sleep for `duration`, ended early by an interruption.
pub(super) fn pause(repo: &Repo, duration: Duration) -> Result<()> {
    let until = Instant::now() + duration;
    loop {
        if repo.cancel.requested() {
            return Err(Error::interrupted());
        }
        let now = Instant::now();
        if now >= until {
            return Ok(());
        }
        std::thread::sleep((until - now).min(Duration::from_millis(100)));
    }
}

/// Publish the draft `release` the tag's workflow left, once it is checked: the tag's
/// draft, the committed notes and exactly the candidate's files. Recorded as intended
/// before it is made, then reconciled: the release as it now stands, published.
fn publish_left_draft(
    runner: &Runner,
    store: &Publisher,
    github: &GitHub,
    state: &mut Value,
    path: &Path,
    release: &Published,
    directory: &Path,
) -> Result<Published> {
    let plan = state["plan"].clone();
    let tag = text(&plan["tag"]).to_owned();
    let notes = text(&plan["notes"]).to_owned();
    let checked = draft::check(
        release,
        &github.assets(&release.id)?,
        &draft::Expected {
            tag: &tag,
            version: text(&plan["version"]),
            names: &plan["assets"],
            files: &plan["candidate"]["files"],
            notes: &notes,
        },
    )
    .map_err(|error| {
        refused(format!(
            "the draft of {tag} the tag's workflow left was not published: {error}"
        ))
    })?;
    match checked {
        Ok(_) => {}
        Err(Mismatch::State) => {
            return Err(refused(format!(
                "the tag's workflow left a draft of {tag} that is not this plan's unpublished \
                 draft; inspect it, nothing was published"
            )));
        }
        Err(Mismatch::Notes) => {
            return Err(refused(format!(
                "the draft of {tag} the tag's workflow left has notes that differ from the \
                 committed changelog entry; nothing was published"
            )));
        }
        Err(Mismatch::Files) => {
            return Err(refused(format!(
                "the draft of {tag} the tag's workflow left differs from the prepared \
                 candidate in its names, sizes or digests; nothing was published"
            )));
        }
    }
    github.preflight()?;
    let identifier = release
        .id
        .as_u64()
        .ok_or_else(|| refused("malformed release id"))?;
    runner.say(&format!(
        "relkit release: the tag's workflow left a complete draft of {tag}; checked against \
         the candidate, publishing it"
    ));
    state["publish_intent"] = true.into();
    save(path, state)?;
    github.publish_draft(identifier, directory)?;
    let (_, published) = reconcile(runner, store, state)?;
    save(path, state)?;
    match published {
        Some(published) if !published.draft => Ok(published),
        _ => Err(Error::Pending(format!(
            "the draft of {tag} was not seen published; run `relkit release resume {tag} \
             --publish` to reconcile"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_matrix_leg_is_its_job_and_a_longer_name_is_not() {
        assert!(job_matches("build", "build"));
        assert!(job_matches("build (ubuntu-latest, 3.12)", "build"));
        assert!(!job_matches("build-docs", "build"));
        assert!(!job_matches("builder (x)", "build"));
        assert!(!job_matches("build", "build (ubuntu-latest)"));
    }

    fn environment(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        move |name| {
            pairs
                .iter()
                .find(|(known, _)| known == name)
                .map(|(_, value)| value.clone())
        }
    }

    const DISPATCH: [(&str, &str); 5] = [
        ("GITHUB_EVENT_NAME", "workflow_dispatch"),
        ("GITHUB_SHA", "abc"),
        ("GITHUB_REPOSITORY", "Example/Project"),
        ("GITHUB_RUN_ID", "35"),
        ("GITHUB_RUN_ATTEMPT", "2"),
    ];

    #[test]
    fn a_manifest_names_the_dispatch_run_it_was_written_in() {
        let scratch = tempfile::tempdir().expect("scratch");
        std::fs::write(scratch.path().join("app.txt"), "application").expect("file");
        let expected = json!({"schema": 1, "sha": "abc", "repository": "example/project",
                              "assets": ["app.txt"], "checksum_file": ""});
        let record =
            manifest(&expected, scratch.path(), environment(&DISPATCH)).expect("a manifest");
        assert_eq!(record["ci"], json!({"id": 35, "attempt": 2}));
        assert_eq!(record["sha"], "abc");
        assert_eq!(record["files"][0]["name"], "app.txt");
        assert_eq!(record["files"][0]["size"], 11);
        for (name, value) in [
            ("GITHUB_EVENT_NAME", "push"),
            ("GITHUB_SHA", "abd"),
            ("GITHUB_REPOSITORY", "example/other"),
        ] {
            let mut changed = DISPATCH.to_vec();
            changed.retain(|(known, _)| *known != name);
            changed.push((name, value));
            let refusal = manifest(&expected, scratch.path(), environment(&changed))
                .expect_err("another run");
            assert!(
                refusal.to_string().contains("workflow_dispatch CI"),
                "{refusal}"
            );
        }
        for (name, value) in [("GITHUB_RUN_ID", "0"), ("GITHUB_RUN_ATTEMPT", "x")] {
            let mut changed = DISPATCH.to_vec();
            changed.retain(|(known, _)| *known != name);
            changed.push((name, value));
            let refusal = manifest(&expected, scratch.path(), environment(&changed))
                .expect_err("no identity");
            assert_eq!(refusal.to_string(), "invalid candidate CI identity");
        }
        let mut missing = DISPATCH.to_vec();
        missing.retain(|(known, _)| *known != "GITHUB_RUN_ATTEMPT");
        assert!(manifest(&expected, scratch.path(), environment(&missing)).is_err());
    }

    fn plan() -> Value {
        json!({"sha": "abc", "tag": "v1.2.0", "workflow_id": 8, "repository_id": 4242,
               "settings": {"workflow": ".github/workflows/release.yml",
                            "required_jobs": ["publish", "test"]}})
    }

    fn run(id: u64, created_at: &str) -> Value {
        json!({"id": id, "head_sha": "abc", "head_branch": "v1.2.0", "event": "push",
               "workflow_id": 8, "path": ".github/workflows/release.yml",
               "repository": {"id": 4242}, "created_at": created_at,
               "conclusion": "success", "status": "completed", "run_attempt": 1})
    }

    #[test]
    fn only_a_run_of_the_tags_push_since_it_began_is_the_tags_run() {
        let started = "2026-11-28T10:00:00.750000+00:00";
        let mut runs = vec![
            run(1, "2026-11-28T10:00:00Z"),
            run(2, "2026-11-28T09:59:59Z"),
        ];
        for (key, value) in [
            ("head_sha", json!("abd")),
            ("head_branch", json!("main")),
            ("event", json!("workflow_dispatch")),
            ("workflow_id", json!(9)),
            ("path", json!(".github/workflows/other.yml")),
            ("repository", json!({"id": 1})),
        ] {
            let mut other = run(3, "2026-11-28T10:05:00Z");
            other[key] = value;
            runs.push(other);
        }
        let found = tag_runs(&runs, &plan(), started).expect("runs");
        // Created in the second the push began counts; the second before does not.
        assert_eq!(found, [run(1, "2026-11-28T10:00:00Z")]);
        assert!(tag_runs(&[run(1, "yesterday")], &plan(), started).is_err());
    }

    fn job(name: &str, conclusion: &str) -> Value {
        json!({"name": name, "status": "completed", "conclusion": conclusion, "head_sha": "abc"})
    }

    #[test]
    fn a_finished_run_passes_only_with_every_leg_of_every_required_job() {
        let passed = [
            job("publish", "success"),
            job("test (linux)", "success"),
            job("test (win)", "success"),
        ];
        assert!(problems(&run(1, ""), &passed, &plan(), "published").is_empty());
        let failed_leg = [
            job("publish", "success"),
            job("test (win)", "failure"),
            job("test (linux)", "success"),
        ];
        assert_eq!(
            problems(&run(1, ""), &failed_leg, &plan(), "published"),
            ["required CI job did not pass for this exact commit: test (win)"]
        );
        let mut elsewhere = job("publish", "success");
        elsewhere["head_sha"] = "abd".into();
        let mut running = job("test", "success");
        running["status"] = "in_progress".into();
        assert_eq!(
            problems(&run(1, ""), &[elsewhere, running], &plan(), "draft"),
            [
                "required CI job did not pass for this exact commit: publish",
                "required CI job did not pass for this exact commit: test",
            ]
        );
        let mut failed = run(1, "");
        failed["conclusion"] = "failure".into();
        assert_eq!(
            problems(&failed, &[job("publish", "success")], &plan(), "published"),
            [
                "CI failed (failure); release publication is published",
                "required CI job never ran in this run: test",
            ]
        );
    }
}
