//! A local candidate (`release/local.py`): the files a release publishes, built and
//! smoked on this machine before any tag exists, and their publication by a local
//! publisher once the tag is made.
//!
//! `release prepare` runs the gate, builds the files from the committed tree and
//! smokes them, then records the attempt under `.git/relkit/candidates/<tag>/`: its
//! receipt `<attempt>.json`, its log `<attempt>.log`, its files `<attempt>/assets/`,
//! and `ready.json`, a copy of the receipt of the attempt that passed. A plan made
//! afterwards carries the proof of that attempt; the run that publishes it loads the
//! files again and refuses any that changed. Once the published files are verified the
//! prepared ones are of no further use, and [`discard`] removes them, not the receipts
//! and the logs.
//!
//! `release rehearse` runs the build and smoke of a preparation alone, in a workspace of
//! its own below `.git/relkit/tmp/`, and records nothing: a project finds out whether
//! its build and smoke pass before it pays for the gate.

use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::candidate::{self, copy_tree, inventory, receipt_path, report_retained};
use super::checks::{Phase, Runner, clean, commands, local_checks};
use super::github::GitHub;
use super::plan::{self as planning, platform};
use super::scratch::Scratch;
use super::semver::Version;
use super::state::save;
use super::versions::truthy;
use super::{
    Error, Published, Publisher, Result, draft, files_audit, publication, refused, utc_now,
};
use crate::canonical;
use crate::output::Report;
use crate::storage;

// Limit the extra path to 30 characters. Older Windows installers may still
// use MAX_PATH when opening an include nested deep below {temp}.
const REHEARSAL_PREFIX: &str = "r-";
const REHEARSAL_TEMP: &str = "wd";

/// `plan` without the proof of its candidate: the plan the candidate was prepared for.
pub fn base(plan: &Value) -> Value {
    let mut base = plan.clone();
    if let Value::Object(fields) = &mut base {
        fields.shift_remove("candidate");
    }
    base
}

