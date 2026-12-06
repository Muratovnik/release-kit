//! The text functions held to the tables Python 3.15.2 produced.
//!
//! Every expected value was computed with the reference under Python 3.15.2 by
//! the generator `tools/python_tables.py` of tag `v1.0.0`, which wrote it to
//! `crates/relkit/tests/python/`; the tables are data now, and that generator's
//! `--check` is where a table and Python are compared again. Each check here takes the
//! implementation as a parameter, so a control can hand it a plausible wrong one and see
//! the table reject it.

use std::fmt::Debug;

use serde_json::Value;

use super::decode::decode_text;
use super::glob::fnmatchcase;
use super::paths::{
    PurePosixPath, archive_symlink_escapes, dirname, escapes, has_drive_prefix, join, normpath,
    reserved_stem, splitext, symlink_target_escapes, unsafe_archive_path,
};
use super::pystr::{
    collapse_whitespace, lstrip, lstrip_chars, remove_whitespace, repr, rstrip, rstrip_chars,
    split_whitespace, splitlines, strip, strip_chars,
};
use super::unicode::{casefold, is_format, lower, nfkc, normalized};

/// One generated table, parsed.
pub(crate) fn table(name: &str) -> Value {
    let source = match name {
        "decode" => include_str!("../../tests/python/decode.json"),
        "glob" => include_str!("../../tests/python/glob.json"),
        "paths" => include_str!("../../tests/python/paths.json"),
        "patterns" => include_str!("../../tests/python/patterns.json"),
        "rules" => include_str!("../../tests/python/rules.json"),
        "strings" => include_str!("../../tests/python/strings.json"),
        "unicode" => include_str!("../../tests/python/unicode.json"),
        _ => panic!("no table {name}"),
    };
    serde_json::from_str(source).unwrap_or_else(|error| panic!("table {name}: {error}"))
}

/// The bytes a table stores as hex.
pub(crate) fn bytes(value: &Value) -> Vec<u8> {
    let hex = value.as_str().expect("a hex string");
    (0..hex.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).expect("hex"))
        .collect()
}

/// The text a table stores as hex UTF-8.
pub(crate) fn text(value: &Value) -> String {
    String::from_utf8(bytes(value)).expect("UTF-8")
}

/// The texts of a list of hex strings.
pub(crate) fn texts(value: &Value) -> Vec<String> {
    rows(value).iter().map(text).collect()
}

pub(crate) fn rows(value: &Value) -> &Vec<Value> {
    value.as_array().expect("a list")
}

pub(crate) fn flag(value: &Value) -> bool {
    value.as_bool().expect("a boolean")
}

/// The disagreements with a table: how many, and the first few to read.
#[derive(Default)]
pub(crate) struct Mismatches {
    checked: usize,
    count: usize,
    shown: Vec<String>,
}

impl Mismatches {
    pub(crate) fn compare<T: PartialEq + Debug>(
        &mut self,
        input: impl Debug,
        actual: T,
        expected: T,
    ) {
        self.checked += 1;
        if actual != expected {
            self.count += 1;
            if self.shown.len() < 12 {
                self.shown.push(format!(
                    "{input:?}: got {actual:?}, Python gives {expected:?}"
                ));
            }
        }
    }

    /// The number of disagreements, after at least `minimum` comparisons: a table that
    /// lost its rows would otherwise agree with anything.
    pub(crate) fn count(&self, minimum: usize) -> usize {
        assert!(
            self.checked >= minimum,
            "{} comparisons, expected {minimum}",
            self.checked
        );
        self.count
    }

    pub(crate) fn assert_none(&self, what: &str, minimum: usize) {
        assert!(
            self.count(minimum) == 0,
            "{what}: {} of {} disagree with Python 3.15.2:\n{}",
            self.count,
            self.checked,
            self.shown.join("\n")
        );
    }
}

// ------------------------------------------------------------------------- unicode

/// Every scalar value Unicode 17.0 assigns, the version of the reference's Python; the
/// results for characters assigned later may differ by the owner's decision.
fn assigned(unicode: &Value) -> Vec<char> {
    let unassigned: Vec<(u32, u32)> = rows(&unicode["unassigned"])
        .iter()
        .map(|range| {
            (
                range[0].as_u64().unwrap() as u32,
                range[1].as_u64().unwrap() as u32,
            )
        })
        .collect();
    (0..=0x10ffff_u32)
        .filter_map(char::from_u32)
        .filter(|&c| {
            !unassigned
                .iter()
                .any(|&(lo, hi)| (lo..=hi).contains(&u32::from(c)))
        })
        .collect()
}

