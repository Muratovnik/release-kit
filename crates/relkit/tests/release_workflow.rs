//! This repository's own release. `relkit release` holds a CI run to the job names of
//! `[release] candidate_jobs` and `required_jobs`, and `.github/workflows/release.yml`
//! gives the jobs those names. `release plan` reads them only on a release commit and
//! `release prepare` only after a full CI run; a matrix leg no name covers gates
//! nothing. These read the committed files with the functions the release reads them
//! with.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use relkit::config::{self, Publisher, Release};
use relkit::release::actions::job_matches;
use relkit::release::plan::{job_coverage, workflow_jobs};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn release() -> Release {
    let release = config::load(&root())
        .expect("this repository's relkit.toml")
        .release
        .expect("this repository declares its own [release]");
    assert_eq!(release.publisher, Publisher::GithubActions);
    release
}

fn read(relative: &str) -> String {
    std::fs::read_to_string(root().join(relative)).expect(relative)
}

/// Every name the release holds a run to, required jobs first, as `release plan`
/// gathers them.
fn names(release: &Release) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in release.required_jobs.iter().chain(&release.candidate_jobs) {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    names
}

/// The value of a `key: value` line, unquoted.
fn value(pair: &str) -> String {
    let (_, value) = pair.split_once(": ").expect("a key: value line");
    value.trim().trim_matches('"').to_owned()
}

/// GitHub's label of every job and matrix leg of `workflow`: the job id, and for a
/// matrix of `include` entries without `name:`, `id (value, ...)` with the entry's
/// values in the order they are written. Only the layout release.yml uses is read.
fn labels(workflow: &str) -> Vec<String> {
    fn finish(job: Option<String>, legs: &mut Vec<Vec<String>>, labels: &mut Vec<String>) {
        let Some(job) = job else { return };
        if legs.is_empty() {
            labels.push(job);
            return;
        }
        for leg in legs.drain(..) {
            labels.push(format!("{job} ({})", leg.join(", ")));
        }
    }
    let (_, jobs) = workflow
        .split_once("\njobs:\n")
        .expect("a top-level jobs mapping");
    let mut labels = Vec::new();
    let mut job = None;
    let mut legs: Vec<Vec<String>> = Vec::new();
    let mut include = None;
    for line in jobs.lines() {
        let content = line.trim();
        if content.is_empty() || content.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent == 2 {
            finish(job.take(), &mut legs, &mut labels);
            job = Some(content.strip_suffix(':').expect("a job id").to_owned());
            include = None;
            continue;
        }
        assert!(
            !(indent == 4 && content.starts_with("name:")),
            "a job named in release.yml: {line}"
        );
        if include.is_some_and(|level| indent > level) {
            match content.strip_prefix("- ") {
                Some(first) => legs.push(vec![value(first)]),
                None => legs
                    .last_mut()
                    .expect("an include entry")
                    .push(value(content)),
            }
            continue;
        }
        include = (content == "include:").then_some(indent);
    }
    finish(job, &mut legs, &mut labels);
    labels
}

#[test]
fn release_plan_finds_every_job_name_and_no_job_that_gates_nothing() {
    let release = release();
    let coverage = job_coverage(&names(&release), workflow_jobs(&read(&release.workflow)));
    assert!(coverage.declared.is_some(), "plan cannot read the jobs");
    assert_eq!(coverage.missing, Vec::<String>::new());
    assert_eq!(coverage.unverified, Vec::<String>::new());
    assert_eq!(coverage.optional, Vec::<String>::new());
}

#[test]
fn each_job_name_is_exactly_one_job_or_matrix_leg_of_the_workflow() {
    let release = release();
    let names = names(&release);
    let labels = labels(&read(&release.workflow));
    assert_eq!(labels.len(), names.len(), "{labels:#?}");
    for name in &names {
        let found = labels.iter().filter(|label| job_matches(label, name));
        assert_eq!(found.count(), 1, "{name} among {labels:#?}");
    }
    for label in &labels {
        let found = names.iter().filter(|name| job_matches(label, name));
        assert_eq!(found.count(), 1, "{label} among {names:#?}");
    }
}

#[test]
fn every_dist_target_is_built_and_smoked_on_a_runner_of_its_own() {
    let release = release();
    let labels = labels(&read(&release.workflow));
    let dist: toml::Table = toml::from_str(&read("dist-workspace.toml")).expect("dist's TOML");
    let targets: BTreeSet<&str> = dist["dist"]["targets"]
        .as_array()
        .expect("dist.targets")
        .iter()
        .map(|target| target.as_str().expect("a target triple"))
        .collect();
    let legs = |job: &str| -> Vec<(String, String)> {
        let prefix = format!("{job} (");
        labels
            .iter()
            .filter_map(|label| label.strip_prefix(&prefix)?.strip_suffix(')'))
            .map(|values| {
                let (image, target) = values.split_once(", ").expect("image, target");
                (image.to_owned(), target.to_owned())
            })
            .collect()
    };
    let built = legs("build");
    assert_eq!(built.len(), targets.len(), "{built:?}");
    let built_targets: BTreeSet<&str> = built.iter().map(|(_, target)| target.as_str()).collect();
    assert_eq!(built_targets, targets);
    let images: BTreeSet<&str> = built.iter().map(|(image, _)| image.as_str()).collect();
    assert_eq!(images.len(), built.len(), "one runner builds one target");
    let smoked = legs("smoke");
    assert!(!smoked.is_empty());
    for (image, target) in &smoked {
        assert!(targets.contains(target.as_str()), "{image} smokes {target}");
    }
}
