//! `release run`, `resume` and `verify` (`coordinator.run` and the steps it calls):
//! the gate, the annotated tag, the publication and the verification of what was
//! published, recorded step by step in the receipt `.git/relkit/releases/<tag>/state.json`
//! so an interrupted run resumes from what it proved rather than from what it hoped.
//!
//! `directory` publishes and verifies; `github` pushes the tag, publishes a draft through
//! `gh` and verifies it, in the run that publishes it and again in each `verify`;
//! `github-actions` holds the CI candidate to its proof before the tag, waits for the tag's
//! workflow and verifies what it published (`actions`); `verify` reads that run again and
//! verifies the release without publishing anything.
//!
//! Every step reconciles first: the tag this run owns, the destination's release and the
//! previous publication are read again before a write, and a write is recorded as
//! intended before it is made, so a lost answer never becomes a second write.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::actions::{self, Hold};
use super::branch_checks;
use super::candidate::{checksums, digest, report_retained};
use super::checks::{Phase, Runner, clean, commands, list2cmdline, local_checks, require_guard};
use super::github::{GitHub, Provenance};
use super::lock::{self, Lock};
use super::plan::{plan, platform, source_tree};
use super::repo::{Repo, TIMEOUT};
use super::saved::{self, saved_settings};
use super::scratch::Scratch;
use super::semver::Version;
use super::state::{self, Layout, release_view, save, validate_saved_plan};
use super::{
    Action, Error, Published, Publisher, Request, Result, feedback, files_audit, local, refused,
    republish, shown, utc_now, versions,
};
use crate::canonical;
use crate::config::release::filename;
use crate::config::{self, Publisher as Kind};
use crate::exposure::history::History;
use crate::output::{Report, VERSION};
use crate::storage;
use crate::text::pystr;
use crate::text::unicode::casefold;

/// The stages a run performs, in order, as the receipt records them; `ci` only for the
/// hosted publisher, `branch-checks` only with `release.check_branch`.
const STAGE_ORDER: [&str; 10] = [
    "local-checks",
    "worktree-audit",
    "history-audit",
    "candidate-audit",
    branch_checks::STAGE,
    "annotated-tag",
    "push",
    "ci",
    "publication-verification",
    "application-smoke",
];

/// The stages before the tag, which a preparation in the same invocation went through.
const GATE: [&str; 4] = [
    "local-checks",
    "worktree-audit",
    "history-audit",
    "candidate-audit",
];

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// What a failed run must still record: the receipt and the workspace it had.
#[derive(Default)]
struct Recorded {
    state: Option<Value>,
    path: Option<PathBuf>,
    workspace: Option<Scratch>,
    /// The candidate workspace a run that prepares its CI candidate keeps until the
    /// publication is verified.
    hold: Hold,
}

/// Run `request`, a `run`, `resume` or `verify`. A failure after the receipt exists is
/// recorded in it and reported here, and `written` says so.
pub fn run(
    request: &Request,
    repo: &Repo,
    report: &mut Report,
    held: &mut Option<Lock>,
    written: &mut bool,
) -> Result<()> {
    let runner = Runner::new(repo, request.json);
    let mut recorded = Recorded::default();
    let outcome = carry(&runner, request, report, held, &mut recorded);
    if let Err(error) = &outcome {
        // The error decides the held candidate workspace's fate: an unconfirmed
        // termination retains it, a completed failure keeps only what is not this run's.
        recorded
            .hold
            .close(true, matches!(error, Error::CleanupUnconfirmed(_)));
        if let Some(kept) = &recorded.hold.path {
            report_retained(Some(kept));
        }
    }
    if let Err(error) = &outcome
        && let (Some(mut state), Some(path)) = (recorded.state.take(), recorded.path.take())
    {
        *written = true;
        record_failure(
            &repo.root,
            error,
            &mut state,
            &path,
            recorded.workspace.as_ref(),
            report,
        );
    }
    runner.set_run_log(None);
    outcome
}

/// The failure of a run that has a receipt, recorded in it and reported.
fn record_failure(
    root: &Path,
    error: &Error,
    state: &mut Value,
    path: &Path,
    workspace: Option<&Scratch>,
    report: &mut Report,
) {
    let unconfirmed = matches!(error, Error::CleanupUnconfirmed(_));
    let pending = matches!(error, Error::Pending(_));
    report.error(error.code(), error.to_string());
    if unconfirmed {
        report
            .data
            .insert("process_cleanup".into(), "unconfirmed".into());
        report.next_action = None;
    }
    state["error"] = error.to_string().into();
    if unconfirmed {
        state["process_cleanup"] = "unconfirmed".into();
        state["cleanup"] = "retained-process-cleanup-unconfirmed".into();
    }
    if state["verification"] == "running" {
        state["verification"] = "failed".into();
    }
    let stage = text(&state["stage"]).to_owned();
    if !stage.is_empty() && state["stages"][&stage] == "running" {
        state["stages"][&stage] = if pending { "pending" } else { "failed" }.into();
    }
    if let Some(workspace) = workspace
        && !unconfirmed
    {
        // Only known unchanged scratch bytes are disposable; the receipt, the log and
        // any changed or unknown file stay.
        state["cleanup"] = match workspace.cleanup(false) {
            Ok(true) => "passed",
            Ok(false) => "retained-unowned-or-changed-files",
            Err(_) => "blocked-unsafe-path",
        }
        .into();
    }
    let _ = save(path, state);
    eprintln!("relkit release: {}; {error}", feedback::summary(state));
    eprintln!(
        "relkit release: diagnostics: {}",
        path.parent().unwrap_or(path).display()
    );
    if !text(&state["temporary"]).is_empty() && state["cleanup"] != "passed" {
        eprintln!(
            "relkit release: retained scratch files: {}",
            text(&state["temporary"])
        );
    }
    record_result(root, report, state, path);
    if let Some(next) = &report.next_action {
        eprintln!("relkit release: next: {}", list2cmdline(next));
    }
    if state.get("ci_problems").is_some_and(versions::truthy) {
        eprintln!(
            "relkit release: review the failed CI run; a rerun of it is not accepted, so the \
             path forward is a new version"
        );
    }
}

/// `data.release` and the next action for the run that wrote `state`.
fn record_result(root: &Path, report: &mut Report, state: &Value, path: &Path) {
    report
        .data
        .insert("release".into(), release_view(state, path, false));
    report.next_action = feedback::next_action(state, root);
}

/// Refuse what this implementation does not carry: an Actions release without a CI
/// candidate, whose tag-first workflow was withdrawn, and a publisher it does not know.
fn require_carried(action: Action, settings: &Value) -> Result<()> {
    let publisher = settings
        .get("publisher")
        .and_then(Value::as_str)
        .unwrap_or("github-actions");
    let candidates = settings["candidate_jobs"]
        .as_array()
        .is_some_and(|jobs| !jobs.is_empty());
    if publisher == "github-actions" && action != Action::Verify && !candidates {
        return Err(refused(format!(
            "release {} publishes a CI candidate with the Actions adapter: configure \
             release.candidate_jobs and a tagless release workflow; a tag-first workflow is \
             not carried",
            action.name()
        )));
    }
    if !matches!(publisher, "directory" | "github" | "github-actions") {
        return Err(Error::NotCarried(format!(
            "release {} with the {publisher} publisher is not carried by this relkit yet",
            action.name()
        )));
    }
    Ok(())
}

