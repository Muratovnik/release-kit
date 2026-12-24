//! What GitHub Actions concluded on earlier pushes, said at the next one. A run ends long
//! after the push that started it, when nobody is waiting for it, so both ways of pushing
//! (the pre-push guard of a `git push` and the push of a release) read what the previous
//! runs of the pushed branch and of the tags left. Nothing here refuses a push.
//!
//! A run is red when a job of it failed. A run that was cancelled or timed out judged
//! nothing, and is said as such. Each attempt of a run is said once; the ones already said
//! are in `.git/relkit/ci-verdicts.json`. A private repository is passed over in silence.

use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};

use super::github::GitHub;
use super::repo::{Repo, github_repository};
use super::{Error, Result, shown};
use crate::storage;

/// How long one call may hold a push up.
const PATIENCE: Duration = Duration::from_secs(15);

/// What a run left for the reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Red,
    None,
}

/// Lines about the finished runs on `branches` and on the tags of the repository that
/// `remote` (a remote's name or a URL) pushes to: none when it is not on github.com, is
/// private, or has nothing new to say.
pub fn unread(repo: &Repo, remote: &str, branches: &[String]) -> Vec<String> {
    let url = repo
        .git(&["remote", "get-url", "--push", remote])
        .unwrap_or_else(|_| remote.to_owned());
    let Some(repository) = github_repository(url.trim()) else {
        return Vec::new();
    };
    let github = GitHub {
        timeout: PATIENCE,
        ..GitHub::new(repo, repository.to_owned())
    };
    read(&github, branches).unwrap_or_else(|_| {
        vec![format!(
            "the GitHub Actions runs of {repository} were not read; `gh run list --repo \
             {repository}` shows why"
        )]
    })
}

fn read(github: &GitHub, branches: &[String]) -> Result<Vec<String>> {
    let repo = github.repo;
    let runs = github.recent_runs()?;
    // The API says so in every run; without its word the repository counts as private.
    if runs
        .iter()
        .any(|run| run["repository"]["private"] != Value::Bool(false))
    {
        return Ok(Vec::new());
    }
    let tags = repo.local_tags()?;
    let on_pushed = |name: &str| {
        branches.iter().any(|branch| branch == name)
            || tags.contains_key(&format!("refs/tags/{name}"))
    };
    let record = record(repo);
    let said: BTreeSet<String> = record
        .as_ref()
        .ok()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut lines = Vec::new();
    let mut now_said = Vec::new();
    for run in unsettled(&runs, on_pushed) {
        let attempt = attempt(run);
        if said.contains(&attempt) {
            continue;
        }
        lines.push(line(github, run)?);
        now_said.push(attempt);
    }
    if let Ok(path) = record
        && !now_said.is_empty()
    {
        // Runs that left the listing are never asked about again.
        let listed: HashSet<String> = runs.iter().map(attempt).collect();
        let kept: BTreeSet<String> = said
            .into_iter()
            .filter(|attempt| listed.contains(attempt))
            .chain(now_said)
            .collect();
        // A record that cannot be written costs only a repeated line.
        let _ = storage::atomic_write(&path, "ci-verdicts-", json!(kept).to_string().as_bytes());
    }
    Ok(lines)
}

/// The runs of `runs`, newest first, that left a branch or tag `on_pushed` accepts without
/// a passing verdict: for each workflow and ref the newest failure no later success
/// settled, and its newest run when that one reached no verdict.
fn unsettled(runs: &[Value], on_pushed: impl Fn(&str) -> bool) -> Vec<&Value> {
    let mut newer = HashSet::new();
    let mut settled = HashSet::new();
    let mut found = Vec::new();
    for run in runs {
        let head = run["head_branch"].as_str().unwrap_or_default();
        let event = run["event"].as_str().unwrap_or_default();
        // A pull request's branch belongs to its author, whatever it is called.
        if event.starts_with("pull_request") || !on_pushed(head) {
            continue;
        }
        let line = (run["workflow_id"].as_u64(), head.to_owned());
        let newest = newer.insert(line.clone());
        if settled.contains(&line) || run["status"] != "completed" {
            continue;
        }
        match run["conclusion"].as_str() {
            Some("success") => drop(settled.insert(line)),
            Some("failure" | "startup_failure") => {
                found.push(run);
                settled.insert(line);
            }
            Some("cancelled" | "timed_out" | "stale" | "action_required") if newest => {
                found.push(run);
            }
            _ => {}
        }
    }
    found
}

