//! The receipts of the gate's stages, `.git/relkit/stages/<stage>.json`: what a stage
//! that passed had read, so that a later invocation runs it again only when one of its
//! inputs differs.
//!
//! A commit does not name the ignored dependencies, tools, environment, hooks and owner
//! policy a later process runs under, so a stage counts only while all of these are
//! what they were:
//!
//! - every stage: the commit and its tree, the version, relkit itself (its version and
//!   the digest of its executable, which carries the built-in rules), the machine and its
//!   operating system build, the owner policy that applies and the Git configuration;
//! - `local-checks`: what the project declares in `[release.reuse]`, the output of its
//!   tool and dependency probes and the values of its variables, and the interpreter
//!   `{python}` stands for. A project that declares nothing has its checks run each time;
//! - the audits: the engines and the variables that steer them; the history audit also
//!   every ref and what makes Git see another history;
//! - `candidate-audit`: the engines, the digest of every file and the accounts whose home
//!   directory it looks for.
//!
//! In any doubt the stage runs: an input that cannot be read, a probe that fails or says
//! nothing, a receipt that cannot be read. A receipt is removed before its stage runs and
//! written only when the inputs after the stage equal those before it. The state of the
//! checkout and the managed guard are never taken from a receipt.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::checks::{Phase, Runner, fill_command, phase_values, python_on_path};
use super::lock::hostname;
use super::repo::{Logged, Repo, TIMEOUT, child_environment};
use super::{Error, Result, refused, state, utc_now};
use crate::config::Release;
use crate::engines::provision::Overrides;
use crate::engines::unpack::file_sha256;
use crate::exposure::release_files::accounts;
use crate::output::VERSION;
use crate::process::Cancel;
use crate::storage;

/// The largest stage receipt relkit reads.
const READ_LIMIT: u64 = 1024 * 1024;

/// A stage of the gate that ends in a verdict on its inputs alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    LocalChecks,
    WorktreeAudit,
    HistoryAudit,
    /// The audit of the files a release publishes, by their inventory.
    CandidateAudit,
}

impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Stage::LocalChecks => "local-checks",
            Stage::WorktreeAudit => "worktree-audit",
            Stage::HistoryAudit => "history-audit",
            Stage::CandidateAudit => "candidate-audit",
        }
    }
}

/// Variables that steer an audit's engines or the Git they and relkit read with.
const AUDIT_VARIABLES: [&str; 5] = [
    "RELKIT_",
    "BETTERLEAKS_",
    "GITLEAKS_",
    "LYCHEE_",
    "GIT_CONFIG",
];

/// The gate of one plan, whose stages may count from an earlier invocation.
pub struct Receipts<'g> {
    pub runner: &'g Runner<'g>,
    pub plan: &'g Value,
    pub release: &'g Release,
    /// Where the checks run and what their placeholders name.
    pub checks: &'g Phase<'g>,
    /// The inventory of the candidate's files, for their audit.
    pub files: &'g [Value],
}

