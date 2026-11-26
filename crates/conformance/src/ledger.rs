//! Ledgers: the cases one implementation is known not to meet, and why.
//!
//! The cases stay neutral: each describes the contract any `relkit` must meet. What
//! one implementation does not meet is listed in its own ledger in `ledgers/`, which
//! `RELKIT_CONFORMANCE_LEDGER` selects by name; without it the suite is strict.
//!
//! - `[pending]` lists a case the implementation does not meet yet:
//!   `"case" = "the surface it needs, in plain words"`.
//! - `[differs]` lists a case the implementation meets differently by design:
//!   `"case" = "DIFFERENCES.md#<id>"`, naming the approved record of the difference.
//!
//! Every case still runs. A listed case whose result differs from the case passes and
//! is shown under its table's name. A listed case that meets the case fails the run
//! until it is removed from the ledger, so a ledger only ever shrinks by evidence. A
//! harness error (no executable, a fixture that cannot be built, a missing engine
//! archive, an invalid case) is never a result and a ledger never absorbs it.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::Verdict;

/// The variable naming the ledger a run uses.
pub const LEDGER: &str = "RELKIT_CONFORMANCE_LEDGER";

/// The record file `[differs]` entries point into.
pub const DIFFERENCES: &str = "DIFFERENCES.md";

/// Why a case is listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listing {
    /// Not met yet; the surface it needs.
    Pending(String),
    /// Met differently by design; the record's anchor in `DIFFERENCES.md`.
    Differs(String),
}

impl Listing {
    /// The table that lists it, which is also how a run shows the case.
    pub fn table(&self) -> &'static str {
        match self {
            Listing::Pending(_) => "pending",
            Listing::Differs(_) => "differs",
        }
    }

    fn note(&self) -> &str {
        match self {
            Listing::Pending(note) | Listing::Differs(note) => note,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    pending: BTreeMap<String, String>,
    #[serde(default)]
    differs: BTreeMap<String, String>,
}

/// The cases one run expects not to be met; empty for a strict run.
#[derive(Debug, Default)]
pub struct Ledger {
    /// The ledger's name, or empty for a strict run.
    pub name: String,
    entries: BTreeMap<String, Listing>,
}

/// The directory holding the ledgers.
pub fn directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("ledgers")
}

impl Ledger {
    /// The ledger `value` names (the value of `RELKIT_CONFORMANCE_LEDGER`), checked
    /// against the known cases and `DIFFERENCES.md`; strict when unset or empty.
    pub fn load(value: Option<OsString>, cases: &[String]) -> Result<Ledger, String> {
        let Some(value) = value.filter(|value| !value.is_empty()) else {
            return Ok(Ledger::default());
        };
        let directory = directory();
        let known = || -> String {
            let mut names: Vec<String> = std::fs::read_dir(&directory)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|entry| {
                    let path = entry.path();
                    (path.extension()? == "toml")
                        .then(|| path.file_stem()?.to_str().map(str::to_owned))?
                })
                .collect();
            names.sort();
            names.join(", ")
        };
        let name = value
            .to_str()
            .filter(|name| {
                !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            })
            .ok_or_else(|| {
                format!(
                    "{LEDGER} names a ledger by its name in {}, such as rust; got {value:?}. \
                     Known: {}",
                    directory.display(),
                    known()
                )
            })?;
        let path = directory.join(format!("{name}.toml"));
        let text = std::fs::read_to_string(&path).map_err(|error| {
            format!(
                "{LEDGER}={name}: cannot read {}: {error}. Known: {}",
                path.display(),
                known()
            )
        })?;
        let differences = Path::new(env!("CARGO_MANIFEST_DIR")).join(DIFFERENCES);
        let differences = std::fs::read_to_string(&differences)
            .map_err(|error| format!("cannot read {}: {error}", differences.display()))?;
        Ledger::parse(name, &text, cases, &differences)
    }

    /// A ledger from its text, refused when it names a case that does not exist, lists
    /// a case twice or points at a record `differences` does not hold.
    pub fn parse(
        name: &str,
        text: &str,
        cases: &[String],
        differences: &str,
    ) -> Result<Ledger, String> {
        let file: File =
            toml::from_str(text).map_err(|error| format!("ledger {name} is invalid: {error}"))?;
        let mut problems = Vec::new();
        let mut entries = BTreeMap::new();
        let listed = file
            .pending
            .into_iter()
            .map(|(case, note)| (case, Listing::Pending(note)))
            .chain(
                file.differs
                    .into_iter()
                    .map(|(case, record)| (case, Listing::Differs(record))),
            );
        for (case, listing) in listed {
            if !cases.contains(&case) {
                problems.push(format!("names {case:?}, which is not a case"));
            }
            match &listing {
                Listing::Pending(note) if note.trim().is_empty() => {
                    problems.push(format!("[pending] {case:?} names no surface"));
                }
                Listing::Differs(record) => {
                    if let Err(problem) = record_exists(record, differences) {
                        problems.push(format!("[differs] {case:?}: {problem}"));
                    }
                }
                Listing::Pending(_) => {}
            }
            if let Some(earlier) = entries.insert(case.clone(), listing) {
                problems.push(format!(
                    "lists {case:?} under both [{}] and [differs]",
                    earlier.table()
                ));
            }
        }
        if !problems.is_empty() {
            return Err(format!("ledger {name} {}", problems.join("; ")));
        }
        Ok(Ledger {
            name: name.to_owned(),
            entries,
        })
    }

    /// Why `case` is listed, if it is.
    pub fn listing(&self, case: &str) -> Option<&Listing> {
        self.entries.get(case)
    }

    /// How many cases each table lists.
    pub fn counts(&self) -> (usize, usize) {
        let pending = self
            .entries
            .values()
            .filter(|listing| matches!(listing, Listing::Pending(_)))
            .count();
        (pending, self.entries.len() - pending)
    }

    /// The test outcome of `case` with this `verdict`: a listed case must still differ,
    /// an unlisted one must be met.
    pub fn judge(&self, case: &str, verdict: Verdict) -> Result<(), String> {
        match (self.listing(case), verdict) {
            (None, Verdict::Meets) | (Some(_), Verdict::Misses(_)) => Ok(()),
            (None, Verdict::Misses(differences)) => Err(differences),
            (Some(listing), Verdict::Meets) => Err(format!(
                "this case now passes, but ledger {} lists it under [{}] ({}): remove it from \
                 the ledger",
                self.name,
                listing.table(),
                listing.note()
            )),
        }
    }
}

