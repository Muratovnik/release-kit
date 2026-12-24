//! The independent facts a receipt records, as `release status` and a failed run show
//! them, older receipts included (`release/feedback.py`): the tag, the publication, the
//! CI verdict and whether the release is accepted.

use std::path::Path;

use serde_json::{Value, json};

/// A string field of `state`, or `""`.
fn text<'a>(state: &'a Value, key: &str) -> &'a str {
    state.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Python's truthiness of an optional field.
fn present(state: &Value, key: &str) -> bool {
    match state.get(key) {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Number(number)) => number.as_f64() != Some(0.0),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(fields)) => !fields.is_empty(),
        Some(Value::Bool(true)) => true,
    }
}

fn publisher(state: &Value) -> Option<&str> {
    state
        .get("plan")
        .and_then(|plan| plan.get("settings"))
        .and_then(|settings| settings.get("publisher"))
        .and_then(Value::as_str)
}

/// The CI verdict; a receipt from before the verdict was recorded reads it from its CI
/// stage, and an unknown verdict is never taken for a pass.
pub fn ci_verdict(state: &Value) -> String {
    match state.get("ci_verdict") {
        Some(Value::String(verdict)) => verdict.clone(),
        Some(verdict) if !verdict.is_null() => verdict.to_string(),
        _ => {
            let stage = state
                .get("stages")
                .and_then(|stages| stages.get("ci"))
                .and_then(Value::as_str);
            if stage == Some("passed") {
                "passed"
            } else {
                "unknown"
            }
            .into()
        }
    }
}

/// `tag_state`, `publication_state`, `ci_verdict` and `acceptance`.
pub fn facts(state: &Value) -> Value {
    let publication = text(state, "publication");
    let ci = ci_verdict(state);
    let tag_state = if publisher(state) == Some("directory") && present(state, "tag_oid") {
        "local"
    } else if present(state, "pushed") {
        "pushed"
    } else if present(state, "tag_oid") {
        "local"
    } else {
        "absent"
    };
    let accepted = publication == "published"
        && text(state, "process_cleanup") != "unconfirmed"
        && text(state, "verification") == "passed"
        && (ci == "passed"
            || (ci == "not-required" && matches!(publisher(state), Some("directory" | "github"))));
    json!({
        "tag_state": tag_state,
        "publication_state": if publication == "not-pushed" { "absent" } else { publication },
        "ci_verdict": ci,
        "acceptance": if accepted { "accepted" } else { "incomplete" },
    })
}

fn accepted(state: &Value) -> bool {
    facts(state)["acceptance"] == "accepted"
}

/// The command that would carry the release on, if one would, in the checkout at `root`:
/// it may have moved since the receipt was written.
pub fn next_action(state: &Value, root: &Path) -> Option<Vec<String>> {
    if text(state, "process_cleanup") == "unconfirmed"
        || present(state, "outcome")
        || accepted(state)
    {
        return None;
    }
    let plan = state.get("plan")?;
    let tag = plan.get("tag").and_then(Value::as_str).unwrap_or_default();
    let root = &*root.to_string_lossy();
    let words = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect();
    if text(state, "publication") == "published" && text(state, "verification") != "passed" {
        return Some(words(&["relkit", "release", "verify", tag, "--root", root]));
    }
    // A failed check judged the commit: what follows is a fix or a rerun, and a person's
    // decision between them, not the same command again.
    if ci_verdict(state) == "failed" || state["branch_checks"]["verdict"] == "failed" {
        return None;
    }
    Some(words(&[
        "relkit",
        "release",
        "resume",
        tag,
        "--publish",
        "--root",
        root,
    ]))
}

