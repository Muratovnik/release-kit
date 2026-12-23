//! The policy scan of the worktree or the index (`audit.scan`): every inventoried file
//! judged by the path and content rules, the files in parallel and the report in
//! inventory order. Only where the bytes come from differs between the two scopes.
//!
//! A path `exclude` names meets only the owner's checks. A path of the index scope, and
//! a skip-worktree path, is judged by its indexed bytes, read before the worktree's
//! files with one Git process per bounded piece; a submodule is reported without being
//! read.
//!
//! The worktree's files are judged on the rayon pool, the largest first, so the longest
//! one does not start last. Each file is read and decoded once, and a budget of bytes
//! bounds how much file content the workers hold at once. Each result goes into the slot
//! of its path, so nothing in the report depends on scheduling: the report is built by
//! one sequential pass over the slots, in the order of the inventory, and the baseline
//! is applied in that pass.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};

use rayon::prelude::*;
use serde_json::{Value, json};

use super::baseline::Ledger;
use super::declarations::{self, Declarations};
use super::index::{self, IndexPayloads};
use super::payload::{self, Checks, Details};
use super::{EXTERNAL_REPOSITORY, OWNER_PRIVACY_KINDS, hosted_ci};
use crate::audit::{PolicyOutcome, PolicyScan};
use crate::config::Exposure;
use crate::fault::Fault;
use crate::inventory::{GitPath, Inventory, Scope};
use crate::owner::{OwnerRules, Policy};
use crate::process::Cancel;
use crate::rules::{self, PathOptions, PrivatePattern, TextOptions};
use crate::text::paths::symlink_target_escapes;

/// How many bytes of file content the workers may hold at once. A file larger than this
/// is judged alone. The decoded text and the forms the rules compare against take a few
/// times a file's size again, so this bounds the scan's memory, not to the byte.
const CONTENT_BUDGET: u64 = 256 * 1024 * 1024;

/// One finding: a path, its kind and, when the kind alone would not say what to fix,
/// what was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub path: String,
    pub kind: String,
    pub detail: String,
}

impl fmt::Display for Finding {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.path, self.kind)?;
        if !self.detail.is_empty() {
            write!(formatter, " ({})", self.detail)?;
        }
        Ok(())
    }
}

/// What the scan found, as the reference's `audit.Report` holds it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub new: Vec<Finding>,
    pub baselined: Vec<Finding>,
    /// Baseline records that no longer match, each as its failure line.
    pub stale: Vec<String>,
    pub unreadable: Vec<String>,
    pub excluded: Vec<String>,
}

impl Report {
    /// The lines that fail the audit: new findings, stale records, unreadable files.
    pub fn failures(&self) -> Vec<String> {
        self.new
            .iter()
            .map(Finding::to_string)
            .chain(self.stale.iter().cloned())
            .chain(
                self.unreadable
                    .iter()
                    .map(|path| format!("could not read {path}")),
            )
            .collect()
    }

    /// `data.exposure`.
    pub fn data(&self) -> Value {
        let findings = |findings: &[Finding]| -> Vec<Value> {
            findings
                .iter()
                .map(|finding| {
                    json!({"path": finding.path, "kind": finding.kind, "detail": finding.detail})
                })
                .collect()
        };
        json!({
            "new": findings(&self.new),
            "baselined": findings(&self.baselined),
            "stale": self.stale,
            "unreadable": self.unreadable,
            "excluded": self.excluded,
        })
    }

    /// The report as the audit takes it.
    pub fn outcome(&self) -> PolicyOutcome {
        PolicyOutcome {
            exposure: self.data(),
            failures: self.failures(),
            baselined: self.baselined.iter().map(Finding::to_string).collect(),
        }
    }
}

/// Where the scan reads one listed path from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    /// The worktree: a file's content, or the target a symbolic link records.
    Worktree,
    /// The index: every path of the index scope, and a skip-worktree path, published
    /// from the index whatever the worktree holds. `symlink` is whether the index
    /// records a symbolic link.
    Index { symlink: bool },
    /// A submodule: another repository's commit, which this audit does not read.
    Gitlink,
}

