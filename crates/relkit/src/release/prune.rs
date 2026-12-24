//! `release prune`: what the prepared files of every version take below
//! `.git/relkit/candidates/`, and their removal once their publication is checked again.
//!
//! Without `--remove` it only reads: each version with prepared files, their size, and
//! why those that must stay do. With it, every version whose receipt says it was
//! published and verified is compared with its publication as `release verify` compares
//! it, by its identity, its signed statement and a fresh download of every file, and only
//! then are its prepared files removed, by the rules of [`local::discard`]. A version
//! never published, one whose receipt cannot be read or was never verified, and files no
//! receipt accounts for are named and left alone.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::checks::{Runner, list2cmdline};
use super::lock;
use super::publication::{published_files, reconcile, touch_private};
use super::repo::Repo;
use super::scratch::Scratch;
use super::semver::Version;
use super::versions::truthy;
use super::{Error, Publisher, Request, Result, local, refused, saved, shown, state};
use crate::output::Report;
use crate::storage::{self, Entry};

/// Why a version's prepared files stay, or that they need not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    /// Published and verified; removed after its publication is checked again.
    Removable,
    Removed,
    /// No publication of it is recorded.
    Unpublished,
    /// Published, but never found identical to these files.
    Unverified,
    /// Its receipt or its folder is not what a release writes.
    Damaged,
    /// No receipt accounts for the files there.
    Retained,
    /// The check of its publication or the removal failed.
    Failed,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Status::Removable => "removable",
            Status::Removed => "removed",
            Status::Unpublished => "unpublished",
            Status::Unverified => "unverified",
            Status::Damaged => "damaged",
            Status::Retained => "retained",
            Status::Failed => "failed",
        }
    }
}

/// The prepared files of one version.
#[derive(Debug)]
struct Prepared {
    /// The name of its folder: its tag, or whatever stands there instead of one.
    tag: String,
    attempts: usize,
    /// The size of its attempts' files, and the part of it a removal frees.
    bytes: u64,
    removable: u64,
    removed: u64,
    status: Status,
    /// Why files of it stay, a line for each reason.
    reasons: Vec<String>,
}

