//! Archive inspection held to the table the reference produced
//! (`archives.json`, written by the generator `tools/python_tables.py` of tag `v1.0.0`):
//! each archive there is built field by field, many of them malformed, and judged by
//! `audit._archive_details`.
//!
//! Where the reference raises instead of reporting (a corrupt compressed stream, a name
//! flagged as UTF-8 that is not), the table names the exception and the archive is
//! unreadable here.

use serde_json::Value;

use super::*;
use crate::rules::{self, PrivatePattern};
use crate::text::tests::{Mismatches, bytes, flag, rows, text};

fn table() -> Value {
    serde_json::from_str(include_str!("../../../tests/python/archives.json"))
        .expect("archives.json")
}

fn strings(options: &Value, key: &str) -> Vec<String> {
    options
        .get(key)
        .map(|items| rows(items).iter().map(text).collect())
        .unwrap_or_default()
}

/// One set of options of the table.
struct Options {
    names: Vec<String>,
    owner_workflows: Vec<String>,
    private_paths: Vec<String>,
    private_files: Vec<String>,
    private_suffixes: Vec<String>,
    allowed_users: Vec<String>,
    private_patterns: Vec<PrivatePattern>,
    providers: Vec<(String, Vec<String>)>,
    forbid_ai_attribution: bool,
    forbid_internal_planning: bool,
    forbid_machine_observations: bool,
    forbid_png_metadata: bool,
}

