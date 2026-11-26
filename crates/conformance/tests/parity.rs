//! The parity tool's controls on a scratch repository with a planted owner-policy
//! finding: the reference agrees with itself, and a relkit that passes everything is
//! reported as different. Both engines run as the stand-ins the cases use, through the
//! environment the tool passes to both implementations.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use conformance::case::Fixture;
use conformance::fixture::Scratch;
use conformance::{UNDER_TEST, process, under_test};
use serde_json::Value;

const FIXTURE: &str = r##"
remote = true

[private]
".publication-private-values" = "Someservice\n"

[[commits]]
message = "docs: start the project"
push = true
[commits.files]
".gitignore" = ".cache/\n"
"relkit.toml" = """
[exposure]
"""
"README.md" = "# Example\n"

[[commits]]
message = "docs: describe the service"
push = true
[commits.files]
"docs/notes.md" = "This project talks to Someservice.\n"
"##;

struct Comparison {
    exit: i32,
    rows: Vec<Value>,
    /// Every difference line of every run, from the run records.
    differences: Vec<String>,
    report: String,
}

fn compare(left: &Path, right: &Path) -> Comparison {
    let scratch = Scratch::new().expect("scratch directory");
    let fixture: Fixture = toml::from_str(FIXTURE).expect("fixture");
    scratch.build(&fixture).expect("fixture repository");
    // The owner policy reaches relkit as it does in an adopting checkout.
    let private = scratch.private.to_string_lossy().into_owned();
    scratch
        .git(
            &scratch.root,
            &["config", "releasekit.privateRoot", &private],
            None,
        )
        .expect("owner policy setting");

    let out = scratch.base.join("parity");
    let arguments: Vec<String> = [
        "--left",
        &left.to_string_lossy(),
        "--right",
        &right.to_string_lossy(),
        "--out",
        &out.to_string_lossy(),
        "--modes",
        "tree,commit,push",
        "--commits",
        "2",
        "--pushes",
        "1",
        "--push-span",
        "1",
        &scratch.root.to_string_lossy(),
    ]
    .map(str::to_owned)
    .to_vec();
    let output = process::run(
        Path::new(env!("CARGO_BIN_EXE_relkit-parity")),
        &arguments,
        &scratch.base,
        &environment(&scratch),
        None,
    )
    .expect("relkit-parity runs");
    let summary = std::fs::read_to_string(out.join("summary.json")).expect("summary.json");
    let summary: Value = serde_json::from_str(&summary).expect("summary is JSON");
    let mut differences = Vec::new();
    for entry in std::fs::read_dir(&out).expect("output directory").flatten() {
        let Ok(records) = std::fs::read_to_string(entry.path().join("runs.jsonl")) else {
            continue;
        };
        for record in records.lines() {
            let record: Value = serde_json::from_str(record).expect("a run record is JSON");
            for line in record["differences"].as_array().expect("differences") {
                let mode = record["mode"].as_str().unwrap_or("");
                differences.push(format!("{mode}: {}", line.as_str().unwrap_or("")));
            }
        }
    }
    Comparison {
        exit: output.code,
        rows: summary["rows"].as_array().expect("rows").clone(),
        differences,
        report: format!("{}\n{}", output.stdout, output.stderr),
    }
}

/// The case environment with both engines replaced by their stand-ins, as a case sets
/// them; the parity tool runs both implementations with its own environment.
fn environment(scratch: &Scratch) -> Vec<(OsString, OsString)> {
    let mut environment = scratch.environment().to_vec();
    for (name, value) in [
        (
            "RELKIT_BETTERLEAKS",
            env!("CARGO_BIN_EXE_stand-in-betterleaks"),
        ),
        ("STAND_IN_BETTERLEAKS_VERSION", "1.8.1"),
        ("RELKIT_LYCHEE", env!("CARGO_BIN_EXE_stand-in-lychee")),
        ("STAND_IN_LYCHEE_VERSION", "0.24.2"),
    ] {
        environment.push((name.into(), value.into()));
    }
    environment
}

fn row<'a>(comparison: &'a Comparison, mode: &str) -> &'a Value {
    comparison
        .rows
        .iter()
        .find(|row| row["mode"] == mode)
        .unwrap_or_else(|| panic!("no {mode} row:\n{}", comparison.report))
}

fn reference() -> PathBuf {
    under_test(std::env::var_os(UNDER_TEST)).expect("the relkit under test")
}

#[test]
fn the_reference_agrees_with_itself_on_a_repository_with_findings() {
    let relkit = reference();

    let comparison = compare(&relkit, &relkit);

    assert_eq!(comparison.exit, 0, "{}", comparison.report);
    for mode in ["tree", "tree-no-owner", "commit", "push"] {
        let row = row(&comparison, mode);
        assert_eq!(row["differences"], 0, "{mode}: {}", comparison.report);
        assert_eq!(row["not_compared"], 0, "{mode}: {}", comparison.report);
        assert!(row["pairs"].as_u64() >= Some(1), "{mode}");
    }
    // The planted value is found, so agreement is not two empty answers.
    for mode in ["tree-no-owner", "commit"] {
        let found = row(&comparison, mode)["findings_left"].as_u64();
        assert!(found >= Some(1), "{mode}: {}", comparison.report);
    }
}

#[test]
fn a_relkit_that_passes_everything_is_reported_as_different() {
    let stub = Path::new(env!("CARGO_BIN_EXE_relkit-stub"));

    let comparison = compare(&reference(), stub);

    assert_eq!(comparison.exit, 1, "{}", comparison.report);
    for mode in ["tree", "tree-no-owner", "commit"] {
        let row = row(&comparison, mode);
        assert!(
            row["differences"].as_u64() >= Some(2),
            "{mode}: {}",
            comparison.report
        );
        assert_eq!(row["findings_right"], 0, "{mode}");
    }
    let has =
        |wanted: &dyn Fn(&str) -> bool| comparison.differences.iter().any(|line| wanted(line));
    assert!(
        has(&|line| line == "tree-no-owner: exit code: left 1, right 0"),
        "{:#?}",
        comparison.differences
    );
    for mode in ["tree-no-owner", "commit"] {
        assert!(
            has(
                &|line| line.starts_with(&format!("{mode}: finding only on the left"))
                    && line.contains("private-value")
                    && line.contains("docs/notes.md")
            ),
            "{mode}: {:#?}",
            comparison.differences
        );
    }
}