fn carry(
    runner: &Runner,
    request: &Request,
    report: &mut Report,
    held: &mut Option<Lock>,
    recorded: &mut Recorded,
) -> Result<()> {
    let repo = runner.repo;
    let action = request.action;
    let (_, tag) = state::version_tag(request.version)?;
    let verify = action == Action::Verify;
    if !verify && !request.publish {
        return Err(refused(
            "run/resume require --publish after reviewing release plan; plan is read-only",
        ));
    }
    // A run that prepares its candidate refuses what it does not carry after its own
    // refusals of the options it was given.
    if action == Action::Run
        && !request.prepare
        && let Some(release) = &config::load(&repo.root)?.release
    {
        require_carried(action, &saved_settings(release))?;
    }
    *held = Some(lock::acquire(repo, &tag)?);
    let path = storage::checked(&state::receipt_path(repo, &tag)?)?;
    let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut state;
    let mut held = None;
    if action == Action::Run {
        if path.exists() {
            let Some(archived) = archive_abandoned(repo, &path, &tag)? else {
                if state::read_state(repo, &path, &tag, false)
                    .is_ok_and(|saved| saved["candidate_files"] == "removed")
                {
                    return Err(refused(format!(
                        "{tag} is already published and verified, and its prepared files were \
                         removed after that; nothing is left to run. Use release verify {tag} \
                         to check the publication again"
                    )));
                }
                return Err(refused(format!(
                    "a run for {tag} is already recorded; use release resume, or release \
                     abandon --reason for an attempt that will never publish"
                )));
            };
            let archived = archived.to_string_lossy().into_owned();
            runner.say(&format!(
                "relkit release: archived the abandoned attempt receipt: {archived}"
            ));
            report
                .data
                .insert("archived_receipt".into(), archived.into());
        }
        let value = if request.prepare {
            let (value, candidate) = prepare_and_bind(
                runner,
                request,
                report,
                &folder.join("run.log"),
                &mut recorded.hold,
            )?;
            held = candidate;
            value
        } else {
            let value = plan(runner, request.version, true)?;
            let settings = &value["settings"];
            let candidates = settings["candidate_jobs"]
                .as_array()
                .is_some_and(|jobs| !jobs.is_empty());
            let local = !saved::hosted(settings);
            if (candidates || local) && !value.get("candidate").is_some_and(versions::truthy) {
                return Err(refused(format!(
                    "no matching prepared candidate; run release prepare VERSION{}, then review \
                     plan again",
                    if local { "" } else { " --ci-run ID" }
                )));
            }
            if !request.plan_hash.is_empty() && canonical::fingerprint(&value) != request.plan_hash
            {
                return Err(refused(
                    "reviewed plan is stale; plan again before publishing",
                ));
            }
            value
        };
        let mut fields = Map::new();
        fields.insert("schema".into(), 1.into());
        fields.insert("plan_sha256".into(), canonical::fingerprint(&value).into());
        fields.insert("publication".into(), "not-pushed".into());
        fields.insert("verification".into(), "not-run".into());
        fields.insert("cleanup".into(), "not-run".into());
        if request.prepare {
            // A local candidate names its attempt in the plan; an Actions one in the
            // preparation's result, because the plan's proof is fingerprinted.
            let attempt = value["candidate"]
                .get("attempt")
                .filter(|attempt| versions::truthy(attempt))
                .or_else(|| {
                    report
                        .data
                        .get("candidate")
                        .and_then(|candidate| candidate.get("attempt"))
                })
                .cloned()
                .unwrap_or(Value::Null);
            fields.insert(
                "preparation".into(),
                json!({"invocation": "same", "attempt": attempt}),
            );
        }
        fields.insert("plan".into(), value);
        state = Value::Object(fields);
        save(&path, &state)?;
    } else {
        let saved = state::read_state(repo, &path, &tag, false)?;
        if let Some(outcome) = saved
            .get("outcome")
            .filter(|outcome| versions::truthy(outcome))
        {
            return Err(refused(format!(
                "{tag} was recorded as {} at {}; start a new release run instead of resuming",
                shown(outcome.get("status").unwrap_or(&Value::Null)),
                shown(outcome.get("at").unwrap_or(&Value::Null))
            )));
        }
        if action == Action::Resume && saved["plan"]["tool_version"] != VERSION {
            return Err(refused(
                "saved plan identity/version is invalid; use the same release-kit version and \
                 checkout",
            ));
        }
        require_carried(action, &saved["plan"]["settings"])?;
        if action == Action::Resume && saved["candidate_files"] == "removed" {
            runner.say(&format!(
                "relkit release: {tag} is already published and verified, and its prepared \
                 files were removed after that; checking the publication again"
            ));
        }
        state = saved;
        recorded.path = Some(path.clone());
        recorded.state = Some(state.clone());
        // Verification reads a release that is published already; any other action here
        // may still publish the plan.
        let layout = if verify {
            Layout::AsRecorded
        } else {
            Layout::Judged
        };
        validate_saved_plan(repo, &state["plan"], layout)?;
    }
    recorded.path = Some(path.clone());
    recorded.state = Some(state.clone());
    let result = publish_and_verify(runner, request, report, &mut state, &path, recorded, held);
    if result.is_err() {
        recorded.state = Some(state);
    }
    result
}

/// Everything after the receipt exists: reconciliation, the gate and the tag when
/// nothing was published yet, the publication, its verification and cleanup.
fn publish_and_verify(
    runner: &Runner,
    request: &Request,
    report: &mut Report,
    state: &mut Value,
    path: &Path,
    recorded: &mut Recorded,
    held: Option<PathBuf>,
) -> Result<()> {
    let repo = runner.repo;
    let action = request.action;
    let verify = action == Action::Verify;
    let value = state["plan"].clone();
    let tag = text(&value["tag"]).to_owned();
    if action != Action::Run
        && !request.plan_hash.is_empty()
        && request.plan_hash != canonical::fingerprint(&value)
    {
        return Err(refused("supplied plan hash differs from the saved plan"));
    }
    let declared = value["settings"]["smoke_platforms"]
        .as_array()
        .is_some_and(|hosts| hosts.iter().any(|host| host == platform()));
    if !declared {
        return Err(refused(
            "resume host is not declared for the downloaded-application smoke",
        ));
    }
    let log = path.parent().unwrap_or(path).join("run.log");
    touch_private(&log)?;
    runner.set_log(Some(log));
    let settings = saved::from_plan(&value["settings"])?;
    let store = Publisher::new(repo, &settings.release)?;
    state["verification"] = "not-run".into();
    if let Value::Object(fields) = state {
        fields.shift_remove("process_cleanup");
    }
    let (pushed, existing) = runner.stage("preflight", || reconcile(runner, &store, state))?;
    save(path, state)?;
    if verify
        && !existing
            .as_ref()
            .is_some_and(|existing| pushed && !existing.draft)
    {
        return Err(refused(
            "verify requires an existing published release for the saved plan",
        ));
    }
    let mut workspace = Scratch::create(repo, "release-")?;
    let mut held = held;
    let outcome = (|| {
        let made = |path: &Path| {
            std::fs::create_dir(path)
                .map_err(|error| refused(format!("{}: {error}", path.display())))
        };
        let runtime = workspace.path().join("runtime");
        made(&runtime)?;
        workspace.remember(&runtime)?;
        let temporary = workspace.path().join("project-temp");
        made(&temporary)?;
        workspace.remember(&temporary)?;
        workspace.scratch(&temporary)?;
        // A checkout since moved took its scratch along: nothing is at the recorded path.
        if versions::same_root(&state["plan"]["root"], &repo.root)
            && let Some(old) = state
                .get("temporary")
                .and_then(Value::as_str)
                .map(str::to_owned)
        {
            let old_path = storage::inside(&repo.root, Path::new(&old)).map_err(Error::from)?;
            if old_path.exists() {
                if state.get("retained_temporaries").is_none() {
                    state["retained_temporaries"] = json!([]);
                }
                if let Some(kept) = state["retained_temporaries"].as_array_mut()
                    && !kept.contains(&json!(old))
                {
                    kept.push(json!(old));
                }
            }
        }
        state["temporary"] = workspace.path().to_string_lossy().into_owned().into();
        save(path, state)?;
        if !pushed && !verify {
            held = prepare(
                runner,
                &store,
                state,
                path,
                &mut workspace,
                request.no_download,
                request.prepare,
                held.as_deref(),
            )?;
        }
        if !verify {
            branch_checks::discard(runner, &settings.release, state, path)?;
        }
        let published = if saved::hosted(&value["settings"]) {
            let timeout = value["settings"]["timeout"].as_f64().unwrap_or_default();
            let deadline = Instant::now() + Duration::from_secs_f64(timeout.max(0.0));
            let directory = workspace.path().to_path_buf();
            let mut github = GitHub::new(repo, settings.release.repository.clone());
            github.poll_deadline = Some(deadline);
            let store = Publisher::GitHub(github.clone());
            runner.stage("ci", || {
                actions::wait(
                    runner, &store, &github, state, path, deadline, verify, &directory,
                )
            })?
        } else {
            runner.stage("publish", || {
                local::publish(runner, &store, state, path, &mut workspace, verify)
            })?
        };
        state["verifier_version"] = VERSION.into();
        verify_publication(
            runner,
            &store,
            state,
            path,
            &published,
            &mut workspace,
            held.as_deref(),
        )?;
        recorded.hold.close(false, false);
        if !matches!(text(&state["ci_verdict"]), "passed" | "not-required") {
            let problems: Vec<String> = state["ci_problems"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|problem| text(problem).to_owned())
                .collect();
            return Err(refused(format!(
                "artifacts verified; release acceptance incomplete: {}",
                problems.join("; ")
            )));
        }
        Ok(())
    })();
    if let Err(error) = outcome {
        recorded.workspace = Some(workspace);
        return Err(error);
    }
    let cleaned = runner.stage("cleanup", || workspace.cleanup(true))?;
    // The candidate workspace held for this run was closed after verification; what it
    // kept is this run's retained scratch too, and the receipt says so.
    let held_kept = recorded.hold.path.clone().filter(|kept| kept.exists());
    if let Some(kept) = &held_kept {
        let kept = json!(kept.to_string_lossy());
        if state.get("retained_temporaries").is_none() {
            state["retained_temporaries"] = json!([]);
        }
        if let Some(paths) = state["retained_temporaries"].as_array_mut()
            && !paths.contains(&kept)
        {
            paths.push(kept);
        }
    }
    state["cleanup"] = if cleaned && held_kept.is_none() {
        "passed"
    } else {
        "retained-unowned-or-changed-files"
    }
    .into();
    if let Value::Object(fields) = state {
        fields.shift_remove("error");
    }
    discard_prepared(runner, state, report);
    let changes = repo.git(&["status", "--porcelain=v1", "--untracked-files=all"])?;
    state["local_changes"] = (!changes.is_empty()).into();
    save(path, state)?;
    record_result(&repo.root, report, state, path);
    runner.say(&format!(
        "relkit release: published and verified {tag} @ {}; receipt: {}",
        text(&value["sha"]),
        path.display()
    ));
    runner.say(&format!("relkit release: {}", feedback::summary(state)));
    if !changes.is_empty() {
        runner.say(
            "relkit release: new local changes are separate from the published result; left \
             untouched",
        );
    }
    if !cleaned {
        runner.say(&format!(
            "relkit release: cleanup retained changed/unowned files: {}",
            text(&state["temporary"])
        ));
    }
    if let Some(kept) = held_kept {
        runner.say(&format!(
            "relkit release: cleanup retained changed/unowned files: {}",
            kept.display()
        ));
    }
    Ok(())
}

