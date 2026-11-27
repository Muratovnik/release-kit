//! The policy scan of the worktree (`audit.scan`): every inventoried file judged by the
//! path and content rules, the files in parallel and the report in inventory order.
//!
//! The files are judged on the rayon pool, the largest first, so the longest one does
//! not start last. Each file is read and decoded once, and a budget of bytes bounds how
//! much file content the workers hold at once. Each result goes into the slot of its
//! path, so nothing in the report depends on scheduling: the report is built by one
//! sequential pass over the slots, in the order of the inventory.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};

use rayon::prelude::*;
use serde_json::{Value, json};

use crate::audit::{PolicyOutcome, PolicyScan};
use crate::config::Exposure;
use crate::exposure::payload;
use crate::fault::Fault;
use crate::inventory::{GitPath, Inventory};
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

/// What the scan established about one listed path.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Judged {
    path: String,
    /// Each kind found with its detail, sorted by kind as the reference records them.
    found: Vec<(String, String)>,
    /// Whether the payload could not be read; the kinds of the path alone still count.
    unreadable: bool,
}

/// The repository policy and the owner's rules over the worktree.
pub struct ExposureScan<'p> {
    exposure: &'p Exposure,
    owner: &'p OwnerRules,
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
            patterns: policy
                .rules
                .patterns
                .iter()
                .map(|pattern| PrivatePattern {
                    name: pattern.name.clone(),
                    kind: pattern.kind.as_str().to_owned(),
                    regex: pattern.regex.clone(),
                })
                .collect(),
            providers: exposure
                .providers
                .iter()
                .map(|provider| (provider.name.clone(), provider.allowed_surfaces.clone()))
                .collect(),
            budget: CONTENT_BUDGET,
        }
    }

    fn path_options(&self) -> PathOptions<'_> {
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

    fn text_options<'a>(&'a self, relative_path: &'a str) -> TextOptions<'a> {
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
        }
    }

    /// Judge one listed path by its name and its payload.
    fn judge(&self, root: &Path, relative: &GitPath) -> Judged {
        // A path that is not UTF-8 is judged and reported with each undecodable byte
        // replaced.
        let path = relative.lossy().into_owned();
        let mut found: BTreeMap<String, String> = rules::kinds_in_path(&path, &self.path_options())
            .into_iter()
            .map(|kind| (kind.to_owned(), String::new()))
            .collect();
        let mut unreadable = false;
        match payload::read(root, relative) {
            Ok(payload) => {
                if payload.symlink && symlink_target_escapes(&path, &payload.bytes) {
                    found
                        .entry(rules::ESCAPES_REPOSITORY.to_owned())
                        .or_default();
                }
                let content = payload::content_findings(&payload.bytes, &self.text_options(&path));
                for (kind, detail) in content.iter() {
                    found.insert(kind.to_owned(), detail.to_owned());
                }
            }
            Err(_) => unreadable = true,
        }
        Judged {
            path,
            found: found.into_iter().collect(),
            unreadable,
        }
    }

    /// Judge every path present in the worktree, each into its own slot.
    fn judge_all(
        &self,
        root: &Path,
        paths: &[GitPath],
        cancel: &Cancel,
    ) -> Result<Vec<Judged>, Fault> {
        let sizes: Vec<u64> = paths
            .par_iter()
            .map(|relative| {
                std::fs::symlink_metadata(relative.under(root)).map_or(0, |entry| entry.len())
            })
            .collect();
        // Largest first; files of one size keep the inventory's order.
        let mut order: Vec<usize> = (0..paths.len()).collect();
        order.sort_by_key(|&index| std::cmp::Reverse(sizes[index]));
        let slots: Vec<OnceLock<Judged>> = paths.iter().map(|_| OnceLock::new()).collect();
        let next = AtomicUsize::new(0);
        let budget = Budget::new(self.budget);
        // Each worker takes the next file in size order, so the largest files start first
        // whichever worker is free.
        rayon::scope(|scope| {
            for _ in 0..rayon::current_num_threads() {
                scope.spawn(|_| {
                    while !cancel.requested() {
                        let Some(&index) = order.get(next.fetch_add(1, Ordering::Relaxed)) else {
                            break;
                        };
                        let _held = budget.hold(sizes[index]);
                        let judged = self.judge(root, &paths[index]);
                        slots[index].set(judged).expect("each slot is judged once");
                    }
                });
            }
        });
        if cancel.requested() {
            return Err(Fault::Interrupted);
        }
        Ok(slots
            .into_iter()
            .map(|slot| slot.into_inner().expect("every slot is judged"))
            .collect())
    }
}

impl PolicyScan for ExposureScan<'_> {
    fn scan(
        &self,
        root: &Path,
        inventory: &Inventory,
        cancel: &Cancel,
    ) -> Result<PolicyOutcome, Fault> {
        let judged = self.judge_all(root, &inventory.worktree, cancel)?;
        Ok(report(judged).outcome())
    }
}

/// The report of the judged paths, in their order. The baseline and the exclusions are
/// applied in this pass.
fn report(judged: Vec<Judged>) -> Report {
    let mut report = Report::default();
    for file in judged {
        if file.unreadable {
            report.unreadable.push(file.path.clone());
        }
        for (kind, detail) in file.found {
            report.new.push(Finding {
                path: file.path.clone(),
                kind,
                detail,
            });
        }
    }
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