impl Receipts<'_> {
    /// Whether `stage` passed before on the inputs it has now. When it has to run, its
    /// receipt is gone and the inputs to record once it passed are returned; `None` in
    /// them says that the stage is not one to reuse.
    pub fn earlier(&self, stage: Stage) -> Result<Earlier> {
        if !self.release.reuse.enabled {
            return Ok(Earlier::Run(None));
        }
        let path = self.path(stage)?;
        let inputs = self.inputs(stage)?;
        let recorded = read(&path);
        if let (Some(inputs), Some(recorded)) = (&inputs, &recorded) {
            let changed = differing(&recorded["inputs"], inputs);
            let passed_at = recorded["passed_at"].as_str().unwrap_or_default();
            if changed.is_empty() {
                return Ok(Earlier::Passed(recorded.clone()));
            }
            self.runner.say(&format!(
                "relkit release: {} runs again: since it passed at {passed_at}, {} changed",
                stage.name(),
                changed.join(", ")
            ));
        }
        // A stage that now fails must not leave the pass before it to count.
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(refused(format!(
                    "the receipt {} of an earlier pass could not be removed before the stage \
                     runs again: {error}",
                    path.display()
                )));
            }
        }
        Ok(Earlier::Run(inputs))
    }

    /// Record that `stage`, started at `started` on `before`, passed. Nothing is recorded
    /// for a stage that is not reused or whose inputs changed while it ran.
    pub fn record(&self, stage: Stage, before: Option<Value>, started: Instant) -> Result<()> {
        let Some(before) = before else {
            return Ok(());
        };
        let seconds = started.elapsed().as_secs_f64();
        if self.inputs(stage)?.as_ref() != Some(&before) {
            return Ok(());
        }
        let receipt = json!({
            "schema": 1,
            "stage": stage.name(),
            "passed_at": utc_now(),
            "seconds": (seconds * 10.0).round() / 10.0,
            "log": self.runner.log().map(|log| log.to_string_lossy().into_owned()),
            "inputs": before,
        });
        // Without its receipt the stage only runs again.
        if let Err(error) = state::save(&self.path(stage)?, &receipt) {
            self.runner.say(&format!(
                "relkit release: {} passed, but its receipt was not written: {error}",
                stage.name()
            ));
        }
        Ok(())
    }

    fn path(&self, stage: Stage) -> Result<PathBuf> {
        let repo = self.runner.repo;
        let service = storage::service_root(&repo.root, repo.cancel).map_err(Error::from)?;
        storage::inside(
            &repo.root,
            &service
                .join("stages")
                .join(format!("{}.json", stage.name())),
        )
        .map_err(Error::from)
    }

    /// What `stage` reads, or `None` when that cannot be told in full.
    fn inputs(&self, stage: Stage) -> Result<Option<Value>> {
        let repo = self.runner.repo;
        let known = |found: Result<Value>| match found {
            Ok(value) => Ok(Some(value)),
            Err(error) => doubt(repo.cancel, error).map(|why| {
                self.runner.say(&format!(
                    "relkit release: {} cannot be reused: {why}",
                    stage.name()
                ));
                None
            }),
        };
        let common = known(self.common())?;
        let Some(Value::Object(mut inputs)) = common else {
            return Ok(None);
        };
        let own = match stage {
            Stage::LocalChecks => self.declared()?,
            Stage::WorktreeAudit => known(self.engines())?,
            Stage::CandidateAudit => known(self.engines())?.map(|mut engines| {
                engines["files"] = self.files.into();
                engines["accounts"] = json!(accounts());
                engines
            }),
            Stage::HistoryAudit => {
                let engines = known(self.engines())?;
                let refs = known(self.refs())?;
                engines.zip(refs).map(|(mut engines, refs)| {
                    engines["refs"] = refs;
                    engines
                })
            }
        };
        let Some(Value::Object(own)) = own else {
            return Ok(None);
        };
        inputs.extend(own);
        Ok(Some(Value::Object(inputs)))
    }

    fn common(&self) -> Result<Value> {
        let repo = self.runner.repo;
        let commit = self.plan["sha"].as_str().unwrap_or_default();
        let information = repo.root.join(".git").join("info");
        let policy = crate::owner::select(&repo.root, self.release.owner_audit)
            .map_err(|error| refused(error.to_string()))?;
        let policy = match policy {
            None => Value::Null,
            Some(policy) => json!([
                present_digest(&policy.values_path)?,
                present_digest(&policy.semantic_path)?,
            ]),
        };
        Ok(json!({
            "commit": commit,
            "tree": repo.git(&["rev-parse", "--verify", &format!("{commit}^{{tree}}")])?,
            "version": self.plan["version"],
            "relkit": {"version": VERSION, "sha256": own_digest()?},
            "host": {
                "name": hostname().map_err(|error| refused(error.to_string()))?,
                "system": system_build(repo)?,
            },
            "owner policy": policy,
            // What Git ignores and how it reads files, beside what the commit holds.
            "git configuration": [
                git_digest(repo, &["config", "--null", "--list"])?,
                present_digest(&information.join("exclude"))?,
                present_digest(&information.join("attributes"))?,
            ],
        }))
    }

    /// The project's declaration for its checks, asked anew.
    fn declared(&self) -> Result<Option<Value>> {
        let Some(declared) = &self.release.reuse.checks else {
            return Ok(None);
        };
        let Some(tools) = self.probed(&declared.tools)? else {
            return Ok(None);
        };
        let Some(dependencies) = self.probed(&declared.dependencies)? else {
            return Ok(None);
        };
        Ok(Some(json!({
            "tools": tools,
            "dependencies": dependencies,
            "environment": environment_digest(
                declared.environment.iter().map(|name| {
                    (name.clone(), std::env::var_os(name))
                }),
            ),
            "python": python_on_path().map(|path| path.to_string_lossy().into_owned()),
        })))
    }

    /// The digest of what each of `probes` prints, or `None`, said, when one fails or
    /// prints nothing. They run where and as the checks do.
    fn probed(&self, probes: &[Vec<String>]) -> Result<Option<Value>> {
        let values = phase_values(self.plan, self.checks);
        let timeout = Duration::from_secs(u64::from(self.release.command_timeout));
        let mut printed = Sha256::new();
        for probe in probes {
            let unusable = |why: String| {
                self.runner.say(&format!(
                    "relkit release: local-checks cannot be reused: the probe `{}` of \
                     [release.reuse] {why}",
                    super::checks::list2cmdline(probe)
                ));
                Ok(None)
            };
            let (argv, _) = match fill_command(probe, &values, &mut python_on_path) {
                Ok(filled) => filled,
                Err(error) => return unusable(format!("cannot run: {error}")),
            };
            let mut command = Command::new(&argv[0]);
            command.args(&argv[1..]).current_dir(self.checks.source);
            child_environment(&mut command, Some(self.checks.temporary));
            let repo = self.runner.repo;
            let ran = match repo.run_command(command, &argv[0], timeout, Logged::Output) {
                Ok(ran) => ran,
                Err(error) => {
                    doubt(repo.cancel, error).map_or_else(Err, unusable)?;
                    return Ok(None);
                }
            };
            if ran.code != 0 {
                return unusable(format!("exited {}", ran.code));
            }
            let said = |bytes: &[u8]| bytes.iter().any(|byte| !byte.is_ascii_whitespace());
            if !said(&ran.stdout) && !said(&ran.stderr) {
                return unusable("printed nothing".into());
            }
            for part in [&ran.stdout, &ran.stderr] {
                printed.update((part.len() as u64).to_le_bytes());
                printed.update(part);
            }
        }
        Ok(Some(hexadecimal(printed).into()))
    }

    /// What an audit runs besides relkit: an engine the operator provided by its bytes;
    /// a pinned one is named by relkit itself.
    fn engines(&self) -> Result<Value> {
        let overrides = Overrides::from_env();
        let provided = |path: &Option<OsString>| match path {
            None => Ok(Value::Null),
            Some(path) => digest(&self.runner.repo.root.join(path)).map(Value::from),
        };
        Ok(json!({
            "engines": [provided(&overrides.betterleaks)?, provided(&overrides.lychee)?],
            "environment": environment_digest(std::env::vars_os().filter_map(|(name, value)| {
                let name = name.to_string_lossy().to_ascii_uppercase();
                AUDIT_VARIABLES
                    .iter()
                    .any(|prefix| name.starts_with(prefix))
                    .then_some((name, Some(value)))
            })),
        }))
    }

    /// Every ref with the object it names, and the files that make Git see another
    /// history than the objects hold.
    fn refs(&self) -> Result<Value> {
        let repo = self.runner.repo;
        let metadata = repo.root.join(".git");
        Ok(json!([
            git_digest(
                repo,
                &[
                    "for-each-ref",
                    "--format=%(refname) %(objectname) %(symref)",
                ],
            )?,
            present_digest(&metadata.join("shallow"))?,
            present_digest(&metadata.join("info").join("grafts"))?,
        ]))
    }
}