/// Remove the files the version of `state` was prepared with, now that the published ones
/// are verified, and say so. Files that stay are a warning: the release itself is done.
fn discard_prepared(runner: &Runner, state: &mut Value, report: &mut Report) {
    let discarded = local::discard(runner.repo, &state["plan"]);
    if discarded.attempts > 0 {
        let megabytes = discarded.bytes as f64 / 1e6;
        runner.say(&format!(
            "relkit release: removed the prepared files of {} ({} attempt(s), {megabytes:.1} \
             MB); receipts and logs stay",
            text(&state["plan"]["tag"]),
            discarded.attempts
        ));
    }
    if !discarded.kept.is_empty() {
        state["candidate_files"] = "retained".into();
    } else if discarded.attempts > 0 || !state["candidate_files"].is_null() {
        state["candidate_files"] = "removed".into();
    }
    for why in discarded.kept {
        let message = format!("prepared files stay in {why}");
        runner.say(&format!("relkit release: {message}"));
        report
            .warnings
            .push(json!({"code": "candidate_files_retained", "message": message}));
    }
}

/// Create `log` if it is missing, readable by its owner only.
pub(super) fn touch_private(log: &Path) -> Result<()> {
    let log = storage::checked(log).map_err(Error::from)?;
    if let Some(parent) = log.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| refused(format!("{}: {error}", parent.display())))?;
    }
    std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&log)
        .map_err(|error| refused(format!("{}: {error}", log.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o600))
            .map_err(|error| refused(format!("{}: {error}", log.display())))?;
    }
    Ok(())
}

/// Prepare the candidate inside the run that publishes it, from the plan the reviewer saw
/// before a candidate existed: the plan bound to that candidate, and for a CI candidate
/// the directory of its checked files, whose workspace `hold` keeps.
fn prepare_and_bind(
    runner: &Runner,
    request: &Request,
    report: &mut Report,
    run_log: &Path,
    hold: &mut Hold,
) -> Result<(Value, Option<PathBuf>)> {
    let base = plan(runner, request.version, false)?;
    let hosted = saved::hosted(&base["settings"]);
    if !hosted && request.ci_run != 0 {
        return Err(refused("local preparation needs no --ci-run"));
    }
    if hosted
        && base["settings"]["candidate_jobs"]
            .as_array()
            .is_none_or(Vec::is_empty)
    {
        return Err(refused(
            "--prepare runs the local gate once and publishes; the Actions adapter needs \
             release.candidate_jobs for that and prepares from a CI candidate, not from a \
             tag-first workflow",
        ));
    }
    if hosted && request.ci_run < 1 {
        return Err(refused(
            "the Actions adapter prepares from a CI candidate: pass --ci-run ID, the completed \
             tagless workflow run, together with --prepare",
        ));
    }
    if !request.plan_hash.is_empty() && canonical::fingerprint(&base) != request.plan_hash {
        return Err(refused(
            "reviewed plan is stale; plan again before publishing",
        ));
    }
    // Opened before the candidate is prepared, so its stage lines reach run.log too and
    // a preparation that fails still leaves them.
    touch_private(run_log)?;
    runner.set_run_log(Some(run_log.to_path_buf()));
    let mut held = None;
    if hosted {
        let github = GitHub::new(
            runner.repo,
            saved::from_plan(&base["settings"])?.release.repository,
        );
        held = actions::prepare(
            runner,
            &github,
            &base,
            request.ci_run,
            request.no_download,
            report,
            Some(hold),
        )?;
    } else {
        local::prepare(runner, &base, request.no_download, report)?;
    }
    let value = plan(runner, request.version, true)?;
    if local::base(&value) != base || !value.get("candidate").is_some_and(versions::truthy) {
        return Err(refused("release plan changed during preparation"));
    }
    Ok((value, held))
}

/// The stages of the run `state` records, without those its settings do not have.
fn stages_of(state: &Value) -> Vec<&'static str> {
    let settings = &state["plan"]["settings"];
    let hosted = saved::hosted(settings);
    let checked = !text(&settings["check_branch"]).is_empty();
    STAGE_ORDER
        .into_iter()
        .filter(|name| hosted || *name != "ci")
        .filter(|name| checked || *name != branch_checks::STAGE)
        .collect()
}

/// Record `name` as `status` in the receipt; a stage that starts is announced with its
/// position among the run's stages. `reused` is a stage that passed in an earlier
/// invocation and did not run.
pub(super) fn stage(
    runner: &Runner,
    path: &Path,
    state: &mut Value,
    name: &str,
    status: &str,
) -> Result<()> {
    if status == "running" {
        let order = stages_of(state);
        if let Some(index) = order.iter().position(|known| *known == name) {
            runner.say(&format!(
                "relkit release: [{}/{}] {name}",
                index + 1,
                order.len()
            ));
        }
    }
    state["stage"] = name.into();
    let fields = state
        .as_object_mut()
        .ok_or_else(|| refused("malformed saved release state"))?;
    let stages = fields
        .entry("stages")
        .or_insert_with(|| Value::Object(Map::new()));
    if !stages.is_object() {
        *stages = Value::Object(Map::new());
    }
    // A stage counted from an earlier invocation passed; which ones did is kept apart.
    let reused = status == "reused";
    stages[name] = if reused { "passed" } else { status }.into();
    let mut names: Vec<Value> = match fields.shift_remove("reused_stages") {
        Some(Value::Array(names)) => names,
        _ => Vec::new(),
    };
    names.retain(|known| known != name);
    if reused {
        names.push(name.into());
    }
    if !names.is_empty() {
        fields.insert("reused_stages".into(), names.into());
    }
    save(path, state)
}

/// Move an abandoned receipt's folder aside so the version can be attempted again;
/// `None` when the receipt there is not an abandoned one.
fn archive_abandoned(repo: &Repo, path: &Path, tag: &str) -> Result<Option<PathBuf>> {
    let Ok(saved) = state::read_state(repo, path, tag, false) else {
        return Ok(None);
    };
    if saved["outcome"]["status"] != "abandoned" {
        return Ok(None);
    }
    let directory = storage::checked(path.parent().unwrap_or(path)).map_err(Error::from)?;
    let stamp = jiff::Timestamp::now()
        .strftime("%Y%m%dT%H%M%SZ")
        .to_string();
    let parent = directory.parent().unwrap_or(&directory).to_path_buf();
    let target = std::iter::once(String::new())
        .chain((1..100).map(|number| format!("-{number}")))
        .map(|suffix| parent.join(format!("{tag}.abandoned-{stamp}{suffix}")))
        .find(|target| !target.exists())
        .ok_or_else(|| refused("too many archived attempts for one tag in one second"))?;
    let target = storage::checked(&target).map_err(Error::from)?;
    std::fs::rename(&directory, &target)
        .map_err(|error| refused(format!("{}: {error}", directory.display())))?;
    Ok(Some(target))
}

/// The tag message of `plan`, which binds the tag to the plan and its candidate.
pub fn tag_message(plan: &Value) -> String {
    let mut message = format!(
        "Release {}\n\nRelease plan SHA-256: {}",
        text(&plan["version"]),
        canonical::fingerprint(plan)
    );
    if let Some(proof) = plan
        .get("candidate")
        .filter(|proof| versions::truthy(proof))
    {
        if proof["kind"] == "local" {
            message.push_str(&format!(
                "\nRelease candidate: local/{} {}",
                text(&proof["attempt"]),
                text(&proof["sha256"])
            ));
        } else {
            message.push_str(&format!(
                "\nRelease candidate: {}/{} {}",
                shown(&proof["ci"]["id"]),
                shown(&proof["ci"]["attempt"]),
                text(&proof["sha256"])
            ));
        }
    }
    message
}