/// What `run` concluded, by its jobs, with the command that shows why.
fn line(github: &GitHub, run: &Value) -> Result<String> {
    let jobs = github.jobs(&run["id"], &run["run_attempt"])?;
    let (verdict, names) = judged(run, &jobs);
    let said = match verdict {
        Verdict::Red => "is red",
        Verdict::None => "reached no verdict",
    };
    let named = match names.as_slice() {
        [] => shown(&run["conclusion"]),
        names => names.join(", "),
    };
    let workflow = shown(&run["path"]);
    let workflow = workflow.rsplit('/').next().unwrap_or_default();
    let sha: String = shown(&run["head_sha"]).chars().take(12).collect();
    Ok(format!(
        "GitHub Actions {said} on {} at {sha}: {workflow} ({named}); read it with `gh run view {} \
         --repo {} --log-failed`",
        shown(&run["head_branch"]),
        shown(&run["id"]),
        github.repository,
    ))
}

/// Whether `run` failed or judged nothing, and the jobs that say so. GitHub calls a run
/// failed also when its jobs only timed out.
fn judged(run: &Value, jobs: &[Value]) -> (Verdict, Vec<String>) {
    let ended = |conclusions: &[&str]| -> Vec<String> {
        jobs.iter()
            .filter(|job| {
                job["conclusion"]
                    .as_str()
                    .is_some_and(|conclusion| conclusions.contains(&conclusion))
            })
            .map(|job| format!("{}: {}", shown(&job["name"]), shown(&job["conclusion"])))
            .collect()
    };
    let failed = ended(&["failure", "startup_failure"]);
    let unjudged = ended(&["timed_out", "cancelled", "stale", "action_required"]);
    let failure = matches!(
        run["conclusion"].as_str(),
        Some("failure" | "startup_failure")
    );
    if !failed.is_empty() || (failure && unjudged.is_empty()) {
        (Verdict::Red, failed)
    } else {
        (Verdict::None, unjudged)
    }
}

fn attempt(run: &Value) -> String {
    format!("{}/{}", shown(&run["id"]), shown(&run["run_attempt"]))
}

/// Where the attempts already said are kept.
fn record(repo: &Repo) -> Result<PathBuf> {
    let service = storage::service_root(&repo.root, repo.cancel).map_err(Error::from)?;
    storage::inside(&repo.root, &service.join("ci-verdicts.json")).map_err(Error::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(id: u64, workflow: u64, head: &str, event: &str, ended: &str) -> Value {
        let running = ended == "in_progress";
        json!({
            "id": id, "workflow_id": workflow, "head_branch": head, "event": event,
            "status": if running { "in_progress" } else { "completed" },
            "conclusion": if running { Value::Null } else { ended.into() },
        })
    }

    #[test]
    fn a_later_success_settles_a_failure_and_a_running_run_does_not() {
        let push = |id, workflow, ended| run(id, workflow, "main", "push", ended);
        let runs = [
            push(9, 1, "in_progress"),
            push(8, 1, "cancelled"),
            push(7, 1, "failure"),
            push(6, 1, "failure"),
            push(5, 2, "success"),
            push(4, 2, "failure"),
            push(3, 3, "timed_out"),
            push(2, 3, "failure"),
            push(1, 4, "skipped"),
        ];
        let found: Vec<u64> = unsettled(&runs, |head| head == "main")
            .iter()
            .filter_map(|run| run["id"].as_u64())
            .collect();
        // 8 was replaced by the run in progress, and 7 stands for 6 before it.
        assert_eq!(found, [7, 3, 2]);
    }

    #[test]
    fn a_run_of_another_branch_or_of_a_pull_request_says_nothing() {
        let runs = [
            run(3, 1, "topic", "push", "failure"),
            run(2, 1, "main", "pull_request", "failure"),
            run(1, 1, "main", "schedule", "failure"),
        ];
        let found = unsettled(&runs, |head| head == "main");
        assert_eq!(found, [&runs[2]]);
    }

    #[test]
    fn a_run_is_red_only_by_a_job_that_failed() {
        let job = |conclusion: &str| json!({"name": conclusion, "conclusion": conclusion});
        for (conclusion, jobs, verdict) in [
            ("failure", vec!["success", "failure"], Verdict::Red),
            ("failure", vec!["timed_out", "failure"], Verdict::Red),
            ("failure", vec!["success", "timed_out"], Verdict::None),
            ("cancelled", vec!["failure", "cancelled"], Verdict::Red),
            ("cancelled", vec!["success", "cancelled"], Verdict::None),
            // A workflow GitHub cannot read has no jobs.
            ("startup_failure", vec![], Verdict::Red),
        ] {
            let jobs: Vec<Value> = jobs.into_iter().map(job).collect();
            let run = json!({"conclusion": conclusion});
            assert_eq!(judged(&run, &jobs).0, verdict, "{conclusion}: {jobs:?}");
        }
    }
}
