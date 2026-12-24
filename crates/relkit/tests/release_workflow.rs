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
use yaml_rust2::{Yaml, YamlLoader};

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

#[test]
fn every_push_starts_the_engines_on_the_images_linux_is_built_on() {
    // A pin that needs a newer glibc than relkit's Linux builds passes on every other
    // machine; without this job the release run is the first to notice.
    let linux = |labels: Vec<String>, job: &str| -> BTreeSet<String> {
        let prefix = format!("{job} (ubuntu-");
        labels
            .iter()
            .filter(|label| label.starts_with(&prefix))
            .map(|label| {
                let image = label.split(['(', ',', ')']).nth(1);
                image.expect("an image").to_owned()
            })
            .collect()
    };
    let built = linux(labels(&read(&release().workflow)), "build");
    assert!(!built.is_empty());
    let text = read(".github/workflows/check.yml");
    // The matrix of `check` is no `include` list, which is all `labels` reads.
    let (floor, _) = text.split_once("\n  check:\n").expect("the check job");
    assert_eq!(linux(labels(floor), "floor"), built);

    let workflow = &YamlLoader::load_from_str(&text).expect("YAML")[0];
    assert_eq!(workflow["on"]["push"]["branches"][0].as_str(), Some("**"));
    let job = &workflow["jobs"]["floor"];
    assert!(job["if"].is_badvalue(), "the job runs on every push");
    let provisions = job["steps"]
        .as_vec()
        .expect("steps")
        .iter()
        .any(|step| step["uses"].as_str() == Some("./.github/actions/gates"));
    assert!(provisions, "the job provisions the engines");
    assert!(read(".github/actions/gates/action.yml").contains("run: cargo xtask engines"));
}

/// The workflow's lines that run something, without comments.
fn commands(workflow: &str) -> Vec<&str> {
    workflow
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect()
}

#[test]
fn the_tag_run_only_ever_creates_a_draft_for_the_coordinator_to_check() {
    // `release run` publishes after it has held the draft to the candidate; a release
    // CI published first is accepted as it stands, and on an immutable release that
    // cannot be undone.
    let workflow = read(&release().workflow);
    let lines = commands(&workflow);
    let calls: Vec<&&str> = lines
        .iter()
        .filter(|line| line.contains("gh release"))
        .collect();
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert!(calls[0].starts_with("gh release create "), "{}", calls[0]);
    assert!(
        calls[0].split_whitespace().any(|word| word == "--draft"),
        "{}",
        calls[0]
    );
    for line in &lines {
        assert!(!line.contains("--draft=false"), "{line}");
        assert!(
            !(line.contains("gh api") && line.contains("releases")),
            "{line}"
        );
    }
}

#[test]
fn dist_is_installed_by_the_guarded_workflow_at_the_version_and_digests_it_records() {
    // The guard pins the workflow, not the local actions it calls: the tool that builds
    // every archive is installed here, where a change to it needs the guard's consent.
    let workflow = read(&release().workflow);
    let dist: toml::Table = toml::from_str(&read("dist-workspace.toml")).expect("dist's TOML");
    let version = dist["dist"]["cargo-dist-version"]
        .as_str()
        .expect("cargo-dist-version");
    let lines = commands(&workflow);
    assert!(
        !lines
            .iter()
            .any(|line| line.starts_with("- uses: ./") && line.contains("dist")),
        "dist is installed by a local action"
    );
    let marker = "cargo-dist/releases/download/v";
    let downloads: Vec<&str> = lines
        .iter()
        .filter_map(|line| Some(line.split_once(marker)?.1))
        .collect();
    assert!(!downloads.is_empty(), "the workflow installs no dist");
    for rest in &downloads {
        assert!(
            rest.starts_with(&format!("{version}/")),
            "dist v{rest}, not {version}"
        );
    }
    // Each archive has one recorded digest wherever a job installs it.
    let mut digests: Vec<(&str, &str)> = Vec::new();
    for line in &lines {
        let Some((host, rest)) = line.split_once(") sha=") else {
            continue;
        };
        let digest = rest.trim_end_matches(";;").trim();
        assert_eq!(digest.len(), 64, "{line}");
        match digests.iter().find(|(known, _)| *known == host) {
            Some((_, known)) => assert_eq!(known, &digest, "two digests for {host}"),
            None => digests.push((host, digest)),
        }
    }
    let targets: BTreeSet<&str> = dist["dist"]["targets"]
        .as_array()
        .expect("dist.targets")
        .iter()
        .map(|target| target.as_str().expect("a target triple"))
        .collect();
    let recorded: BTreeSet<&str> = digests.iter().map(|(host, _)| *host).collect();
    assert_eq!(
        recorded, targets,
        "a build runner without a recorded dist archive"
    );
}