/// The object id of the annotated tag this run made, if it exists; refused when the
/// tag there is not exactly that one.
fn owned_tag(repo: &Repo, state: &Value) -> Result<Option<String>> {
    let plan = &state["plan"];
    let reference = format!("refs/tags/{}", text(&plan["tag"]));
    let recorded = state.get("tag_oid").filter(|oid| versions::truthy(oid));
    let Some(oid) = repo.local_tags()?.remove(&reference) else {
        if recorded.is_some() {
            return Err(refused(
                "owned local tag is missing; restore it explicitly from the verified remote",
            ));
        }
        return Ok(None);
    };
    if recorded.is_some_and(|recorded| recorded != oid.as_str()) {
        return Err(refused("owned local tag object changed"));
    }
    if repo.git(&["cat-file", "-t", &oid])? != "tag"
        || repo.git(&["rev-parse", &format!("{reference}^{{commit}}")])? != text(&plan["sha"])
    {
        return Err(refused("existing tag is not the planned annotated tag"));
    }
    let object = repo.git(&["cat-file", "tag", &oid])?;
    let message = object.split_once("\n\n").map_or("", |(_, message)| message);
    let unsigned = [
        "\n-----BEGIN PGP SIGNATURE-----",
        "\n-----BEGIN SSH SIGNATURE-----",
    ]
    .iter()
    .filter_map(|marker| message.find(marker))
    .min()
    .map_or(message, |at| &message[..at]);
    if !state.get("tag_intent").is_some_and(versions::truthy)
        || pystr::strip(unsigned) != tag_message(plan)
    {
        return Err(refused("existing tag is not owned by this release plan"));
    }
    Ok(Some(oid))
}

/// The refs a publisher's tags are read from: the checkout's own for a directory.
fn publication_refs(
    repo: &Repo,
    release: &crate::config::Release,
) -> Result<BTreeMap<String, String>> {
    if release.publisher == Kind::Directory {
        repo.local_tags()
    } else {
        repo.remote_refs(&release.remote)
    }
}

/// Read again what the run `state` records against the destination: its identity, the
/// previous publication, this run's tag and its release. Whether the tag is published,
/// and the release of it, if there is one.
pub fn reconcile(
    runner: &Runner,
    store: &Publisher,
    state: &mut Value,
) -> Result<(bool, Option<Published>)> {
    let repo = runner.repo;
    let plan = state["plan"].clone();
    let release = saved::from_plan(&plan["settings"])?.release;
    let directory = release.publisher == Kind::Directory;
    if !directory {
        repo.remote_identity(&release.remote, &release.repository)?;
    }
    let (identity, full_name) = store.described()?;
    if identity != plan["repository_id"] || casefold(&full_name) != casefold(&release.repository) {
        return Err(refused("repository identity changed since planning"));
    }
    let refs = publication_refs(repo, &release)?;
    if let Some(previous) = plan
        .get("previous")
        .filter(|previous| versions::truthy(previous))
    {
        let previous_tag = text(&previous["tag"]);
        if previous.get("release_id").is_some() {
            let observed = store.release(previous_tag)?;
            let prerelease = Version::parse(previous_tag.strip_prefix('v').unwrap_or(previous_tag))
                .map_err(refused)?
                .is_prerelease();
            let same = observed.is_some_and(|observed| {
                observed.id == previous["release_id"]
                    && !observed.draft
                    && observed.prerelease == prerelease
            });
            if !same {
                return Err(refused(
                    "previous published release disappeared or changed identity",
                ));
            }
        }
        let oid = text(&previous["oid"]);
        if refs
            .get(&format!("refs/tags/{previous_tag}"))
            .map(String::as_str)
            != Some(oid)
            || repo.git(&["rev-parse", &format!("{oid}^{{commit}}")])? != text(&previous["sha"])
        {
            return Err(refused(
                "previous release tag identity changed since planning",
            ));
        }
    }
    let tag = text(&plan["tag"]);
    if refs.contains_key(&format!("refs/heads/{tag}")) {
        return Err(refused("remote branch now collides with the release tag"));
    }
    let reference = format!("refs/tags/{tag}");
    let tag_oid = owned_tag(repo, state)?;
    let flag = |key: &str| state.get(key).is_some_and(versions::truthy);
    let pushed = if directory {
        flag("export_started")
    } else {
        refs.contains_key(&reference)
    };
    if pushed
        && (!flag("push_started")
            || refs.get(&reference) != tag_oid.as_ref()
            || (!directory
                && refs.get(&format!("{reference}^{{}}")).map(String::as_str)
                    != plan["sha"].as_str()))
    {
        return Err(refused(
            "remote tag differs from this run's annotated tag and commit",
        ));
    }
    if !pushed && flag("pushed") {
        return Err(refused(
            "previously pushed tag disappeared; no automatic recreation",
        ));
    }
    if pushed && !release.branch.is_empty() {
        let branch = refs.get(&format!("refs/heads/{}", release.branch));
        let sha = text(&plan["sha"]);
        let advanced = match branch {
            Some(branch) if branch == sha => true,
            Some(branch) => repo.ancestor(sha, branch)?,
            None => false,
        };
        if !advanced {
            return Err(refused(
                "planned publication branch is missing or its advancement cannot be proven",
            ));
        }
    }
    // Once this run knows the release it created, read that one rather than a list that
    // may not have caught up with the write.
    let identifier = state
        .get("release_id")
        .filter(|identifier| versions::truthy(identifier))
        .cloned();
    let published = match &identifier {
        Some(identifier) => store.release_by_id(identifier)?,
        None => store.release(tag)?,
    };
    match &published {
        Some(published) => {
            if !pushed || published.tag_name != tag {
                return Err(refused(
                    "release exists without this run's verified pushed tag",
                ));
            }
            if identifier
                .as_ref()
                .is_some_and(|identifier| *identifier != published.id)
            {
                return Err(refused("release identity changed since observation"));
            }
            state["release_id"] = published.id.clone();
            state["publication"] = if published.draft {
                "draft"
            } else {
                "published"
            }
            .into();
        }
        None if identifier.is_some() => {
            return Err(refused("previously observed release disappeared"));
        }
        None => {}
    }
    state["tag_oid"] = tag_oid.map_or(Value::Null, Value::from);
    state["pushed"] = pushed.into();
    Ok((pushed, published))
}

