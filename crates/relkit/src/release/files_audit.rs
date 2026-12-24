//! The audit of the files a release publishes, before its tag exists: `candidate-audit`.
//!
//! The worktree and history audits judge the source. A build can add what no source file
//! holds: a generated file, a path or a token of the machine compiled into a program. The
//! files are opened, what is not a committed file is judged by the owner's rules and for
//! this machine's home directory (`exposure::release_files`), and its text is given to
//! Betterleaks under the project's own policy, which reads a directory's files but takes
//! no text out of a program.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Instant;

use regex::Regex;
use serde_json::Value;

use super::checks::{Phase, Runner, counted};
use super::plan::source_tree;
use super::publication::blob_sizes;
use super::repo::{append_to, without_url_credentials};
use super::reuse::{Earlier, Receipts, Stage};
use super::{Error, Result, refused, saved};
use crate::engines::provision::{self, Provisioning};
use crate::engines::run::{self, BETTERLEAKS_FINDINGS_EXIT, Context};
use crate::exposure::release_files::{Made, ReleaseFiles, accounts};
use crate::fault::Fault;
use crate::owner::{self, Policy};
use crate::process::Sink;
use crate::storage::Workspace;
use crate::text::paths::reserved_stem;

/// How many findings a refusal names.
const NAMED: usize = 10;

/// Audit `files`, the inventory of the files of `plan` in `directory`, unless an earlier
/// invocation passed the same ones on the same inputs. `stage` records its start and end.
pub fn audit(
    runner: &Runner,
    plan: &Value,
    directory: &Path,
    files: &[Value],
    no_download: bool,
    stage: &mut dyn FnMut(&str, &str) -> Result<()>,
) -> Result<()> {
    let settings = saved::from_plan(&plan["settings"])?;
    let release = &settings.release;
    let name = Stage::CandidateAudit.name();
    let phase = Phase {
        commands: &[],
        source: &runner.repo.root,
        assets: directory,
        temporary: directory,
        stage: name,
    };
    let receipts = Receipts {
        runner,
        plan,
        release,
        checks: &phase,
        files,
    };
    let started = Instant::now();
    let inputs = match receipts.earlier(Stage::CandidateAudit)? {
        Earlier::Passed(receipt) => {
            counted(runner, Stage::CandidateAudit, &receipt);
            return stage(name, "reused");
        }
        Earlier::Run(inputs) => inputs,
    };
    stage(name, "running")?;
    runner.stage(name, || {
        let policy = owner::load_policy(&runner.repo.root, release.owner_audit)
            .map_err(|error| refused(error.to_string()))?;
        let mut workspace = Workspace::create(&runner.repo.root, "files-", runner.repo.cancel)?;
        let outcome = scan(
            runner,
            plan,
            directory,
            files,
            no_download,
            &policy,
            &mut workspace,
        );
        let failure = match &outcome {
            Err(Error::CleanupUnconfirmed(message)) => {
                Some(Fault::CleanupUnconfirmed(message.clone()))
            }
            _ => None,
        };
        // The copies hold what must not be published; the log names it.
        workspace.finish(failure.as_ref());
        outcome
    })?;
    receipts.record(Stage::CandidateAudit, inputs, started)?;
    stage(name, "passed")
}