impl Options {
    fn new(options: &Value) -> Options {
        let switch = |key: &str| options.get(key).is_some_and(flag);
        Options {
            names: strings(options, "names"),
            owner_workflows: strings(options, "owner_workflows"),
            private_paths: strings(options, "private_paths"),
            private_files: strings(options, "private_files"),
            private_suffixes: strings(options, "private_suffixes"),
            allowed_users: strings(options, "allowed_users"),
            private_patterns: options
                .get("private_patterns")
                .map(|patterns| {
                    rows(patterns)
                        .iter()
                        .map(|pattern| PrivatePattern {
                            name: text(&pattern[0]),
                            kind: text(&pattern[1]),
                            regex: regex::Regex::new(&text(&pattern[2])).expect("a pattern"),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            providers: options
                .get("providers")
                .map(|providers| {
                    rows(providers)
                        .iter()
                        .map(|provider| {
                            (
                                text(&provider[0]),
                                rows(&provider[1]).iter().map(text).collect(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default(),
            forbid_ai_attribution: switch("forbid_ai_attribution"),
            forbid_internal_planning: switch("forbid_internal_planning"),
            forbid_machine_observations: switch("forbid_machine_observations"),
            forbid_png_metadata: switch("forbid_png_metadata"),
        }
    }

    fn rules<'a>(&'a self, relative: &'a str) -> Checks<'a> {
        Checks {
            path: PathOptions {
                names: &self.names,
                owner_workflows: &self.owner_workflows,
                forbidden_suffixes: &[],
                private_paths: &self.private_paths,
                private_files: &self.private_files,
                private_suffixes: &self.private_suffixes,
                providers: &self.providers,
            },
            text: TextOptions {
                relative_path: relative,
                names: &self.names,
                owner_workflows: &self.owner_workflows,
                private_patterns: &self.private_patterns,
                allowed_users: &self.allowed_users,
                forbid_ai_attribution: self.forbid_ai_attribution,
                forbid_internal_planning: self.forbid_internal_planning,
                forbid_machine_observations: self.forbid_machine_observations,
                providers: &self.providers,
                lines: 0,
            },
            forbid_png_metadata: self.forbid_png_metadata,
        }
    }
}

fn sorted(findings: &Findings) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = findings
        .iter()
        .map(|(kind, detail)| (kind.to_owned(), detail.to_owned()))
        .collect();
    found.sort();
    found
}

/// The findings as the reference details them: it names no place of a home directory.
fn without_places(mut findings: Vec<(String, String)>) -> Vec<(String, String)> {
    for (kind, detail) in &mut findings {
        if kind == "home-directory"
            && let Some(place) = detail.find("; line ")
        {
            detail.truncate(place);
        }
    }
    findings
}

#[test]
fn archives_are_judged_as_the_reference_judges_them() {
    let corpus = table();
    let options: Vec<Options> = rows(&corpus["options"]).iter().map(Options::new).collect();
    let mut mismatches = Mismatches::default();
    let mut raised = 0;
    for case in rows(&corpus["inspect"]) {
        let relative = text(&case[0]);
        let payload = bytes(&case[1]);
        let rules = options[case[2].as_u64().expect("an index") as usize].rules(&relative);
        let inspection = inspect(&payload, &rules);
        let expected = match &case[3] {
            Value::String(_) => {
                raised += 1;
                vec![(ARCHIVE_LIMIT.to_owned(), UNREADABLE.to_owned())]
            }
            findings => rows(findings)
                .iter()
                .map(|finding| (text(&finding[0]), text(&finding[1])))
                .collect(),
        };
        mismatches.compare(
            (&relative, case[2].as_u64()),
            (
                without_places(sorted(&inspection.findings)),
                inspection.owner_policy_member,
            ),
            (expected, flag(&case[4])),
        );
    }
    assert!(
        raised >= 5,
        "the table names {raised} archives the reference raises on"
    );
    mismatches.assert_none("archives", 70);
}

/// A central directory of `count` empty members without local headers: enough to be
/// listed, never read.
fn listed_only(count: usize) -> Vec<u8> {
    let mut directory = Vec::new();
    for _ in 0..count {
        let mut record = vec![0u8; 46];
        record[..4].copy_from_slice(b"PK\x01\x02");
        record[6] = 20;
        record[28] = 1;
        directory.extend_from_slice(&record);
        directory.push(b'a');
    }
    let mut archive = directory.clone();
    archive.extend_from_slice(b"PK\x05\x06");
    archive.extend_from_slice(&[0; 4]);
    let entries = u16::try_from(count.min(0xFFFF)).expect("a count");
    archive.extend_from_slice(&entries.to_le_bytes());
    archive.extend_from_slice(&entries.to_le_bytes());
    archive.extend_from_slice(
        &u32::try_from(directory.len())
            .expect("a size")
            .to_le_bytes(),
    );
    archive.extend_from_slice(&[0; 6]);
    archive
}

#[test]
fn an_archive_listing_more_members_than_the_budget_is_not_inspected() {
    let options = Options::new(&serde_json::json!({}));
    let rules = options.rules("many.zip");
    let over = inspect(&listed_only(MAX_ENTRIES + 1), &rules);
    assert_eq!(over.findings.detail(ARCHIVE_LIMIT), Some(OVER_BUDGET));
    // At the budget the members are read, and these cannot be.
    let at = inspect(&listed_only(MAX_ENTRIES), &rules);
    assert_eq!(at.findings.detail(ARCHIVE_LIMIT), Some(UNREADABLE));
}

/// An archive of `members`, each a name, its content, and its Unix mode.
fn archive(members: &[(&str, &[u8], u32)]) -> Vec<u8> {
    use std::io::Write as _;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, content, mode) in members {
        let options = zip::write::SimpleFileOptions::default().unix_permissions(*mode);
        if name.ends_with('/') || name.ends_with('\\') {
            writer.add_directory(*name, options).expect("a directory");
        } else {
            writer.start_file(*name, options).expect("a member");
            writer.write_all(content).expect("content");
        }
    }
    writer.finish().expect("an archive").into_inner()
}

#[test]
fn a_backslash_in_a_member_name_is_a_separator() {
    let options = Options::new(&serde_json::json!({}));
    let rules = options.rules("windows.zip");
    let climbing = inspect(
        &archive(&[("dir\\..\\..\\up.txt", b"clean\n", 0o644)]),
        &rules,
    );
    assert_eq!(
        climbing.findings.detail(ARCHIVE_PATH),
        Some("unsafe archive entry dir/../../up.txt")
    );
    // A directory written with a backslash is a directory, and is not judged.
    let directory = inspect(&archive(&[("..\\", b"", 0o755)]), &rules);
    assert_eq!(directory.findings, Findings::default());
}

#[test]
fn every_compression_method_the_reference_reads_is_read() {
    use std::io::Write as _;
    let names = vec!["Someservice".to_owned()];
    let options = Options {
        names,
        ..Options::new(&serde_json::json!({}))
    };
    for method in [
        zip::CompressionMethod::Stored,
        zip::CompressionMethod::Deflated,
        zip::CompressionMethod::Bzip2,
        zip::CompressionMethod::Zstd,
    ] {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let file = zip::write::SimpleFileOptions::default().compression_method(method);
        writer.start_file("a.txt", file).expect("a member");
        writer
            .write_all(&b"Someservice\n".repeat(64))
            .expect("content");
        let payload = writer.finish().expect("an archive").into_inner();
        let inspection = inspect(&payload, &options.rules("a.zip"));
        assert_eq!(
            sorted(&inspection.findings),
            [(
                rules::DECLARED_NAME.to_owned(),
                "archive entry a.txt".to_owned()
            )],
            "{method:?}"
        );
    }
}

/// A ZIP of one stored member `a.txt` holding `hi`, as Python 3.15.2's `zipfile`
/// writes it with a fixed date.
const ONE_MEMBER: &str = concat!(
    "504b03041400000000000000215cac2a93d8020000000200000005000000612e74787468",
    "69504b010214001400000000000000215cac2a93d8020000000200000005000000000000",
    "0000000000800100000000612e747874504b050600000000010001003300000025000000",
    "0000",
);

fn hex_bytes(digits: &str) -> Vec<u8> {
    let digits: Vec<u8> = digits.bytes().filter(u8::is_ascii_hexdigit).collect();
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

#[test]
fn answers_as_python_3_15_is_zipfile() {
    let zip = hex_bytes(ONE_MEMBER);
    assert_eq!(zip.len(), 110);
    // Each verdict is CPython 3.15.2's `zipfile.is_zipfile(io.BytesIO(bytes))`.
    let empty = [b"PK\x05\x06".as_slice(), &[0; 18]].concat();
    let mut commented = zip.clone();
    let comment_at = commented.len() - 2;
    commented[comment_at] = 3;
    commented.extend_from_slice(b"abc");
    let prefixed = [b"#!/bin/sh\n".as_slice(), &zip].concat();
    let mut wrong_directory = zip.clone();
    wrong_directory[40] = b'X';
    let mut other_disk = zip.clone();
    let disk_at = zip.len() - 18;
    other_disk[disk_at] = 1;
    let cases: [(&str, &[u8], bool); 8] = [
        ("one member", &zip, true),
        ("empty archive", &empty, true),
        ("archive comment", &commented, true),
        ("data before the archive", &prefixed, true),
        (
            "central directory signature broken",
            &wrong_directory,
            false,
        ),
        ("end record on another disk", &other_disk, false),
        ("too short", b"PK\x05\x06", false),
        ("gzip", b"\x1f\x8b\x08\x00\x00\x00\x00\x00", false),
    ];
    for (name, bytes, expected) in cases {
        assert_eq!(is_zipfile(bytes), expected, "{name}");
    }
}

#[test]
fn a_directory_that_would_start_before_the_payload_is_an_archive_that_cannot_be_read() {
    // An end record that claims a central directory larger than what precedes it, so
    // the reference's `is_zipfile` raises (the table holds its verdict). However short
    // the directory it claims, the payload is no file to pass.
    for size in [100u32, 1] {
        let mut end = b"PK\x05\x06".to_vec();
        end.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0]);
        end.extend_from_slice(&size.to_le_bytes());
        end.extend_from_slice(&0u32.to_le_bytes());
        end.extend_from_slice(&[0, 0]);
        assert!(is_zipfile(&end), "directory of {size} bytes");
        assert_eq!(
            zipfile::members(&end),
            Err(zipfile::Unreadable),
            "directory of {size} bytes"
        );
    }
}