/// The gate, the candidate loaded again, the inputs read again and the annotated tag,
/// then, for a local publisher, the export recorded as started: what comes before a
/// publication. `checked` says the gate already ran in this invocation.
#[allow(clippy::too_many_arguments)]
fn prepare(
    runner: &Runner,
    store: &Publisher,
    state: &mut Value,
    path: &Path,
    workspace: &mut Scratch,
    no_download: bool,
    checked: bool,
    held: Option<&Path>,
) -> Result<Option<PathBuf>> {
    let repo = runner.repo;
    let plan = state["plan"].clone();
    let sha = plan["sha"].as_str();
    let release = saved::from_plan(&plan["settings"])?.release;
    let mut candidate_assets = None;
    if saved::hosted(&plan["settings"]) {
        let github = GitHub::new(repo, release.repository.clone());
        // Files this invocation's preparation checked are checked again from disk, after
        // only the drift checks the gate ends with; otherwise the gate runs and the
        // candidate is downloaded again.
        candidate_assets = Some(actions::revalidate(
            runner,
            &github,
            &plan,
            held,
            workspace,
            &mut |workspace: &mut Scratch| {
                if held.is_some() {
                    clean(repo, sha)?;
                    require_guard(repo, &release)?;
                    for name in GATE {
                        stage(runner, path, state, name, "passed")?;
                    }
                    Ok(())
                } else {
                    local_checks(
                        runner,
                        &plan,
                        workspace.path(),
                        no_download,
                        &mut |name, status| stage(runner, path, state, name, status),
                    )
                }
            },
        )?);
    } else {
        local::load(repo, &plan)?;
        if checked {
            // The gate ran in this same invocation, inside the preparation that produced
            // this candidate, and nothing else has run since: only the cheap drift checks
            // it ends with are repeated before the tag.
            clean(repo, sha)?;
            require_guard(repo, &release)?;
            for name in GATE {
                stage(runner, path, state, name, "passed")?;
            }
        } else {
            local_checks(
                runner,
                &plan,
                workspace.path(),
                no_download,
                &mut |name, status| stage(runner, path, state, name, status),
            )?;
        }
        store.preflight(repo)?;
    }
    if !checked && held.is_none() {
        // The plan names the files that were loaded or downloaded, by their digests.
        let directory = match &candidate_assets {
            Some(directory) => directory.clone(),
            None => local::load(repo, &plan)?,
        };
        let files = plan["candidate"]["files"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        files_audit::audit(
            runner,
            &plan,
            &directory,
            &files,
            no_download,
            &mut |name, status| stage(runner, path, state, name, status),
        )?;
        clean(repo, sha)?;
    }
    if !release.check_branch.is_empty() {
        // After the audits, since this push publishes the commit, and before the tag, so a
        // commit that fails leaves none.
        branch_checks::pass(runner, &release, state, path)?;
        clean(repo, sha)?;
    }
    runner.stage("preflight", || {
        let refs = publication_refs(repo, &release)?;
        if !release.check_branch.is_empty() {
            still_ahead(repo, &release, &refs, text(&plan["sha"]))?;
        }
        let policy = config::load(&repo.root)?;
        let unchanged = match &policy.release {
            Some(current) if saved_settings(current) == plan["settings"] => {
                plan["previous_source"] == "published-release"
                    && versions::predecessor(
                        repo,
                        store,
                        &refs,
                        text(&plan["version"]),
                        text(&plan["sha"]),
                        policy.changelog.first_version.as_deref(),
                    )?
                    .unwrap_or(Value::Null)
                        == plan["previous"]
            }
            _ => false,
        };
        if !unchanged {
            return Err(refused(
                "release inputs or previous tag changed since planning",
            ));
        }
        Ok(())
    })?;
    let tag_oid = owned_tag(repo, state)?;
    stage(runner, path, state, "annotated-tag", "running")?;
    runner.stage("annotated-tag", || {
        if tag_oid.is_some() {
            return Ok(());
        }
        state["tag_intent"] = true.into();
        save(path, state)?;
        repo.git(&[
            "tag",
            "--annotate",
            text(&plan["tag"]),
            text(&plan["sha"]),
            "--message",
            &tag_message(&plan),
        ])?;
        state["tag_oid"] = owned_tag(repo, state)?.map_or(Value::Null, Value::from);
        save(path, state)?;
        // The annotation is a publication input although the commit is unchanged; this
        // focused check of the tag's metadata stands in for both full scans again.
        let policy = crate::owner::load_policy(&repo.root, release.owner_audit)
            .map_err(|error| refused(error.to_string()))?;
        let problems = History::new(&policy).tag_metadata_failures(&repo.root, repo.cancel)?;
        if !problems.is_empty() {
            return Err(refused(format!(
                "new tag metadata fails publication policy: {}",
                problems.join("; ")
            )));
        }
        Ok(())
    })?;
    stage(runner, path, state, "annotated-tag", "passed")?;
    clean(repo, sha)?;
    // Refuse a release or tag made concurrently, before the authorized write.
    let (pushed, existing) = reconcile(runner, store, state)?;
    if pushed || existing.is_some() {
        return Err(refused(
            "remote release state changed during preparation; resume to reconcile",
        ));
    }
    state["push_started"] = utc_now().into();
    if release.publisher == Kind::Directory {
        state["export_started"] = true.into();
        state["pushed"] = true.into();
        save(path, state)?;
        return Ok(candidate_assets);
    }
    save(path, state)?;
    let push_timeout = Duration::from_secs(u64::from(release.timeout)).max(TIMEOUT);
    push(runner, store, state, path, &release.remote, push_timeout)?;
    Ok(candidate_assets)
}

/// Refuse when the publication branch in `refs` took a commit that `sha` does not follow:
/// minutes pass while the checks run, and the push would be rejected with the tag made.
fn still_ahead(
    repo: &Repo,
    release: &crate::config::Release,
    refs: &BTreeMap<String, String>,
    sha: &str,
) -> Result<()> {
    let Some(tip) = refs.get(&format!("refs/heads/{}", release.branch)) else {
        return Ok(());
    };
    match repo.ancestor(tip, sha) {
        Ok(true) => Ok(()),
        // Git does not know a commit that was never fetched, so that one is not behind.
        Ok(false) | Err(Error::Refused(_)) => Err(refused(format!(
            "{} moved to {tip} on {} while the release was prepared, and the release commit \
             does not follow it; no tag was made. Fetch it and prepare a new release commit",
            release.branch, release.remote
        ))),
        Err(error) => Err(error),
    }
}

/// Push the plan's refs to `remote` in one atomic push, and prove from the remote that
/// they arrived: a failed or lost answer is reconciled before it counts as a failure.
fn push(
    runner: &Runner,
    store: &Publisher,
    state: &mut Value,
    path: &Path,
    remote: &str,
    timeout: Duration,
) -> Result<()> {
    runner.say(&format!(
        "relkit release: push planned refs (timeout {}s)",
        timeout.as_secs()
    ));
    stage(runner, path, state, "push", "running")?;
    let pushes = state["plan"]["pushes"].clone();
    let branches: Vec<String> = pushes
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|refspec| text(refspec).split_once(":refs/heads/"))
        .map(|(_, branch)| branch.to_owned())
        .collect();
    // The guard says the same into the log of this push, which nobody reads when it passes.
    for line in super::ci_verdicts::unread(runner.repo, remote, &branches) {
        runner.say(&format!("relkit release: {line}"));
    }
    let mut arguments = vec!["push", "--atomic", remote];
    arguments.extend(pushes.as_array().into_iter().flatten().map(text));
    // The repository's pre-push hooks run inside this stage, so their time is its own.
    runner.stage("push", || {
        if let Err(error) = runner.repo.call_with_timeout("git", &arguments, timeout) {
            if !matches!(error, Error::Refused(_) | Error::Pending(_)) {
                return Err(error);
            }
            // A lost answer is no proof that the remote write failed.
            let (pushed, _) = reconcile(runner, store, state)?;
            save(path, state)?;
            if !pushed {
                return Err(error);
            }
        }
        let (pushed, _) = reconcile(runner, store, state)?;
        if !pushed {
            return Err(Error::Pending("push was not observed on the server".into()));
        }
        Ok(())
    })?;
    stage(runner, path, state, "push", "passed")
}

/// The sizes of the blobs of the tree at `sha`, by object id.
pub(super) fn blob_sizes(repo: &Repo, sha: &str) -> Result<BTreeMap<String, u64>> {
    let listed = repo.call(
        "git",
        &["ls-tree", "-r", "-z", "--long", "--full-tree", sha],
    )?;
    let mut sizes = BTreeMap::new();
    for record in listed.split('\0').filter(|record| !record.is_empty()) {
        let metadata = record
            .split_once('\t')
            .map_or(record, |(metadata, _)| metadata);
        let fields: Vec<&str> = metadata.split_whitespace().collect();
        if let [_, "blob", oid, size] = fields[..]
            && let Ok(size) = size.parse()
        {
            sizes.insert(oid.to_owned(), size);
        }
    }
    Ok(sizes)
}

/// The exact committed blobs of `plan`'s commit, written to `source/` in the workspace:
/// no archive attributes, no checkout filters. Each file is recorded once it is final.
pub fn snapshot(runner: &Runner, plan: &Value, workspace: &mut Scratch) -> Result<PathBuf> {
    let repo = runner.repo;
    let sha = text(&plan["sha"]);
    let snapshot = workspace.path().join("source");
    std::fs::create_dir(&snapshot)
        .map_err(|error| refused(format!("{}: {error}", snapshot.display())))?;
    // The project's commands work in this copy and leave their dependencies and build
    // output in it (`node_modules`, `target`), so like their temporary directory it is
    // declared before they run and goes whole with a run that succeeds.
    workspace.scratch(&snapshot)?;
    let mut targets: BTreeMap<String, Vec<(PathBuf, String)>> = BTreeMap::new();
    let mut order = Vec::new();
    for (mode, oid, name) in source_tree(repo, sha)? {
        let target = storage::inside(&snapshot, &snapshot.join(&name)).map_err(Error::from)?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| refused(format!("{}: {error}", parent.display())))?;
        }
        if !targets.contains_key(&oid) {
            order.push(oid.clone());
        }
        targets.entry(oid).or_default().push((target, mode));
    }
    let sizes = blob_sizes(repo, sha)?;
    runner.stage("source-snapshot", || {
        let sized: Vec<(String, u64)> = order
            .iter()
            .map(|oid| (oid.clone(), sizes.get(oid).copied().unwrap_or(0)))
            .collect();
        for batch in crate::git::batches(&sized) {
            for (oid, payload) in
                crate::git::batch_objects(&repo.root, &batch, "blob", repo.cancel)?
            {
                for (target, mode) in targets.get(&oid).into_iter().flatten() {
                    std::fs::write(target, &payload)
                        .map_err(|error| refused(format!("{}: {error}", target.display())))?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let bits = if mode == "100755" { 0o755 } else { 0o644 };
                        std::fs::set_permissions(target, std::fs::Permissions::from_mode(bits))
                            .map_err(|error| refused(format!("{}: {error}", target.display())))?;
                    }
                    #[cfg(not(unix))]
                    let _ = mode;
                    workspace.remember(target)?;
                }
            }
        }
        Ok(())
    })?;
    Ok(snapshot)
}