fn scan(
    runner: &Runner,
    plan: &Value,
    directory: &Path,
    files: &[Value],
    no_download: bool,
    policy: &Policy,
    workspace: &mut Workspace,
) -> Result<()> {
    let mut judge = ReleaseFiles::new(policy, &accounts());
    if !files.is_empty() {
        commit(runner, plan, &mut judge)?;
    }
    let mut texts = Copies::create(workspace, "files")?;
    let mut programs = Copies::create(workspace, "programs")?;
    for file in files {
        let name = file["name"].as_str().unwrap_or_default();
        let path = directory.join(name);
        let content = std::fs::read(&path)
            .map_err(|error| refused(format!("{} could not be read: {error}", path.display())))?;
        judge.judge(name, &content, &mut |made: Made| {
            if runner.repo.cancel.requested() {
                return Err(Error::interrupted());
            }
            if made.binary {
                programs.write(&made)
            } else {
                texts.write(&made)
            }
        })?;
    }
    for unread in &judge.unread {
        runner.say(&format!(
            "relkit release: candidate-audit does not open {unread}; only its own bytes were \
             judged"
        ));
    }
    let mut problems: Vec<String> = judge.findings.iter().map(ToString::to_string).collect();
    let betterleaks = if texts.names.is_empty() && programs.names.is_empty() {
        None
    } else {
        Some(provision::resolve(
            &crate::engines::BETTERLEAKS,
            &runner.repo.root,
            &Provisioning::from_env(!no_download, "release"),
            runner.repo.cancel,
        )?)
    };
    for (copies, sure) in [(&texts, false), (&programs, true)] {
        if let Some(betterleaks) = &betterleaks
            && !copies.names.is_empty()
        {
            problems.extend(secrets(runner, policy, betterleaks, copies, sure)?);
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    let log = runner.log();
    if let Some(log) = &log {
        let _ = append_to(log, format!("{}\n", problems.join("\n")).as_bytes(), true);
    }
    let mut message = format!(
        "the files of the candidate hold {} thing(s) that must not be published:",
        problems.len()
    );
    for problem in problems.iter().take(NAMED) {
        message.push_str(&format!("\n  {problem}"));
    }
    if problems.len() > NAMED {
        message.push_str(&format!("\n  ... and {} more", problems.len() - NAMED));
    }
    if let Some(log) = log {
        message.push_str(&format!("\nfull output: {}", log.display()));
    }
    Err(refused(message))
}

/// Give `judge` every file of the planned commit, whose bytes the source audits judged.
fn commit(runner: &Runner, plan: &Value, judge: &mut ReleaseFiles) -> Result<()> {
    let repo = runner.repo;
    let sha = plan["sha"].as_str().unwrap_or_default();
    let sizes = blob_sizes(repo, sha)?;
    let objects: BTreeSet<String> = source_tree(repo, sha)?
        .into_iter()
        .map(|(_, object, _)| object)
        .collect();
    let sized: Vec<(String, u64)> = objects
        .into_iter()
        .map(|object| {
            let size = sizes.get(&object).copied().unwrap_or(0);
            (object, size)
        })
        .collect();
    for batch in crate::git::batches(&sized) {
        for (_, content) in crate::git::batch_objects(&repo.root, &batch, "blob", repo.cancel)? {
            judge.commits(&content);
        }
    }
    Ok(())
}

/// What Betterleaks finds in `copies`, a line for each file it names.
fn secrets(
    runner: &Runner,
    policy: &Policy,
    executable: &Path,
    copies: &Copies,
    sure: bool,
) -> Result<Vec<String>> {
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^[│\s]*path \.+ (.+?)\s*$").expect("the path of a finding")
    });
    let repo = runner.repo;
    let mut workspace = Workspace::create(&repo.root, "files-scan-", repo.cancel)?;
    let mut context = Context {
        root: &repo.root,
        workspace: &mut workspace,
        snapshot: &copies.root,
        stdout: Sink::Capture,
        cancel: repo.cancel,
    };
    let config = &policy.config.exposure.betterleaks_config;
    let scanned = run::betterleaks_files(executable, config, sure, &mut context);
    workspace.finish(scanned.as_ref().err());
    let (code, output) = scanned?;
    if let Some(log) = runner.log() {
        let output = without_url_credentials(&output);
        let _ = append_to(&log, &output, true);
    }
    if code == 0 {
        return Ok(Vec::new());
    }
    if code != BETTERLEAKS_FINDINGS_EXIT {
        return Err(refused(format!(
            "Betterleaks could not judge the files of the candidate (exit {code}); see the \
             release log"
        )));
    }
    let output = String::from_utf8_lossy(&output).replace('\\', "/");
    let mut found: BTreeSet<String> = BTreeSet::new();
    for captures in NAMED.captures_iter(&output) {
        let path = &captures[1];
        let known = copies.names.iter().find(|(copy, _)| path.ends_with(copy));
        let name = known.map_or(path, |(_, name)| name);
        found.insert(format!("{name}: secret (Betterleaks)"));
    }
    if found.is_empty() {
        found.insert("Betterleaks reports a secret; the release log names the file".to_owned());
    }
    Ok(found.into_iter().collect())
}

/// Copies of what a build made, for a scanner that reads a directory.
struct Copies {
    root: PathBuf,
    /// Each copy's path below the root with `/`, and the name it has in the release.
    names: Vec<(String, String)>,
}

impl Copies {
    fn create(workspace: &mut Workspace, name: &str) -> Result<Copies> {
        let root = workspace.child(name)?;
        std::fs::create_dir(&root)
            .map_err(|error| refused(format!("{}: {error}", root.display())))?;
        workspace.scratch(&root)?;
        Ok(Copies {
            root,
            names: Vec::new(),
        })
    }

    /// Write `made` below a directory of its own number, so that no two names meet, with
    /// its path kept: rules and allowances of the project's policy judge paths.
    fn write(&mut self, made: &Made) -> Result<()> {
        let parts: Vec<String> = made
            .name
            .split('/')
            .filter(|part| !matches!(*part, "" | "."))
            .map(portable)
            .collect();
        let relative = format!("{}/{}", self.names.len(), parts.join("/"));
        let path = relative
            .split('/')
            .fold(self.root.clone(), |path, part| path.join(part));
        std::fs::create_dir_all(path.parent().unwrap_or(&self.root))
            .and_then(|()| std::fs::write(&path, made.text))
            .map_err(|error| refused(format!("{}: {error}", path.display())))?;
        self.names.push((relative, made.name.to_owned()));
        Ok(())
    }
}

/// `part` as a file name every system takes and none reads as a way out of its directory.
fn portable(part: &str) -> String {
    let mut name: String = part
        .chars()
        .map(|character| match character {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\\' => '_',
            character if character.is_control() => '_',
            character => character,
        })
        .take(120)
        .collect();
    if name.ends_with(['.', ' ']) || reserved_stem(&name) {
        name.push('_');
    }
    name
}
