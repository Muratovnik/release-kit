//! The checks of the release commit on a branch of its own, `release.check_branch`.
//!
//! A protected publication branch takes only a commit whose required checks passed, and
//! the release commit is on no remote branch until it is published. So the run pushes it
//! to the check branch first and waits for `release.check_jobs`, before the tag exists.
//! Checks of the commit that passed earlier, or still run, count: the remote is asked
//! before anything is pushed, which is also how a resume continues.
//!
//! The branch belongs to these checks. Another commit left on it is replaced, and once
//! the publication branch holds the release commit the branch is removed.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::actions::{job_matches, pause};
use super::checks::Runner;
use super::github::GitHub;
use super::publication::stage;
use super::repo::TIMEOUT;
use super::state::save;
use super::{Error, Result, refused, shown};
use crate::config::Release;

/// The stage, as the receipt records it.
pub const STAGE: &str = "branch-checks";

/// The first wait between two readings of the checks and the longest.
const POLL: Duration = Duration::from_secs(5);
const POLL_CEILING: Duration = Duration::from_secs(20);
/// How long GitHub gets to start a run after a push, and a job after the last run ended.
const START: Duration = Duration::from_secs(300);

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// The jobs of one reading that ended without passing, with the runs they are in.
#[derive(Debug, Default, PartialEq, Eq)]
struct Ended {
    jobs: Vec<String>,
    runs: Vec<u64>,
}

impl Ended {
    fn add(&mut self, job: String, run: u64) {
        self.jobs.push(job);
        if !self.runs.contains(&run) {
            self.runs.push(run);
        }
    }
}

/// The required jobs of one commit as one reading found them.
#[derive(Debug, Default, PartialEq, Eq)]
struct Reading {
    /// The failed ones.
    failed: Ended,
    /// The ones that ended without judging the commit: cancelled, timed out, skipped.
    unjudged: Ended,
    /// The ones that still run or wait for a runner.
    going: Vec<String>,
    /// The required names no job has.
    missing: Vec<String>,
    /// Whether a run of the commit goes on, so that a missing job may still start.
    running: bool,
    /// The names of the jobs that are not required, for a refusal that names a wrong one.
    others: Vec<String>,
}

impl Reading {
    fn passed(&self) -> bool {
        self.failed.jobs.is_empty()
            && self.unjudged.jobs.is_empty()
            && self.going.is_empty()
            && self.missing.is_empty()
    }

    /// The jobs that have not passed, for the reader who waits.
    fn waiting(&self) -> String {
        let missing = self
            .missing
            .iter()
            .map(|name| format!("{name}: not started"));
        let ended = self.unjudged.jobs.iter().cloned();
        let jobs: Vec<String> = ended
            .chain(self.going.iter().cloned())
            .chain(missing)
            .collect();
        jobs.join(", ")
    }
}

/// The newest of `runs` for each workflow: GitHub's rule judges a commit by those.
fn newest(mut runs: Vec<Value>) -> Vec<Value> {
    runs.sort_by_key(|run| std::cmp::Reverse(run["id"].as_u64()));
    let mut seen = HashSet::new();
    runs.retain(|run| seen.insert(run["workflow_id"].as_u64()));
    runs
}

/// What `runs`, each with its jobs, say about the `required` jobs.
fn read(runs: &[(Value, Vec<Value>)], required: &[String]) -> Reading {
    let mut reading = Reading {
        running: runs.iter().any(|(run, _)| run["status"] != "completed"),
        ..Reading::default()
    };
    for name in required {
        let mut found = false;
        for (run, jobs) in runs {
            for job in jobs
                .iter()
                .filter(|job| job_matches(text(&job["name"]), name))
            {
                found = true;
                let said = |state: &Value| format!("{}: {}", text(&job["name"]), shown(state));
                let run = run["id"].as_u64().unwrap_or_default();
                match (text(&job["status"]), text(&job["conclusion"])) {
                    ("completed", "success") => {}
                    ("completed", "failure" | "startup_failure") => {
                        reading.failed.add(said(&job["conclusion"]), run);
                    }
                    ("completed", _) => reading.unjudged.add(said(&job["conclusion"]), run),
                    _ => reading.going.push(said(&job["status"])),
                }
            }
        }
        if !found {
            reading.missing.push(name.clone());
        }
    }
    for (_, jobs) in runs {
        for job in jobs.iter().map(|job| text(&job["name"])) {
            if !required.iter().any(|name| job_matches(job, name)) {
                reading.others.push(job.to_owned());
            }
        }
    }
    reading
}

/// Hold the release commit of the run `state` records to `release.check_jobs`: push it to
/// the check branch unless its checks already ran or run, and wait until they passed.
pub fn pass(runner: &Runner, release: &Release, state: &mut Value, path: &Path) -> Result<()> {
    stage(runner, path, state, STAGE, "running")?;
    state["branch_checks"] = json!({"branch": release.check_branch, "verdict": "pending"});
    save(path, state)?;
    runner.stage(STAGE, || wait(runner, release, state))?;
    state["branch_checks"]["verdict"] = "passed".into();
    stage(runner, path, state, STAGE, "passed")
}