/// What an earlier invocation leaves of a stage.
pub enum Earlier {
    /// It passed on the same inputs: its receipt.
    Passed(Value),
    /// It has to run, on these inputs.
    Run(Option<Value>),
}

/// Why an input could not be read, unless `error` has to end the release: an interruption,
/// or a child that may still run.
fn doubt(cancel: &Cancel, error: Error) -> Result<String> {
    match error {
        Error::CleanupUnconfirmed(_) => Err(error),
        error if cancel.requested() => Err(error),
        error => Ok(error.to_string()),
    }
}

/// The names of the inputs that differ, those only one side has included.
fn differing(recorded: &Value, now: &Value) -> Vec<String> {
    let empty = Map::new();
    let recorded = recorded.as_object().unwrap_or(&empty);
    let now = now.as_object().unwrap_or(&empty);
    let mut names: Vec<String> = now
        .iter()
        .filter(|(name, value)| recorded.get(*name) != Some(value))
        .map(|(name, _)| name.clone())
        .collect();
    names.extend(
        recorded
            .keys()
            .filter(|name| !now.contains_key(*name))
            .cloned(),
    );
    names
}

/// The receipt at `path`, if there is one that can be read.
fn read(path: &Path) -> Option<Value> {
    let path = storage::checked(path).ok()?;
    let metadata = std::fs::metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > READ_LIMIT {
        return None;
    }
    let receipt = super::directory::read_json(&path).ok()?;
    (receipt["schema"] == 1 && receipt["inputs"].is_object()).then_some(receipt)
}

