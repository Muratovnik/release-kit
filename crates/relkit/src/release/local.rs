//! A local candidate (`release/local.py`): the files a release publishes, built and
//! smoked on this machine before any tag exists, and their publication by a local
//! publisher once the tag is made.
//!
//! `release prepare` runs the gate, builds the files from the committed tree and
//! smokes them, then records the attempt under `.git/relkit/candidates/<tag>/`: its
//! receipt `<attempt>.json`, its log `<attempt>.log`, its files `<attempt>/assets/`,
//! and `ready.json`, a copy of the receipt of the attempt that passed. A plan made
//! afterwards carries the proof of that attempt; the run that publishes it loads the
//! files again and refuses any that changed.

use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::candidate::{self, copy_tree, inventory, receipt_path, report_retained};
use super::checks::{Phase, Runner, clean, commands, local_checks};
use super::plan::{self as planning, platform};
use super::scratch::Scratch;
use super::state::save;
use super::{Error, Published, Publisher, Result, publication, refused, utc_now};
use crate::canonical;
use crate::output::Report;
use crate::storage;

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

/// A new attempt id: 32 random lowercase hexadecimal digits, as `uuid4().hex` spells one.
fn attempt_id() -> String {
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
    let repo = runner.repo;
    let created = |path: &Path| {
        std::fs::create_dir(path).map_err(|error| refused(format!("{}: {error}", path.display())))
    };
    created(&workspace.path().join("runtime"))?;
    let temporary = workspace.path().join("project-temp");
    created(&temporary)?;
    workspace.remember(&temporary)?;
    workspace.scratch(&temporary)?;
    local_checks(runner, plan, workspace.path(), no_download, &mut |_, _| {
        Ok(())
    })?;
    let snapshot = publication::snapshot(runner, plan, workspace)?;
    let attempt_folder = directory.parent().unwrap_or(directory);
    std::fs::create_dir_all(attempt_folder.parent().unwrap_or(attempt_folder))
        .and_then(|()| std::fs::create_dir(attempt_folder))
        .map_err(|error| refused(format!("{}: {error}", attempt_folder.display())))?;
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
                source: &snapshot,
                assets: directory,
                temporary: &temporary,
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
            source: &snapshot,
            assets: directory,
            temporary: &temporary,
            stage: "candidate-smoke",
        },
    )?;
    if inventory(plan, directory)? != files {
        return Err(refused("candidate files changed during smoke"));
    }
    clean(repo, plan["sha"].as_str())?;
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
    if let Some(existing) = existing.filter(|existing| !existing.draft) {
        if !state
            .get("publish_intent")
            .is_some_and(super::versions::truthy)
        {
            return Err(refused(format!(
                "publication of {tag} was not initiated by this run; inspect it before \
                 resuming, release verify only checks a publication this run made"
            )));
        }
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
    let Publisher::Directory(exported) = store else {
        return Err(Error::NotCarried(
            "publishing a local candidate to GitHub is not carried by this implementation yet"
                .into(),
        ));
    };
    state["publish_intent"] = true.into();
    save(path, state)?;
    let tag_oid = text(&state["tag_oid"]).to_owned();
    let release = exported.export(runner.repo, &plan, &directory, &tag_oid)?;
    if release.draft {
        return Err(refused(format!(
            "publication of {tag} has not completed; run `relkit release resume {tag} \
             --publish` to reconcile"
        )));
    }
    state["publication"] = "published".into();
    state["release_id"] = release.id.clone();
    save(path, state)?;
    Ok(release)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::Cancel;
    use crate::release::repo::Repo;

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
        let repo = Repo {
            root: root.clone(),
            cancel: &cancel,
        };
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
    fn an_edited_receipt_is_refused_by_its_fingerprint() {
        let plan = json!({"tag": "v1.0.0", "assets": [], "checksum_file": ""});
        let (_scratch, root, _) = prepared(&plan, &[]);
        let ready_path = root.join(".git/relkit/candidates/v1.0.0/ready.json");
        let mut state = crate::release::directory::read_json(&ready_path).expect("read");
        state["candidate"]["host"] = "elsewhere".into();
        save(&ready_path, &state).expect("edit");
        let cancel = Cancel::new();
        let repo = Repo {
            root,
            cancel: &cancel,
        };
        let refusal = ready(&repo, &plan).expect_err("an edited receipt");
        assert!(
            refusal.to_string().contains("fingerprint differs"),
            "{refusal}"
        );
    }
}