impl Prepared {
    fn to_json(&self) -> Value {
        json!({
            "tag": self.tag,
            "attempts": self.attempts,
            "bytes": self.bytes,
            "removable_bytes": self.removable,
            "removed_bytes": self.removed,
            "status": self.status.name(),
            "reasons": self.reasons,
        })
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

/// The size of the ordinary files below `path`, following no link.
fn size(path: &Path) -> u64 {
    let mut total = 0;
    let mut pending = vec![path.to_path_buf()];
    while let Some(item) = pending.pop() {
        match storage::entry(&item) {
            Ok(Entry::Directory) => pending.extend(
                std::fs::read_dir(&item)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| entry.path()),
            ),
            Ok(Entry::File) => {
                total += std::fs::metadata(&item).map_or(0, |metadata| metadata.len());
            }
            _ => {}
        }
    }
    total
}

/// What the receipt of `tag` says about removing its prepared files: its plan when it was
/// published and verified from a local candidate, otherwise why they stay.
fn published_plan(repo: &Repo, tag: &str) -> std::result::Result<Value, (Status, String)> {
    let damaged = |error: Error| (Status::Damaged, error.to_string());
    let path = state::receipt_path(repo, tag).map_err(damaged)?;
    if storage::entry(&path).is_ok_and(|entry| entry == Entry::Missing) {
        return Err((
            Status::Unpublished,
            "no release run of it is recorded".into(),
        ));
    }
    let receipt = state::read_state(repo, &path, tag, false).map_err(damaged)?;
    if let Some(outcome) = receipt.get("outcome").filter(|outcome| truthy(outcome)) {
        return Err((
            Status::Unpublished,
            format!(
                "recorded as {} at {}",
                shown(&outcome["status"]),
                shown(&outcome["at"])
            ),
        ));
    }
    if receipt["publication"] != "published" {
        return Err((
            Status::Unpublished,
            format!(
                "its release run is not finished (publication {}); see release status {tag}",
                shown(&receipt["publication"])
            ),
        ));
    }
    if receipt["verification"] != "passed" {
        return Err((
            Status::Unverified,
            format!(
                "its publication is not verified (verification {}); run release verify {tag}",
                shown(&receipt["verification"])
            ),
        ));
    }
    if receipt["plan"]["candidate"]["kind"] != "local" {
        return Err((
            Status::Unverified,
            "it was not published from files prepared here, so nothing compares them".into(),
        ));
    }
    Ok(receipt)
}

/// The prepared files of `tag`, `None` when they take no space.
fn version(repo: &Repo, tag: &str) -> Option<Prepared> {
    let mut found = Prepared {
        tag: tag.to_owned(),
        attempts: 0,
        bytes: 0,
        removable: 0,
        removed: 0,
        status: Status::Damaged,
        reasons: Vec::new(),
    };
    if !state::version_tag(tag).is_ok_and(|(_, named)| named == tag) {
        found
            .reasons
            .push("not the folder of a version; relkit did not make it".into());
        return Some(found);
    }
    let folders = match local::folders(repo, tag) {
        Ok(folders) => folders,
        Err(error) => {
            found.reasons.push(error.to_string());
            return Some(found);
        }
    };
    found.attempts = folders.len();
    found.bytes = folders.iter().map(|folder| size(folder)).sum();
    // A release that publishes no files leaves empty folders, which free nothing.
    if found.bytes == 0 {
        return None;
    }
    match published_plan(repo, tag) {
        Ok(receipt) => {
            for folder in &folders {
                match local::disposable(folder, &receipt["plan"]) {
                    Ok(bytes) => {
                        found.removable += bytes;
                        found.status = Status::Removable;
                    }
                    Err(why) => found.reasons.push(format!("{}: {why}", folder.display())),
                }
            }
            if found.status != Status::Removable {
                found.status = Status::Retained;
            }
        }
        Err((status, why)) => {
            found.status = status;
            found.reasons.push(why);
        }
    }
    Some(found)
}

/// Every version below the candidates folder that has prepared files, or only `tag`, in
/// version order, and the folder.
fn survey(repo: &Repo, tag: &str) -> Result<(PathBuf, Vec<Prepared>)> {
    let folder = local::candidates(repo)?;
    let mut names = Vec::new();
    if storage::entry(&folder).is_ok_and(|entry| entry != Entry::Missing) {
        let unreadable = |error: std::io::Error| refused(format!("{}: {error}", folder.display()));
        for entry in std::fs::read_dir(&folder).map_err(unreadable)? {
            let name = entry.map_err(unreadable)?.file_name();
            names.push(name.to_string_lossy().into_owned());
        }
    }
    names.retain(|name| tag.is_empty() || name == tag);
    let parsed = |name: &str| {
        name.strip_prefix('v')
            .and_then(|version| Version::parse(version).ok())
    };
    names.sort_by(|first, second| {
        let by_version = match (parsed(first), parsed(second)) {
            (Some(first), Some(second)) => first.precedence(&second),
            (first, second) => second.is_some().cmp(&first.is_some()),
        };
        by_version.then_with(|| first.cmp(second))
    });
    let versions = names
        .iter()
        .filter_map(|name| version(repo, name))
        .collect();
    Ok((folder, versions))
}

/// Compare the publication of `found` with the candidate its receipt records, as
/// `release verify` does before its smoke, and then remove its prepared files.
fn remove(runner: &Runner, found: &mut Prepared) -> Result<()> {
    let repo = runner.repo;
    let tag = &found.tag;
    let path = storage::checked(&state::receipt_path(repo, tag)?)?;
    // Read again under the lock: a run may have changed it since the survey.
    let mut receipt = published_plan(repo, tag).map_err(|(_, why)| refused(why))?;
    let plan = receipt["plan"].clone();
    state::validate_saved_plan(repo, &plan, state::Layout::AsRecorded)?;
    let log = path.with_file_name("run.log");
    touch_private(&log)?;
    runner.set_log(Some(log));
    let store = Publisher::new(repo, &saved::from_plan(&plan["settings"])?.release)?;
    let mut observed = receipt.clone();
    let release = match reconcile(runner, &store, &mut observed)? {
        (true, Some(release)) if !release.draft => release,
        _ => return Err(refused("its published release is no longer there")),
    };
    let mut workspace = Scratch::create(repo, "release-")?;
    let checked = published_files(
        runner,
        &store,
        &observed,
        &release,
        &mut workspace,
        None,
        &mut |_| Ok(()),
    );
    workspace.finish(
        checked.is_err(),
        matches!(checked, Err(Error::CleanupUnconfirmed(_))),
    );
    checked?;
    let discarded = local::discard(repo, &plan);
    found.removed = discarded.bytes;
    found.reasons = discarded.kept;
    if discarded.attempts > 0 {
        found.status = Status::Removed;
    } else if !found.reasons.is_empty() {
        found.status = Status::Retained;
    }
    receipt["candidate_files"] = if found.reasons.is_empty() {
        "removed"
    } else {
        "retained"
    }
    .into();
    state::save(&path, &receipt)
}

/// One version's line, and a line for each reason files of it stay.
fn describe(runner: &Runner, version: &Prepared) {
    runner.say(&format!(
        "  {:<12} {:>10}  {} attempt(s)  {}",
        version.tag,
        megabytes(version.bytes),
        version.attempts,
        version.status.name()
    ));
    for reason in &version.reasons {
        runner.say(&format!("    stays: {reason}"));
    }
}

/// `release prune [VERSION] [--remove]`.
pub fn run(request: &Request, repo: &Repo, report: &mut Report, written: &mut bool) -> Result<()> {
    let tag = if request.version.is_empty() {
        String::new()
    } else {
        state::version_tag(request.version)?.1
    };
    if request.remove {
        super::require_native_layout(request, repo)?;
    }
    let runner = Runner::new(repo, request.json);
    let (folder, mut versions) = survey(repo, &tag)?;
    let total: u64 = versions.iter().map(|version| version.bytes).sum();
    runner.say(&format!(
        "relkit release: prepared files in {}: {} version(s), {}",
        folder.display(),
        versions.len(),
        megabytes(total)
    ));
    let mut failures = Vec::new();
    let mut stopped = None;
    for version in &mut versions {
        if request.remove && stopped.is_none() && version.status == Status::Removable {
            runner.say(&format!(
                "relkit release: comparing {} with its publication",
                version.tag
            ));
            let outcome = lock::acquire(repo, &version.tag).and_then(|lock| {
                let outcome = remove(&runner, version);
                let unconfirmed = matches!(outcome, Err(Error::CleanupUnconfirmed(_)));
                lock.release(unconfirmed, report);
                outcome
            });
            runner.set_log(None);
            if let Err(error) = outcome {
                version.status = Status::Failed;
                version.reasons.push(error.to_string());
                failures.push(version.tag.clone());
                // An interruption and processes that may still run end the whole command;
                // any other failure is this version's own.
                if repo.cancel.requested() || matches!(error, Error::CleanupUnconfirmed(_)) {
                    stopped = Some(error);
                }
            }
        }
        describe(&runner, version);
    }
    let removable: u64 = versions
        .iter()
        .filter(|version| version.status == Status::Removable)
        .map(|version| version.removable)
        .sum();
    let removed: u64 = versions.iter().map(|version| version.removed).sum();
    report.data.insert(
        "prune".into(),
        json!({
            "directory": folder.to_string_lossy(),
            "removes": request.remove,
            "bytes": total,
            "removable_bytes": removable,
            "removed_bytes": removed,
            "versions": versions.iter().map(Prepared::to_json).collect::<Vec<Value>>(),
        }),
    );
    if request.remove {
        runner.say(&format!(
            "relkit release: removed {}; receipts and logs stay",
            megabytes(removed)
        ));
    } else if removable > 0 {
        let mut next = vec!["relkit".to_owned(), "release".into(), "prune".into()];
        if !tag.is_empty() {
            next.push(tag);
        }
        next.extend([
            "--remove".into(),
            "--root".into(),
            repo.root.to_string_lossy().into_owned(),
        ]);
        runner.say(&format!(
            "relkit release: nothing was removed; {} can go once each publication is compared \
             again: {}",
            megabytes(removable),
            list2cmdline(&next)
        ));
        report.next_action = Some(next);
    }
    if let Some(error) = stopped {
        return Err(error);
    }
    if failures.is_empty() {
        return Ok(());
    }
    let message = format!(
        "the prepared files of {} stay: the check of their publication or their removal \
         failed; the reason is with each version",
        failures.join(", ")
    );
    eprintln!("relkit release: {message}");
    report.error("release_error", message.clone());
    *written = true;
    Err(refused(message))
}