/// How the scan judges one listed path.
struct Plan<'i> {
    relative: &'i GitPath,
    /// The path as the report names it.
    path: String,
    source: Source,
    /// Whether `exclude` names it: then only the owner's checks apply.
    excluded: bool,
}

/// What the scan established about one listed path.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Judged {
    path: String,
    /// Whether a baseline record can name the path. A path that is not UTF-8 is
    /// reported by its lossy name, which no record may match: a TOML key cannot hold
    /// its bytes, and one lossy name stands for many paths.
    named: bool,
    /// Each kind found with its detail, sorted by kind as the reference records them.
    found: Vec<(String, String)>,
    /// Whether the payload could not be read; the kinds of the path alone still count.
    unreadable: bool,
    excluded: bool,
    /// Whether its private-path finding is one no baseline accepts: the path has the
    /// name of an owner-policy file, or it is an archive with a member of that name.
    owner_policy_file: bool,
}

/// The payload a path is judged by: its bytes and whether they are a symbolic link's
/// target, or `Err` when they could not be read.
type Read<'a> = Result<(&'a [u8], bool), ()>;

/// The repository policy and the owner's rules over the worktree.
pub struct ExposureScan<'p> {
    exposure: &'p Exposure,
    owner: &'p OwnerRules,
    pub(super) declarations: Declarations,
    patterns: Vec<PrivatePattern>,
    providers: Vec<(String, Vec<String>)>,
    budget: u64,
}

impl<'p> ExposureScan<'p> {
    pub fn new(policy: &'p Policy) -> ExposureScan<'p> {
        let exposure = &policy.config.exposure;
        ExposureScan {
            exposure,
            owner: &policy.rules,
            declarations: Declarations::new(exposure),
            patterns: policy.rules.private_patterns(),
            providers: exposure
                .providers
                .iter()
                .map(|provider| (provider.name.clone(), provider.allowed_surfaces.clone()))
                .collect(),
            budget: CONTENT_BUDGET,
        }
    }

    pub(super) fn path_options(&self) -> PathOptions<'_> {
        PathOptions {
            names: &self.owner.private_values,
            owner_workflows: &self.owner.owner_workflows,
            forbidden_suffixes: &[],
            private_paths: &self.exposure.private_paths,
            private_files: &self.exposure.private_files,
            private_suffixes: &self.exposure.private_suffixes,
            providers: &self.providers,
        }
    }

