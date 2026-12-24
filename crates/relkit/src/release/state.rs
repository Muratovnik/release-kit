//! A release's receipt, `.git/relkit/releases/<tag>/state.json`: reading it, checking
//! the plan it saved against the committed inputs that plan pinned, and the view of it
//! `release status` reports (`coordinator.read_state`, `validate_saved_plan`,
//! `record_result`, `described_plan`).
//!
//! A receipt is read in the reference's form whichever implementation wrote it: its
//! `plan_sha256` is the fingerprint of the plan's canonical JSON, its root is compared
//! after the release root's spelling, and its settings are read tolerantly.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::plan::notes_for;
use super::repo::{Repo, is_object_id};
use super::semver::Version;
use super::versions::{moved_elsewhere, moved_from, read_receipt, say_moved};
use super::{Publisher as Destination, Result, feedback, refused, saved};
use crate::canonical;
use crate::config::release::{filename, fill_template};
use crate::config::{CONFIG_NAME, ChangelogProfile, Publisher};
use crate::output::VERSION;
use crate::storage;

/// Where the receipt of `tag` is kept for the checkout at `root`.
pub fn receipt_path(repo: &Repo, tag: &str) -> Result<PathBuf> {
    let service = storage::service_root(&repo.root, repo.cancel).map_err(super::Error::from)?;
    Ok(service.join("releases").join(tag).join("state.json"))
}

/// Write `state` to the receipt at `path` in the reference's bytes, whole or not at all.
/// Keys it does not know stay as they were read: the receipt is one JSON object.
pub fn save(path: &Path, state: &Value) -> Result<()> {
    storage::atomic_write(path, ".receipt-", canonical::pretty(state).as_bytes())?;
    Ok(())
}

/// The version and tag a version argument names: SemVer, with or without a `v`.
pub fn version_tag(value: &str) -> Result<(String, String)> {
    let version = crate::changelog::normalize(value);
    Version::parse(version).map_err(|error| {
        refused(format!(
            "release version must be SemVer, optionally prefixed with v: {error}"
        ))
    })?;
    Ok((version.to_owned(), format!("v{version}")))
}

/// The receipt of `tag` at `path`, refused unless it is this checkout's schema-1
/// receipt of that tag, its plan unchanged since it was fingerprinted and its recorded
/// states ones a release writes. `same_version` also requires the plan to be this
/// version's, as resuming it does. The receipt of a checkout since moved here counts
/// when it publishes where this one does, as far as that is known without asking GitHub:
/// publishing, verifying and republishing compare the recorded repository id themselves.
pub fn read_state(repo: &Repo, path: &Path, tag: &str, same_version: bool) -> Result<Value> {
    let saved = read_receipt(&repo.root, path)?;
    if saved.get("schema") != Some(&json!(1)) || !saved.is_object() {
        return Err(refused("unsupported saved release state schema"));
    }
    let plan = saved
        .get("plan")
        .filter(|plan| plan.is_object())
        .ok_or_else(|| refused("malformed saved release state"))?;
    let text = |key: &str| plan.get(key).and_then(Value::as_str);
    let moved = moved_from(plan.get("root"), &repo.root, path)?;
    let identity_holds = saved.get("plan_sha256").and_then(Value::as_str)
        == Some(canonical::fingerprint(plan).as_str())
        && text("tag") == Some(tag)
        && plan.get("schema") == Some(&json!(1))
        && text("tool_version").is_some_and(|version| !same_version || version == VERSION);
    if !identity_holds {
        return Err(refused(
            "saved plan identity/version is invalid; use the same release-kit version and \
             checkout",
        ));
    }
    let settings = saved::from_plan(plan.get("settings").unwrap_or(&Value::Null))?;
    if let Some(moved) = moved {
        let release = &settings.release;
        let destination = Destination::new(repo, release)?;
        if let Destination::GitHub(_) = destination {
            repo.remote_identity(&release.remote, &release.repository)?;
        } else if plan.get("repository_id") != Some(&destination.identity()?) {
            return Err(moved_elsewhere(moved, path));
        }
        say_moved(moved);
    }
    let one_of = |key: &str, allowed: &[&str]| {
        saved
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|value| allowed.contains(&value))
    };
    let well_formed = text("version")
        .is_some_and(|version| version_tag(version).is_ok_and(|(_, named)| named == tag))
        && text("sha").is_some_and(is_object_id)
        && one_of("publication", &["not-pushed", "draft", "published"])
        && one_of("verification", &["not-run", "running", "failed", "passed"])
        && one_of(
            "cleanup",
            &[
                "not-run",
                "passed",
                "retained-unowned-or-changed-files",
                "retained-process-cleanup-unconfirmed",
                "blocked-unsafe-path",
            ],
        );
    if !well_formed {
        return Err(refused("malformed saved release state"));
    }
    if let Some(revisions) = saved.get("notes_revisions") {
        check_revisions(revisions)?;
    }
    // Scratch paths were recorded below the checkout as it was then.
    let recorded_root = moved.map_or(&*repo.root, Path::new);
    let retained = saved
        .get("retained_temporaries")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for temporary in std::iter::once(saved.get("temporary").unwrap_or(&Value::Null)).chain(retained)
    {
        match temporary {
            Value::String(path) if !path.is_empty() => {
                storage::inside(recorded_root, Path::new(path)).map_err(super::Error::from)?;
            }
            Value::Null | Value::Bool(false) => {}
            Value::String(_) => {}
            _ => return Err(refused("malformed saved release state")),
        }
    }
    Ok(saved)
}

