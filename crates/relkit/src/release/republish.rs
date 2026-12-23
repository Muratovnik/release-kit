//! `release notes`: republishing the notes of a published release from a later
//! committed changelog (`release/republish.py`).
//!
//! A release's notes start as the changelog entry at its tag commit. A maintainer who
//! rewrites that entry afterwards commits it and runs `release notes VERSION --publish`:
//! the hosted body is replaced, read back, and the receipt records a revision naming the
//! commit the entry came from. `release verify` then expects the entry at that commit,
//! extracted again from Git, so a body changed without a recorded revision still fails.
//!
//! A revision is recorded beside the plan, in `notes_revisions`, never inside it: the
//! plan is what the tag signs.

use std::path::Path;

use serde_json::{Map, Value, json};

use super::lock;
use super::plan::notes_at;
use super::publication::body_text;
use super::repo::Repo;
use super::scratch::Scratch;
use super::state::{self, Layout, save, validate_saved_plan};
use super::{
    Error, Published, Publisher, Request, Result, refused, require_native_layout, saved, say,
    shown, tagged, utc_now, versions,
};
use crate::canonical;
use crate::config::CONFIG_NAME;
use crate::output::{Report, VERSION};
use crate::storage;
use crate::text::unicode::casefold;

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// The first twelve characters of an object name, as a message shows it.
fn short(name: &str) -> &str {
    name.get(..12).unwrap_or(name)
}

/// The fingerprint of notes as a receipt records it.
fn fingerprint(notes: &str) -> String {
    canonical::fingerprint(&Value::from(notes))
}

/// The entry for the planned version in the changelog committed at `commit`, held to
/// the checks publication applied at the tag: the `[changelog]` profile committed at
/// `commit`, the saved release settings and the release's own commit range.
pub fn entry_at(repo: &Repo, plan: &Value, commit: &str) -> Result<String> {
    let (sha, tag, version) = (
        text(&plan["sha"]),
        text(&plan["tag"]),
        text(&plan["version"]),
    );
    if !repo.ancestor(sha, commit)? {
        return Err(refused(format!(
            "{} does not descend from the {tag} commit {}; republish notes from a commit that \
             contains the release",
            short(commit),
            short(sha)
        )));
    }
    let release = saved::from_plan(&plan["settings"])?.release;
    let changelog = saved::changelog_of(&repo.source(commit, CONFIG_NAME)?)?;
    let previous = plan.get("previous").filter(|previous| !previous.is_null());
    let notes = notes_at(
        repo, &changelog, &release, version, tag, sha, previous, commit,
    )?;
    versions::check_carried_changes(
        repo,
        &repo.source(commit, &release.changelog)?,
        &notes,
        version,
        previous,
    )?;
    Ok(notes)
}

/// The body a verified publication of the receipt `state` must carry: the plan's entry
/// while no revision is recorded; with one, the entry at the latest revision's commit,
/// extracted again from Git and required to have the fingerprint the revision recorded.
pub fn expected_notes(repo: &Repo, state: &Value) -> Result<String> {
    let latest = state
        .get("notes_revisions")
        .and_then(Value::as_array)
        .and_then(|revisions| revisions.last());
    let Some(latest) = latest else {
        return Ok(text(&state["plan"]["notes"]).to_owned());
    };
    let source = text(&latest["source"]);
    let notes = entry_at(repo, &state["plan"], source)?;
    if latest["notes_sha256"] != fingerprint(&notes) {
        return Err(refused(format!(
            "the changelog entry at {} differs from the notes revision recorded for it; the \
             receipt and the repository disagree",
            short(source)
        )));
    }
    Ok(notes)
}

/// The fingerprint of the notes the receipt accounts for now.
fn recorded_sha256(state: &Value) -> String {
    match state
        .get("notes_revisions")
        .and_then(Value::as_array)
        .and_then(|revisions| revisions.last())
    {
        Some(latest) => text(&latest["notes_sha256"]).to_owned(),
        None => canonical::fingerprint(&state["plan"]["notes"]),
    }
}