    /// The path rules an excluded path still meets: the owner's alone.
    pub(super) fn owner_path_options(&self) -> PathOptions<'_> {
        PathOptions {
            names: &self.owner.private_values,
            owner_workflows: &self.owner.owner_workflows,
            ..PathOptions::default()
        }
    }

    pub(super) fn text_options<'a>(&'a self, relative_path: &'a str) -> TextOptions<'a> {
        TextOptions {
            relative_path,
            names: &self.owner.private_values,
            owner_workflows: &self.owner.owner_workflows,
            private_patterns: &self.patterns,
            allowed_users: &self.exposure.allowed_users,
            forbid_ai_attribution: self.exposure.forbid_ai_attribution,
            forbid_internal_planning: self.exposure.forbid_internal_planning,
            forbid_machine_observations: self.exposure.forbid_machine_observations,
            providers: &self.providers,
            lines: 0,
        }
    }

    /// The text rules an excluded path's content still meets: the owner's alone.
    pub(super) fn owner_text_options<'a>(&'a self, relative_path: &'a str) -> TextOptions<'a> {
        TextOptions {
            relative_path,
            names: &self.owner.private_values,
            owner_workflows: &self.owner.owner_workflows,
            private_patterns: &self.patterns,
            ..TextOptions::default()
        }
    }

    /// Where each path the audit publishes is read from, and whether it is excluded.
    fn plans<'i>(&self, root: &Path, inventory: &'i Inventory) -> Vec<Plan<'i>> {
        let modes = inventory.modes();
        let tracked: HashSet<&GitPath> = inventory.index.iter().map(|entry| &entry.path).collect();
        inventory
            .worktree
            .iter()
            .map(|relative| {
                // A path that is not UTF-8 is judged and reported with each undecodable
                // byte replaced.
                let path = relative.lossy().into_owned();
                let mode = modes.get(relative).copied();
                let from_index =
                    inventory.scope == Scope::Index || inventory.skipped.contains(relative);
                let gitlink = mode == Some("160000")
                    && (from_index
                        || std::fs::metadata(relative.under(root))
                            .is_ok_and(|entry| entry.is_dir()));
                let source = if gitlink {
                    Source::Gitlink
                } else if from_index && tracked.contains(relative) {
                    Source::Index {
                        symlink: mode == Some("120000"),
                    }
                } else {
                    Source::Worktree
                };
                let excluded = self
                    .declarations
                    .excluded(&declarations::glob_name(relative.as_bytes()));
                Plan {
                    relative,
                    path,
                    source,
                    excluded,
                }
            })
            .collect()
    }

    /// Judge one listed path by its name and by `read`, its payload; a submodule is
    /// judged without one.
    fn judge(&self, plan: &Plan, read: Read) -> Judged {
        let path = &plan.path;
        let gitlink = plan.source == Source::Gitlink;
        let mut found = Details::new();
        let mut unreadable = false;
        let mut owner_policy_member = false;
        if plan.excluded {
            for kind in rules::kinds_in_path(path, &self.owner_path_options()) {
                if OWNER_PRIVACY_KINDS.contains(&kind) {
                    found.entry(kind.to_owned()).or_default();
                }
            }
            if rules::is_owner_policy_path(path) {
                found.entry(rules::PRIVATE_PATH.to_owned()).or_default();
            }
            if gitlink {
                found.insert(EXTERNAL_REPOSITORY.into(), SUBMODULE_DETAIL.into());
            } else {
                match read {
                    Ok((bytes, _)) => {
                        let content = payload::owner_details(bytes, self.owner_text_options(path));
                        owner_policy_member = content.owner_policy_member;
                        found.extend(content.details);
                    }
                    Err(()) => unreadable = true,
                }
            }
        } else {
            for kind in rules::kinds_in_path(path, &self.path_options()) {
                found.entry(kind.to_owned()).or_default();
            }
            found.extend(
                self.declarations
                    .provenance(&declarations::glob_name(plan.relative.as_bytes())),
            );
            if gitlink {
                found.insert(EXTERNAL_REPOSITORY.into(), SUBMODULE_DETAIL.into());
            } else {
                match read {
                    Ok((bytes, symlink)) => {
                        if symlink && symlink_target_escapes(path, bytes) {
                            found
                                .entry(rules::ESCAPES_REPOSITORY.to_owned())
                                .or_default();
                        }
                        let checks = Checks {
                            text: self.text_options(path),
                            path: self.path_options(),
                            forbid_png_metadata: self.exposure.forbid_png_metadata,
                        };
                        let content = payload::details(bytes, &checks);
                        owner_policy_member = content.owner_policy_member;
                        found.extend(content.details);
                        // Only the current tree: a workflow since guarded or removed
                        // starts no job.
                        if let Some(detail) =
                            hosted_ci::finding(path, bytes, self.exposure.hosted_ci)
                        {
                            found.insert(hosted_ci::HOSTED_CI.to_owned(), detail);
                        }
                    }
                    Err(()) => unreadable = true,
                }
            }
        }
        Judged {
            path: path.clone(),
            named: std::str::from_utf8(plan.relative.as_bytes()).is_ok(),
            found: found.into_iter().collect(),
            unreadable,
            excluded: plan.excluded,
            // As the reference records it, a submodule's own entry has no owner-policy
            // exception unless it is excluded; an archive holding an owner-policy file
            // has one.
            owner_policy_file: ((plan.excluded || !gitlink) && rules::is_owner_policy_path(path))
                || owner_policy_member,
        }
    }

    /// Judge the paths the index publishes, one piece of indexed objects at a time:
    /// each piece is read with one Git process, and its paths are judged in parallel.
    /// A piece that cannot be read leaves its paths unreadable, as a path without a
    /// merged index entry is.
    fn judge_indexed(
        &self,
        root: &Path,
        inventory: &Inventory,
        plans: &[Plan],
        slots: &[OnceLock<Judged>],
        cancel: &Cancel,
    ) -> Result<(), Fault> {
        let indexed: Vec<usize> = (0..plans.len())
            .filter(|&index| matches!(plans[index].source, Source::Index { .. }))
            .collect();
        if indexed.is_empty() {
            return Ok(());
        }
        let wanted = indexed.iter().map(|&index| plans[index].relative);
        let payloads = IndexPayloads::new(root, inventory, wanted, self.budget, cancel)?;
        let mut by_object: HashMap<&str, Vec<usize>> = HashMap::new();
        for &index in &indexed {
            match payloads.object(plans[index].relative) {
                Some(object) => by_object.entry(object).or_default().push(index),
                None => self.judge_into(slots, plans, index, Err(())),
            }
        }
        for piece in payloads.pieces() {
            if cancel.requested() {
                return Err(Fault::Interrupted);
            }
            let blobs = match index::read(root, piece, cancel) {
                Ok(blobs) => Some(blobs),
                Err(Fault::Interrupted) => return Err(Fault::Interrupted),
                Err(_) => None,
            };
            let members: Vec<usize> = piece
                .iter()
                .flat_map(|object| by_object.get(object.as_str()).into_iter().flatten())
                .copied()
                .collect();
            members.par_iter().for_each(|&index| {
                let read = match (&blobs, plans[index].source) {
                    (Some(blobs), Source::Index { symlink }) => payloads
                        .object(plans[index].relative)
                        .and_then(|object| blobs.get(object))
                        .map(|bytes| (bytes.as_slice(), symlink))
                        .ok_or(()),
                    _ => Err(()),
                };
                self.judge_into(slots, plans, index, read);
            });
        }
        Ok(())
    }

    fn judge_into(&self, slots: &[OnceLock<Judged>], plans: &[Plan], index: usize, read: Read) {
        let judged = self.judge(&plans[index], read);
        slots[index].set(judged).expect("each slot is judged once");
    }

    /// Judge every path the worktree holds, each into its own slot.
    fn judge_worktree(
        &self,
        root: &Path,
        plans: &[Plan],
        slots: &[OnceLock<Judged>],
        cancel: &Cancel,
    ) -> Result<(), Fault> {
        let members: Vec<usize> = (0..plans.len())
            .filter(|&index| !matches!(plans[index].source, Source::Index { .. }))
            .collect();
        let sizes: Vec<u64> = members
            .par_iter()
            .map(|&index| match plans[index].source {
                Source::Worktree => std::fs::symlink_metadata(plans[index].relative.under(root))
                    .map_or(0, |entry| entry.len()),
                _ => 0,
            })
            .collect();
        // Largest first; files of one size keep the inventory's order.
        let mut order: Vec<usize> = (0..members.len()).collect();
        order.sort_by_key(|&position| std::cmp::Reverse(sizes[position]));
        let next = AtomicUsize::new(0);
        let budget = Budget::new(self.budget);
        // Each worker takes the next file in size order, so the largest files start first
        // whichever worker is free.
        rayon::scope(|scope| {
            for _ in 0..rayon::current_num_threads() {
                scope.spawn(|_| {
                    while !cancel.requested() {
                        let Some(&position) = order.get(next.fetch_add(1, Ordering::Relaxed))
                        else {
                            break;
                        };
                        let index = members[position];
                        let _held = budget.hold(sizes[position]);
                        if plans[index].source == Source::Gitlink {
                            self.judge_into(slots, plans, index, Err(()));
                            continue;
                        }
                        let payload = payload::read(root, plans[index].relative);
                        let read = payload
                            .as_ref()
                            .map(|payload| (payload.bytes.as_slice(), payload.symlink))
                            .map_err(|_| ());
                        self.judge_into(slots, plans, index, read);
                    }
                });
            }
        });
        if cancel.requested() {
            return Err(Fault::Interrupted);
        }
        Ok(())
    }
}