/// An asset as a publisher lists it, reduced to its identity: refused unless it is an
/// uploaded file with a size and a SHA-256 digest.
fn asset_identity(asset: &Value) -> Result<Value> {
    let integer = |key: &str| {
        asset
            .get(key)
            .is_some_and(|value| value.is_u64() || value.is_i64())
    };
    let digest = text(&asset["digest"]);
    let digest_ok = digest.len() == 71
        && digest.starts_with("sha256:")
        && digest[7..]
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    if !integer("id")
        || !integer("size")
        || asset["size"].as_i64().is_some_and(|size| size < 0)
        || asset["state"] != "uploaded"
        || !digest_ok
    {
        return Err(refused(
            "release asset lacks uploaded identity, size or SHA-256 digest",
        ));
    }
    filename(text(&asset["name"]))?;
    Ok(json!({
        "id": asset["id"],
        "name": asset["name"],
        "size": asset["size"],
        "digest": asset["digest"],
    }))
}

/// The identities of `assets`, in name order, refused unless they are exactly `names`.
pub(super) fn asset_set(assets: &[Value], names: &Value) -> Result<Vec<Value>> {
    let mut identities = assets
        .iter()
        .map(asset_identity)
        .collect::<Result<Vec<Value>>>()?;
    identities.sort_by(|first, second| text(&first["name"]).cmp(text(&second["name"])));
    let mut planned: Vec<&str> = names.as_array().into_iter().flatten().map(text).collect();
    planned.sort_unstable();
    let found: Vec<&str> = identities
        .iter()
        .map(|asset| text(&asset["name"]))
        .collect();
    if found != planned {
        return Err(refused(
            "release assets differ from the planned exact file set",
        ));
    }
    Ok(identities)
}

/// The body of `release` as the notes comparison reads it: line ends as LF, without the
/// newlines it ends on. A directory's manifest records it as its notes.
pub(super) fn body_text(store: &Publisher, release: &Published) -> String {
    let key = match store {
        Publisher::Directory(_) => "notes",
        Publisher::GitHub(_) => "body",
    };
    let body = text(&release.record[key]).replace("\r\n", "\n");
    pystr::rstrip_chars(&body, "\n").to_owned()
}

/// The predicate type of the statement GitHub signs about a release.
const RELEASE_ATTESTATION_PREDICATE: &str = "https://in-toto.io/attestation/release/v0.2";

/// The SHA-256 of each asset by name, read only from a statement that names exactly
/// this repository, release and tag. The subject without a name is the release itself:
/// its SHA-1 is the tag as GitHub resolved it, the tag object of an annotated tag.
fn attested_assets(
    statement: &Value,
    plan: &Value,
    release: &Published,
    tag_oid: &str,
) -> Result<BTreeMap<String, String>> {
    let predicate = &statement["predicate"];
    if statement["predicateType"] != RELEASE_ATTESTATION_PREDICATE || !predicate.is_object() {
        return Err(refused(
            "release attestation is not a GitHub release statement",
        ));
    }
    let field = |key: &str| shown(predicate.get(key).unwrap_or(&Value::Null));
    let repository = predicate.get("repository").map_or_else(String::new, shown);
    if casefold(&repository) != casefold(text(&plan["settings"]["repository"]))
        || field("repositoryId") != shown(&plan["repository_id"])
        || field("databaseId") != shown(&release.id)
        || predicate.get("tag") != Some(&plan["tag"])
    {
        return Err(refused(
            "release attestation names another repository, release or tag",
        ));
    }
    let subjects = match &statement["subject"] {
        Value::Array(subjects) => subjects.as_slice(),
        empty if !versions::truthy(empty) => &[],
        _ => return Err(refused("release attestation carries a malformed subject")),
    };
    let mut assets = BTreeMap::new();
    let mut tagged = 0;
    for subject in subjects {
        let digest = &subject["digest"];
        if !subject.is_object() || !digest.is_object() {
            return Err(refused("release attestation carries a malformed subject"));
        }
        let name = subject.get("name").unwrap_or(&Value::Null);
        if name.is_null() {
            if digest.get("sha1").and_then(Value::as_str) != Some(tag_oid) {
                return Err(refused("release attestation binds a different tag object"));
            }
            tagged += 1;
            continue;
        }
        let name = shown(name);
        filename(&name)?;
        if assets.contains_key(&name) {
            return Err(refused("release attestation lists an asset twice"));
        }
        let sha256 = shown(digest.get("sha256").unwrap_or(&Value::Null));
        let hexadecimal = sha256.len() == 64
            && sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if !hexadecimal {
            return Err(refused(format!(
                "release attestation asset lacks a SHA-256 digest: {name}"
            )));
        }
        assets.insert(name, sha256);
    }
    if tagged != 1 {
        return Err(refused(
            "release attestation does not bind exactly one tag object",
        ));
    }
    Ok(assets)
}

/// Refuse reported `assets` that are not exactly the files and SHA-256 digests the signed
/// release statement names as `attested`.
fn require_attested(attested: &BTreeMap<String, String>, assets: &[Value]) -> Result<()> {
    let reported: BTreeMap<String, String> = assets
        .iter()
        .map(|asset| {
            let digest = text(&asset["digest"]);
            let digest = digest.strip_prefix("sha256:").unwrap_or(digest);
            (text(&asset["name"]).to_owned(), digest.to_owned())
        })
        .collect();
    if *attested != reported {
        return Err(refused(
            "GitHub's signed release attestation does not match the reported assets or digests",
        ));
    }
    Ok(())
}

/// Whether `plan` verifies build provenance; a receipt older than the setting was made
/// when provenance was unconditional, so a missing key reads as required.
fn required_provenance(plan: &Value) -> bool {
    plan["settings"]
        .get("require_provenance")
        .is_none_or(versions::truthy)
}

/// The identity of a publication of `plan` whose body must be `notes`.
fn published_identity(
    store: &Publisher,
    plan: &Value,
    release: &Published,
    tag_oid: &str,
    notes: &str,
) -> Result<Value> {
    let prerelease = Version::parse(text(&plan["version"]))
        .map_err(refused)?
        .is_prerelease();
    let directory = matches!(store, Publisher::Directory(_));
    let immutable = release.record.get("immutable") == Some(&Value::Bool(true));
    if release.draft || release.prerelease != prerelease || (!directory && !immutable) {
        return Err(refused(
            "release must be published and immutable with the planned prerelease status",
        ));
    }
    if release.tag_name != text(&plan["tag"]) {
        return Err(refused("published release names another tag"));
    }
    if body_text(store, release) != notes {
        return Err(refused(
            "published notes differ from the committed changelog entry",
        ));
    }
    let assets = asset_set(&store.assets(&release.id)?, &plan["assets"])?;
    match store {
        Publisher::Directory(directory) => directory.verify(plan, release, tag_oid)?,
        Publisher::GitHub(github) => {
            // Everything above came from unsigned answers. GitHub also signs a statement
            // about an immutable release and its exact files; the two must agree, so a
            // rewritten answer cannot decide what was published.
            let statement = github.release_attestation(text(&plan["tag"]))?;
            let attested = attested_assets(&statement, plan, release, tag_oid)?;
            require_attested(&attested, &assets)?;
        }
    }
    Ok(json!({
        "release_id": release.id,
        "assets": assets,
        "notes_sha256": canonical::fingerprint(&Value::from(notes)),
    }))
}

/// Whether the observed identity is the recorded one, up to recorded notes revisions.
fn same_artifacts(state: &Value, recorded: &Value, observed: &Value) -> bool {
    if recorded == observed {
        return true;
    }
    let mut explained = vec![Value::from(canonical::fingerprint(&state["plan"]["notes"]))];
    for revision in state["notes_revisions"].as_array().into_iter().flatten() {
        explained.push(revision["notes_sha256"].clone());
    }
    let without = |identity: &Value| {
        let mut identity = identity.clone();
        identity["notes_sha256"] = Value::Null;
        identity
    };
    without(recorded) == without(observed)
        && explained.contains(&recorded["notes_sha256"])
        && explained.contains(&observed["notes_sha256"])
}

/// Refuse the downloaded file `destination` unless it has the size and SHA-256 the
/// published `asset` reports.
fn check_download(destination: &Path, asset: &Value) -> Result<()> {
    let size = std::fs::metadata(destination)
        .map(|metadata| metadata.len())
        .ok();
    let expected = text(&asset["digest"]).get(7..).unwrap_or_default();
    if size != asset["size"].as_u64() || digest(destination)? != expected {
        return Err(refused(format!(
            "downloaded checksum/size mismatch: {}",
            text(&asset["name"])
        )));
    }
    Ok(())
}

