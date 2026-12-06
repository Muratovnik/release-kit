//! The hosted CI check held to the table the reference produced
//! (`hosted_ci.json`, written by the generator `tools/python_tables.py` of tag
//! `v1.0.0`), and the finding the scan reports.
//!
//! Each table check takes the implementation as a parameter, so a control can hand it a
//! plausible wrong one and see the table reject it.

use serde_json::Value;

use super::*;
use crate::text::tests::{Mismatches, flag, rows, text};

fn table() -> Value {
    serde_json::from_str(include_str!("../../../tests/python/hosted_ci.json"))
        .expect("hosted_ci.json")
}

fn workflow_mismatches(is_workflow: impl Fn(&str) -> bool) -> Mismatches {
    let mut mismatches = Mismatches::default();
    for case in rows(&table()["is_workflow"]) {
        let path = text(&case[0]);
        mismatches.compare(&path, is_workflow(&path), flag(&case[1]));
    }
    mismatches
}

fn guard_mismatches(is_guarded: impl Fn(&str) -> bool) -> Mismatches {
    let mut mismatches = Mismatches::default();
    for case in rows(&table()["is_guarded"]) {
        let condition = text(&case[0]);
        mismatches.compare(&condition, is_guarded(&condition), flag(&case[1]));
    }
    mismatches
}

fn jobs_mismatches(unguarded_jobs: impl Fn(&str) -> Vec<String>) -> Mismatches {
    let mut mismatches = Mismatches::default();
    for case in rows(&table()["unguarded_jobs"]) {
        let workflow = text(&case[0]);
        let expected: Vec<String> = rows(&case[1]).iter().map(text).collect();
        mismatches.compare(&workflow, unguarded_jobs(&workflow), expected);
    }
    mismatches
}

#[test]
fn workflow_paths_are_the_references() {
    workflow_mismatches(is_workflow).assert_none("is_workflow", 12);
}

#[test]
fn guards_are_the_references() {
    guard_mismatches(is_guarded).assert_none("is_guarded", 300);
}

#[test]
fn unguarded_jobs_are_the_references() {
    jobs_mismatches(unguarded_jobs).assert_none("unguarded_jobs", 300);
}

#[test]
fn the_table_reaches_every_problem_the_reference_reports() {
    let mut seen = [false; 4];
    for case in rows(&table()["unguarded_jobs"]) {
        for problem in rows(&case[1]).iter().map(text) {
            for (index, ending) in [
                "jobs cannot be read as a block mapping",
                "cannot be read as a block mapping",
                "takes its keys from a merge and cannot be verified",
                "can start in a private repository",
            ]
            .iter()
            .enumerate()
            {
                seen[index] |= if index == 0 {
                    problem == *ending
                } else {
                    problem.starts_with("job '") && problem.ends_with(ending)
                };
            }
        }
    }
    assert_eq!(seen, [true; 4]);
}

#[test]
fn the_tables_reject_plausible_wrong_readings() {
    // A guard that an `||` can bypass is no guard.
    let ignores_alternatives = |condition: &str| {
        let normalized = casefold(&remove_whitespace(condition)).into_owned();
        GUARD_CONJUNCTS
            .iter()
            .all(|conjunct| normalized.contains(conjunct))
    };
    assert!(guard_mismatches(ignores_alternatives).count(300) > 0);
    // A file below the workflows directory is not loaded by the host.
    let any_depth = |path: &str| path.starts_with(".github/workflows/") && path.ends_with(".yml");
    assert!(workflow_mismatches(any_depth).count(12) > 0);
    // A job whose keys come from a merge cannot be verified, even when it has an `if`
    // elsewhere in the file.
    let trusts_merges = |workflow: &str| {
        unguarded_jobs(workflow)
            .into_iter()
            .filter(|problem| !problem.contains("merge"))
            .collect()
    };
    assert!(jobs_mismatches(trusts_merges).count(300) > 0);
}

#[test]
fn the_finding_names_each_unguarded_job_of_a_loaded_workflow() {
    let workflow = b"on: push\njobs:\n  build:\n    runs-on: x\n  test:\n    if: always()\n";
    let mode = Some(HostedCi::PublicOnly);
    assert_eq!(
        finding(".github/workflows/ci.yml", workflow, mode).as_deref(),
        Some(
            "job 'build' can start in a private repository; \
             job 'test' can start in a private repository"
        )
    );
    // Without the mode, outside the workflows directory and for a guarded workflow there
    // is nothing to report.
    assert_eq!(finding(".github/workflows/ci.yml", workflow, None), None);
    assert_eq!(finding(".github/workflows/x/ci.yml", workflow, mode), None);
    let guarded = b"jobs:\n  build:\n    if: ${{ github.event.repository && !github.event.repository.private }}\n";
    assert_eq!(finding(".github/workflows/ci.yml", guarded, mode), None);
}
