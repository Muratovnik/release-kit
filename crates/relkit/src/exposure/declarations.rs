//! What `relkit.toml` declares about paths beside the rules: the paths excluded from
//! the public rules, the provenance of test data, and the paths the repository must
//! ignore. Every glob is matched as `fnmatch.fnmatchcase` matches it, with the case
//! it is written in, on every platform.

use std::borrow::Cow;
use std::path::Path;

use super::payload::Details;
use super::{MACHINE_DERIVED, PROVENANCE_CONFLICT, PROVENANCE_MISSING};
use crate::config::{Exposure, ProvenanceKind};
use crate::fault::Fault;
use crate::git;
use crate::process::Cancel;
use crate::text::glob::Glob;

/// The first of the characters [`glob_name`] puts for undecodable bytes, at the end of
/// the last private use plane, where no declared pattern has a reason to name one.
const UNDECODABLE: u32 = 0x10_FF00;

/// A path's bytes as its declarations' globs are matched against them.
///
/// A UTF-8 path is its text. In any other path each byte that does not decode is one
/// character no literal of a pattern matches, as the reference decodes it with
/// `surrogateescape`: a `?` or `*` covers it, a written name does not, and two
/// undecodable bytes never collapse into the one U+FFFD the reported name shows.
pub fn glob_name(bytes: &[u8]) -> Cow<'_, str> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Cow::Borrowed(text);
    }
    let mut name = String::with_capacity(bytes.len() + 8);
    for chunk in bytes.utf8_chunks() {
        name.push_str(chunk.valid());
        for byte in chunk.invalid() {
            name.extend(char::from_u32(UNDECODABLE + u32::from(*byte)));
        }
    }
    Cow::Owned(name)
}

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
    /// `relative` is the path as [`glob_name`] gives it.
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
    fn a_path_that_is_not_utf8_is_matched_byte_by_byte_and_never_by_its_lossy_name() {
        let declared = declarations(
            "exclude = [\"a?.txt\", \"b\u{FFFD}.txt\", \"wild/*\"]\n\
             provenance_required = [\"data/??.json\"]\n",
        );
        // Two bytes that do not decode are two characters, not one U+FFFD.
        let two = glob_name(b"a\xe2\x82.txt");
        assert_eq!(two.chars().count(), "a??.txt".len());
        assert!(!declared.excluded(&two));
        // A name written in the pattern never matches an undecodable byte.
        assert!(!declared.excluded(&glob_name(b"b\xff.txt")));
        // A wildcard covers it, as it covers any character.
        assert!(declared.excluded(&glob_name(b"wild/\xff\xfe.txt")));
        assert!(declared.excluded(&glob_name(b"a\xff.txt")));
        assert_eq!(
            kinds(&declared.provenance(&glob_name(b"data/\xe2\x82.json"))),
            ["provenance-missing"]
        );
        // A UTF-8 path is its text, U+FFFD included.
        assert_eq!(glob_name("b\u{FFFD}.txt".as_bytes()), "b\u{FFFD}.txt");
        assert!(declared.excluded(&glob_name("b\u{FFFD}.txt".as_bytes())));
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
