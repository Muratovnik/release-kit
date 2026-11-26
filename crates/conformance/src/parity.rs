//! Parity of two relkit implementations: one run's result reduced to what both must
//! agree on, and the differences between two such results.
//!
//! What is kept: the process exit, the envelope `status`, `data.scope`, the engines'
//! native exit codes, the multisets of error and warning codes, and the multiset of
//! findings as (source, kind, path, line). What is dropped, because `docs/cli-json.md`
//! does not make it a stable identifier or because it differs between two correct
//! runs: message wording, ordering, `tool_version`, `root`, `command`, `next_action`,
//! `data.timing` and every other `data` field, and stderr.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use crate::matching::Normaliser;

/// One finding as both implementations must report it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Finding {
    /// Where the envelope carries it: `error` (a `check_failed` error), `exposure`
    /// (`data.exposure.new`), `baselined`, `stale`, `unreadable` or `published`
    /// (`data.already_published.findings`, once per counted occurrence).
    pub source: String,
    /// The finding kind; `unparsed` for a `check_failed` message that does not end in
    /// one, which is then compared by its count alone.
    pub kind: String,
    /// The path or subject, with the repository root written as `${root}`.
    pub path: Option<String>,
    /// The one-based line, when the error names one.
    pub line: Option<u64>,
}

/// One run's result, reduced to what two correct implementations agree on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Outcome {
    pub exit: i32,
    /// Whether stdout was exactly one JSON object and a newline.
    pub envelope: bool,
    pub status: Option<String>,
    pub scope: Option<String>,
    pub engines: BTreeMap<String, Option<i64>>,
    pub errors: BTreeMap<String, usize>,
    pub warnings: BTreeMap<String, usize>,
    /// Sorted, duplicates kept: a multiset.
    pub findings: Vec<Finding>,
}