fn wait(runner: &Runner, release: &Release, state: &mut Value) -> Result<()> {
    let repo = runner.repo;
    let sha = text(&state["plan"]["sha"]).to_owned();
    let tag = text(&state["plan"]["tag"]).to_owned();
    let (branch, repository) = (&release.check_branch, &release.repository);
    let what = format!("{} on {branch}", sha.get(..12).unwrap_or(&sha));
    let limit = Duration::from_secs(u64::from(release.timeout));
    let deadline = Instant::now() + limit;
    let mut github = GitHub::new(repo, repository.clone());
    github.poll_deadline = Some(deadline);
    let reference = format!("refs/heads/{branch}");
    let occupant = repo.remote_refs(&release.remote)?.remove(&reference);
    let mut asked = occupant.as_deref() == Some(sha.as_str());
    // Runs up to this one are from before the push, which a new run replaces.
    let mut replaced = 0;
    let mut quiet = Instant::now();
    let mut delay = POLL;
    let mut told = String::new();
    loop {
        let runs = newest(github.commit_runs(&sha)?)
            .into_iter()
            .map(|run| {
                let jobs = github.jobs(&run["id"], &run["run_attempt"])?;
                Ok((run, jobs))
            })
            .collect::<Result<Vec<_>>>()?;
        let reading = read(&runs, &release.check_jobs);
        let unpublished = format!("neither {} nor {tag} was pushed", release.branch);
        let shows = |ended: &Ended| {
            let commands: Vec<String> = ended
                .runs
                .iter()
                .map(|run| format!("`gh run view {run} --repo {repository} --log-failed`"))
                .collect();
            commands.join(", ")
        };
        if !reading.failed.jobs.is_empty() {
            state["branch_checks"]["verdict"] = "failed".into();
            return Err(refused(format!(
                "the checks of {what} failed: {}; {unpublished}. Read why with {}. If the \
                 commit is at fault, run `relkit release abandon {tag} --reason TEXT`, commit \
                 the fix and start a new run. If it is not, rerun the job on GitHub, then \
                 `relkit release resume {tag} --publish` reads the new result",
                reading.failed.jobs.join(", "),
                shows(&reading.failed),
            )));
        }
        if reading.passed() {
            runner.say(&format!(
                "relkit release: the checks of {what} passed: {}",
                release.check_jobs.join(", ")
            ));
            return Ok(());
        }
        let now = Instant::now();
        if reading.running {
            quiet = now;
        } else if !asked {
            replaced = runs
                .iter()
                .filter_map(|(run, _)| run["id"].as_u64())
                .max()
                .unwrap_or_default();
            push(runner, release, &sha, occupant.as_deref())?;
            asked = true;
            quiet = Instant::now();
            // The run of that push may be there at once.
            continue;
        } else if reading.unjudged.runs.iter().any(|run| *run > replaced) {
            return Err(refused(format!(
                "the checks of {what} reached no verdict: {}; {unpublished}. Another push to \
                 {branch} cancels the run before it. Rerun it on GitHub, then `relkit release \
                 resume {tag} --publish` reads the new result; see {}",
                reading.unjudged.jobs.join(", "),
                shows(&reading.unjudged),
            )));
        } else if now >= deadline || quiet.elapsed() >= START {
            let others = match reading.others.as_slice() {
                [] => "no other job ran on it".to_owned(),
                others => format!("the jobs that ran are {}", others.join(", ")),
            };
            return Err(refused(format!(
                "no check of {what} started: {}; {unpublished}. The workflow must run on a \
                 push to {branch}, and release.check_jobs must name its jobs as GitHub shows \
                 them; {others}",
                reading.waiting(),
            )));
        }
        if now >= deadline {
            return Err(Error::Pending(format!(
                "the checks of {what} have not ended in {} s: {}; {unpublished}, resume waits \
                 for them again",
                limit.as_secs(),
                reading.waiting(),
            )));
        }
        let waiting = reading.waiting();
        if waiting != told {
            runner.say(&format!(
                "relkit release: waiting for the checks of {what}: {waiting}"
            ));
            told = waiting;
        }
        pause(repo, delay.min(deadline - now))?;
        delay = POLL_CEILING.min(delay.mul_f64(1.5));
    }
}

/// Push `sha` to the check branch in place of `occupant`, the commit it was seen at. A
/// branch someone moved since is left alone and refused.
fn push(runner: &Runner, release: &Release, sha: &str, occupant: Option<&str>) -> Result<()> {
    let reference = format!("refs/heads/{}", release.check_branch);
    let short = |oid: &str| oid.get(..12).unwrap_or(oid).to_owned();
    let instead = occupant.map_or_else(String::new, |oid| format!(" in place of {}", short(oid)));
    runner.say(&format!(
        "relkit release: push {} to {}{instead} for its checks",
        short(sha),
        release.check_branch
    ));
    let lease = format!(
        "--force-with-lease={reference}:{}",
        occupant.unwrap_or_default()
    );
    let refspec = format!("{sha}:{reference}");
    let pushed = runner.repo.call_with_timeout(
        "git",
        &["push", &lease, &release.remote, &refspec],
        Duration::from_secs(u64::from(release.timeout)).max(TIMEOUT),
    );
    match pushed {
        Ok(_) => Ok(()),
        // A lost answer is no proof that the remote write failed.
        Err(error @ (Error::Refused(_) | Error::Pending(_))) => {
            let refs = runner.repo.remote_refs(&release.remote)?;
            if refs.get(&reference).map(String::as_str) == Some(sha) {
                Ok(())
            } else {
                Err(error)
            }
        }
        Err(error) => Err(error),
    }
}

