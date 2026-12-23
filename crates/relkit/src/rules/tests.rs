//! The builtin patterns and rules held to what Python 3.15.2 reports.
//!
//! Two tables from the generator `tools/python_tables.py` of tag `v1.0.0`:
//! `patterns.json` puts each character at an edge of each builtin pattern (before a match, inside a literal, at a word boundary,
//! inside a captured name) and records what Python's pattern finds; `rules.json` is a
//! corpus of texts, paths and owner policies with the findings the reference reports,
//! kind and detail in the reference's order.

use serde_json::Value;

use super::patterns::builtin;
use super::{
    PathOptions, PrivatePattern, TextOptions, contains_wrapped_declared_name, is_ai_identity,
    is_owner_policy_path, kinds_in_path, provider_surface_finding, text_findings,
};
use crate::text::tests::{Mismatches, flag, rows, table, text, texts};

/// What one pattern reports for a text, as the scan reads it.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// Whether a match exists.
    Found(bool),
    /// The span of group 1 of each match, in characters.
    Spans(Vec<(usize, usize)>),
}

fn characters_before(text: &str, offset: usize) -> usize {
    text[..offset].chars().count()
}

/// The candidate characters, expanded from their ranges.
fn candidates(patterns: &Value) -> Vec<char> {
    rows(&patterns["candidates"])
        .iter()
        .flat_map(|range| range[0].as_u64().unwrap()..=range[1].as_u64().unwrap())
        .map(|point| char::from_u32(point as u32).expect("a scalar value"))
        .collect()
}

/// Every case of `patterns.json` against `outcome(pattern name, mode, text)`, for the
/// patterns `select` admits.
fn pattern_mismatches(
    select: impl Fn(&str) -> bool,
    outcome: impl Fn(&str, &str, &str) -> Outcome,
) -> Mismatches {
    let patterns = table("patterns");
    let candidates = candidates(&patterns);
    let mut mismatches = Mismatches::default();
    for case in rows(&patterns["cases"]) {
        let name = case["pattern"].as_str().unwrap();
        if !select(name) {
            continue;
        }
        let mode = case["mode"].as_str().unwrap();
        let template = text(&case["template"]);
        for result in rows(&case["outcomes"]) {
            let expected = match &result[0] {
                Value::Bool(found) => Outcome::Found(*found),
                spans => Outcome::Spans(
                    rows(spans)
                        .iter()
                        .map(|span| {
                            (
                                span[0].as_u64().unwrap() as usize,
                                span[1].as_u64().unwrap() as usize,
                            )
                        })
                        .collect(),
                ),
            };
            for range in rows(&result[1]) {
                for index in range[0].as_u64().unwrap()..=range[1].as_u64().unwrap() {
                    let character = candidates[index as usize];
                    let input = template.replace("{c}", &character.to_string());
                    let actual = outcome(name, mode, &input);
                    let label = format!("{name} at U+{:04X} in {input:?}", u32::from(character));
                    mismatches.compare(label, actual, expected_clone(&expected));
                }
            }
        }
    }
    mismatches
}

fn expected_clone(outcome: &Outcome) -> Outcome {
    match outcome {
        Outcome::Found(found) => Outcome::Found(*found),
        Outcome::Spans(spans) => Outcome::Spans(spans.clone()),
    }
}

/// The builtin pattern's outcome for a text.
fn builtin_outcome(name: &str, mode: &str, input: &str) -> Outcome {
    let pattern = builtin(name).unwrap_or_else(|| panic!("no builtin pattern {name}"));
    match mode {
        "search" => Outcome::Found(pattern.search(input)),
        "spans" => Outcome::Spans(
            pattern
                .captures_iter(input)
                .map(|captures| {
                    let group = captures.get(1).expect("group 1");
                    (
                        characters_before(input, group.start()),
                        characters_before(input, group.end()),
                    )
                })
                .collect(),
        ),
        _ => panic!("unknown mode {mode}"),
    }
}