/// A candidate receipt, refused beyond the read limit.
fn read(path: &Path) -> Result<Value> {
    candidate::read(path, || {
        format!(
            "candidate receipt {} exceeds the read limit; delete it and run `relkit release \
             prepare VERSION` again",
            path.display()
        )
    })
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// The proof of the local candidate prepared for exactly `plan`, if one passed.
pub fn ready(repo: &super::repo::Repo, plan: &Value) -> Result<Option<Value>> {
    let tag = text(&plan["tag"]);
    let path = receipt_path(repo, tag)?;
    if !path.exists() {
        return Ok(None);
    }
    let state = read(&path)?;
    if state.get("status").and_then(Value::as_str) != Some("passed")
        || state.get("plan") != Some(plan)
    {
        return Ok(None);
    }
    let record = state.get("candidate").cloned().unwrap_or(Value::Null);
    if state.get("plan_sha256").and_then(Value::as_str)
        != Some(canonical::fingerprint(plan).as_str())
        || state.get("candidate_sha256").and_then(Value::as_str)
            != Some(canonical::fingerprint(&record).as_str())
    {
        return Err(refused(format!(
            "local candidate receipt {} fingerprint differs from its plan; do not edit \
             receipts, run `relkit release prepare {tag}` again",
            path.display()
        )));
    }
    Ok(Some(json!({
        "kind": "local",
        "attempt": state["attempt"],
        "sha256": canonical::fingerprint(&record),
        "files": record["files"],
    })))
}

/// Whether `attempt` is an attempt id: 32 lowercase hexadecimal digits.
fn is_attempt(attempt: &str) -> bool {
    attempt.len() == 32
        && attempt
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// The directory of the files of the candidate `plan` names, refused unless its
/// receipt and its files are exactly what the plan's proof records.
pub fn load(repo: &super::repo::Repo, plan: &Value) -> Result<PathBuf> {
    let tag = text(&plan["tag"]);
    let proof = plan.get("candidate").cloned().unwrap_or_else(|| json!({}));
    let attempt = proof
        .get("attempt")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if proof.get("kind").and_then(Value::as_str) != Some("local") || !is_attempt(attempt) {
        return Err(refused(format!(
            "no matching local candidate for {tag}; run `relkit release prepare {tag}`, then \
             plan"
        )));
    }
    let parent = attempts(repo, tag)?;
    let receipt = parent.join(format!("{attempt}.json"));
    let state = read(&receipt)?;
    let base = base(plan);
    let fingerprint = canonical::fingerprint(&base);
    let record = state.get("candidate").cloned().unwrap_or_else(|| json!({}));
    let matches = state.get("status").and_then(Value::as_str) == Some("passed")
        && state.get("plan") == Some(&base)
        && state.get("plan_sha256").and_then(Value::as_str) == Some(fingerprint.as_str())
        && state.get("attempt").and_then(Value::as_str) == Some(attempt)
        && Some(canonical::fingerprint(&record).as_str()) == proof["sha256"].as_str()
        && record.get("plan_sha256").and_then(Value::as_str) == Some(fingerprint.as_str())
        && record.get("files") == proof.get("files");
    if !matches {
        return Err(refused(format!(
            "local candidate {} does not match the reviewed plan for {tag}; run `relkit release \
             prepare {tag}`, then plan again",
            receipt.display()
        )));
    }
    let directory =
        storage::inside(&repo.root, &parent.join(attempt).join("assets")).map_err(Error::from)?;
    if !directory.exists() {
        return Err(refused(format!(
            "the prepared files of {tag} are no longer in {}; relkit removes them once `relkit \
             release verify {tag}` finds the published files identical. If {tag} is published, \
             run that command; otherwise release a new version",
            directory.display()
        )));
    }
    if Some(&Value::from(inventory(plan, &directory)?)) != proof.get("files") {
        return Err(refused(format!(
            "local candidate files changed under {}; run `relkit release prepare {tag}` and \
             review the plan again before tagging",
            directory.display()
        )));
    }
    Ok(directory)
}

/// The folder of the attempts of `tag`.
fn attempts(repo: &super::repo::Repo, tag: &str) -> Result<PathBuf> {
    let ready = receipt_path(repo, tag)?;
    Ok(ready.parent().map(Path::to_path_buf).unwrap_or(ready))
}

/// The folder every version's attempts are below.
pub(super) fn candidates(repo: &super::repo::Repo) -> Result<PathBuf> {
    let attempts = attempts(repo, "any")?;
    Ok(attempts.parent().map(Path::to_path_buf).unwrap_or(attempts))
}

/// The folders of the attempts of `tag` that have one, refused when a folder above them
/// is a link.
pub(super) fn folders(repo: &super::repo::Repo, tag: &str) -> Result<Vec<PathBuf>> {
    let parent = storage::inside(&repo.root, &attempts(repo, tag)?).map_err(Error::from)?;
    // `inside` trusts a directory it has seen before, and the project's commands ran
    // since: what is about to lose files is looked at again.
    for directory in parent.ancestors().take_while(|path| *path != repo.root) {
        let found = storage::entry(directory)
            .map_err(|error| refused(format!("{}: {error}", directory.display())))?;
        if found == storage::Entry::Missing {
            return Ok(Vec::new());
        }
        if found != storage::Entry::Directory {
            return Err(refused(format!(
                "{}: {} is not a folder relkit made",
                parent.display(),
                directory.display()
            )));
        }
    }
    let unreadable = |error: std::io::Error| refused(format!("{}: {error}", parent.display()));
    let mut folders = Vec::new();
    for entry in std::fs::read_dir(&parent).map_err(unreadable)? {
        let path = entry.map_err(unreadable)?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if is_attempt(&name) {
            folders.push(path);
        }
    }
    folders.sort();
    Ok(folders)
}

/// What [`discard`] did with the prepared files of one version.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Discarded {
    /// How many attempts' files were removed, and their size.
    pub attempts: usize,
    pub bytes: u64,
    /// Why the files of an attempt stayed, a line for each.
    pub kept: Vec<String>,
}

/// Remove the prepared files of every attempt at `plan`'s version, whose published files
/// were just verified against the plan's candidate. The receipts and logs stay, and so
/// does whatever an attempt's receipt does not account for: a folder without a receipt, a
/// link, a file beside the prepared ones, and the files of an attempt whose processes may
/// still run. It never fails: what stayed is told.
pub fn discard(repo: &super::repo::Repo, plan: &Value) -> Discarded {
    let mut done = Discarded::default();
    // Without a local candidate in the plan nothing compared the published files to one.
    if plan["candidate"]["kind"] != "local" {
        return done;
    }
    let folders = match folders(repo, text(&plan["tag"])) {
        Ok(folders) => folders,
        Err(error) => {
            done.kept.push(error.to_string());
            return done;
        }
    };
    for folder in folders {
        let removed = disposable(&folder, plan).and_then(|bytes| {
            std::fs::remove_dir_all(&folder)
                .map(|()| bytes)
                .map_err(|error| error.to_string())
        });
        match removed {
            Ok(bytes) => {
                done.attempts += 1;
                done.bytes += bytes;
            }
            Err(why) => done.kept.push(format!("{}: {why}", folder.display())),
        }
    }
    done
}

/// The size of what the attempt folder `folder` holds, when all of it is the prepared
/// files its receipt beside it accounts for; otherwise why not.
pub(super) fn disposable(folder: &Path, plan: &Value) -> std::result::Result<u64, String> {
    let kind = |path: &Path| storage::entry(path).map_err(|error| error.to_string());
    if kind(folder)? != storage::Entry::Directory {
        return Err("not a folder relkit made".into());
    }
    let attempt = folder.file_name().unwrap_or_default().to_string_lossy();
    let receipt = read(&folder.with_extension("json"))
        .map_err(|error| format!("its receipt cannot be read: {error}"))?;
    if receipt["attempt"] != *attempt || receipt["plan"]["tag"] != plan["tag"] {
        return Err("its receipt names another attempt".into());
    }
    let prepared: Option<Vec<&str>> = match text(&receipt["status"]) {
        "passed" => Some(
            receipt["candidate"]["files"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|file| text(&file["name"]))
                .collect(),
        ),
        // What a failed build left is its own; no list of it exists.
        "failed" => None,
        _ => return Err("its receipt does not say that the preparation ended".into()),
    };
    let assets = folder.join("assets");
    let mut bytes = 0;
    let mut pending = vec![folder.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).map_err(|error| error.to_string())? {
            let path = entry.map_err(|error| error.to_string())?.path();
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let known = if directory == *folder {
                path == assets
            } else {
                directory != assets
                    || prepared
                        .as_ref()
                        .is_none_or(|files| files.contains(&&*name))
            };
            if !known {
                return Err(format!("{name} is not a prepared file"));
            }
            match kind(&path)? {
                storage::Entry::Directory => pending.push(path),
                storage::Entry::File => {
                    bytes += std::fs::metadata(&path).map_or(0, |metadata| metadata.len());
                }
                _ => return Err(format!("{name} is a link or no ordinary file")),
            }
        }
    }
    Ok(bytes)
}

/// A new attempt id: 32 random lowercase hexadecimal digits, as `uuid4().hex` spells one.
pub(super) fn attempt_id() -> String {
    let state = std::collections::hash_map::RandomState::new();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    (0u64..2)
        .map(|half| {
            let mut hasher = state.build_hasher();
            hasher.write_u64(half);
            hasher.write_u128(nanos);
            hasher.write_u32(std::process::id());
            format!("{:016x}", hasher.finish())
        })
        .collect()
}