/// Copy the published file `asset` to `destination` from the candidate this invocation
/// checked in `candidate_assets`, when that file is exactly the published one by size and
/// a fresh digest. Whatever is missing, changed or unreadable there is downloaded as
/// always, and the copy is checked again like a download.
fn from_candidate(candidate_assets: Option<&Path>, destination: &Path, asset: &Value) -> bool {
    let Some(base) = candidate_assets else {
        return false;
    };
    let copied = (|| -> Result<bool> {
        let source =
            storage::inside(base, &base.join(text(&asset["name"]))).map_err(Error::from)?;
        let Ok(metadata) = std::fs::metadata(&source) else {
            return Ok(false);
        };
        let expected = text(&asset["digest"]).get(7..).unwrap_or_default();
        if !metadata.is_file()
            || Some(metadata.len()) != asset["size"].as_u64()
            || digest(&source)? != expected
        {
            return Ok(false);
        }
        std::fs::copy(&source, destination)
            .map_err(|error| refused(format!("{}: {error}", destination.display())))?;
        Ok(true)
    })();
    copied.unwrap_or_else(|_| {
        // `gh` creates its output exclusively; a half-written copy would block the download.
        let _ = std::fs::remove_file(destination);
        false
    })
}

/// A publication compared with the candidate of its plan.
pub(super) struct Compared {
    identity: Value,
    /// Its files, downloaded again into the workspace.
    directory: PathBuf,
    notes: String,
}

/// Compare the publication `release` of the run `state` records with its plan: its
/// identity, which `identified` hears before anything is downloaded, its files,
/// downloaded into `workspace` and checked against the candidate, and its signatures.
pub(super) fn published_files(
    runner: &Runner,
    store: &Publisher,
    state: &Value,
    release: &Published,
    workspace: &mut Scratch,
    candidate_assets: Option<&Path>,
    identified: &mut dyn FnMut(&Value) -> Result<()>,
) -> Result<Compared> {
    let plan = &state["plan"];
    let notes = republish::expected_notes(runner.repo, state)?;
    let identity = published_identity(store, plan, release, text(&state["tag_oid"]), &notes)?;
    if let Some(recorded) = state
        .get("artifacts")
        .filter(|recorded| versions::truthy(recorded))
        && !same_artifacts(state, recorded, &identity)
    {
        return Err(refused("published artifact identity changed across resume"));
    }
    identified(&identity)?;
    let directory = workspace.path().join("assets");
    std::fs::create_dir(&directory)
        .map_err(|error| refused(format!("{}: {error}", directory.display())))?;
    // Recorded now: with no files to download nothing below would record it.
    workspace.remember(&directory)?;
    let assets = identity["assets"].as_array().cloned().unwrap_or_default();
    runner.stage("asset-download", || {
        for asset in &assets {
            let name = text(&asset["name"]);
            let destination = directory.join(name);
            if !from_candidate(candidate_assets, &destination, asset) {
                store.download(text(&plan["tag"]), asset, &destination)?;
            }
            workspace.remember(&destination)?;
            check_download(&destination, asset)?;
        }
        Ok(())
    })?;
    checksums(plan, &directory, &assets)?;
    if let Some(proof) = plan
        .get("candidate")
        .filter(|proof| versions::truthy(proof))
    {
        let mut files: Vec<Value> = assets
            .iter()
            .map(|asset| {
                json!({"name": asset["name"], "size": asset["size"], "digest": asset["digest"]})
            })
            .collect();
        files.sort_by(|first, second| text(&first["name"]).cmp(text(&second["name"])));
        if Some(&Value::from(files)) != proof.get("files") {
            return Err(refused(
                "published files differ from the prepared candidate",
            ));
        }
    }
    if let Publisher::GitHub(github) = store {
        let paths: Vec<PathBuf> = assets
            .iter()
            .map(|asset| directory.join(text(&asset["name"])))
            .collect();
        let ci = state.get("ci").cloned().unwrap_or_else(|| json!({}));
        let provenance = Provenance {
            sha: text(&plan["sha"]),
            workflow: text(&plan["settings"]["workflow"]),
            ci: &ci,
            repository_id: &plan["repository_id"],
        };
        runner.stage("signatures", || {
            github.signatures(
                text(&plan["tag"]),
                &paths,
                required_provenance(plan).then_some(&provenance),
            )
        })?;
    }
    Ok(Compared {
        identity,
        directory,
        notes,
    })
}