/// A mapping of one character to another text, absent where it maps to itself.
fn mapping_mismatches(
    unicode: &Value,
    characters: &[char],
    key: &str,
    function: impl Fn(&str) -> String,
) -> Mismatches {
    let mapping = unicode[key].as_object().expect("a mapping");
    let mut mismatches = Mismatches::default();
    for &character in characters {
        let input = character.to_string();
        let expected = mapping
            .get(&u32::from(character).to_string())
            .map_or_else(|| input.clone(), text);
        mismatches.compare(
            format!("{key} U+{:04X}", u32::from(character)),
            function(&input),
            expected,
        );
    }
    mismatches
}

#[test]
fn unicode_mappings_of_every_assigned_character_are_pythons() {
    let unicode = table("unicode");
    assert_eq!(unicode["python"], "3.15.2");
    assert_eq!(unicode["unicode"], "17.0.0");
    let characters = assigned(&unicode);
    assert!(
        characters.len() > 290_000,
        "{} assigned characters",
        characters.len()
    );
    let minimum = characters.len();
    mapping_mismatches(&unicode, &characters, "nfkc", |c| nfkc(c).into_owned())
        .assert_none("NFKC", minimum);
    mapping_mismatches(&unicode, &characters, "casefold", |c| {
        casefold(c).into_owned()
    })
    .assert_none("casefold", minimum);
    mapping_mismatches(&unicode, &characters, "lower", |c| lower(c).into_owned())
        .assert_none("lower", minimum);

    let format: Vec<(u32, u32)> = rows(&unicode["format"])
        .iter()
        .map(|range| {
            (
                range[0].as_u64().unwrap() as u32,
                range[1].as_u64().unwrap() as u32,
            )
        })
        .collect();
    let mut mismatches = Mismatches::default();
    for &character in &characters {
        let point = u32::from(character);
        let expected = format.iter().any(|&(lo, hi)| (lo..=hi).contains(&point));
        mismatches.compare(format!("Cf U+{point:04X}"), is_format(character), expected);
    }
    mismatches.assert_none("category Cf", minimum);
}

#[test]
fn unicode_functions_of_whole_strings_are_pythons() {
    let unicode = table("unicode");
    let mut mismatches = Mismatches::default();
    for row in rows(&unicode["strings"]) {
        let input = text(&row["input"]);
        mismatches.compare(
            ("nfkc", &input),
            nfkc(&input).into_owned(),
            text(&row["nfkc"]),
        );
        mismatches.compare(
            ("casefold", &input),
            casefold(&input).into_owned(),
            text(&row["casefold"]),
        );
        mismatches.compare(
            ("lower", &input),
            lower(&input).into_owned(),
            text(&row["lower"]),
        );
        mismatches.compare(
            ("normalized", &input),
            normalized(&input).into_owned(),
            text(&row["normalized"]),
        );
    }
    mismatches.assert_none("unicode strings", 20 * 4);
}

/// A plausible wrong case folding, Rust's lowercase mapping, disagrees with the table:
/// `ß` folds to `ss` and the final sigma folds to `σ` only under full case folding.
#[test]
fn control_a_lowercase_mapping_is_not_casefolding() {
    let unicode = table("unicode");
    let characters: Vec<char> = assigned(&unicode)
        .into_iter()
        .filter(|&c| !c.is_ascii())
        .collect();
    let mismatches = mapping_mismatches(&unicode, &characters, "casefold", |c| c.to_lowercase());
    assert!(
        mismatches.count(1000) > 0,
        "the casefold table tells folding from lowering"
    );
}

// ------------------------------------------------------------------------- strings

fn splitlines_mismatches(function: fn(&str) -> Vec<&str>) -> Mismatches {
    let strings = table("strings");
    let mut mismatches = Mismatches::default();
    for row in rows(&strings["splitlines"]) {
        let input = text(&row[0]);
        let actual: Vec<String> = function(&input).into_iter().map(str::to_owned).collect();
        mismatches.compare(&input, actual, texts(&row[1]));
    }
    mismatches
}