/// Prepare the local candidate of `plan`, a plan made without a candidate: the gate,
/// the build from the committed tree, the smoke of its files and the plan made again,
/// all recorded in the attempt's receipt. `data.candidate` describes the attempt
/// whether it passed or not.
pub fn prepare(
    runner: &Runner,
    plan: &Value,
    no_download: bool,
    report: &mut Report,
) -> Result<()> {
    let repo = runner.repo;
    let tag = text(&plan["tag"]).to_owned();
    let attempt = attempt_id();
    let parent = attempts(repo, &tag)?;
    let path = storage::inside(&repo.root, &parent.join(format!("{attempt}.json")))
        .map_err(Error::from)?;
    let directory =
        storage::inside(&repo.root, &parent.join(&attempt).join("assets")).map_err(Error::from)?;
    let log = path.with_extension("log");
    let mut state = Map::new();
    state.insert("schema".into(), 1.into());
    state.insert("attempt".into(), attempt.clone().into());
    state.insert("plan".into(), plan.clone());
    state.insert("plan_sha256".into(), canonical::fingerprint(plan).into());
    state.insert("status".into(), "running".into());
    state.insert("log".into(), log.to_string_lossy().into_owned().into());
    state.insert("started_at".into(), utc_now().into());
    let mut state = Value::Object(state);
    save(&path, &state)?;
    let previous_log = runner.set_log(Some(log.clone()));
    let outcome = (|| {
        std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&log)
            .map_err(|error| refused(format!("{}: {error}", log.display())))?;
        runner.say(&format!(
            "relkit release: local preparation {tag}; log: {}",
            log.display()
        ));
        let mut workspace = Scratch::create(repo, "candidate-")?;
        state["temporary"] = workspace.path().to_string_lossy().into_owned().into();
        save(&path, &state)?;
        let built = build(
            runner,
            plan,
            no_download,
            &mut workspace,
            &directory,
            &attempt,
        );
        let unconfirmed = matches!(built, Err(Error::CleanupUnconfirmed(_)));
        if unconfirmed {
            state["process_cleanup"] = "unconfirmed".into();
        } else {
            // The interpreter's own temporary files are this run's too.
            let _ = workspace.remember(&workspace.path().join("runtime"));
        }
        workspace.finish(built.is_err(), unconfirmed);
        let record = built?;
        state["status"] = "passed".into();
        state["candidate_sha256"] = canonical::fingerprint(&record).into();
        state["candidate"] = record;
        save(&path, &state)?;
        save(&receipt_path(repo, &tag)?, &state)?;
        let mut data = state.as_object().cloned().unwrap_or_default();
        data.insert("receipt".into(), path.to_string_lossy().into_owned().into());
        data.insert(
            "assets".into(),
            directory.to_string_lossy().into_owned().into(),
        );
        report.data.insert("candidate".into(), Value::Object(data));
        runner.say(&format!(
            "relkit release: prepared {tag} locally; no tag or hosting write; assets: {}",
            directory.display()
        ));
        Ok(())
    })();
    if let Err(error) = &outcome {
        let unconfirmed = matches!(error, Error::CleanupUnconfirmed(_));
        state["status"] = if unconfirmed {
            "cleanup-unconfirmed"
        } else {
            "failed"
        }
        .into();
        state["error"] = error.to_string().into();
        let temporary = state
            .get("temporary")
            .and_then(Value::as_str)
            .map(PathBuf::from);
        let kept = report_retained(temporary.as_deref());
        if !kept.is_empty() {
            state["retained"] = json!(kept);
        }
        let _ = save(&path, &state);
        let mut data = state.as_object().cloned().unwrap_or_default();
        data.insert("receipt".into(), path.to_string_lossy().into_owned().into());
        report.data.insert("candidate".into(), Value::Object(data));
        eprintln!(
            "relkit release: preparation failed; {}; receipt: {}; log: {}",
            if unconfirmed {
                "verify owned commands before recovery"
            } else {
                "retry the same version"
            },
            path.display(),
            log.display()
        );
    }
    runner.set_log(previous_log);
    outcome
}

/// The work of one preparation inside its workspace; the candidate's record.
fn build(
    runner: &Runner,
    plan: &Value,
    no_download: bool,
    workspace: &mut Scratch,
    directory: &Path,
    attempt: &str,
) -> Result<Value> {
    created(&workspace.path().join("runtime"))?;
    let temporary = project_temp(workspace, "project-temp")?;
    local_checks(runner, plan, workspace.path(), no_download, &mut |_, _| {
        Ok(())
    })?;
    let snapshot = publication::snapshot(runner, plan, workspace)?;
    let attempt_folder = directory.parent().unwrap_or(directory);
    std::fs::create_dir_all(attempt_folder.parent().unwrap_or(attempt_folder))
        .and_then(|()| std::fs::create_dir(attempt_folder))
        .map_err(|error| refused(format!("{}: {error}", attempt_folder.display())))?;
    let files = build_and_smoke(runner, plan, &snapshot, directory, &temporary)?;
    files_audit::audit(runner, plan, directory, &files, no_download, &mut |_, _| {
        Ok(())
    })?;
    clean(runner.repo, plan["sha"].as_str())?;
    let version = text(&plan["version"]).to_owned();
    let replanned = runner.stage("preflight", || planning::plan(runner, &version, false))?;
    if &replanned != plan {
        return Err(refused("release plan changed during preparation"));
    }
    Ok(json!({
        "schema": 1,
        "kind": "local",
        "attempt": attempt,
        "plan_sha256": canonical::fingerprint(plan),
        "host": platform(),
        "files": files,
    }))
}

/// Make the directory `path`, refused when it exists or cannot be made.
fn created(path: &Path) -> Result<()> {
    std::fs::create_dir(path).map_err(|error| refused(format!("{}: {error}", path.display())))
}

/// The project commands' temporary directory in `workspace`, `{temp}`: their scratch,
/// kept after a failure for inspection.
fn project_temp(workspace: &mut Scratch, name: &str) -> Result<PathBuf> {
    let temporary = workspace.path().join(name);
    created(&temporary)?;
    workspace.remember(&temporary)?;
    workspace.scratch(&temporary)?;
    Ok(temporary)
}