/// The release the receipt `state` records, read again by its recorded id from the
/// repository it was published in.
fn published(repo: &Repo, store: &Publisher, state: &Value) -> Result<Published> {
    let plan = &state["plan"];
    let release = saved::from_plan(&plan["settings"])?.release;
    repo.remote_identity(&release.remote, &release.repository)?;
    let (identity, name) = store.described()?;
    if identity != plan["repository_id"] || casefold(&name) != casefold(&release.repository) {
        return Err(refused(
            "repository identity changed since the release was published",
        ));
    }
    let tag = text(&plan["tag"]);
    let identifier = state.get("release_id").unwrap_or(&Value::Null);
    let found = if versions::truthy(identifier) {
        store.release_by_id(identifier)?
    } else {
        None
    };
    match found {
        Some(found) if found.id == *identifier && found.tag_name == tag && !found.draft => {
            Ok(found)
        }
        _ => Err(refused(format!(
            "the release recorded for {tag} is no longer published under its recorded id; \
             inspect it on the hosting side"
        ))),
    }
}

/// Plan, or with `publish` perform, republishing the notes of the release the receipt
/// `state` at `path` records, and return what `data.notes` reports. A revision is
/// recorded only once the hosted body reads back as the committed entry.
pub fn notes(
    repo: &Repo,
    store: &Publisher,
    state: &mut Value,
    path: &Path,
    publish: bool,
) -> Result<Value> {
    let plan = state["plan"].clone();
    let tag = text(&plan["tag"]);
    if let Some(outcome) = state
        .get("outcome")
        .filter(|outcome| versions::truthy(outcome))
    {
        return Err(refused(format!(
            "{tag} was recorded as {} at {}",
            shown(outcome.get("status").unwrap_or(&Value::Null)),
            shown(outcome.get("at").unwrap_or(&Value::Null))
        )));
    }
    if state["publication"] != "published" {
        return Err(refused(format!(
            "the receipt for {tag} records publication '{}'; notes are republished only for a \
             release this checkout published (finish it with release resume first)",
            text(&state["publication"])
        )));
    }
    let Publisher::GitHub(github) = store else {
        return Err(refused(
            "the directory publisher never rewrites a publication, notes included; its \
             manifest identifies the release, so publish a new version instead",
        ));
    };
    let relative = saved::from_plan(&plan["settings"])?.release.changelog;
    let head = repo.git(&["rev-parse", "HEAD"])?;
    let literal = format!(":(literal){relative}");
    let changed = repo.git(&[
        "status",
        "--porcelain=v1",
        "--untracked-files=all",
        "--",
        &literal,
    ])?;
    if !changed.is_empty() {
        return Err(refused(format!(
            "{relative} has uncommitted changes; commit the rewritten entry, then run again"
        )));
    }
    let entry = entry_at(repo, &plan, &head)?;
    let release = published(repo, store, state)?;
    let hosted = body_text(store, &release);
    let entry_sha256 = fingerprint(&entry);
    let mut data = Map::new();
    for (key, value) in [
        ("tag", json!(tag)),
        ("release_id", release.id.clone()),
        ("source", json!(head)),
        ("changelog", json!(relative)),
        ("notes", json!(entry)),
        ("notes_sha256", json!(entry_sha256)),
        ("hosted_notes_sha256", json!(fingerprint(&hosted))),
        ("differs", json!(hosted != entry)),
        ("recorded", json!(recorded_sha256(state) == entry_sha256)),
        ("edited", json!(false)),
        ("revision", Value::Null),
    ] {
        data.insert(key.to_owned(), value);
    }
    if !publish {
        return Ok(Value::Object(data));
    }
    if hosted != entry {
        let identifier = release
            .id
            .as_u64()
            .ok_or_else(|| refused("malformed saved release id"))?;
        // The request file is the workspace's only content, and the edit removes it; the
        // emptied workspace then goes with it.
        let workspace = Scratch::create(repo, "notes-")?;
        let edited = github.edit_notes(identifier, &entry, workspace.path());
        workspace.finish(
            edited.is_err(),
            matches!(edited, Err(Error::CleanupUnconfirmed(_))),
        );
        if let Err(Error::Pending(_)) = edited {
            // The timeout's own hint names `release resume`, which does not reconcile a
            // notes edit: this command reads the release back itself.
            return Err(Error::Pending(format!(
                "editing the notes of {tag} timed out and may have reached the host; run \
                 `relkit release notes {tag} --publish` again, which reads the release back, \
                 edits it only if it still differs and records the revision"
            )));
        }
        edited?;
        data.insert("edited".into(), true.into());
    }
    let observed = published(repo, store, state)?;
    if body_text(store, &observed) != entry {
        return Err(refused(format!(
            "the hosted notes of {tag} differ from the committed entry after the edit; inspect \
             the release, then run release notes again"
        )));
    }
    if data["recorded"] == false {
        let revision = json!({
            "source": head,
            "notes_sha256": entry_sha256,
            "previous_notes_sha256": data["hosted_notes_sha256"],
            "edited": data["edited"],
            "at": utc_now(),
            "tool_version": VERSION,
        });
        record_revision(state, revision.clone());
        save(path, state)?;
        data.insert("revision".into(), revision);
        data.insert("recorded".into(), true.into());
    }
    Ok(Value::Object(data))
}