/// What a submodule's finding says.
const SUBMODULE_DETAIL: &str = "Git submodule content is not audited";

impl PolicyScan for ExposureScan<'_> {
    fn scan(
        &self,
        root: &Path,
        inventory: &Inventory,
        cancel: &Cancel,
    ) -> Result<PolicyOutcome, Fault> {
        let plans = self.plans(root, inventory);
        let slots: Vec<OnceLock<Judged>> = plans.iter().map(|_| OnceLock::new()).collect();
        // The ignore checks are Git processes of their own; they run beside the judging.
        let (judged, unignored) = std::thread::scope(|scope| {
            let unignored = scope.spawn(|| {
                let required = &self.exposure.required_ignores;
                declarations::unignored(root, required, &inventory.index, cancel)
            });
            let judged = self
                .judge_indexed(root, inventory, &plans, &slots, cancel)
                .and_then(|()| self.judge_worktree(root, &plans, &slots, cancel));
            (
                judged,
                unignored
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            )
        });
        judged?;
        let unignored = unignored?;
        let judged = slots
            .into_iter()
            .map(|slot| slot.into_inner().expect("every slot is judged"))
            .collect();
        let values_declared = !self.owner.private_values.is_empty();
        Ok(report(judged, &self.exposure.baseline, unignored, values_declared).outcome())
    }
}