/// One line of the facts, as the reference prints it.
pub fn summary(state: &Value) -> String {
    let value = facts(state);
    let field = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
    format!(
        "tag={}, publication={}, CI={}, artifacts={}, acceptance={}, cleanup={}",
        field("tag_state"),
        field("publication_state"),
        field("ci_verdict"),
        text(state, "verification"),
        field("acceptance"),
        text(state, "cleanup"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where the checkout is now; its receipts record where it was.
    const MOVED: &str = "/srv/moved";

    fn receipt(publisher: Option<&str>, fields: Value) -> Value {
        let mut state = json!({
            "publication": "published",
            "verification": "passed",
            "cleanup": "passed",
            "plan": {"tag": "v1.0.0", "root": "/srv/project", "settings": {}},
        });
        if let Some(publisher) = publisher {
            state["plan"]["settings"]["publisher"] = publisher.into();
        }
        for (key, value) in fields.as_object().expect("fields") {
            state[key] = value.clone();
        }
        state
    }

    #[test]
    fn a_verified_local_publication_needing_no_ci_is_accepted() {
        for publisher in ["directory", "github"] {
            let state = receipt(
                Some(publisher),
                json!({"ci_verdict": "not-required", "tag_oid": "a"}),
            );
            assert_eq!(facts(&state)["acceptance"], "accepted", "{publisher}");
            assert_eq!(next_action(&state, Path::new(MOVED)), None);
        }
        // An Actions release, or one whose receipt predates the publisher field, needs
        // its CI to have passed.
        for publisher in [Some("github-actions"), None] {
            let state = receipt(publisher, json!({"ci_verdict": "not-required"}));
            assert_eq!(facts(&state)["acceptance"], "incomplete", "{publisher:?}");
        }
    }

    #[test]
    fn an_old_receipt_reads_its_ci_verdict_from_its_stage() {
        let passed = receipt(None, json!({"stages": {"ci": "passed"}}));
        assert_eq!(facts(&passed)["ci_verdict"], "passed");
        assert_eq!(facts(&passed)["acceptance"], "accepted");
        let running = receipt(None, json!({"stages": {"ci": "running"}}));
        assert_eq!(facts(&running)["ci_verdict"], "unknown");
        assert_eq!(facts(&running)["acceptance"], "incomplete");
    }

    #[test]
    fn the_tag_state_of_a_directory_release_is_local_even_when_pushed() {
        let state = receipt(Some("directory"), json!({"tag_oid": "a", "pushed": true}));
        assert_eq!(facts(&state)["tag_state"], "local");
        let state = receipt(Some("github"), json!({"tag_oid": "a", "pushed": true}));
        assert_eq!(facts(&state)["tag_state"], "pushed");
        let state = receipt(Some("github"), json!({"publication": "not-pushed"}));
        assert_eq!(facts(&state)["tag_state"], "absent");
        assert_eq!(facts(&state)["publication_state"], "absent");
    }

    #[test]
    fn an_unfinished_release_names_its_next_command() {
        let unverified = receipt(Some("github"), json!({"verification": "failed"}));
        assert_eq!(
            next_action(&unverified, Path::new(MOVED))
                .expect("verify")
                .join(" "),
            "relkit release verify v1.0.0 --root /srv/moved"
        );
        let pending = receipt(
            Some("github"),
            json!({"publication": "draft", "ci_verdict": "pending"}),
        );
        assert_eq!(
            next_action(&pending, Path::new(MOVED))
                .expect("resume")
                .join(" "),
            "relkit release resume v1.0.0 --publish --root /srv/moved"
        );
        let failed = receipt(
            Some("github"),
            json!({"publication": "draft", "ci_verdict": "failed"}),
        );
        assert_eq!(next_action(&failed, Path::new(MOVED)), None);
        // A failed check on the check branch asks for a fix or a rerun first.
        for (verdict, resumes) in [("pending", true), ("failed", false)] {
            let checked = receipt(
                Some("github"),
                json!({"publication": "not-pushed", "ci_verdict": null,
                       "branch_checks": {"branch": "candidate", "verdict": verdict}}),
            );
            let next = next_action(&checked, Path::new(MOVED));
            assert_eq!(next.is_some(), resumes, "{verdict}");
        }
        let abandoned = receipt(
            Some("github"),
            json!({"publication": "draft", "outcome": {"status": "abandoned"}}),
        );
        assert_eq!(next_action(&abandoned, Path::new(MOVED)), None);
        assert_eq!(
            summary(&pending),
            "tag=absent, publication=draft, CI=pending, artifacts=passed, acceptance=incomplete, cleanup=passed"
        );
    }
}