/// Check that `record`, `DIFFERENCES.md#<id>`, names an entry of `differences`.
fn record_exists(record: &str, differences: &str) -> Result<(), String> {
    let id = record
        .strip_prefix(DIFFERENCES)
        .and_then(|rest| rest.strip_prefix('#'))
        .filter(|id| !id.is_empty())
        .ok_or_else(|| format!("{record:?} is not {DIFFERENCES}#<id>"))?;
    if differences.contains(&format!("<a id=\"{id}\"></a>")) {
        Ok(())
    } else {
        Err(format!("{DIFFERENCES} has no record with the id {id:?}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFFERENCES_TEXT: &str = "## <a id=\"d1\"></a>D1. One\n\n## <a id=\"d2\"></a>D2. Two\n";

    fn cases() -> Vec<String> {
        ["first", "second", "third"].map(str::to_owned).to_vec()
    }

    fn parse(text: &str) -> Result<Ledger, String> {
        Ledger::parse("example", text, &cases(), DIFFERENCES_TEXT)
    }

    #[test]
    fn a_ledger_lists_pending_and_differing_cases() {
        let ledger = parse(
            "[pending]\nfirst = \"the worktree scan\"\n\n[differs]\nsecond = \"DIFFERENCES.md#d2\"\n",
        )
        .expect("a valid ledger");
        assert_eq!(
            ledger.listing("first"),
            Some(&Listing::Pending("the worktree scan".into()))
        );
        assert_eq!(
            ledger.listing("second"),
            Some(&Listing::Differs("DIFFERENCES.md#d2".into()))
        );
        assert_eq!(ledger.listing("third"), None);
        assert_eq!(ledger.counts(), (1, 1));
    }

    #[test]
    fn a_ledger_naming_an_unknown_case_is_refused() {
        let problem = parse("[pending]\nfourth = \"a surface\"\n").expect_err("unknown case");
        assert!(
            problem.contains("\"fourth\", which is not a case"),
            "{problem}"
        );
    }

    #[test]
    fn a_differs_entry_must_name_an_existing_record() {
        for (record, wanted) in [
            ("DIFFERENCES.md#d3", "no record with the id \"d3\""),
            ("DIFFERENCES.md#", "is not DIFFERENCES.md#<id>"),
            ("NOTES.md#d1", "is not DIFFERENCES.md#<id>"),
            ("d1", "is not DIFFERENCES.md#<id>"),
        ] {
            let problem =
                parse(&format!("[differs]\nfirst = \"{record}\"\n")).expect_err("a missing record");
            assert!(problem.contains(wanted), "{record}: {problem}");
        }
    }

    #[test]
    fn a_case_listed_twice_an_empty_surface_or_an_unknown_table_is_refused() {
        let twice = parse("[pending]\nfirst = \"a\"\n[differs]\nfirst = \"DIFFERENCES.md#d1\"\n")
            .expect_err("listed twice");
        assert!(twice.contains("under both"), "{twice}");
        let empty = parse("[pending]\nfirst = \" \"\n").expect_err("no surface");
        assert!(empty.contains("names no surface"), "{empty}");
        let table = parse("[skipped]\nfirst = \"a\"\n").expect_err("unknown table");
        assert!(table.contains("invalid"), "{table}");
    }

    #[test]
    fn a_listed_case_must_still_differ_and_an_unlisted_one_must_pass() {
        let ledger = parse("[pending]\nfirst = \"the worktree scan\"\n").expect("valid");
        let misses = || Verdict::Misses("exit code: expected 1, got 2".into());

        assert_eq!(ledger.judge("first", misses()), Ok(()));
        assert_eq!(ledger.judge("second", Verdict::Meets), Ok(()));
        assert_eq!(
            ledger.judge("second", misses()),
            Err("exit code: expected 1, got 2".into())
        );
        let ratchet = ledger
            .judge("first", Verdict::Meets)
            .expect_err("a listed case that passes fails the run");
        assert!(ratchet.contains("remove it from the ledger"), "{ratchet}");
        assert!(
            ratchet.contains("[pending] (the worktree scan)"),
            "{ratchet}"
        );
    }

    #[test]
    fn without_a_ledger_the_run_is_strict() {
        for value in [None, Some(OsString::new())] {
            let ledger = Ledger::load(value, &cases()).expect("strict");
            assert_eq!(ledger.counts(), (0, 0));
            assert!(ledger.judge("first", Verdict::Misses("x".into())).is_err());
        }
    }

    #[test]
    fn an_unknown_ledger_name_is_refused_with_the_known_ones() {
        for value in ["no-such-ledger", "../rust", "ledgers/rust.toml", "Rust"] {
            let problem = Ledger::load(Some(value.into()), &cases()).expect_err("unknown ledger");
            assert!(
                problem.contains("Known: reference, rust"),
                "{value}: {problem}"
            );
        }
    }
}