/// The report of the judged paths, in their order, then of the paths that must be
/// ignored and are not. The baseline and the exclusions are applied in this pass.
fn report(
    judged: Vec<Judged>,
    baseline: &[(String, Vec<String>)],
    unignored: Vec<String>,
    values_declared: bool,
) -> Report {
    let mut ledger = Ledger::new(baseline);
    let mut report = Report::default();
    for file in judged {
        if file.excluded {
            report.excluded.push(file.path.clone());
            if file.named {
                ledger.forget(&file.path);
            }
        }
        if file.unreadable {
            report.unreadable.push(file.path.clone());
        }
        for (kind, detail) in file.found {
            let unsuppressible = file.owner_policy_file && kind == rules::PRIVATE_PATH;
            let finding = Finding {
                path: file.path.clone(),
                kind,
                detail,
            };
            if file.named {
                ledger.record(finding, unsuppressible, &mut report);
            } else {
                ledger.record_unnamed(finding, &mut report);
            }
        }
    }
    for path in unignored {
        let finding = Finding {
            path,
            kind: rules::NOT_IGNORED.into(),
            detail: String::new(),
        };
        ledger.record(finding, false, &mut report);
    }
    report.stale = ledger.stale(values_declared);
    report
}

/// A count of bytes the workers share: holding a file's size waits until that many
/// bytes are free. A hold larger than the whole budget takes the whole budget.
struct Budget {
    capacity: u64,
    free: Mutex<u64>,
    released: Condvar,
}

impl Budget {
    fn new(capacity: u64) -> Budget {
        Budget {
            capacity,
            free: Mutex::new(capacity),
            released: Condvar::new(),
        }
    }

    fn hold(&self, bytes: u64) -> Held<'_> {
        let bytes = bytes.min(self.capacity);
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        while *free < bytes {
            free = self
                .released
                .wait(free)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *free -= bytes;
        Held {
            budget: self,
            bytes,
        }
    }
}

/// Bytes of a [`Budget`] held until dropped.
struct Held<'b> {
    budget: &'b Budget,
    bytes: u64,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut free = self
            .budget
            .free
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *free += self.bytes;
        self.budget.released.notify_all();
    }
}

#[cfg(test)]
mod tests;