fn split_mismatches(function: fn(&str) -> Vec<&str>) -> Mismatches {
    let strings = table("strings");
    let mut mismatches = Mismatches::default();
    for row in rows(&strings["split"]) {
        let input = text(&row[0]);
        let actual: Vec<String> = function(&input).into_iter().map(str::to_owned).collect();
        mismatches.compare(&input, actual, texts(&row[1]));
    }
    mismatches
}

#[test]
fn splitlines_is_pythons() {
    splitlines_mismatches(splitlines).assert_none("str.splitlines", 400);
}

/// Rust's `str::lines` ends a line only at `\n`; the table holds Python's other
/// boundaries.
#[test]
fn control_rust_lines_are_not_splitlines() {
    assert!(splitlines_mismatches(|text| text.lines().collect()).count(400) > 0);
}

#[test]
fn split_is_pythons() {
    split_mismatches(split_whitespace).assert_none("str.split", 400);
}

/// Rust's whitespace is not Python's: U+001C to U+001F are Python whitespace only.
#[test]
fn control_rust_whitespace_is_not_pythons() {
    assert!(split_mismatches(|text| text.split_whitespace().collect()).count(400) > 0);
}

#[test]
fn strip_and_whitespace_runs_are_pythons() {
    let strings = table("strings");
    let mut mismatches = Mismatches::default();
    for row in rows(&strings["strip"]) {
        let input = text(&row[0]);
        mismatches.compare(("strip", &input), strip(&input).to_owned(), text(&row[1]));
        mismatches.compare(("lstrip", &input), lstrip(&input).to_owned(), text(&row[2]));
        mismatches.compare(("rstrip", &input), rstrip(&input).to_owned(), text(&row[3]));
    }
    for row in rows(&strings["strip_chars"]) {
        let (input, characters) = (text(&row[0]), text(&row[1]));
        let case = (&input, &characters);
        mismatches.compare(
            ("strip", case),
            strip_chars(&input, &characters).to_owned(),
            text(&row[2]),
        );
        mismatches.compare(
            ("lstrip", case),
            lstrip_chars(&input, &characters).to_owned(),
            text(&row[3]),
        );
        mismatches.compare(
            ("rstrip", case),
            rstrip_chars(&input, &characters).to_owned(),
            text(&row[4]),
        );
    }
    for row in rows(&strings["collapse"]) {
        let input = text(&row[0]);
        mismatches.compare(
            ("collapse", &input),
            collapse_whitespace(&input).into_owned(),
            text(&row[1]),
        );
    }
    for row in rows(&strings["remove_space"]) {
        let input = text(&row[0]);
        mismatches.compare(
            ("remove", &input),
            remove_whitespace(&input).into_owned(),
            text(&row[1]),
        );
    }
    for row in rows(&strings["reserved_stem"]) {
        let input = text(&row[0]);
        mismatches.compare(
            ("reserved_stem", &input),
            reserved_stem(&input),
            flag(&row[1]),
        );
    }
    mismatches.assert_none("str methods", 400 * 3 + 2000 * 3 + 400 * 2 + 18);
}

// ------------------------------------------------------------------------- paths

#[test]
fn posix_paths_are_pythons() {
    let paths = table("paths");
    let mut mismatches = Mismatches::default();
    for row in rows(&paths["normpath"]) {
        let input = text(&row[0]);
        mismatches.compare(("normpath", &input), normpath(&input), text(&row[1]));
    }
    for row in rows(&paths["dirname"]) {
        let input = text(&row[0]);
        mismatches.compare(
            ("dirname", &input),
            dirname(&input).to_owned(),
            text(&row[1]),
        );
    }
    for row in rows(&paths["splitext"]) {
        let input = text(&row[0]);
        let (root, extension) = splitext(&input);
        mismatches.compare(
            ("splitext", &input),
            vec![root.to_owned(), extension.to_owned()],
            texts(&row[1]),
        );
    }
    for row in rows(&paths["join"]) {
        let (first, second) = (text(&row[0]), text(&row[1]));
        mismatches.compare(
            ("join", &first, &second),
            join(&first, &second),
            text(&row[2]),
        );
    }
    for row in rows(&paths["pure_posix"]) {
        let input = text(&row[0]);
        let path = PurePosixPath::new(&input);
        mismatches.compare(("as_posix", &input), path.as_posix(), text(&row[1]));
        mismatches.compare(("name", &input), path.name().to_owned(), text(&row[2]));
        mismatches.compare(("suffix", &input), path.suffix().to_owned(), text(&row[3]));
        let parts: Vec<String> = path.parts().into_iter().map(str::to_owned).collect();
        mismatches.compare(("parts", &input), parts, texts(&row[4]));
    }
    mismatches.assert_none("posixpath and PurePosixPath", 517 * 7 + 500);
}