/// Append `revision` to the receipt's notes revisions, the list started when it has none.
fn record_revision(state: &mut Value, revision: Value) {
    match state
        .get_mut("notes_revisions")
        .and_then(Value::as_array_mut)
    {
        Some(revisions) => revisions.push(revision),
        None => state["notes_revisions"] = json!([revision]),
    }
}

/// `release notes`: show, or with `--publish` perform under the release lock, the
/// republication of a published release's notes from the changelog committed at HEAD.
pub fn run(
    request: &Request,
    repo: &Repo,
    report: &mut Report,
    held: &mut Option<lock::Lock>,
) -> Result<()> {
    let tag = tagged(request)?;
    if !request.plan_hash.is_empty() || request.no_download {
        return Err(refused(
            "release notes accepts only --publish, --root and --json",
        ));
    }
    if request.publish {
        require_native_layout(request, repo)?;
    }
    let path = storage::checked(&state::receipt_path(repo, &tag)?)?;
    if !path.is_file() {
        return Err(refused(format!(
            "no release receipt for {tag} in this checkout ({}); notes are republished only \
             for a release this checkout published",
            path.display()
        )));
    }
    if request.publish {
        *held = Some(lock::acquire(repo, &tag)?);
    }
    let mut saved = state::read_state(repo, &path, &tag, false)?;
    validate_saved_plan(repo, &saved["plan"], Layout::AsRecorded)?;
    let settings = saved::from_plan(&saved["plan"]["settings"])?;
    let store = Publisher::new(repo, &settings.release)?;
    let mut data = notes(repo, &store, &mut saved, &path, request.publish)?;
    data["receipt"] = path.to_string_lossy().into_owned().into();
    let line = |line: &str| say(request, line);
    if request.publish {
        let edited = if data["edited"] == true {
            "replaced and read back"
        } else {
            "already published"
        };
        let recorded = if data["revision"].is_null() {
            "; no new revision to record".to_owned()
        } else {
            format!(
                "; revision from {} recorded in {}",
                text(&data["source"]),
                path.display()
            )
        };
        line(&format!(
            "relkit release: notes of {tag} {edited}{recorded}"
        ));
    } else {
        let compared = if data["differs"] == true {
            "differ from the hosted body; release notes --publish replaces it"
        } else {
            "already equal the hosted body"
        };
        let recorded = if data["recorded"] == true {
            ""
        } else {
            "; a revision would be recorded"
        };
        line(&format!(
            "relkit release: notes of {tag} (release {}) from {} at {}: {compared}{recorded}",
            shown(&data["release_id"]),
            text(&data["changelog"]),
            text(&data["source"])
        ));
        line(&format!(
            "  Hosted notes SHA-256: {}",
            text(&data["hosted_notes_sha256"])
        ));
        line(&format!("  Entry SHA-256: {}", text(&data["notes_sha256"])));
        if !request.json {
            line(text(&data["notes"]));
        }
        line("relkit release: plan only; the hosted release and the receipt are unchanged");
    }
    report.data.insert("notes".into(), data);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn revision(sha256: &str) -> Value {
        json!({"source": "a".repeat(40), "notes_sha256": sha256,
               "previous_notes_sha256": "b".repeat(64), "edited": true,
               "at": "2026-01-01T00:00:00+00:00", "tool_version": VERSION})
    }

    #[test]
    fn a_revision_is_appended_beside_the_plan_and_the_latest_is_what_is_recorded() {
        let mut state = json!({"plan": {"notes": "one"}});
        assert_eq!(recorded_sha256(&state), fingerprint("one"));
        let plan = state["plan"].clone();
        record_revision(&mut state, revision(&"c".repeat(64)));
        record_revision(&mut state, revision(&"d".repeat(64)));
        assert_eq!(state["plan"], plan, "the plan the tag signs is unchanged");
        assert_eq!(state["notes_revisions"].as_array().map(Vec::len), Some(2));
        assert_eq!(recorded_sha256(&state), "d".repeat(64));
    }

    #[test]
    fn an_edit_that_timed_out_names_this_command_again_and_records_no_revision() {
        use crate::process::{RunError, stand_in};
        let directory = tempfile::tempdir().expect("directory");
        let cancel = crate::process::Cancel::new();
        let repo = Repo::new(
            dunce::canonicalize(directory.path()).expect("canonical"),
            &cancel,
        );
        repo.git(&["init", "-q"]).expect("init");
        repo.git(&[
            "remote",
            "add",
            "origin",
            "https://github.com/example/project.git",
        ])
        .expect("remote");
        let write = |name: &str, text: &str| {
            std::fs::write(repo.root.join(name), text).expect("write");
        };
        write("relkit.toml", "[changelog]\nprofile = \"strict\"\n");
        write("CHANGELOG.md", "## [1.0.0]\n\n- Rewritten.\n");
        repo.git(&["add", "-A"]).expect("add");
        repo.git(&[
            "-c",
            "user.name=Example",
            "-c",
            "user.email=dev@example.invalid",
            "commit",
            "-qm",
            "docs: rewrite",
        ])
        .expect("commit");
        let mut state = json!({
            "publication": "published",
            "release_id": 1,
            "plan": {
                "tag": "v1.0.0",
                "version": "1.0.0",
                "sha": repo.git(&["rev-parse", "HEAD"]).expect("commit"),
                "previous": null,
                "repository_id": 4242,
                "notes": "## [1.0.0]\n\n- First.",
                "settings": {
                    "publisher": "github",
                    "repository": "example/project",
                    "version_file": "VERSION",
                    "version_pattern": "^([0-9]+[.][0-9]+[.][0-9]+)$",
                    "assets": [],
                    "checks": [["check"]],
                    "smoke": [["smoke"]],
                    "smoke_platforms": ["linux"],
                },
            },
        });
        let settings = saved::from_plan(&state["plan"]["settings"]).expect("settings");
        let store = Publisher::new(&repo, &settings.release).expect("publisher");
        let before = state.clone();
        let receipt = repo.root.join("state.json");
        // The repository and the release answer; the edit is the third call.
        let _ends = stand_in::ends(
            "gh",
            "api",
            [
                stand_in::succeeds(r#"{"id": 4242, "full_name": "example/project"}"#),
                stand_in::succeeds(
                    r#"{"id": 1, "tag_name": "v1.0.0", "draft": false, "prerelease": false,
                        "body": "First."}"#,
                ),
                Err(RunError::TimedOut),
            ],
        );

        let outcome = notes(&repo, &store, &mut state, &receipt, true);

        let Err(Error::Pending(message)) = outcome else {
            panic!("expected pending work, got {outcome:?}");
        };
        assert!(
            message.contains("run `relkit release notes v1.0.0 --publish` again"),
            "{message}"
        );
        assert!(!message.contains("release resume"), "{message}");
        assert_eq!(state, before);
        assert!(!receipt.exists());
    }

    #[test]
    fn without_a_revision_verify_expects_the_plans_own_entry() {
        let cancel = crate::process::Cancel::new();
        // No Git is asked: the plan's notes are the answer.
        let repo = Repo::new(std::path::PathBuf::from("/nonexistent"), &cancel);
        let state = json!({"plan": {"notes": "the entry"}});
        assert_eq!(expected_notes(&repo, &state).expect("notes"), "the entry");
        let state = json!({"plan": {"notes": "the entry"}, "notes_revisions": []});
        assert_eq!(expected_notes(&repo, &state).expect("notes"), "the entry");
    }
}