/// The build of `plan` from `snapshot` into `directory`, its files checked against the
/// planned assets, then the smoke of those files, which must leave them unchanged.
/// A preparation and a rehearsal run this same sequence.
fn build_and_smoke(
    runner: &Runner,
    plan: &Value,
    snapshot: &Path,
    directory: &Path,
    temporary: &Path,
) -> Result<Vec<Value>> {
    let settings = &plan["settings"];
    let configured = |key: &str| -> Vec<Vec<String>> {
        serde_json::from_value(settings[key].clone()).unwrap_or_default()
    };
    let build = configured("build");
    if build.is_empty() {
        // A release without files: the inventory below still records that this exact,
        // empty set is what gets published.
        created(directory)?;
    } else {
        commands(
            runner,
            plan,
            &Phase {
                commands: &build,
                source: snapshot,
                assets: directory,
                temporary,
                stage: "build",
            },
        )?;
    }
    let files = inventory(plan, directory)?;
    commands(
        runner,
        plan,
        &Phase {
            commands: &configured("smoke"),
            source: snapshot,
            assets: directory,
            temporary,
            stage: "candidate-smoke",
        },
    )?;
    if inventory(plan, directory)? != files {
        return Err(refused("candidate files changed during smoke"));
    }
    Ok(files)
}

fn finish_rehearsal(
    workspace: &mut Scratch,
    log: &Path,
    original: storage::Identity,
    files: &[Value],
) {
    let assets = workspace.path().join("assets");
    let recorded = (|| -> Result<()> {
        if storage::identity(log).ok() == Some(original) {
            workspace.record_file(log, None)?;
        }
        workspace.remember_directory(&assets)?;
        for file in files {
            let digest = text(&file["digest"])
                .strip_prefix("sha256:")
                .ok_or_else(|| refused("missing asset digest"))?;
            workspace.record_file(&assets.join(text(&file["name"])), Some(digest))?;
        }
        Ok(())
    })();
    if let Err(error) = recorded {
        eprintln!("relkit release: {error}");
    }
    workspace.finish(false, false);
}

/// Rehearse the local candidate of `plan`, a plan made without a candidate: the build
/// and smoke a preparation runs, in a workspace of their own, with neither the gate
/// before them nor anything recorded after. Nothing is written outside the workspace,
/// whose unowned files survive cleanup. A failure keeps the log.
/// `data.rehearsal` describes the outcome.
pub fn rehearse(runner: &Runner, plan: &Value, head: &str, report: &mut Report) -> Result<()> {
    let tag = text(&plan["tag"]).to_owned();
    let mut workspace = Scratch::create(runner.repo, REHEARSAL_PREFIX)?;
    let log = workspace.path().join("rehearsal.log");
    std::fs::File::create(&log).map_err(|error| refused(format!("{}: {error}", log.display())))?;
    runner.say(&format!(
        "relkit release: rehearsal of {tag}: build and smoke only, without the checks or \
         audits; nothing is recorded; log: {}",
        log.display()
    ));
    let original =
        storage::identity(&log).map_err(|error| refused(format!("{}: {error}", log.display())))?;
    let previous_log = runner.set_log(Some(log.clone()));
    let outcome = (|| {
        let temporary = project_temp(&mut workspace, REHEARSAL_TEMP)?;
        let snapshot = publication::snapshot(runner, plan, &mut workspace)?;
        let files = build_and_smoke(
            runner,
            plan,
            &snapshot,
            &workspace.path().join("assets"),
            &temporary,
        )?;
        clean(runner.repo, Some(head))?;
        Ok(files)
    })();
    runner.set_log(previous_log);
    let mut data = Map::new();
    data.insert("tag".into(), tag.clone().into());
    data.insert("sha".into(), plan["sha"].clone());
    data.insert("host".into(), platform().into());
    match &outcome {
        Ok(files) => {
            finish_rehearsal(&mut workspace, &log, original, files);
            data.insert("status".into(), "passed".into());
            data.insert("files".into(), json!(files));
            runner.say(&format!(
                "relkit release: rehearsed {tag}: build and smoke passed; nothing recorded"
            ));
        }
        Err(error) => {
            let unconfirmed = matches!(error, Error::CleanupUnconfirmed(_));
            workspace.finish(true, unconfirmed);
            let kept = report_retained(Some(workspace.path()));
            data.insert(
                "status".into(),
                if unconfirmed {
                    "cleanup-unconfirmed"
                } else {
                    "failed"
                }
                .into(),
            );
            data.insert("log".into(), log.to_string_lossy().into_owned().into());
            data.insert("retained".into(), json!(kept));
            eprintln!(
                "relkit release: rehearsal failed; nothing was recorded; log: {}",
                log.display()
            );
        }
    }
    report.data.insert("rehearsal".into(), Value::Object(data));
    outcome.map(drop)
}

/// Where the publication of a run stands, as reconciliation found it: what a run, or a
/// resume after an interruption, does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// No release exists: the draft is created, then filled and published.
    Unpublished,
    /// A draft exists: it must be this plan's, and is filled and published.
    Draft,
    /// This run published: only the verification remains.
    Published,
}

/// The standing of the run `state` records, `existing` its release as reconciliation
/// found it; a published release this run did not set out to publish is refused.
fn standing(existing: Option<&Published>, state: &Value) -> Result<Standing> {
    match existing {
        None => Ok(Standing::Unpublished),
        Some(release) if release.draft => Ok(Standing::Draft),
        Some(_) if state.get("publish_intent").is_some_and(truthy) => Ok(Standing::Published),
        Some(_) => Err(refused(format!(
            "publication of {} was not initiated by this run; inspect it before resuming, \
             release verify only checks a publication this run made",
            text(&state["plan"]["tag"])
        ))),
    }
}