fn hexadecimal(digest: Sha256) -> String {
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn digest(path: &Path) -> Result<String> {
    file_sha256(path).map_err(Error::from)
}

/// The digest of the file at `path`, or `null` when nothing is there.
fn present_digest(path: &Path) -> Result<Value> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        _ => digest(path).map(Value::from),
    }
}

/// One digest of the variables, by name, so that no value is in a receipt.
fn environment_digest(variables: impl Iterator<Item = (String, Option<OsString>)>) -> String {
    let mut variables: Vec<_> = variables.collect();
    variables.sort();
    let mut digest = Sha256::new();
    for (name, value) in variables {
        let value = value.as_ref().map(|value| value.as_encoded_bytes());
        digest.update((name.len() as u64).to_le_bytes());
        digest.update(&name);
        digest.update([u8::from(value.is_some())]);
        digest.update((value.map_or(0, <[u8]>::len) as u64).to_le_bytes());
        digest.update(value.unwrap_or_default());
    }
    hexadecimal(digest)
}

/// The digest of what `git` prints for `arguments`; the log keeps none of it, since a
/// configuration may hold a credential.
fn git_digest(repo: &Repo, arguments: &[&str]) -> Result<String> {
    let ran = repo.run_logged("git", arguments, TIMEOUT, Logged::ExitOnly)?;
    if ran.code != 0 {
        return Err(refused(format!("git {} exited {}", arguments[0], ran.code)));
    }
    Ok(hexadecimal(Sha256::new_with_prefix(&ran.stdout)))
}

/// The digest of this relkit's executable, read once: it does not change while it runs.
fn own_digest() -> Result<String> {
    static DIGEST: OnceLock<Result<String>> = OnceLock::new();
    DIGEST
        .get_or_init(|| {
            let program = std::env::current_exe().map_err(|error| refused(error.to_string()))?;
            digest(&program)
        })
        .clone()
}

/// The build of the operating system, updates included: what Windows' `ver` prints, or
/// the kernel's build and the file that names the distribution or the macOS build.
fn system_build(repo: &Repo) -> Result<Value> {
    let (program, arguments): (_, &[&str]) = if cfg!(windows) {
        ("cmd", &["/d", "/c", "ver"])
    } else {
        ("uname", &["-srvm"])
    };
    let ran = repo.run_logged(program, arguments, TIMEOUT, Logged::ExitOnly)?;
    let printed = String::from_utf8_lossy(&ran.stdout).trim().to_owned();
    if ran.code != 0 || printed.is_empty() {
        return Err(refused(format!("{program} did not name the system")));
    }
    Ok(json!([
        printed,
        present_digest(Path::new("/etc/os-release"))?,
        present_digest(Path::new(
            "/System/Library/CoreServices/SystemVersion.plist"
        ))?,
    ]))
}