/// Refuse recorded notes revisions that are not the shape a republication writes.
fn check_revisions(revisions: &Value) -> Result<()> {
    let digest = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .is_some_and(|text| text.len() == 64 && is_object_id(text))
    };
    let valid = revisions.as_array().is_some_and(|items| {
        items.iter().all(|item| {
            item.as_object().is_some_and(|fields| {
                let mut keys: Vec<&str> = fields.keys().map(String::as_str).collect();
                keys.sort_unstable();
                keys == [
                    "at",
                    "edited",
                    "notes_sha256",
                    "previous_notes_sha256",
                    "source",
                    "tool_version",
                ] && fields["source"].as_str().is_some_and(is_object_id)
                    && digest(fields.get("notes_sha256"))
                    && digest(fields.get("previous_notes_sha256"))
                    && fields["edited"].is_boolean()
                    && fields["at"].is_string()
                    && fields["tool_version"].is_string()
            })
        })
    });
    if valid {
        Ok(())
    } else {
        Err(refused("malformed saved release state: notes_revisions"))
    }
}

/// How a saved plan's notes are held to the changelog profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// By the layout rules of this relkit, for a plan an action may still publish.
    Judged,
    /// As recorded, for a receipt that is only read: the layout was judged by the relkit
    /// that made the plan, and a rule added since does not make its receipt unreadable.
    AsRecorded,
}