/// Publish the candidate of the run `state` records with the local publisher `store`,
/// or, for `verify_only`, find the publication this run made. The published release.
pub fn publish(
    runner: &Runner,
    store: &Publisher,
    state: &mut Value,
    path: &Path,
    workspace: &mut Scratch,
    verify_only: bool,
) -> Result<Published> {
    let plan = state["plan"].clone();
    let tag = text(&plan["tag"]).to_owned();
    state["ci_verdict"] = "not-required".into();
    let (_, existing) = publication::reconcile(runner, store, state)?;
    let standing = standing(existing.as_ref(), state)?;
    if let (Standing::Published, Some(existing)) = (standing, existing) {
        return Ok(existing);
    }
    if verify_only {
        return Err(refused(format!(
            "{tag} has no published release to verify; publish it first with `relkit release \
             run {tag} --publish`"
        )));
    }
    let source = load(runner.repo, &plan)?;
    let directory = workspace.path().join("prepared-assets");
    copy_tree(&source, &directory)?;
    workspace.remember(&directory)?;
    if Some(&Value::from(inventory(&plan, &directory)?)) != plan["candidate"].get("files") {
        return Err(refused("candidate changed while copying for publication"));
    }
    let release = match store {
        Publisher::Directory(exported) => {
            state["publish_intent"] = true.into();
            save(path, state)?;
            let tag_oid = text(&state["tag_oid"]).to_owned();
            Some(exported.export(runner.repo, &plan, &directory, &tag_oid)?)
        }
        Publisher::GitHub(github) => {
            store.preflight(runner.repo)?;
            if standing == Standing::Unpublished {
                create_draft(github, state, path, workspace)?;
            }
            upload_and_publish(runner, store, github, state, path, &directory)?
        }
    };
    let Some(release) = release.filter(|release| !release.draft) else {
        return Err(refused(format!(
            "publication of {tag} has not completed; run `relkit release resume {tag} \
             --publish` to reconcile"
        )));
    };
    state["publication"] = "published".into();
    state["release_id"] = release.id.clone();
    save(path, state)?;
    Ok(release)
}

/// Create the draft of the run `state` records, its intent and title recorded first, so
/// a lost answer is found again by its title rather than created twice.
fn create_draft(
    github: &GitHub,
    state: &mut Value,
    path: &Path,
    workspace: &mut Scratch,
) -> Result<()> {
    let plan = state["plan"].clone();
    let tag = text(&plan["tag"]);
    state["draft_intent"] = true.into();
    state["draft_title"] = format!("{tag} [relkit:{}]", text(&state["plan_sha256"])).into();
    save(path, state)?;
    let notes = workspace.path().join("release-notes.md");
    std::fs::write(&notes, text(&plan["notes"]))
        .map_err(|error| refused(format!("{}: {error}", notes.display())))?;
    workspace.remember(&notes)?;
    let created = github.create_draft(
        tag,
        text(&plan["sha"]),
        text(&state["draft_title"]),
        &notes,
        text(&state["tag_oid"]),
    )?;
    state["release_id"] = created.id;
    save(path, state)
}

/// The draft of the run `state` records, refused unless this exact plan made it: its
/// tag, title, commit, prerelease status, id and notes.
fn owned_draft(store: &Publisher, state: &Value) -> Result<Published> {
    let plan = &state["plan"];
    let tag = text(&plan["tag"]);
    let identifier = state
        .get("release_id")
        .filter(|identifier| truthy(identifier));
    let release = match identifier {
        Some(identifier) => store.release_by_id(identifier)?,
        None => store.release(tag)?,
    };
    match release {
        Some(release) if owns(&release, state)? => Ok(release),
        _ => Err(refused(format!(
            "the draft for {tag} is not owned by this exact release plan or its notes changed; \
             inspect it on the hosting side, nothing was overwritten"
        ))),
    }
}

/// Whether `release` is the draft the run `state` records set out to create.
fn owns(release: &Published, state: &Value) -> Result<bool> {
    let plan = &state["plan"];
    let prerelease = Version::parse(text(&plan["version"]))
        .map_err(refused)?
        .is_prerelease();
    let identifier = state
        .get("release_id")
        .filter(|identifier| truthy(identifier));
    Ok(release.tag_name == text(&plan["tag"])
        && release.draft
        && release.prerelease == prerelease
        && state.get("draft_intent").is_some_and(truthy)
        && release.record.get("name") == state.get("draft_title")
        && release.record.get("target_commitish") == plan.get("sha")
        && identifier.is_none_or(|identifier| *identifier == release.id)
        && draft::body(release) == text(&plan["notes"]))
}

/// Whether the draft whose files are `known` still lacks `file`; refused when it holds a
/// file that is not exactly one of the candidate's `files`.
fn lacks(known: &[Value], files: &[Value], file: &Value) -> Result<bool> {
    for item in known {
        let expected = files.iter().find(|file| file["name"] == item["name"]);
        if expected != Some(&draft::file_identity(item)) {
            return Err(refused(
                "draft contains unexpected or changed files; nothing was overwritten",
            ));
        }
    }
    Ok(!known.iter().any(|item| item["name"] == file["name"]))
}

