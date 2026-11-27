//! The baseline (`[exposure.baseline]`): adoption debt a repository records so it can
//! adopt the gate while it still fails it. A recorded finding passes and is reported as
//! baselined; a record that no longer matches is stale and fails, so the debt can only
//! shrink. The record and stale logic of `audit.scan`.

use std::collections::{BTreeSet, HashMap};

use super::UNSUPPRESSIBLE_KINDS;
use super::scan::{Finding, Report};
use crate::rules::DECLARED_NAME;

/// The records of one scan, and which of them no finding has matched yet.
pub struct Ledger<'b> {
    /// Each recorded path with its kinds.
    recorded: HashMap<&'b str, Vec<&'b str>>,
    /// The kinds of each path no finding has matched, in the baseline's order; `None`
    /// once the path is excluded, whose records cannot go stale.
    unmatched: Vec<(&'b str, Option<BTreeSet<&'b str>>)>,
    position: HashMap<&'b str, usize>,
}

impl<'b> Ledger<'b> {
    pub fn new(baseline: &'b [(String, Vec<String>)]) -> Ledger<'b> {
        let kinds = |kinds: &'b [String]| kinds.iter().map(String::as_str);
        Ledger {
            recorded: baseline
                .iter()
                .map(|(path, recorded)| (path.as_str(), kinds(recorded).collect()))
                .collect(),
            unmatched: baseline
                .iter()
                .map(|(path, recorded)| (path.as_str(), Some(kinds(recorded).collect())))
                .collect(),
            position: baseline
                .iter()
                .enumerate()
                .map(|(index, (path, _))| (path.as_str(), index))
                .collect(),
        }
    }

    /// An excluded path's records are never stale: nothing that would match them is
    /// judged.
    pub fn forget(&mut self, path: &str) {
        if let Some(&index) = self.position.get(path) {
            self.unmatched[index].1 = None;
        }
    }

    /// Put a finding into the report: baselined when a record accepts it, new otherwise.
    /// A finding of a kind no baseline accepts, or one `unsuppressible` marks, is new
    /// even when recorded, though the record still counts as matched.
    pub fn record(&mut self, finding: Finding, unsuppressible: bool, report: &mut Report) {
        let is_recorded = self
            .recorded
            .get(finding.path.as_str())
            .is_some_and(|kinds| kinds.contains(&finding.kind.as_str()));
        if is_recorded
            && let Some(&index) = self.position.get(finding.path.as_str())
            && let Some(kinds) = &mut self.unmatched[index].1
        {
            kinds.remove(finding.kind.as_str());
        }
        if is_recorded && !unsuppressible && !UNSUPPRESSIBLE_KINDS.contains(&finding.kind.as_str())
        {
            report.baselined.push(finding);
        } else {
            report.new.push(finding);
        }
    }

    /// Put a finding on a path no record can name into the report: new, and matching no
    /// record. Its path is not UTF-8, so it is reported by a lossy name that a TOML key
    /// could hold but that stands for every path with the same replaced bytes.
    pub fn record_unnamed(&mut self, finding: Finding, report: &mut Report) {
        report.new.push(finding);
    }

    /// The failure line of each record no finding matched, by path in the baseline's
    /// order and by kind. A recorded private value is not stale while no values are
    /// declared: a clone without the owner's list cannot evaluate it, and must still be
    /// able to run the structural rules.
    pub fn stale(self, values_declared: bool) -> Vec<String> {
        let mut lines = Vec::new();
        for (path, kinds) in self.unmatched {
            for kind in kinds.into_iter().flatten() {
                if kind == DECLARED_NAME && !values_declared {
                    continue;
                }
                lines.push(format!(
                    "{path}: no longer carries '{kind}'; remove it from the baseline"
                ));
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn baseline(records: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
        records
            .iter()
            .map(|(path, kinds)| {
                (
                    (*path).to_owned(),
                    kinds.iter().map(|kind| (*kind).to_owned()).collect(),
                )
            })
            .collect()
    }

    fn finding(path: &str, kind: &str) -> Finding {
        Finding {
            path: path.into(),
            kind: kind.into(),
            detail: String::new(),
        }
    }

    fn lines(findings: &[Finding]) -> Vec<String> {
        findings.iter().map(Finding::to_string).collect()
    }

    #[test]
    fn a_recorded_finding_is_baselined_and_another_kind_is_new() {
        let records = baseline(&[("config.toml", &["home-directory"])]);
        let mut ledger = Ledger::new(&records);
        let mut report = Report::default();
        ledger.record(finding("config.toml", "home-directory"), false, &mut report);
        ledger.record(
            finding("config.toml", "escapes-repository"),
            false,
            &mut report,
        );
        ledger.record(finding("other.toml", "home-directory"), false, &mut report);
        assert_eq!(lines(&report.baselined), ["config.toml: home-directory"]);
        assert_eq!(
            lines(&report.new),
            [
                "config.toml: escapes-repository",
                "other.toml: home-directory"
            ]
        );
        assert!(ledger.stale(true).is_empty());
    }

    #[test]
    fn an_unsuppressible_finding_is_new_and_still_matches_its_record() {
        let records = baseline(&[
            ("notes.txt", &["owner-workflow"]),
            ("asset.bin", &["external-content"]),
            (".publication-owner.toml", &["private-path"]),
        ]);
        let mut ledger = Ledger::new(&records);
        let mut report = Report::default();
        ledger.record(finding("notes.txt", "owner-workflow"), false, &mut report);
        ledger.record(finding("asset.bin", "external-content"), false, &mut report);
        ledger.record(
            finding(".publication-owner.toml", "private-path"),
            true,
            &mut report,
        );
        assert!(report.baselined.is_empty());
        assert_eq!(report.new.len(), 3);
        assert!(ledger.stale(true).is_empty());
    }

    #[test]
    fn records_no_finding_matched_are_stale_in_baseline_order_and_by_kind() {
        let records = baseline(&[
            ("z.toml", &["home-directory", "escapes-repository"]),
            ("a.toml", &["private-value"]),
            ("excluded.toml", &["home-directory"]),
        ]);
        let mut ledger = Ledger::new(&records);
        ledger.forget("excluded.toml");
        ledger.forget("not-recorded.toml");
        assert_eq!(
            ledger.stale(true),
            [
                "z.toml: no longer carries 'escapes-repository'; remove it from the baseline",
                "z.toml: no longer carries 'home-directory'; remove it from the baseline",
                "a.toml: no longer carries 'private-value'; remove it from the baseline",
            ]
        );
    }

    #[test]
    fn a_recorded_private_value_is_not_stale_while_no_values_are_declared() {
        let records = baseline(&[("a.toml", &["private-value", "home-directory"])]);
        assert_eq!(
            Ledger::new(&records).stale(false),
            ["a.toml: no longer carries 'home-directory'; remove it from the baseline"]
        );
    }
}