#[test]
fn builtin_patterns_match_what_python_matches() {
    let patterns = table("patterns");
    let names: std::collections::BTreeSet<&str> = rows(&patterns["cases"])
        .iter()
        .map(|case| case["pattern"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 17, "every builtin pattern has cases");
    pattern_mismatches(|_| true, builtin_outcome).assert_none("builtin patterns", 70 * 1000);
}

/// The pattern as Python spells it, compiled by the `regex` crate with its own `\b` and
/// classes, disagrees with Python: the crate's `\w` takes combining marks and leaves
/// `²` and `½` out. The table sees it.
#[test]
fn control_the_regex_crates_word_boundary_is_not_pythons() {
    let naive = regex::Regex::new(&format!(r"(?i)\b{}\b", super::patterns::AI_VENDOR)).unwrap();
    let mismatches = pattern_mismatches(
        |name| name == "AI_IDENTITY",
        |_, _, input| Outcome::Found(naive.is_match(input)),
    );
    assert!(mismatches.count(1000) > 0);
}

// ------------------------------------------------------------------------- rules

fn strings(options: &Value, key: &str) -> Vec<String> {
    options.get(key).map(texts).unwrap_or_default()
}

fn providers(value: Option<&Value>) -> Vec<(String, Vec<String>)> {
    value
        .map(|declared| {
            rows(declared)
                .iter()
                .map(|entry| (text(&entry[0]), texts(&entry[1])))
                .collect()
        })
        .unwrap_or_default()
}

/// One set of options of the corpus, owning what `TextOptions` and `PathOptions` borrow.
struct Policy {
    names: Vec<String>,
    owner_workflows: Vec<String>,
    allowed_users: Vec<String>,
    private_patterns: Vec<PrivatePattern>,
    providers: Vec<(String, Vec<String>)>,
    forbidden_suffixes: Vec<String>,
    private_paths: Vec<String>,
    private_files: Vec<String>,
    private_suffixes: Vec<String>,
    forbid_ai_attribution: bool,
    forbid_internal_planning: bool,
    forbid_machine_observations: bool,
}

impl Policy {
    fn new(options: &Value) -> Policy {
        let known = [
            "names",
            "owner_workflows",
            "allowed_users",
            "private_patterns",
            "providers",
            "forbidden_suffixes",
            "private_paths",
            "private_files",
            "private_suffixes",
            "forbid_ai_attribution",
            "forbid_internal_planning",
            "forbid_machine_observations",
        ];
        for key in options.as_object().expect("options").keys() {
            assert!(known.contains(&key.as_str()), "unknown option {key}");
        }
        let switch = |key: &str| options.get(key).is_some_and(flag);
        Policy {
            names: strings(options, "names"),
            owner_workflows: strings(options, "owner_workflows"),
            allowed_users: strings(options, "allowed_users"),
            private_patterns: options
                .get("private_patterns")
                .map(|patterns| {
                    rows(patterns)
                        .iter()
                        .map(|pattern| PrivatePattern {
                            name: text(&pattern[0]),
                            kind: text(&pattern[1]),
                            regex: regex::Regex::new(&text(&pattern[2])).unwrap(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            providers: providers(options.get("providers")),
            forbidden_suffixes: strings(options, "forbidden_suffixes"),
            private_paths: strings(options, "private_paths"),
            private_files: strings(options, "private_files"),
            private_suffixes: strings(options, "private_suffixes"),
            forbid_ai_attribution: switch("forbid_ai_attribution"),
            forbid_internal_planning: switch("forbid_internal_planning"),
            forbid_machine_observations: switch("forbid_machine_observations"),
        }
    }

    fn text<'a>(&'a self, relative_path: &'a str) -> TextOptions<'a> {
        TextOptions {
            relative_path,
            names: &self.names,
            owner_workflows: &self.owner_workflows,
            private_patterns: &self.private_patterns,
            allowed_users: &self.allowed_users,
            forbid_ai_attribution: self.forbid_ai_attribution,
            forbid_internal_planning: self.forbid_internal_planning,
            forbid_machine_observations: self.forbid_machine_observations,
            providers: &self.providers,
            lines: 0,
        }
    }

    fn path(&self) -> PathOptions<'_> {
        PathOptions {
            names: &self.names,
            owner_workflows: &self.owner_workflows,
            forbidden_suffixes: &self.forbidden_suffixes,
            private_paths: &self.private_paths,
            private_files: &self.private_files,
            private_suffixes: &self.private_suffixes,
            providers: &self.providers,
        }
    }
}

fn text_findings_mismatches(
    findings: impl Fn(&str, &TextOptions<'_>) -> Vec<(String, String)>,
) -> Mismatches {
    let corpus = table("rules");
    let contents = texts(&corpus["texts"]);
    let relative_paths = texts(&corpus["relative_paths"]);
    let policies: Vec<Policy> = rows(&corpus["options"]).iter().map(Policy::new).collect();
    let mut mismatches = Mismatches::default();
    for case in rows(&corpus["text_findings"]) {
        let index = |position: usize| case[position].as_u64().unwrap() as usize;
        let (content, relative, policy) = (
            &contents[index(0)],
            &relative_paths[index(1)],
            &policies[index(2)],
        );
        let expected: Vec<(String, String)> = rows(&case[3])
            .iter()
            .map(|finding| (text(&finding[0]), text(&finding[1])))
            .collect();
        let actual = findings(content, &policy.text(relative));
        mismatches.compare((content, relative, index(2)), actual, expected);
    }
    mismatches
}

fn rust_findings(content: &str, options: &TextOptions<'_>) -> Vec<(String, String)> {
    text_findings(content, options)
        .iter()
        .map(|(kind, detail)| (kind.to_owned(), detail.to_owned()))
        .collect()
}

#[test]
fn text_findings_are_the_references() {
    let corpus = table("rules");
    let edges = texts(&corpus["texts"]);
    // The corpus reaches the edges the rewritten patterns must reproduce.
    for edge in [
        "",
        "\u{b2}",
        "\u{301}",
        "\u{1c}",
        "\u{130}",
        "\u{131}",
        "\u{df}",
        "\r\n",
        "../",
        "C:\\Users\\",
        "/home/",
    ] {
        assert!(
            edges.iter().any(|content| content.contains(edge)),
            "no text with {edge:?}"
        );
    }
    let mismatches = text_findings_mismatches(rust_findings);
    mismatches.assert_none("text_findings", 5000);
}

#[test]
fn path_and_identity_rules_are_the_references() {
    let corpus = table("rules");
    let mut mismatches = Mismatches::default();
    for case in rows(&corpus["kinds_in_path"]) {
        let relative = text(&case["relative"]);
        let policy = Policy::new(&case["options"]);
        let actual: Vec<String> = kinds_in_path(&relative, &policy.path())
            .into_iter()
            .map(str::to_owned)
            .collect();
        mismatches.compare(
            ("kinds_in_path", &relative, &case["options"]),
            actual,
            texts(&case["kinds"]),
        );
    }
    for case in rows(&corpus["is_ai_identity"]) {
        let identity = text(&case[0]);
        mismatches.compare(
            ("is_ai_identity", &identity),
            is_ai_identity(&identity),
            flag(&case[1]),
        );
    }
    for case in rows(&corpus["is_owner_policy_path"]) {
        let relative = text(&case[0]);
        mismatches.compare(
            ("is_owner_policy_path", &relative),
            is_owner_policy_path(&relative),
            flag(&case[1]),
        );
    }
    for case in rows(&corpus["contains_wrapped_declared_name"]) {
        let (content, names) = (text(&case[0]), texts(&case[1]));
        let actual = contains_wrapped_declared_name(&content, &names);
        mismatches.compare(
            ("contains_wrapped_declared_name", &content, &names),
            actual,
            flag(&case[2]),
        );
    }
    for case in rows(&corpus["provider_surface_finding"]) {
        let (content, relative) = (text(&case[0]), text(&case[1]));
        let declared = providers(Some(&case[2]));
        let actual = provider_surface_finding(&content, &relative, &declared);
        mismatches.compare(
            ("provider_surface_finding", &content, &relative),
            actual,
            text(&case[3]),
        );
    }
    mismatches.assert_none("path and identity rules", 68 + 10 + 6 + 24 + 32);
}

/// The detail of the home-directory finding in `text`, all of whose lines are the file's.
fn home_places(text: &str) -> Option<String> {
    let options = TextOptions {
        lines: usize::MAX,
        ..TextOptions::default()
    };
    text_findings(text, &options)
        .detail(super::HOME_DIRECTORY)
        .map(str::to_owned)
}

// The paths of the two tests below are joined from pieces, so that this source is no
// machine path to the repository's own audit.
#[test]
fn a_home_directory_finding_names_each_line_and_column_without_the_path() {
    let home = concat!("/ho", "me/someone/src");
    let root = concat!("/ro", "ot");
    let windows = concat!("C:", "\\Users\\someone\\x");
    let places = |text: String| home_places(&text);
    assert_eq!(
        places(format!(
            "first\r\ncwd={home} {home}\r\n\n\"{root}\"\n{windows}"
        ))
        .as_deref(),
        Some("line 2, column 5; line 4, column 2; line 5, column 1")
    );
    // An escaped slash is two characters of the line, a letter outside ASCII is one.
    let escaped = home.replace('/', "\\/");
    assert_eq!(
        places(format!("a\\/b\né\\/\\/c {escaped}")).as_deref(),
        Some("line 2, column 8")
    );
    // A line that normalization changes is named without a column.
    assert_eq!(
        places(format!("\u{FB01}x\n\u{FB01}: {home}")).as_deref(),
        Some("line 2")
    );
    // A placeholder account has no place, and is no finding on its own.
    let placeholder = concat!("/ho", "me/example/x");
    assert_eq!(
        places(format!("{placeholder}\n{home}")).as_deref(),
        Some("line 2, column 1")
    );
    assert_eq!(places(placeholder.to_owned()), None);
}

#[test]
fn a_home_directory_finding_names_a_few_lines_and_counts_the_rest() {
    let home = concat!("/ho", "me/someone/src");
    let text = [home; 7].join("\n");
    assert_eq!(
        home_places(&text).as_deref(),
        Some(
            "line 1, column 1; line 2, column 1; line 3, column 1; line 4, column 1; \
             line 5, column 1; 2 more line(s)"
        )
    );
    // Text whose lines are not the file's is still a finding, without a place.
    let finding = text_findings(&text, &TextOptions::default());
    assert_eq!(finding.detail(super::HOME_DIRECTORY), Some(""));
}