#[test]
fn escaping_paths_are_pythons() {
    let paths = table("paths");
    let mut mismatches = Mismatches::default();
    for row in rows(&paths["escapes"]) {
        let (candidate, base) = (text(&row[0]), text(&row[1]));
        mismatches.compare(
            ("escapes", &candidate, &base),
            escapes(&candidate, &base),
            flag(&row[2]),
        );
    }
    for row in rows(&paths["unsafe_archive_path"]) {
        let input = text(&row[0]);
        mismatches.compare(
            ("unsafe_archive_path", &input),
            unsafe_archive_path(&input),
            flag(&row[1]),
        );
    }
    for row in rows(&paths["archive_symlink_escapes"]) {
        let (entry, target) = (text(&row[0]), text(&row[1]));
        let actual = archive_symlink_escapes(&entry, &target);
        mismatches.compare(
            ("archive_symlink_escapes", &entry, &target),
            actual,
            flag(&row[2]),
        );
    }
    for row in rows(&paths["symlink_target_escapes"]) {
        let (relative, payload) = (text(&row[0]), bytes(&row[1]));
        let actual = symlink_target_escapes(&relative, &payload);
        mismatches.compare(
            ("symlink_target_escapes", &relative, &payload),
            actual,
            flag(&row[2]),
        );
    }
    for row in rows(&paths["drive_prefix"]) {
        let input = text(&row[0]);
        mismatches.compare(
            ("drive_prefix", &input),
            has_drive_prefix(&input),
            flag(&row[1]),
        );
    }
    mismatches.assert_none("escaping paths", 500 + 517 + 300 + 300 + 3000);
}

// ------------------------------------------------------------------------- globs

fn glob_mismatches(function: impl Fn(&str, &str) -> bool) -> Mismatches {
    let mut mismatches = Mismatches::default();
    for row in rows(&table("glob")) {
        let (name, pattern) = (text(&row[0]), text(&row[1]));
        mismatches.compare((&name, &pattern), function(&name, &pattern), flag(&row[2]));
    }
    mismatches
}

#[test]
fn globs_are_fnmatchcase() {
    glob_mismatches(fnmatchcase).assert_none("fnmatch.fnmatchcase", 2500);
}

/// The case-insensitive matching `fnmatch.fnmatch` did on Windows is no longer the
/// contract, and the table tells the two apart.
#[test]
fn control_case_insensitive_globs_are_not_fnmatchcase() {
    let folded =
        |name: &str, pattern: &str| fnmatchcase(&name.to_lowercase(), &pattern.to_lowercase());
    assert!(glob_mismatches(folded).count(2500) > 0);
}

// ------------------------------------------------------------------------- decoding

#[test]
fn decoded_text_is_pythons() {
    let mut mismatches = Mismatches::default();
    for row in rows(&table("decode")) {
        let payload = bytes(&row[0]);
        mismatches.compare(&payload, decode_text(&payload), text(&row[1]));
    }
    mismatches.assert_none("_decode_text", 361);
}

// ----------------------------------------------------------------------------- repr

#[test]
fn repr_is_pythons() {
    // What Python's repr printed for each.
    assert_eq!(repr("a b"), "'a b'");
    assert_eq!(repr("it's"), "\"it's\"");
    assert_eq!(repr("'\""), "'\\'\"'");
    assert_eq!(
        repr("a\u{a0}\u{200b}é\u{1f600}"),
        "'a\\xa0\\u200bé\u{1f600}'"
    );
    assert_eq!(repr("\u{e000}\u{10ffff}"), "'\\ue000\\U0010ffff'");
}