/// Verify the publication `release` of the run `state` records: its identity, its
/// files downloaded and checked against the candidate, the smoke from the pinned source,
/// and the publication read again afterwards.
fn verify_publication(
    runner: &Runner,
    store: &Publisher,
    state: &mut Value,
    path: &Path,
    release: &Published,
    workspace: &mut Scratch,
    candidate_assets: Option<&Path>,
) -> Result<()> {
    let plan = state["plan"].clone();
    runner.say(match store {
        Publisher::Directory(_) => "relkit release: verifying exported files",
        Publisher::GitHub(_) => "relkit release: verifying publication and signatures",
    });
    state["verification"] = "running".into();
    stage(runner, path, state, "publication-verification", "running")?;
    let tag_oid = text(&state["tag_oid"]).to_owned();
    let Compared {
        identity,
        directory,
        notes,
    } = runner.stage("publication-verification", || {
        published_files(
            runner,
            store,
            &state.clone(),
            release,
            workspace,
            candidate_assets,
            &mut |identity| {
                state["artifacts"] = identity.clone();
                save(path, state)
            },
        )
    })?;
    stage(runner, path, state, "publication-verification", "passed")?;
    let snapshot = snapshot(runner, &plan, workspace)?;
    let assets = identity["assets"].as_array().cloned().unwrap_or_default();
    runner.say(if assets.is_empty() {
        "relkit release: smoke from pinned source"
    } else {
        "relkit release: downloaded-application smoke from pinned source"
    });
    stage(runner, path, state, "application-smoke", "running")?;
    let smoke: Vec<Vec<String>> =
        serde_json::from_value(plan["settings"]["smoke"].clone()).unwrap_or_default();
    commands(
        runner,
        &plan,
        &Phase {
            commands: &smoke,
            source: &snapshot,
            assets: &directory,
            temporary: &workspace.path().join("project-temp"),
            stage: "application-smoke",
        },
    )?;
    // The smoke must not have replaced the bytes just verified.
    for asset in &assets {
        let expected = text(&asset["digest"]).get(7..).unwrap_or_default();
        if digest(&directory.join(text(&asset["name"])))? != expected {
            return Err(refused("downloaded artifact changed during smoke"));
        }
    }
    let (_, latest) = reconcile(runner, store, state)?;
    let unchanged = match &latest {
        Some(latest) => published_identity(store, &plan, latest, &tag_oid, &notes)? == identity,
        None => false,
    };
    if !unchanged {
        return Err(refused(
            "publication changed during verification (notes remain editable even on immutable \
             releases)",
        ));
    }
    workspace.remember(&workspace.path().join("runtime"))?;
    state["verification"] = "passed".into();
    state["verified_at"] = utc_now().into();
    state["smoke_platform"] = platform().into();
    stage(runner, path, state, "application-smoke", "passed")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(name: &str) -> Value {
        json!({"id": 1, "name": name, "size": 3, "state": "uploaded",
               "digest": format!("sha256:{}", "a".repeat(64))})
    }

    #[test]
    fn an_asset_set_is_the_planned_names_in_name_order() {
        let set = asset_set(
            &[asset("b.bin"), asset("a.bin")],
            &json!(["b.bin", "a.bin"]),
        )
        .expect("the planned set");
        let names: Vec<&str> = set.iter().map(|asset| text(&asset["name"])).collect();
        assert_eq!(names, ["a.bin", "b.bin"]);
        assert!(set[0].get("state").is_none(), "only the identity is kept");
        assert!(asset_set(&[asset("a.bin")], &json!(["a.bin", "b.bin"])).is_err());
        let mut partial = asset("a.bin");
        partial["state"] = "starter".into();
        assert!(asset_set(&[partial], &json!(["a.bin"])).is_err());
    }

    #[test]
    fn a_tag_message_binds_the_plan_and_a_local_candidate() {
        let plan = json!({"version": "1.0.0"});
        let fingerprint = canonical::fingerprint(&plan);
        assert_eq!(
            tag_message(&plan),
            format!("Release 1.0.0\n\nRelease plan SHA-256: {fingerprint}")
        );
        let bound = json!({"version": "1.0.0",
                           "candidate": {"kind": "local", "attempt": "ab", "sha256": "cd"}});
        assert!(tag_message(&bound).ends_with("\nRelease candidate: local/ab cd"));
    }

    #[test]
    fn a_github_run_pushes_after_the_tag_and_verifies_after_the_push() {
        let github = json!({"plan": {"settings": {"publisher": "github"}}});
        assert_eq!(
            stages_of(&github),
            [
                "local-checks",
                "worktree-audit",
                "history-audit",
                "candidate-audit",
                "annotated-tag",
                "push",
                "publication-verification",
                "application-smoke",
            ]
        );
    }

    /// GitHub's statement about release 7 of `example/project`, tag object `tag`, with
    /// the subjects `assets` beside the release itself.
    fn statement(tag: &str, assets: Value) -> Value {
        let mut subject = vec![json!({"uri": "pkg:github/example/project@v1.0.0",
                                      "digest": {"sha1": tag}})];
        subject.extend(assets.as_array().cloned().unwrap_or_default());
        json!({
            "predicateType": RELEASE_ATTESTATION_PREDICATE,
            "subject": subject,
            "predicate": {"repository": "Example/Project", "repositoryId": "4242",
                          "databaseId": "7", "tag": "v1.0.0"},
        })
    }

    #[test]
    fn a_release_statement_is_read_only_for_this_release_and_tag_object() {
        let plan = json!({"tag": "v1.0.0", "repository_id": 4242,
                          "settings": {"repository": "example/project"}});
        let release = Published {
            id: 7.into(),
            tag_name: "v1.0.0".into(),
            draft: false,
            prerelease: false,
            record: json!({}),
        };
        let tag = "1".repeat(40);
        let sha = "b".repeat(64);
        let asset = json!([{"name": "app.bin", "digest": {"sha256": sha}}]);
        let attested =
            attested_assets(&statement(&tag, asset.clone()), &plan, &release, &tag).expect("read");
        assert_eq!(
            attested,
            BTreeMap::from([("app.bin".to_owned(), sha.clone())])
        );
        let refused_with = |statement: Value, expected: &str| {
            let refusal = attested_assets(&statement, &plan, &release, &tag).expect_err(expected);
            assert!(refusal.to_string().contains(expected), "{refusal}");
        };
        // Another release, another repository or another tag.
        for (key, value) in [
            ("databaseId", "8"),
            ("repository", "example/other"),
            ("tag", "v1.0.1"),
        ] {
            let mut other = statement(&tag, asset.clone());
            other["predicate"][key] = value.into();
            refused_with(other, "names another repository, release or tag");
        }
        refused_with(
            statement(&"2".repeat(40), asset.clone()),
            "binds a different tag object",
        );
        let twice = json!([{"name": "app.bin", "digest": {"sha256": sha}},
                           {"name": "app.bin", "digest": {"sha256": sha}}]);
        refused_with(statement(&tag, twice), "lists an asset twice");
        let short = json!([{"name": "app.bin", "digest": {"sha256": "abc"}}]);
        refused_with(statement(&tag, short), "lacks a SHA-256 digest: app.bin");
        let mut untagged = statement(&tag, asset.clone());
        untagged["subject"] = asset;
        refused_with(untagged, "does not bind exactly one tag object");
        let mut unsigned = statement(&tag, json!([]));
        unsigned["predicateType"] = "https://example.invalid/other".into();
        refused_with(unsigned, "is not a GitHub release statement");
    }

    #[test]
    fn provenance_is_required_unless_the_plan_waives_it() {
        assert!(required_provenance(&json!({"settings": {}})));
        assert!(required_provenance(
            &json!({"settings": {"require_provenance": true}})
        ));
        assert!(!required_provenance(
            &json!({"settings": {"require_provenance": false}})
        ));
    }

    #[test]
    fn a_local_run_counts_eight_stages_and_a_hosted_one_nine() {
        let local = json!({"plan": {"settings": {"publisher": "directory"}}});
        assert_eq!(stages_of(&local).len(), 8);
        assert!(!stages_of(&local).contains(&"ci"));
        let hosted = json!({"plan": {"settings": {"publisher": "github-actions"}}});
        assert_eq!(stages_of(&hosted).len(), 9);
    }

    #[test]
    fn artifacts_differ_only_by_a_recorded_notes_revision() {
        let state = json!({"plan": {"notes": "one"},
                           "notes_revisions": [{"notes_sha256": "later"}]});
        let recorded = json!({"release_id": 1, "assets": [],
                              "notes_sha256": canonical::fingerprint(&json!("one"))});
        let mut observed = recorded.clone();
        observed["notes_sha256"] = "later".into();
        assert!(same_artifacts(&state, &recorded, &observed));
        observed["notes_sha256"] = "unexplained".into();
        assert!(!same_artifacts(&state, &recorded, &observed));
        observed = recorded.clone();
        observed["release_id"] = 2.into();
        assert!(!same_artifacts(&state, &recorded, &observed));
    }

    fn release(body: &str) -> Published {
        Published {
            id: 7.into(),
            tag_name: "v1.0.0".into(),
            draft: false,
            prerelease: false,
            record: json!({"id": 7, "tag_name": "v1.0.0", "draft": false, "prerelease": false,
                           "immutable": true, "body": body}),
        }
    }

    #[test]
    fn verify_refuses_a_hosted_body_that_is_not_the_expected_notes() {
        let cancel = crate::process::Cancel::new();
        let repo = Repo::new(PathBuf::from("/nonexistent"), &cancel);
        let store = Publisher::GitHub(super::super::github::GitHub::new(
            &repo,
            "example/project".into(),
        ));
        let plan = json!({"version": "1.0.0", "tag": "v1.0.0", "assets": []});
        // The body is decided before anything is asked of GitHub.
        let refusal = published_identity(
            &store,
            &plan,
            &release("## 1.0.0\n\n- Edited."),
            "",
            "## 1.0.0\n\n- First.",
        )
        .expect_err("a changed body");
        assert_eq!(
            refusal.to_string(),
            "published notes differ from the committed changelog entry"
        );
        // Line ends and the newlines a body ends on are not a change.
        assert_eq!(
            body_text(&store, &release("## 1.0.0\r\n\r\n- First.\r\n\n")),
            "## 1.0.0\n\n- First."
        );
    }

    #[test]
    fn verify_refuses_reported_files_the_signed_statement_does_not_name() {
        let digest = "a".repeat(64);
        let assets = [asset("app.txt")];
        let attested = BTreeMap::from([("app.txt".to_owned(), digest.clone())]);
        require_attested(&attested, &assets).expect("the statement names them");
        let refusals = [
            BTreeMap::from([("app.txt".to_owned(), "b".repeat(64))]),
            BTreeMap::from([("other.txt".to_owned(), digest.clone())]),
            BTreeMap::new(),
            BTreeMap::from([
                ("app.txt".to_owned(), digest.clone()),
                ("extra.txt".to_owned(), digest),
            ]),
        ];
        for attested in refusals {
            let refusal = require_attested(&attested, &assets).expect_err("disagrees");
            assert_eq!(
                refusal.to_string(),
                "GitHub's signed release attestation does not match the reported assets or digests",
                "{attested:?}"
            );
        }
    }

    #[test]
    fn verify_refuses_a_download_whose_bytes_are_not_the_published_ones() {
        let directory = tempfile::tempdir().expect("scratch");
        let file = directory.path().join("app.txt");
        std::fs::write(&file, b"app").expect("file");
        let sha256 = digest(&file).expect("digest");
        let asset = json!({"name": "app.txt", "size": 3, "digest": format!("sha256:{sha256}")});
        check_download(&file, &asset).expect("the published bytes");
        std::fs::write(&file, b"apP").expect("same size, other bytes");
        let refusal = check_download(&file, &asset).expect_err("corrupt");
        assert_eq!(
            refusal.to_string(),
            "downloaded checksum/size mismatch: app.txt"
        );
        std::fs::write(&file, b"app corrupt").expect("longer");
        assert!(check_download(&file, &asset).is_err());
    }

    fn git(root: &Path, words: &[&str]) -> String {
        let mut command = std::process::Command::new("git");
        command
            .args(words)
            .current_dir(root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Example Maintainer")
            .env("GIT_AUTHOR_EMAIL", "maintainer@example.invalid")
            .env("GIT_COMMITTER_NAME", "Example Maintainer")
            .env("GIT_COMMITTER_EMAIL", "maintainer@example.invalid");
        crate::git::apart_from_the_machine(&mut command);
        let output = command.output().expect("git");
        assert!(output.status.success(), "git {words:?}");
        String::from_utf8(output.stdout)
            .expect("UTF-8")
            .trim()
            .to_owned()
    }

    #[test]
    fn verify_refuses_a_local_tag_that_is_no_longer_the_one_the_run_made() {
        let directory = tempfile::tempdir().expect("scratch");
        let root = dunce::canonicalize(directory.path()).expect("root");
        git(&root, &["init", "--quiet"]);
        git(
            &root,
            &["commit", "--quiet", "--allow-empty", "-m", "feat: start"],
        );
        let sha = git(&root, &["rev-parse", "HEAD"]);
        let plan = json!({"version": "1.0.0", "tag": "v1.0.0", "sha": sha});
        git(&root, &["tag", "-a", "v1.0.0", "-m", &tag_message(&plan)]);
        let tag_oid = git(&root, &["rev-parse", "refs/tags/v1.0.0"]);
        let state = json!({"plan": plan, "tag_oid": tag_oid, "tag_intent": {"sha": sha}});
        let cancel = crate::process::Cancel::new();
        let repo = Repo::new(root.clone(), &cancel);
        assert_eq!(owned_tag(&repo, &state).expect("owned"), Some(tag_oid));
        git(&root, &["tag", "-f", "v1.0.0"]);
        let refusal = owned_tag(&repo, &state).expect_err("moved");
        assert_eq!(refusal.to_string(), "owned local tag object changed");
    }
}