/// Reduce one run's exit code and stdout to its [`Outcome`].
pub fn normalise(exit: i32, stdout: &str, paths: &Normaliser) -> Outcome {
    let mut outcome = Outcome {
        exit,
        envelope: false,
        status: None,
        scope: None,
        engines: BTreeMap::new(),
        errors: BTreeMap::new(),
        warnings: BTreeMap::new(),
        findings: Vec::new(),
    };
    let envelope = match serde_json::from_str::<Value>(stdout) {
        Ok(value @ Value::Object(_)) if stdout.ends_with('\n') => value,
        _ => return outcome,
    };
    outcome.envelope = true;
    outcome.status = envelope["status"].as_str().map(str::to_owned);
    let data = &envelope["data"];
    outcome.scope = data["scope"].as_str().map(str::to_owned);
    if let Some(engines) = data["engines"].as_object() {
        for (name, code) in engines {
            outcome.engines.insert(name.clone(), code.as_i64());
        }
    }
    let path = |value: &Value| value.as_str().map(|text| paths.text(text));
    for error in items(&envelope["errors"]) {
        let code = error["code"].as_str().unwrap_or("").to_owned();
        if code == "check_failed" {
            let message = error["message"].as_str().unwrap_or("");
            let (subject, kind) = match split_finding(message) {
                Some((subject, kind)) => (Some(paths.text(subject)), kind.to_owned()),
                None => (None, "unparsed".to_owned()),
            };
            outcome.findings.push(Finding {
                source: "error".to_owned(),
                kind,
                path: path(&error["path"]).or(subject),
                line: error["line"].as_u64(),
            });
        }
        *outcome.errors.entry(code).or_default() += 1;
    }
    for warning in items(&envelope["warnings"]) {
        let code = warning["code"].as_str().unwrap_or("").to_owned();
        *outcome.warnings.entry(code).or_default() += 1;
    }
    let exposure = &data["exposure"];
    for source in ["new", "baselined"] {
        for finding in items(&exposure[source]) {
            outcome.findings.push(Finding {
                source: if source == "new" { "exposure" } else { source }.to_owned(),
                kind: finding["kind"].as_str().unwrap_or("").to_owned(),
                path: path(&finding["path"]),
                line: None,
            });
        }
    }
    for source in ["stale", "unreadable"] {
        for entry in items(&exposure[source]) {
            outcome.findings.push(Finding {
                source: source.to_owned(),
                kind: source.to_owned(),
                path: path(entry),
                line: None,
            });
        }
    }
    for finding in items(&data["already_published"]["findings"]) {
        let count = finding["count"].as_u64().unwrap_or(1);
        for _ in 0..count {
            outcome.findings.push(Finding {
                source: "published".to_owned(),
                kind: finding["kind"].as_str().unwrap_or("").to_owned(),
                path: path(&finding["subject"]),
                line: None,
            });
        }
    }
    outcome.findings.sort();
    outcome
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// Split a finding message, `SUBJECT: KIND` or `SUBJECT: KIND (DETAIL)`, at the last
/// `: ` that a kind follows. A kind is lowercase letters, digits and hyphens.
pub fn split_finding(message: &str) -> Option<(&str, &str)> {
    let mut end = message.len();
    while let Some(position) = message[..end].rfind(": ") {
        let rest = &message[position + 2..];
        let kind_end = rest
            .find(|character: char| {
                !(character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-')
            })
            .unwrap_or(rest.len());
        let (kind, tail) = rest.split_at(kind_end);
        let starts = kind.starts_with(|character: char| character.is_ascii_lowercase());
        if starts && (tail.is_empty() || (tail.starts_with(" (") && tail.ends_with(')'))) {
            return Some((&message[..position], kind));
        }
        end = position;
    }
    None
}

/// Every way `right` differs from `left`, one line each; empty when they agree.
pub fn differences(left: &Outcome, right: &Outcome) -> Vec<String> {
    let mut found = Vec::new();
    if left.exit != right.exit {
        found.push(format!(
            "exit code: left {}, right {}",
            left.exit, right.exit
        ));
    }
    if left.envelope != right.envelope {
        found.push(format!(
            "envelope: left {}, right {}",
            describe_envelope(left.envelope),
            describe_envelope(right.envelope)
        ));
    }
    for (name, left_value, right_value) in [
        ("status", &left.status, &right.status),
        ("data.scope", &left.scope, &right.scope),
    ] {
        if left_value != right_value {
            found.push(format!(
                "{name}: left {left_value:?}, right {right_value:?}"
            ));
        }
    }
    if left.engines != right.engines {
        found.push(format!(
            "data.engines: left {:?}, right {:?}",
            left.engines, right.engines
        ));
    }
    for (name, left_codes, right_codes) in [
        ("error code", &left.errors, &right.errors),
        ("warning code", &left.warnings, &right.warnings),
    ] {
        compare_counts(name, left_codes, right_codes, &mut found);
    }
    compare_counts(
        "finding",
        &count(&left.findings),
        &count(&right.findings),
        &mut found,
    );
    found
}

fn describe_envelope(valid: bool) -> &'static str {
    if valid {
        "one JSON object"
    } else {
        "not one JSON object and a newline"
    }
}

fn count<T: Ord + Clone>(items: &[T]) -> BTreeMap<T, usize> {
    let mut counts = BTreeMap::new();
    for item in items {
        *counts.entry(item.clone()).or_default() += 1;
    }
    counts
}

fn compare_counts<T: Ord + std::fmt::Debug>(
    name: &str,
    left: &BTreeMap<T, usize>,
    right: &BTreeMap<T, usize>,
    found: &mut Vec<String>,
) {
    for (item, &left_count) in left {
        let right_count = right.get(item).copied().unwrap_or(0);
        if left_count > right_count {
            found.push(format!(
                "{name} only on the left ({}x): {item:?}",
                left_count - right_count
            ));
        }
    }
    for (item, &right_count) in right {
        let left_count = left.get(item).copied().unwrap_or(0);
        if right_count > left_count {
            found.push(format!(
                "{name} only on the right ({}x): {item:?}",
                right_count - left_count
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn root() -> &'static str {
        if cfg!(windows) {
            "C:\\work\\example"
        } else {
            "/work/example"
        }
    }

    fn outcome(exit: i32, envelope: Value) -> Outcome {
        let normaliser = Normaliser::new(&[("root", Path::new(root()))]);
        normalise(exit, &format!("{envelope}\n"), &normaliser)
    }

    fn failed(errors: Value, exposure: Value) -> Value {
        json!({
            "schema_version": 1, "tool_version": "1.0.0", "command": ["audit"],
            "root": root(), "status": "failed", "exit_code": 1,
            "data": {"scope": "worktree", "engines": {"betterleaks": 0, "lychee": null},
                     "exposure": exposure, "timing": {"elapsed_seconds": 1.5}},
            "errors": errors, "warnings": [{"code": "commit_guard", "message": "missing"}],
            "next_action": null,
        })
    }

    fn two_findings_in(order: [usize; 2]) -> Value {
        let errors = [
            json!({"code": "check_failed", "message": "docs/a.md: private-value"}),
            json!({"code": "check_failed", "message": "notes.md: personal-data (an address)"}),
        ];
        let new = [
            json!({"path": "docs/a.md", "kind": "private-value", "detail": ""}),
            json!({"path": "notes.md", "kind": "personal-data", "detail": "an address"}),
        ];
        failed(
            json!([errors[order[0]], errors[order[1]]]),
            json!({"new": [new[order[0]], new[order[1]]], "baselined": [], "stale": [],
                   "unreadable": [], "excluded": []}),
        )
    }

    #[test]
    fn the_same_findings_in_another_order_are_no_difference() {
        let left = outcome(1, two_findings_in([0, 1]));
        let right = outcome(1, two_findings_in([1, 0]));
        assert_eq!(differences(&left, &right), Vec::<String>::new());
        // Each finding is counted from the error and from the structured exposure data.
        assert_eq!(left.findings.len(), 4);
    }

    #[test]
    fn wording_timing_version_and_root_are_not_compared() {
        let left = outcome(1, two_findings_in([0, 1]));
        let mut changed = two_findings_in([0, 1]);
        changed["tool_version"] = json!("2.0.0");
        changed["root"] = json!("/elsewhere");
        changed["data"]["timing"] = json!({"elapsed_seconds": 99.0});
        changed["data"]["exposure"]["new"][1]["detail"] = json!("worded differently");
        changed["errors"][1]["message"] = json!("notes.md: personal-data (worded differently)");
        changed["warnings"][0]["message"] = json!("another wording");
        assert_eq!(
            differences(&left, &outcome(1, changed)),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_missing_finding_is_a_difference_on_the_side_that_has_it() {
        let left = outcome(1, two_findings_in([0, 1]));
        let mut fewer = two_findings_in([0, 1]);
        fewer["errors"].as_array_mut().unwrap().pop();
        let found = differences(&left, &outcome(1, fewer));
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].starts_with("error code only on the left (1x): \"check_failed\""));
        assert!(found[1].starts_with("finding only on the left (1x)"));
        assert!(found[1].contains("personal-data"), "{found:?}");
    }

    #[test]
    fn an_extra_finding_is_a_difference_on_the_right() {
        let left = outcome(1, two_findings_in([0, 1]));
        let mut more = two_findings_in([0, 1]);
        more["data"]["exposure"]["baselined"] =
            json!([{"path": "old.md", "kind": "home-directory", "detail": ""}]);
        let found = differences(&left, &outcome(1, more));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("finding only on the right (1x)"));
        assert!(found[0].contains("baselined") && found[0].contains("old.md"));
    }

    #[test]
    fn the_same_finding_twice_is_not_the_same_as_once() {
        let once = outcome(1, two_findings_in([0, 1]));
        let mut twice = two_findings_in([0, 1]);
        twice["errors"].as_array_mut().unwrap().push(json!(
            {"code": "check_failed", "message": "docs/a.md: private-value"}
        ));
        let found = differences(&once, &outcome(1, twice));
        assert!(
            found
                .iter()
                .any(|line| line.starts_with("finding only on the right (1x)")),
            "{found:?}"
        );
    }

    #[test]
    fn a_different_exit_code_and_status_are_differences() {
        let left = outcome(1, two_findings_in([0, 1]));
        let mut passed = two_findings_in([0, 1]);
        passed["status"] = json!("ok");
        passed["exit_code"] = json!(0);
        let found = differences(&left, &outcome(0, passed));
        assert_eq!(found[0], "exit code: left 1, right 0");
        assert_eq!(
            found[1],
            "status: left Some(\"failed\"), right Some(\"ok\")"
        );
    }

    #[test]
    fn a_missing_envelope_differs_from_a_valid_one() {
        let left = outcome(1, two_findings_in([0, 1]));
        let normaliser = Normaliser::new(&[("root", Path::new(root()))]);
        let broken = normalise(1, "Traceback (most recent call last):\n", &normaliser);
        assert!(!broken.envelope);
        let found = differences(&left, &broken);
        assert!(
            found
                .iter()
                .any(|line| line.starts_with("envelope: left one JSON object")),
            "{found:?}"
        );
    }

    #[test]
    fn engine_codes_scope_and_warning_codes_are_compared() {
        let left = outcome(1, two_findings_in([0, 1]));
        let mut other = two_findings_in([0, 1]);
        other["data"]["engines"]["betterleaks"] = json!(10);
        other["data"]["scope"] = json!("history");
        other["warnings"] = json!([]);
        let found = differences(&left, &outcome(1, other));
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found[0].starts_with("data.scope"));
        assert!(found[1].starts_with("data.engines"));
        assert!(found[2].starts_with("warning code only on the left"));
    }

    #[test]
    fn published_findings_count_once_per_occurrence() {
        let mut envelope = two_findings_in([0, 1]);
        envelope["data"]["already_published"] = json!({"remote": "origin", "commits": 3,
            "findings": [{"subject": "commit message", "kind": "private-value", "count": 2}]});
        let twice = outcome(1, envelope.clone());
        envelope["data"]["already_published"]["findings"][0]["count"] = json!(1);
        let found = differences(&twice, &outcome(1, envelope));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("finding only on the left (1x)"));
    }

    #[test]
    fn the_root_in_a_finding_subject_becomes_a_placeholder() {
        let separator = std::path::MAIN_SEPARATOR;
        let message = format!("{}{separator}docs{separator}a.md: private-value", root());
        let envelope = failed(
            json!([{"code": "check_failed", "message": message}]),
            json!({}),
        );
        let result = outcome(1, envelope);
        assert_eq!(
            result.findings[0].path.as_deref(),
            Some("${root}/docs/a.md")
        );
    }

    #[test]
    fn a_structured_error_location_wins_over_the_message() {
        let envelope = failed(
            json!([{"code": "check_failed", "message": "anything: private-value",
                    "path": "docs/a.md", "line": 7}]),
            json!({}),
        );
        let finding = &outcome(1, envelope).findings[0];
        assert_eq!(finding.path.as_deref(), Some("docs/a.md"));
        assert_eq!(finding.line, Some(7));
        assert_eq!(finding.kind, "private-value");
    }

    #[test]
    fn finding_messages_split_at_the_last_kind() {
        let cases = [
            (
                "docs/a.md: private-value",
                Some(("docs/a.md", "private-value")),
            ),
            (
                "history 0123456789ab: commit-metadata: personal-data",
                Some(("history 0123456789ab: commit-metadata", "personal-data")),
            ),
            (
                "history blob 0123456789ab:a.md: private-value (in a line: x)",
                Some(("history blob 0123456789ab:a.md", "private-value")),
            ),
            ("Betterleaks failed", None),
            (
                "history tag identity is not allowed: Example <a@example.invalid>",
                None,
            ),
        ];
        for (message, expected) in cases {
            assert_eq!(split_finding(message), expected, "{message}");
        }
    }
}
