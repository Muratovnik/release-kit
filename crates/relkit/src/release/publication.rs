//! `release run`, `resume` and `verify` (`coordinator.run` and the steps it calls):
//! the gate, the annotated tag, the publication and the verification of what was
//! published, recorded step by step in the receipt `.git/relkit/releases/<tag>/state.json`
//! so an interrupted run resumes from what it proved rather than from what it hoped.
//!
//! The publishers this implementation carries here are the local ones: `directory`
//! publishes and verifies; a hosted run is refused before it writes anything.
//!
//! Every step reconciles first: the tag this run owns, the destination's release and the
//! previous publication are read again before a write, and a write is recorded as
//! intended before it is made, so a lost answer never becomes a second write.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::candidate::{checksums, digest};
use super::checks::{Phase, Runner, clean, commands, list2cmdline, local_checks, require_guard};
use super::lock::{self, Lock};
use super::plan::{plan, platform, source_tree};
use super::repo::Repo;
use super::saved::{self, saved_settings};
use super::scratch::Scratch;
use super::semver::Version;
use super::state::{self, release_view, save, validate_saved_plan};
use super::{
    Action, Error, Published, Publisher, Request, Result, feedback, local, refused, shown, utc_now,
    versions,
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
/// hosted publisher.
const STAGE_ORDER: [&str; 8] = [
    "local-checks",
    "worktree-audit",
    "history-audit",
    "annotated-tag",
    "push",
    "ci",
    "publication-verification",
    "application-smoke",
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
    if let Err(error) = &outcome
        && let (Some(mut state), Some(path)) = (recorded.state.take(), recorded.path.take())
    {
        *written = true;
        record_failure(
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
    record_result(report, state, path);
    if let Some(next) = &report.next_action {
        eprintln!("relkit release: next: {}", list2cmdline(next));
    }
    if state.get("ci_problems").is_some_and(versions::truthy) {
        eprintln!(
            "relkit release: review the failed CI run before resuming; a newer attempt requires \
             --accept-ci-attempt N"
        );
    }
}

/// `data.release` and the next action for the run that wrote `state`.
fn record_result(report: &mut Report, state: &Value, path: &Path) {
    report
        .data
        .insert("release".into(), release_view(state, path, false));
    report.next_action = feedback::next_action(state);
}

/// Refuse a hosted publisher's run: this implementation carries local publication.
fn require_carried(action: Action, settings: &Value) -> Result<()> {
    let publisher = settings
        .get("publisher")
        .and_then(Value::as_str)
        .unwrap_or("github-actions");
    if publisher != "directory" {
        return Err(Error::NotCarried(format!(
            "release {} with the {publisher} publisher is not carried by this relkit yet; the \
             directory publisher is",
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
    if action == Action::Run
        && let Some(release) = &config::load(&repo.root)?.release
    {
        require_carried(action, &saved_settings(release))?;
    }
    *held = Some(lock::acquire(repo, &tag)?);
    let path = storage::checked(&state::receipt_path(repo, &tag)?)?;
    let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut state;
    if action == Action::Run {
        if path.exists() {
            let Some(archived) = archive_abandoned(repo, &path, &tag)? else {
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
            prepare_and_bind(runner, request, report, &folder.join("run.log"))?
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
            fields.insert(
                "preparation".into(),
                json!({"invocation": "same", "attempt": value["candidate"]["attempt"]}),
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
        state = saved;
        recorded.path = Some(path.clone());
        recorded.state = Some(state.clone());
        validate_saved_plan(repo, &state["plan"])?;
    }
    recorded.path = Some(path.clone());
    recorded.state = Some(state.clone());
    let result = publish_and_verify(runner, request, report, &mut state, &path, recorded);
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
        if let Some(old) = state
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
            prepare(
                runner,
                &store,
                state,
                path,
                &workspace,
                request.no_download,
                request.prepare,
            )?;
        }
        let published = runner.stage("publish", || {
            local::publish(runner, &store, state, path, &mut workspace, verify)
        })?;
        state["verifier_version"] = VERSION.into();
        verify_publication(runner, &store, state, path, &published, &mut workspace)?;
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
    state["cleanup"] = if cleaned {
        "passed"
    } else {
        "retained-unowned-or-changed-files"
    }
    .into();
    if let Value::Object(fields) = state {
        fields.shift_remove("error");
    }
    let changes = repo.git(&["status", "--porcelain=v1", "--untracked-files=all"])?;
    state["local_changes"] = (!changes.is_empty()).into();
    save(path, state)?;
    record_result(report, state, path);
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
    Ok(())
}

/// Create `log` if it is missing, readable by its owner only.
fn touch_private(log: &Path) -> Result<()> {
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

/// Prepare the local candidate inside the run that publishes it, from the plan the
/// reviewer saw before a candidate existed; the plan bound to that candidate.
fn prepare_and_bind(
    runner: &Runner,
    request: &Request,
    report: &mut Report,
    run_log: &Path,
) -> Result<Value> {
    let base = plan(runner, request.version, false)?;
    if saved::hosted(&base["settings"]) {
        return Err(Error::NotCarried(
            "release run --prepare with the github-actions publisher is not carried by this \
             relkit yet"
                .into(),
        ));
    }
    if request.ci_run != 0 {
        return Err(refused("local preparation needs no --ci-run"));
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
    local::prepare(runner, &base, request.no_download, report)?;
    let value = plan(runner, request.version, true)?;
    if local::base(&value) != base || !value.get("candidate").is_some_and(versions::truthy) {
        return Err(refused("release plan changed during preparation"));
    }
    Ok(value)
}

/// The stages of the run `state` records, the hosted `ci` only for the hosted publisher.
fn stages_of(state: &Value) -> Vec<&'static str> {
    let hosted = saved::hosted(&state["plan"]["settings"]);
    STAGE_ORDER
        .into_iter()
        .filter(|name| hosted || *name != "ci")
        .collect()
}

/// Record `name` as `status` in the receipt; a stage that starts is announced with its
/// position among the run's stages.
fn stage(runner: &Runner, path: &Path, state: &mut Value, name: &str, status: &str) -> Result<()> {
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
    stages[name] = status.into();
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
fn prepare(
    runner: &Runner,
    store: &Publisher,
    state: &mut Value,
    path: &Path,
    workspace: &Scratch,
    no_download: bool,
    checked: bool,
) -> Result<()> {
    let repo = runner.repo;
    let plan = state["plan"].clone();
    let sha = plan["sha"].as_str();
    let release = saved::from_plan(&plan["settings"])?.release;
    local::load(repo, &plan)?;
    if checked {
        // The gate ran in this same invocation, inside the preparation that produced
        // this candidate, and nothing else has run since: only the cheap drift checks
        // it ends with are repeated before the tag.
        clean(repo, sha)?;
        require_guard(repo, &release)?;
        for name in ["local-checks", "worktree-audit", "history-audit"] {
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
    local::load(repo, &plan)?;
    store.preflight(repo)?;
    runner.stage("preflight", || {
        let refs = publication_refs(repo, &release)?;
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
    if release.publisher != Kind::Directory {
        return Err(Error::NotCarried(
            "pushing a release tag is not carried by this relkit yet".into(),
        ));
    }
    state["export_started"] = true.into();
    state["pushed"] = true.into();
    save(path, state)
}

/// The sizes of the blobs of the tree at `sha`, by object id.
fn blob_sizes(repo: &Repo, sha: &str) -> Result<BTreeMap<String, u64>> {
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
fn asset_set(assets: &[Value], names: &Value) -> Result<Vec<Value>> {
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
    let Publisher::Directory(directory) = store else {
        return Err(Error::NotCarried(
            "verifying a GitHub release is not carried by this relkit yet".into(),
        ));
    };
    if release.draft || release.prerelease != prerelease {
        return Err(refused(
            "release must be published and immutable with the planned prerelease status",
        ));
    }
    if release.tag_name != text(&plan["tag"]) {
        return Err(refused("published release names another tag"));
    }
    let body = text(&release.record["notes"]).replace("\r\n", "\n");
    if pystr::rstrip_chars(&body, "\n") != notes {
        return Err(refused(
            "published notes differ from the committed changelog entry",
        ));
    }
    let assets = asset_set(&directory.assets(&release.id)?, &plan["assets"])?;
    directory.verify(plan, release, tag_oid)?;
    Ok(json!({
        "release_id": release.id,
        "assets": assets,
        "notes_sha256": canonical::fingerprint(&Value::from(notes)),
    }))
}

/// The notes a verified publication must carry: the plan's entry, while no revision of
/// them is recorded.
fn expected_notes(state: &Value) -> Result<String> {
    if state.get("notes_revisions").is_some_and(versions::truthy) {
        return Err(Error::NotCarried(
            "verifying a release whose notes were republished is not carried by this relkit yet"
                .into(),
        ));
    }
    Ok(text(&state["plan"]["notes"]).to_owned())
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
) -> Result<()> {
    let plan = state["plan"].clone();
    runner.say("relkit release: verifying exported files");
    state["verification"] = "running".into();
    stage(runner, path, state, "publication-verification", "running")?;
    let tag_oid = text(&state["tag_oid"]).to_owned();
    let (identity, directory, notes) = runner.stage("publication-verification", || {
        let notes = expected_notes(state)?;
        let identity = published_identity(store, &plan, release, &tag_oid, &notes)?;
        if let Some(recorded) = state
            .get("artifacts")
            .filter(|recorded| versions::truthy(recorded))
            && !same_artifacts(state, recorded, &identity)
        {
            return Err(refused("published artifact identity changed across resume"));
        }
        state["artifacts"] = identity.clone();
        save(path, state)?;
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
                store.download(text(&plan["tag"]), name, &destination)?;
                workspace.remember(&destination)?;
                let size = std::fs::metadata(&destination)
                    .map(|metadata| metadata.len())
                    .ok();
                let expected = text(&asset["digest"]).get(7..).unwrap_or_default();
                if size != asset["size"].as_u64() || digest(&destination)? != expected {
                    return Err(refused(format!(
                        "downloaded checksum/size mismatch: {name}"
                    )));
                }
            }
            Ok(())
        })?;
        checksums(&plan, &directory, &assets)?;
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
        Ok((identity, directory, notes))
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
    fn a_local_run_counts_seven_stages_and_a_hosted_one_eight() {
        let local = json!({"plan": {"settings": {"publisher": "directory"}}});
        assert_eq!(stages_of(&local).len(), 7);
        assert!(!stages_of(&local).contains(&"ci"));
        let hosted = json!({"plan": {"settings": {"publisher": "github-actions"}}});
        assert_eq!(stages_of(&hosted).len(), 8);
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
}