/// Refuse a saved plan that its pinned committed inputs do not give again: the
/// relkit.toml at its commit (its settings and its digest), the canonical refspecs, the
/// asset names and the notes the changelog at that commit carries, whose layout is held
/// to the profile as `layout` says. A receipt's digest detects corruption; it is no
/// authority to invent commands or refspecs.
pub fn validate_saved_plan(repo: &Repo, plan: &Value, layout: Layout) -> Result<()> {
    let text = |key: &str| plan.get(key).and_then(Value::as_str).unwrap_or_default();
    let (sha, version, tag) = (text("sha"), text("version"), text("tag"));
    let raw = repo.source(sha, CONFIG_NAME)?;
    let (pinned, mut changelog) = saved::from_pinned(&raw)?;
    if layout == Layout::AsRecorded {
        // `strict` selects the entry and refuses a duplicate or an empty one, and has no
        // layout of its own.
        changelog.profile = ChangelogProfile::Strict;
    }
    let digest: String = Sha256::digest(raw.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let settings = saved::from_plan(plan.get("settings").unwrap_or(&Value::Null))?;
    if pinned.to_json() != settings.to_json() || text("source_config_sha256") != digest {
        return Err(refused(
            "saved release settings differ from the pinned committed configuration",
        ));
    }
    let release = &pinned.release;
    let mut expected = Vec::new();
    if release.publisher != Publisher::Directory {
        expected.push(format!("refs/tags/{tag}:refs/tags/{tag}"));
    }
    if !release.branch.is_empty() {
        let branch = format!("refs/heads/{}", release.branch);
        repo.git(&["check-ref-format", &branch])?;
        expected.insert(0, format!("{sha}:{branch}"));
    }
    if plan.get("pushes") != Some(&json!(expected)) {
        return Err(refused(
            "saved refspecs are not the canonical exact-ref publication plan",
        ));
    }
    let mut assets = Vec::new();
    for template in &release.assets {
        let name = fill_template(template, version, tag)?;
        filename(&name)?;
        assets.push(name);
    }
    let checksum = fill_template(&release.checksum_file, version, tag)?;
    if plan.get("assets") != Some(&json!(assets)) || text("checksum_file") != checksum {
        return Err(refused("saved assets differ from the pinned configuration"));
    }
    let previous = plan.get("previous").filter(|previous| !previous.is_null());
    let notes = notes_for(repo, &changelog, release, version, tag, sha, previous)?;
    if plan.get("notes").and_then(Value::as_str) != Some(notes.as_str()) {
        return Err(refused("saved notes differ from the pinned changelog"));
    }
    Ok(())
}

/// The fields of a receipt the release view repeats as recorded, `null` when absent.
const RECORDED: &[&str] = &[
    "publication",
    "verification",
    "cleanup",
    "candidate_files",
    "process_cleanup",
    "stage",
    "stages",
    "reused_stages",
    "preparation",
    "branch_checks",
    "ci",
    "release_id",
    "artifacts",
    "notes_revisions",
    "verified_at",
    "smoke_platform",
    "local_changes",
    "temporary",
    "retained_temporaries",
    "error",
    "outcome",
    "verifier_version",
    "ci_problems",
];

/// `data.release`: what the receipt at `path` records, for a receipt read back
/// (`local-receipt`) or the run that wrote it (`current-run`).
pub fn release_view(state: &Value, path: &Path, saved: bool) -> Value {
    let plan = &state["plan"];
    let mut view = Map::new();
    let mut put = |key: &str, value: Value| {
        view.insert(key.to_owned(), value);
    };
    put(
        "observation",
        if saved {
            "local-receipt"
        } else {
            "current-run"
        }
        .into(),
    );
    put("receipt", path.to_string_lossy().into_owned().into());
    let log = path.parent().unwrap_or(path).join("run.log");
    put("log", log.to_string_lossy().into_owned().into());
    put("tag", plan["tag"].clone());
    put("sha", plan["sha"].clone());
    put("plan_sha256", state["plan_sha256"].clone());
    put("plan", described_plan(plan));
    put("tool_version", plan["tool_version"].clone());
    put(
        "resume_version_matches",
        (plan["tool_version"].as_str() == Some(VERSION)).into(),
    );
    if let Value::Object(facts) = feedback::facts(state) {
        for (key, value) in facts {
            put(&key, value);
        }
    }
    for key in RECORDED {
        put(key, state.get(*key).cloned().unwrap_or(Value::Null));
    }
    Value::Object(view)
}

/// A plan as `release plan` shows it: its fingerprint, the plan itself, the actions a
/// run takes and the limits an operator should know.
pub fn described_plan(plan: &Value) -> Value {
    let settings = &plan["settings"];
    let directory = settings["publisher"] == "directory";
    let files = plan["assets"]
        .as_array()
        .is_some_and(|assets| !assets.is_empty());
    let local = !saved::hosted(settings);
    let mut described = Map::new();
    described.insert("plan_sha256".into(), canonical::fingerprint(plan).into());
    if let Value::Object(fields) = plan {
        for (key, value) in fields {
            described.insert(key.clone(), value.clone());
        }
    }
    let mut actions = vec![
        "project checks".to_owned(),
        "audit worktree + history".to_owned(),
        "protect check if configured".to_owned(),
    ];
    let check_branch = settings["check_branch"].as_str().unwrap_or_default();
    if !check_branch.is_empty() {
        actions.push(format!(
            "push the release commit to {check_branch} and wait for its checks (needs --publish)"
        ));
    }
    let after = [
        "annotated tag + tag metadata audit",
        if directory {
            "export to the configured directory (needs --publish)"
        } else {
            "atomic exact-ref push (needs --publish)"
        },
        match (local, files) {
            (true, true) => "publish the prepared files with the selected adapter",
            (true, false) => "publish the tag and notes with the selected adapter",
            (false, _) => "observe tag CI; CI alone publishes",
        },
        if directory {
            "verify exported manifest, notes and exact assets"
        } else {
            "verify immutable release, notes, assets, signatures"
        },
        if files {
            "smoke downloaded files from pinned source"
        } else {
            "smoke the pinned source snapshot"
        },
        "cleanup inventoried temporary files",
    ];
    actions.extend(after.map(str::to_owned));
    described.insert("actions".into(), json!(actions));
    described.insert("caveats".into(), json!(caveats(plan)));
    Value::Object(described)
}

const NO_FILES: &str = "No files are published: the annotated tag, the committed notes and the \
                        source tree at that tag are the release, and smoke runs from that exact \
                        snapshot.";

/// The limits of a plan that its JSON does not spell out, for the operator.
pub fn caveats(plan: &Value) -> Vec<String> {
    let settings = &plan["settings"];
    let assets = plan["assets"].as_array().map_or(0, Vec::len);
    let files = assets > 0;
    if !saved::hosted(settings) {
        return vec![
            format!(
                "{}; {}",
                if files {
                    "Build, checks and smoke run locally"
                } else {
                    "Checks and smoke run locally"
                },
                match settings["check_branch"].as_str() {
                    Some(branch) => format!(
                        "GitHub Actions must also pass the release commit on {branch} before \
                         the tag exists."
                    ),
                    None => "no hosted CI or paid build-provenance service is required.".to_owned(),
                }
            ),
            if files {
                "The exact prepared files are verified before publication; local checks cover \
                 only this host."
                    .to_owned()
            } else {
                format!("{NO_FILES} Local checks cover only this host.")
            },
            "Directory delivery is portable and needs no hosting account. GitHub delivery is an \
             optional adapter with immutable-release signature verification."
                .to_owned(),
        ];
    }
    let jobs = &plan["workflow_jobs"];
    let mut lines = vec![if files {
        format!(
            "CI must publish exactly the {assets} planned asset(s); the set is checked against \
             GitHub's signed release attestation only after the immutable release exists, and \
             cannot be corrected afterwards"
        )
    } else {
        "CI must publish an immutable release with no assets; GitHub's signed release \
         attestation is checked to bind only the tag object, after the release exists"
            .to_owned()
    }];
    if settings["candidate_jobs"]
        .as_array()
        .is_some_and(|jobs| !jobs.is_empty())
    {
        lines[0] = "Candidate files are checked before tagging; the CI draft gate must compare \
                    the full uploaded set before publication. GitHub's release signature is \
                    verified afterwards."
            .to_owned();
    }
    if let Some(checksum) = plan["checksum_file"]
        .as_str()
        .filter(|name| !name.is_empty())
    {
        lines.push(format!(
            "{checksum} must list every other planned asset; a second manifest cannot be a \
             published asset"
        ));
    }
    let names = |key: &str| -> Vec<String> {
        jobs[key]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .map(|item| {
                        item.as_str()
                            .map_or_else(|| item.to_string(), str::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    if jobs.get("declared").is_some_and(Value::is_null) {
        lines.push(format!(
            "{} jobs could not be read statically; required_jobs are checked only against the \
             finished CI run",
            settings["workflow"].as_str().unwrap_or_default()
        ));
    } else if !names("unverified").is_empty() {
        lines.push(format!(
            "required_jobs matched no literal job id or name and rely on expression names: {}",
            names("unverified").join(", ")
        ));
    }
    if !names("optional").is_empty() {
        lines.push(format!(
            "workflow jobs outside required_jobs do not gate publication: {}",
            names("optional").join(", ")
        ));
    }
    if !files {
        lines.push(NO_FILES.to_owned());
    } else if settings
        .get("require_provenance")
        .is_none_or(|required| required.as_bool() != Some(false))
    {
        lines.push(
            "CI must produce build-provenance attestations for every planned asset; a \
             repository that cannot fails after the tag exists"
                .to_owned(),
        );
    } else {
        lines.push(
            "build provenance is not verified for this release: the published set and its \
             digests still come from GitHub's signed release attestation, but nothing proves \
             which workflow run produced those bytes"
                .to_owned(),
        );
    }
    lines.push(format!(
        "local checks run on {} only; a green local run is not the CI platform matrix",
        plan.get("host")
            .and_then(Value::as_str)
            .unwrap_or("this host")
    ));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(publisher: &str, assets: &[&str]) -> Value {
        json!({
            "tag": "v1.0.0",
            "assets": assets,
            "checksum_file": "",
            "host": "linux",
            "settings": {"publisher": publisher, "workflow": ".github/workflows/release.yml",
                         "candidate_jobs": [], "require_provenance": true},
            "workflow_jobs": {"declared": {}, "unverified": ["build"], "optional": []},
        })
    }

    #[test]
    fn a_described_plan_carries_its_fingerprint_actions_and_caveats() {
        let value = plan("directory", &[]);
        let described = described_plan(&value);
        assert_eq!(described["plan_sha256"], canonical::fingerprint(&value));
        assert_eq!(described["tag"], "v1.0.0");
        assert_eq!(
            described["actions"][4],
            "export to the configured directory (needs --publish)"
        );
        assert_eq!(
            described["actions"][5],
            "publish the tag and notes with the selected adapter"
        );
        assert_eq!(described["caveats"].as_array().map(Vec::len), Some(3));
    }

    #[test]
    fn a_hosted_plan_names_what_ci_must_do() {
        let caveats = caveats(&plan("github-actions", &["tool-{version}.zip"]));
        assert!(caveats[0].starts_with("CI must publish exactly the 1 planned asset(s)"));
        assert!(
            caveats
                .iter()
                .any(|line| line.ends_with("expression names: build"))
        );
        assert!(
            caveats
                .iter()
                .any(|line| line.starts_with("CI must produce build-provenance"))
        );
        assert_eq!(
            caveats.last().map(String::as_str),
            Some("local checks run on linux only; a green local run is not the CI platform matrix")
        );
    }

    #[test]
    fn a_version_argument_names_its_tag() {
        assert_eq!(
            version_tag("v1.2.3").expect("tag"),
            ("1.2.3".to_owned(), "v1.2.3".to_owned())
        );
        assert_eq!(version_tag("1.2.3").expect("version").1, "v1.2.3");
        let error = version_tag("").expect_err("empty");
        assert_eq!(
            error.to_string(),
            "release version must be SemVer, optionally prefixed with v: invalid SemVer version: ''"
        );
    }

    #[test]
    fn notes_revisions_must_have_the_shape_a_republication_writes() {
        let sha = "a".repeat(40);
        let digest = "b".repeat(64);
        let good = json!([{"source": sha, "notes_sha256": digest, "previous_notes_sha256": digest,
                           "edited": true, "at": "2026-11-27T00:00:00+00:00", "tool_version": "0.37.0"}]);
        assert!(check_revisions(&good).is_ok());
        let mut extra = good.clone();
        extra[0]["more"] = 1.into();
        assert!(check_revisions(&extra).is_err());
        let mut short = good.clone();
        short[0]["notes_sha256"] = sha.into();
        assert!(check_revisions(&short).is_err());
        assert!(check_revisions(&json!({})).is_err());
    }
}