/// Upload to the draft each candidate file it lacks, refusing a changed or extra file
/// rather than replacing it, then publish the complete draft. The release as GitHub shows
/// it afterwards.
fn upload_and_publish(
    runner: &Runner,
    store: &Publisher,
    github: &GitHub,
    state: &mut Value,
    path: &Path,
    directory: &Path,
) -> Result<Option<Published>> {
    let plan = state["plan"].clone();
    let tag = text(&plan["tag"]);
    let release = owned_draft(store, state)?;
    state["release_id"] = release.id.clone();
    state["publication"] = "draft".into();
    save(path, state)?;
    let files: Vec<Value> = plan["candidate"]["files"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for file in &files {
        let name = text(&file["name"]);
        owned_draft(store, state)?;
        let observed = github.assets(&release.id)?;
        let names: Vec<Value> = observed.iter().map(|asset| asset["name"].clone()).collect();
        // A partial draft may hold only files already verified: a changed file or an
        // extra one is a conflict, never a reason to replace it.
        let known = publication::asset_set(&observed, &Value::from(names))?;
        if lacks(&known, &files, file)? {
            github.upload(tag, &directory.join(name))?;
        }
    }
    publication::reconcile(runner, store, state)?;
    let complete = owned_draft(store, state)?;
    let expected = draft::Expected {
        tag,
        version: text(&plan["version"]),
        names: &plan["assets"],
        files: &plan["candidate"]["files"],
        notes: text(&plan["notes"]),
    };
    if draft::check(&complete, &github.assets(&complete.id)?, &expected)?.is_err() {
        return Err(refused(
            "complete draft differs from the prepared candidate",
        ));
    }
    state["publish_intent"] = true.into();
    save(path, state)?;
    github.publish(tag)?;
    store.release(tag)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::Cancel;
    use crate::release::repo::Repo;

    #[test]
    fn rehearsal_discards_child_scratch_without_following_links_or_claiming_extra_files() {
        let directory = tempfile::tempdir().expect("root");
        let root = dunce::canonicalize(directory.path()).expect("root");
        std::fs::create_dir(root.join(".git")).expect("git");
        let target = root.join("outside");
        std::fs::create_dir(&target).expect("outside");
        std::fs::write(target.join("keep"), "outside").expect("target");
        let cancel = Cancel::new();
        let repo = Repo::new(root, &cancel);
        let mut workspace = Scratch::create(&repo, REHEARSAL_PREFIX).expect("workspace");
        let temp = project_temp(&mut workspace, REHEARSAL_TEMP).expect("temp");
        let relative = temp.strip_prefix(&repo.root).expect("inside checkout");
        assert!(relative.as_os_str().len() < 30, "allow a leading separator");
        let link = temp.join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link).expect("symlink");
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&target, &link).expect("symlink");
        let log = workspace.path().join("rehearsal.log");
        std::fs::write(&log, "log").expect("log");
        let assets = workspace.path().join("assets");
        created(&assets).expect("assets");
        let source = workspace.path().join("source");
        created(&source).expect("source");
        workspace.remember(&source).expect("source record");
        let unknown = source.join("unexpected.txt");
        std::fs::write(&unknown, "keep").expect("unexpected");
        let foreign = workspace.path().join("foreign.txt");
        std::fs::write(&foreign, "keep").expect("foreign");
        finish_rehearsal(&mut workspace, &log, storage::identity(&log).unwrap(), &[]);
        assert!(!log.exists());
        assert!(!assets.exists());
        assert!(!temp.exists());
        assert_eq!(
            std::fs::read_to_string(target.join("keep")).unwrap(),
            "outside"
        );
        assert_eq!(std::fs::read_to_string(unknown).unwrap(), "keep");
        assert_eq!(std::fs::read_to_string(foreign).unwrap(), "keep");
    }

    #[test]
    fn an_attempt_id_is_what_uuid4_hex_spells() {
        let first = attempt_id();
        assert!(is_attempt(&first), "{first}");
        assert_ne!(first, attempt_id());
        assert!(!is_attempt("A".repeat(32).as_str()));
        assert!(!is_attempt(&"a".repeat(31)));
    }

    #[test]
    fn a_plan_without_its_candidate_is_its_base() {
        let plan = json!({"tag": "v1.0.0", "candidate": {"kind": "local"}});
        assert_eq!(base(&plan), json!({"tag": "v1.0.0"}));
        assert_eq!(base(&base(&plan)), base(&plan));
    }

    /// A checkout with a prepared attempt of `plan` whose files are `files`.
    fn prepared(plan: &Value, files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf, String) {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = dunce::canonicalize(scratch.path()).expect("root");
        std::fs::create_dir(root.join(".git")).expect(".git");
        let attempt = "0123456789abcdef0123456789abcdef".to_owned();
        let folder = root.join(".git/relkit/candidates/v1.0.0");
        let assets = folder.join(&attempt).join("assets");
        std::fs::create_dir_all(&assets).expect("assets");
        for (name, content) in files {
            std::fs::write(assets.join(name), content).expect("file");
        }
        let inventoried = inventory(plan, &assets).expect("inventory");
        let record = json!({
            "schema": 1, "kind": "local", "attempt": attempt,
            "plan_sha256": canonical::fingerprint(plan), "host": platform(),
            "files": inventoried,
        });
        let state = json!({
            "schema": 1, "attempt": attempt, "plan": plan,
            "plan_sha256": canonical::fingerprint(plan), "status": "passed",
            "candidate": record, "candidate_sha256": canonical::fingerprint(&record),
        });
        save(&folder.join(format!("{attempt}.json")), &state).expect("receipt");
        save(&folder.join("ready.json"), &state).expect("ready");
        (scratch, root, attempt)
    }

    #[test]
    fn a_prepared_candidate_is_proved_loaded_and_refused_once_a_file_changes() {
        let plan = json!({"tag": "v1.0.0", "assets": ["app.bin"], "checksum_file": ""});
        let (_scratch, root, attempt) = prepared(&plan, &[("app.bin", "bytes")]);
        let cancel = Cancel::new();
        let repo = Repo::new(root.clone(), &cancel);
        let proof = ready(&repo, &plan).expect("ready").expect("a proof");
        assert_eq!(proof["kind"], "local");
        assert_eq!(proof["attempt"], attempt.as_str());
        assert_eq!(proof["files"][0]["name"], "app.bin");
        assert_eq!(proof["files"][0]["size"], 5);
        let mut bound = plan.clone();
        bound["candidate"] = proof;
        let directory = load(&repo, &bound).expect("loaded");
        assert!(directory.ends_with(format!("{attempt}/assets")));
        // A plan the candidate was not prepared for has no proof.
        let other = json!({"tag": "v1.0.0", "assets": ["other.bin"], "checksum_file": ""});
        assert_eq!(ready(&repo, &other).expect("ready"), None);
        std::fs::write(directory.join("app.bin"), "changed").expect("change");
        let refusal = load(&repo, &bound).expect_err("a changed file");
        assert!(
            refusal
                .to_string()
                .contains("local candidate files changed"),
            "{refusal}"
        );
    }

    #[test]
    fn a_verified_version_loses_its_prepared_files_and_keeps_its_receipts() {
        let plan = json!({"tag": "v1.0.0", "assets": ["app.bin"], "checksum_file": ""});
        let (_scratch, root, attempt) = prepared(&plan, &[("app.bin", "bytes")]);
        let candidates = root.join(".git/relkit/candidates");
        let folder = candidates.join("v1.0.0");
        // An earlier attempt whose build failed, with a partial tree of its own.
        let failed = "f".repeat(32);
        let partial = folder.join(&failed).join("assets/nested");
        std::fs::create_dir_all(&partial).expect("partial");
        std::fs::write(partial.join("half.bin"), "ha").expect("half");
        save(
            &folder.join(format!("{failed}.json")),
            &json!({"attempt": failed, "plan": plan, "status": "failed"}),
        )
        .expect("receipt");
        std::fs::write(folder.join(format!("{attempt}.log")), "log").expect("log");
        let other = candidates.join("v1.0.1").join(&attempt).join("assets");
        std::fs::create_dir_all(&other).expect("another version");
        let cancel = Cancel::new();
        let repo = Repo::new(root, &cancel);
        // A plan bound to no local candidate had nothing compared, so nothing goes.
        assert_eq!(discard(&repo, &plan), Discarded::default());
        let mut bound = plan.clone();
        bound["candidate"] = ready(&repo, &plan).expect("ready").expect("a proof");
        let done = discard(&repo, &bound);
        assert_eq!((done.attempts, done.bytes), (2, 7));
        assert_eq!(done.kept, Vec::<String>::new());
        let mut left: Vec<String> = std::fs::read_dir(&folder)
            .expect("listed")
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        let mut expected = vec![
            format!("{attempt}.json"),
            format!("{attempt}.log"),
            format!("{failed}.json"),
            "ready.json".to_owned(),
        ];
        expected.sort();
        assert_eq!(left, expected);
        assert!(other.is_dir(), "another version's files went too");
        let mut cleared = bound.clone();
        cleared["tag"] = "v0.9.0".into();
        assert_eq!(discard(&repo, &cleared), Discarded::default());
        assert_eq!(discard(&repo, &bound), Discarded::default());
        let refusal = load(&repo, &bound).expect_err("no files").to_string();
        assert!(refusal.contains("are no longer in"), "{refusal}");
    }

    #[test]
    fn prepared_files_no_receipt_accounts_for_stay() {
        let plan = json!({"tag": "v1.0.0", "assets": ["app.bin"], "checksum_file": ""});
        // What is done to the prepared attempt, and what the reason must say.
        type Change = fn(&Path, &Path, &Path);
        let cases: [(&str, Change); 7] = [
            ("notes.txt is not a prepared file", |folder, _, _| {
                std::fs::write(folder.join("assets/notes.txt"), "mine").expect("notes");
            }),
            ("notes.txt is not a prepared file", |folder, _, _| {
                std::fs::write(folder.join("notes.txt"), "mine").expect("notes");
            }),
            ("app.bin is a link", |folder, _, outside| {
                std::fs::remove_file(folder.join("assets/app.bin")).expect("removed");
                storage::link_directory(outside, &folder.join("assets/app.bin"));
            }),
            ("assets is a link", |folder, _, outside| {
                std::fs::remove_dir_all(folder.join("assets")).expect("removed");
                storage::link_directory(outside, &folder.join("assets"));
            }),
            ("not a folder relkit made", |folder, _, outside| {
                std::fs::remove_dir_all(folder).expect("removed");
                storage::link_directory(outside, folder);
            }),
            ("its receipt cannot be read", |_, receipt, _| {
                std::fs::remove_file(receipt).expect("removed");
            }),
            (
                "does not say that the preparation ended",
                |_, receipt, _| {
                    let mut state = crate::release::directory::read_json(receipt).expect("read");
                    state["status"] = "cleanup-unconfirmed".into();
                    save(receipt, &state).expect("edit");
                },
            ),
        ];
        for (reason, change) in cases {
            let (_scratch, root, attempt) = prepared(&plan, &[("app.bin", "bytes")]);
            let cancel = Cancel::new();
            let repo = Repo::new(root.clone(), &cancel);
            let mut bound = plan.clone();
            bound["candidate"] = ready(&repo, &plan).expect("ready").expect("a proof");
            let outside = root.join("outside");
            std::fs::create_dir(&outside).expect("outside");
            std::fs::write(outside.join("app.bin"), "not relkit's").expect("file");
            let folder = root.join(".git/relkit/candidates/v1.0.0").join(&attempt);
            change(&folder, &folder.with_extension("json"), &outside);
            let done = discard(&repo, &bound);
            assert_eq!(done.attempts, 0, "{reason}");
            assert_eq!(done.kept.len(), 1, "{reason}");
            assert!(done.kept[0].contains(reason), "{:?}", done.kept);
            assert!(std::fs::symlink_metadata(&folder).is_ok(), "{reason}");
            assert!(outside.join("app.bin").is_file(), "{reason}");
        }
    }

    #[test]
    fn a_version_folder_that_is_a_link_is_left_alone() {
        let plan = json!({"tag": "v1.0.0", "assets": ["app.bin"], "checksum_file": ""});
        let (_scratch, root, attempt) = prepared(&plan, &[("app.bin", "bytes")]);
        let cancel = Cancel::new();
        let repo = Repo::new(root.clone(), &cancel);
        let mut bound = plan.clone();
        bound["candidate"] = ready(&repo, &plan).expect("ready").expect("a proof");
        let folder = root.join(".git/relkit/candidates/v1.0.0");
        let moved = root.join("moved");
        std::fs::rename(&folder, &moved).expect("moved");
        storage::link_directory(&moved, &folder);
        let done = discard(&repo, &bound);
        assert_eq!((done.attempts, done.kept.len()), (0, 1));
        assert!(moved.join(attempt).join("assets/app.bin").is_file());
    }

    #[test]
    fn an_edited_receipt_is_refused_by_its_fingerprint() {
        let plan = json!({"tag": "v1.0.0", "assets": [], "checksum_file": ""});
        let (_scratch, root, _) = prepared(&plan, &[]);
        let ready_path = root.join(".git/relkit/candidates/v1.0.0/ready.json");
        let mut state = crate::release::directory::read_json(&ready_path).expect("read");
        state["candidate"]["host"] = "elsewhere".into();
        save(&ready_path, &state).expect("edit");
        let cancel = Cancel::new();
        let repo = Repo::new(root, &cancel);
        let refusal = ready(&repo, &plan).expect_err("an edited receipt");
        assert!(
            refusal.to_string().contains("fingerprint differs"),
            "{refusal}"
        );
    }

    /// The receipt of a run of version 1.0.0 with `fields` added, as an interruption
    /// left it.
    fn receipt(fields: Value) -> Value {
        let mut state = json!({
            "plan": {"tag": "v1.0.0", "version": "1.0.0", "sha": "c0ffee", "notes": "Notes."},
            "plan_sha256": "f00d",
        });
        for (key, value) in fields.as_object().expect("fields") {
            state[key] = value.clone();
        }
        state
    }

    /// The draft this receipt's run asks GitHub for, as the API returns it.
    fn draft_record() -> Value {
        json!({"id": 7, "name": "v1.0.0 [relkit:f00d]", "target_commitish": "c0ffee",
               "body": "Notes.\r\n"})
    }

    fn release(draft: bool, record: Value) -> Published {
        Published {
            id: 7.into(),
            tag_name: "v1.0.0".into(),
            draft,
            prerelease: false,
            record,
        }
    }

    #[test]
    fn a_resume_continues_from_what_reconciliation_found() {
        // Interrupted after the push, before the draft was asked for.
        let pushed = receipt(json!({"pushed": true}));
        assert_eq!(standing(None, &pushed), Ok(Standing::Unpublished));
        // Interrupted once the draft was asked for, whether or not the answer arrived.
        let drafted = receipt(
            json!({"pushed": true, "draft_intent": true, "draft_title": "v1.0.0 [relkit:f00d]"}),
        );
        let draft = release(true, draft_record());
        assert_eq!(standing(Some(&draft), &drafted), Ok(Standing::Draft));
        // Interrupted once the publication was asked for, or during its verification.
        let mut publishing = drafted.clone();
        publishing["publish_intent"] = true.into();
        let published = release(false, draft_record());
        assert_eq!(
            standing(Some(&published), &publishing),
            Ok(Standing::Published)
        );
        assert_eq!(standing(Some(&draft), &publishing), Ok(Standing::Draft));
        // A publication this run never set out to make is not adopted.
        let refusal = standing(Some(&published), &drafted).expect_err("not this run's");
        assert!(
            refusal
                .to_string()
                .contains("was not initiated by this run"),
            "{refusal}"
        );
    }

    #[test]
    fn only_the_draft_this_plan_asked_for_is_completed() {
        let state = receipt(
            json!({"draft_intent": true, "draft_title": "v1.0.0 [relkit:f00d]",
                                   "release_id": 7}),
        );
        assert_eq!(owns(&release(true, draft_record()), &state), Ok(true));
        // Renamed, moved to another commit or with other notes.
        for (key, value) in [
            ("name", json!("v1.0.0")),
            ("target_commitish", json!("main")),
            ("body", json!("Other notes.")),
        ] {
            let mut record = draft_record();
            record[key] = value;
            assert_eq!(owns(&release(true, record), &state), Ok(false), "{key}");
        }
        // Another release, one already published, or a draft this run never asked for.
        let mut other = release(true, draft_record());
        other.id = 8.into();
        assert_eq!(owns(&other, &state), Ok(false));
        assert_eq!(owns(&release(false, draft_record()), &state), Ok(false));
        let mut unasked = state.clone();
        unasked["draft_intent"] = false.into();
        assert_eq!(owns(&release(true, draft_record()), &unasked), Ok(false));
    }

    #[test]
    fn a_draft_gets_what_it_lacks_and_nothing_it_has_is_replaced() {
        let digest = format!("sha256:{}", "a".repeat(64));
        let file = |name: &str, size: u64| json!({"name": name, "size": size, "digest": digest});
        let uploaded =
            |name: &str, size: u64| json!({"id": 1, "name": name, "size": size, "digest": digest});
        let files = [file("app.bin", 3), file("SHA256SUMS", 80)];
        assert_eq!(lacks(&[], &files, &files[0]), Ok(true));
        // A resumed upload: the first file arrived before the interruption.
        let known = [uploaded("app.bin", 3)];
        assert_eq!(lacks(&known, &files, &files[0]), Ok(false));
        assert_eq!(lacks(&known, &files, &files[1]), Ok(true));
        // A file that changed on the draft, or one the candidate does not have.
        for known in [uploaded("app.bin", 4), uploaded("extra.bin", 3)] {
            let refusal = lacks(&[known], &files, &files[1]).expect_err("a conflict");
            assert!(
                refusal.to_string().contains("nothing was overwritten"),
                "{refusal}"
            );
        }
    }
}
