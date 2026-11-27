//! What `relkit.toml` declares about paths beside the rules: the paths excluded from
//! the public rules, the provenance of test data, and the paths the repository must
//! ignore. Every glob is matched as `fnmatch.fnmatchcase` matches it, with the case
//! it is written in, on every platform.

use std::path::Path;

use super::payload::Details;
use super::{MACHINE_DERIVED, PROVENANCE_CONFLICT, PROVENANCE_MISSING};
use crate::config::{Exposure, ProvenanceKind};
use crate::fault::Fault;
use crate::git;
use crate::process::Cancel;
use crate::text::glob::Glob;

/// The path declarations of `[exposure]`, each glob compiled once for the whole scan.
pub struct Declarations {
    exclude: Vec<Glob>,
    provenance_required: Vec<Glob>,
    provenance: Vec<(Glob, ProvenanceKind)>,
}

impl Declarations {
    pub fn new(exposure: &Exposure) -> Declarations {
        let globs =
            |patterns: &[String]| patterns.iter().map(|pattern| Glob::new(pattern)).collect();
        Declarations {
            exclude: globs(&exposure.exclude),
            provenance_required: globs(&exposure.provenance_required),
            provenance: exposure
                .provenance
                .iter()
                .map(|(pattern, kind)| (Glob::new(pattern), *kind))
                .collect(),
        }
    }

    /// Whether `exclude` names the path: only the owner's checks still apply to it.
    pub fn excluded(&self, relative: &str) -> bool {
        self.exclude.iter().any(|glob| glob.matches(relative))
    }

    /// `audit._provenance_details`: a path `provenance_required` names that declares no
    /// provenance, a path declarations disagree about, and declared machine-derived
    /// material, which is a finding even though declared.
    pub fn provenance(&self, relative: &str) -> Details {
        let mut kinds: Vec<ProvenanceKind> = Vec::new();
        for (glob, kind) in &self.provenance {
            if glob.matches(relative) && !kinds.contains(kind) {
                kinds.push(*kind);
            }
        }
        let mut found = Details::new();
        if kinds.len() > 1 {
            found.insert(
                PROVENANCE_CONFLICT.into(),
                "path matches conflicting provenance declarations".into(),
            );
        }
        if kinds.is_empty()
            && self
                .provenance_required
                .iter()
                .any(|glob| glob.matches(relative))
        {
            found.insert(
                PROVENANCE_MISSING.into(),
                "publication candidate has no provenance declaration".into(),
            );
        }
        if kinds.contains(&ProvenanceKind::MachineDerived) {
            found.insert(
                MACHINE_DERIVED.into(),
                "declared as derived from an owner's machine".into(),
            );
        }
        found
    }
}

/// `audit.unignored`: which of the paths that must be ignored are not, in their order.
///
/// `--no-index` answers a path already tracked against the ignore rules too, so a
/// surface that must never come back is verified even while it is still there.
pub fn unignored(root: &Path, required: &[String], cancel: &Cancel) -> Result<Vec<String>, Fault> {
    let mut missing = Vec::new();
    for path in required {
        let output = git::run(
            root,
            &["check-ignore", "--quiet", "--no-index", "--", path],
            None,
            cancel,
        )?;
        if !output.success() {
            missing.push(path.clone());
        }
    }
    Ok(missing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;

    fn declarations(exposure: &str) -> Declarations {
        let directory = tempfile::tempdir().expect("scratch");
        let config = config::parse(directory.path(), &format!("[exposure]\n{exposure}"))
            .expect("relkit.toml");
        Declarations::new(&config.exposure)
    }

    fn kinds(found: &Details) -> Vec<&str> {
        found.keys().map(String::as_str).collect()
    }

    #[test]
    fn provenance_names_what_is_missing_conflicting_or_machine_derived() {
        let declared = declarations(
            "provenance_required = [\"data/*\"]\n\
             [exposure.provenance]\n\
             \"data/synthetic/*\" = \"synthetic\"\n\
             \"data/also/*\" = \"synthetic\"\n\
             \"data/also/deep/*\" = \"synthetic\"\n\
             \"data/mixed/*\" = \"anonymized\"\n\
             \"data/mixed/derived/*\" = \"machine-derived\"\n",
        );
        assert_eq!(
            kinds(&declared.provenance("data/plain.json")),
            ["provenance-missing"]
        );
        assert!(declared.provenance("data/synthetic/a.json").is_empty());
        // Two declarations of one provenance agree.
        assert!(declared.provenance("data/also/deep/a.json").is_empty());
        assert_eq!(
            kinds(&declared.provenance("data/mixed/derived/a.json")),
            ["machine-derived", "provenance-conflict"]
        );
        // Outside what provenance_required names, nothing is missing.
        assert!(declared.provenance("docs/plain.json").is_empty());
    }

    #[test]
    fn an_exclusion_matches_with_its_case_and_across_directories() {
        let declared = declarations("exclude = [\"tests/*\"]\n");
        assert!(declared.excluded("tests/deep/fixture.toml"));
        assert!(!declared.excluded("Tests/fixture.toml"));
        assert!(!declared.excluded("src/tests/fixture.toml"));
    }

    #[test]
    fn a_required_ignore_the_rules_do_not_ignore_is_named_even_when_tracked() {
        let directory = tempfile::tempdir().expect("scratch");
        let root = directory.path();
        let cancel = Cancel::new();
        let git = |arguments: &[&str]| {
            let output = git::run(root, arguments, None, &cancel).expect("git");
            assert!(output.success(), "{}", output.message("git failed"));
        };
        git(&["init", "-q"]);
        std::fs::write(root.join(".gitignore"), "/.state\n").expect("ignore");
        std::fs::write(root.join(".state"), "tracked anyway\n").expect("state");
        git(&["add", "-f", ".gitignore", ".state"]);
        let required = [".state", ".client", ".gitignore"].map(String::from);
        assert_eq!(
            unignored(root, &required, &cancel).expect("check-ignore"),
            [".client", ".gitignore"]
        );
    }
}