fn root_checkout_history(step: &Yaml) -> Option<bool> {
    let action = step["uses"].as_str()?;
    let inputs = &step["with"];
    if !action.starts_with("actions/checkout@")
        || (!inputs["path"].is_badvalue() && inputs["path"].as_str() != Some("."))
    {
        return None;
    }
    let same_repository = inputs["repository"].is_badvalue()
        || inputs["repository"].as_str() == Some("${{ github.repository }}");
    let unconditional = step["if"].is_badvalue() || step["if"].as_bool() == Some(true);
    let full =
        inputs["fetch-depth"].as_i64() == Some(0) || inputs["fetch-depth"].as_str() == Some("0");
    Some(same_repository && unconditional && full)
}

// Both maintained workflows invoke the coordinator directly, on its own shell line.
fn coordinated_release_command(line: &str) -> Option<&str> {
    let mut words = line.split_whitespace();
    let executable = words.next()?.trim_matches(['\'', '"']);
    if executable.rsplit('/').next() != Some("relkit") || words.next()? != "release" {
        return None;
    }
    words
        .next()
        .filter(|command| matches!(*command, "bundle" | "promote" | "draft"))
}

#[test]
fn release_commands_check_out_full_history_in_the_workflow_and_its_example() {
    let release = release();
    let workflow = read(&release.workflow);
    let guide_path = "docs/release-coordinator.md";
    let guide = read(guide_path).replace("\r\n", "\n");
    let (_, section) = guide
        .split_once("### Workflow example\n")
        .expect(guide_path);
    let example = section
        .split("\n### ")
        .next()
        .and_then(|section| section.split_once("```yaml\n"))
        .and_then(|(_, block)| block.split_once("\n```"))
        .map(|(workflow, _)| workflow)
        .expect("a YAML workflow in the example");

    for (source, text) in [
        (release.workflow.as_str(), workflow.as_str()),
        (guide_path, example),
    ] {
        let documents = YamlLoader::load_from_str(text).expect(source);
        let [document] = documents.as_slice() else {
            panic!("{source}: expected one workflow");
        };
        let mut commands = BTreeSet::new();
        for (job, definition) in document["jobs"].as_hash().expect(source) {
            let job = job.as_str().expect("a job id");
            let mut full_history = false;
            for step in definition["steps"].as_vec().into_iter().flatten() {
                if let Some(full) = root_checkout_history(step) {
                    full_history = full;
                }
                let Some(script) = step["run"].as_str() else {
                    continue;
                };
                for command in script
                    .replace("\\\n", " ")
                    .lines()
                    .filter_map(coordinated_release_command)
                {
                    assert!(
                        full_history,
                        "{source}: {job} runs release {command} without a preceding full-history checkout (fetch-depth: 0)"
                    );
                    commands.insert(command.to_owned());
                }
            }
        }
        assert_eq!(
            commands,
            BTreeSet::from(["bundle", "draft", "promote"].map(str::to_owned)),
            "{source}: release commands covered"
        );
    }
}