/// Remove the check branch once the release commit is published: it has served. A branch
/// that holds another commit by now stays, and a removal that fails only says so, since
/// the publication does not depend on it.
pub fn discard(runner: &Runner, release: &Release, state: &mut Value, path: &Path) -> Result<()> {
    if release.check_branch.is_empty() || state["branch_checks"]["removed"] == true {
        return Ok(());
    }
    let repo = runner.repo;
    let branch = &release.check_branch;
    let reference = format!("refs/heads/{branch}");
    let sha = text(&state["plan"]["sha"]).to_owned();
    let removal = (|| {
        let refs = repo.remote_refs(&release.remote)?;
        match refs.get(&reference) {
            None => Ok(true),
            Some(oid) if *oid == sha => {
                let lease = format!("--force-with-lease={reference}:{sha}");
                let refspec = format!(":{reference}");
                repo.git(&["push", &lease, &release.remote, &refspec])?;
                runner.say(&format!(
                    "relkit release: removed the check branch {branch}"
                ));
                Ok(true)
            }
            Some(_) => {
                runner.say(&format!(
                    "relkit release: {branch} holds another commit now; left as it is"
                ));
                Ok(false)
            }
        }
    })();
    let removed = match removal {
        Ok(removed) => removed,
        Err(Error::Refused(why)) => {
            runner.say(&format!(
                "relkit release: the check branch {branch} was not removed: {why}; the release \
                 does not depend on it"
            ));
            false
        }
        Err(error) => return Err(error),
    };
    if !state["branch_checks"].is_object() {
        state["branch_checks"] = json!({"branch": branch});
    }
    state["branch_checks"]["removed"] = removed.into();
    save(path, state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(id: u64, workflow: u64, status: &str) -> Value {
        json!({"id": id, "workflow_id": workflow, "status": status})
    }

    fn job(name: &str, status: &str, conclusion: &str) -> Value {
        json!({"name": name, "status": status, "conclusion": conclusion})
    }

    #[test]
    fn a_commit_is_judged_by_the_newest_run_of_each_workflow() {
        let runs = [(3, 1), (9, 2), (5, 1), (4, 2)].map(|(id, workflow)| run(id, workflow, ""));
        let kept: Vec<u64> = newest(runs.to_vec())
            .iter()
            .filter_map(|run| run["id"].as_u64())
            .collect();
        assert_eq!(kept, [9, 5]);
    }

    #[test]
    fn a_commit_passes_only_with_every_leg_of_every_required_job() {
        let required = ["check".to_owned(), "docs".to_owned()];
        let reading = |jobs: Vec<Value>| read(&[(run(7, 1, "completed"), jobs)], &required);
        let passed = |name: &str| job(name, "completed", "success");
        let all = vec![
            passed("check (linux)"),
            passed("check (windows)"),
            passed("docs"),
        ];
        assert!(reading(all.clone()).passed());
        for (conclusion, judged) in [
            ("failure", true),
            ("startup_failure", true),
            ("cancelled", false),
            ("timed_out", false),
            // GitHub's rule takes a skipped job for a pass, though it checked nothing.
            ("skipped", false),
            ("neutral", false),
        ] {
            let mut jobs = all.clone();
            jobs[1] = job("check (windows)", "completed", conclusion);
            let reading = reading(jobs);
            assert!(!reading.passed(), "{conclusion}");
            let ended = if judged {
                &reading.failed
            } else {
                &reading.unjudged
            };
            assert_eq!(ended.jobs, [format!("check (windows): {conclusion}")]);
            assert_eq!(ended.runs, [7], "{conclusion}");
        }
        // Without its job a required name is missing, not passed.
        let none = reading(all[..2].to_vec());
        assert!(!none.passed());
        assert_eq!(none.missing, ["docs"]);
        assert!(!read(&[], &required).passed());
    }

    #[test]
    fn a_required_job_passes_while_other_jobs_of_the_commit_run() {
        let required = ["check".to_owned()];
        let runs = [
            (
                run(7, 1, "in_progress"),
                vec![
                    job("check", "completed", "success"),
                    job("slow", "in_progress", ""),
                ],
            ),
            (run(8, 2, "queued"), vec![]),
        ];
        let reading = read(&runs, &required);
        assert!(reading.passed() && reading.running);
        assert_eq!(reading.others, ["slow"]);
        let waiting = read(&runs, &["slow".to_owned(), "late".to_owned()]);
        assert_eq!(waiting.waiting(), "slow: in_progress, late: not started");
    }
}
