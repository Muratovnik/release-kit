//! Black-box conformance suite for any executable `relkit`.
//!
//! Each case in `cases/` is a TOML file: the fixture repository, the command, its input
//! and environment, and the expected exit code, JSON, output text and files. The
//! runner builds the fixture in a scratch directory, runs the executable named by
//! `RELKIT_UNDER_TEST` (an absolute path) in an environment isolated from the machine,
//! and compares. Without that variable every case fails; nothing is skipped.
//!
//! For the Python reference, `relkit-reference` (a binary of this crate) runs
//! `python -B -m releasekit.cli` from this source tree, or a built zipapp named by
//! `RELKIT_UNDER_TEST_PYZ`; `RELKIT_UNDER_TEST_PYTHON` names the interpreter. Variables
//! starting with `RELKIT_UNDER_TEST_` are the only ones passed through to the command
//! besides those a process needs to start.
//!
//! Placeholders in a case: `${scratch}`, `${root}` (the repository and working
//! directory), `${private}` (the owner-policy directory), `${remote}` (the bare
//! `origin`), `${engine_cache}`, `${home}`, `${stand_in_betterleaks}` and
//! `${stand_in_lychee}` (the engine stand-ins, for `RELKIT_BETTERLEAKS` and
//! `RELKIT_LYCHEE`), `${bin_cache}` (the case's cache of pinned relkit builds), with
//! `fixture.mirror` `${mirror}`, `${archive}`, `${archive_size}` and `${archive_sha256}`
//! (the release mirror serving the relkit under test; see [`mirror::Served`]), `${zero}`
//! (the null object name), `${rev:SPEC}` and `${short:SPEC}`
//! (a full and a 12-character object name in the repository). Paths are expanded in the
//! run section and written back as placeholders in the output; revisions are expanded on
//! both sides. Fixture values that say so expand both as the fixture is built. A
//! fixture's Git directory files (`fixture.git_dir`) also expand `${sha256:PATH}`, the
//! digest of a repository file, which an installed guard pins; `guards/` holds the
//! hooks they copy, as the Python reference writes them.
//!
//! What an implementation is known not to meet is listed in a ledger; see [`ledger`].

pub mod case;
pub mod fixture;
pub mod inspect;
pub mod isolation;
pub mod ledger;
pub mod matching;
pub mod mirror;
pub mod pack;
pub mod parity;
pub mod process;
pub mod sha256;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde_json::Value;

use case::{Case, Program};
use fixture::Scratch;
use matching::Normaliser;

/// The variable naming the executable under test.
pub const UNDER_TEST: &str = "RELKIT_UNDER_TEST";

/// Executables of this crate that cases refer to by placeholder.
pub struct Tools {
    pub stand_in_betterleaks: PathBuf,
    pub stand_in_lychee: PathBuf,
}

/// The executable under test, from the value of `RELKIT_UNDER_TEST`.
pub fn under_test(value: Option<OsString>) -> Result<PathBuf, String> {
    let value = value.filter(|value| !value.is_empty()).ok_or_else(|| {
        format!(
            "{UNDER_TEST} is not set: name the absolute path of the relkit to test, such as \
             the Python reference shim target/debug/relkit-reference built by this crate"
        )
    })?;
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err(format!(
            "{UNDER_TEST} must be an absolute path, not {}",
            path.display()
        ));
    }
    if !path.is_file() {
        return Err(format!("{UNDER_TEST} names no file: {}", path.display()));
    }
    Ok(path)
}

/// The case files in `cases/`, in name order.
pub fn case_files() -> Result<Vec<PathBuf>, String> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("cases");
    let mut cases: Vec<PathBuf> = std::fs::read_dir(&directory)
        .map_err(|error| format!("cannot read {}: {error}", directory.display()))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "toml")
        })
        .collect();
    cases.sort();
    if cases.is_empty() {
        return Err(format!("no case in {}", directory.display()));
    }
    Ok(cases)
}

/// A case's name: its file name without `.toml`.
pub fn case_name(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// What running a case established about the relkit under test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The result is the one the case expects.
    Meets,
    /// The result differs; every difference, with the output, for a reader.
    Misses(String),
}

/// Run one case file against `relkit` and describe every way the result differs. An
/// error is a failure of the harness, not a result: the case could not be read, its
/// fixture could not be built or the command could not be run to its end.
pub fn run_case(path: &Path, relkit: &Path, tools: &Tools) -> Result<Verdict, String> {
    let case = Case::read(path)?;
    let scratch = Scratch::new()?;
    scratch.build(&case.fixture)?;
    let served = if case.fixture.mirror {
        Some(mirror::Served::start(relkit, &scratch.base.join("mirror"))?)
    } else {
        None
    };
    let bin_cache = isolation::binary_cache(&scratch.home);

    let paths: [(&str, &Path); 9] = [
        ("scratch", &scratch.base),
        ("root", &scratch.root),
        ("private", &scratch.private),
        ("remote", &scratch.remote),
        ("engine_cache", &scratch.engine_cache),
        ("home", &scratch.home),
        ("stand_in_betterleaks", &tools.stand_in_betterleaks),
        ("stand_in_lychee", &tools.stand_in_lychee),
        ("bin_cache", &bin_cache),
    ];
    let mut revisions = |name: &str, argument: Option<&str>| -> Result<Option<String>, String> {
        match (name, argument) {
            ("zero", None) => Ok(Some("0".repeat(40))),
            ("rev" | "short", Some(spec)) => {
                let full = scratch.git(&scratch.root, &["rev-parse", "--verify", spec], None)?;
                Ok(Some(if name == "short" {
                    full[..12].to_owned()
                } else {
                    full
                }))
            }
            _ if argument.is_none() && paths.iter().any(|(known, _)| *known == name) => Ok(None),
            _ if argument.is_none() && mirror::PLACEHOLDERS.contains(&name) => served
                .as_ref()
                .and_then(|served| served.placeholder(name))
                .map(Some)
                .ok_or_else(|| format!("${{{name}}} needs fixture.mirror = true")),
            _ if name == "any" => Ok(None),
            _ => Err(format!("unknown placeholder ${{{name}}}")),
        }
    };
    let mut inputs = |name: &str, argument: Option<&str>| -> Result<Option<String>, String> {
        if argument.is_none()
            && let Some((_, path)) = paths.iter().find(|(known, _)| *known == name)
        {
            return Ok(Some(path.to_string_lossy().into_owned()));
        }
        revisions(name, argument)
    };
    let arguments = case
        .run
        .args
        .iter()
        .map(|argument| matching::expand(argument, &mut inputs))
        .collect::<Result<Vec<_>, _>>()?;
    let stdin = case
        .run
        .stdin
        .as_deref()
        .map(|text| matching::expand(text, &mut inputs))
        .transpose()?;
    let mut environment = scratch.environment().to_vec();
    if case.fixture.without_python {
        isolation::with_path(
            &mut environment,
            isolation::python_free_path(&scratch.base)?,
        );
        isolation::assert_without_python(&environment)?;
    }
    for (name, value) in &case.run.env {
        environment.push((name.into(), matching::expand(value, &mut inputs)?.into()));
    }
    let program = match case.run.program {
        Program::Relkit => relkit.to_path_buf(),
        Program::Git => {
            let path = environment
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("PATH"))
                .map(|(_, value)| value.clone())
                .unwrap_or_default();
            isolation::find("git", &path).ok_or("no git on the case's PATH")?
        }
    };

    let output = process::run(
        &program,
        &arguments,
        &scratch.root,
        &environment,
        stdin.as_deref(),
    )?;
    let normaliser = Normaliser::new(&paths);
    let stdout = normaliser.text(&output.stdout);
    let stderr = normaliser.text(&output.stderr);

    let mut differences = Vec::new();
    for (name, wanted) in &case.expect.files {
        let path = scratch.root.join(matching::expand(name, &mut inputs)?);
        match std::fs::read(&path) {
            Ok(bytes) if bytes == wanted.as_bytes() => {}
            Ok(bytes) => differences.push(format!(
                "file {name}: expected {wanted:?}, got {:?}",
                String::from_utf8_lossy(&bytes)
            )),
            Err(error) => differences.push(format!("file {name}: cannot be read: {error}")),
        }
    }
    for name in &case.expect.files_absent {
        let path = scratch.root.join(matching::expand(name, &mut inputs)?);
        if path.symlink_metadata().is_ok() {
            differences.push(format!("file {name}: exists"));
        }
    }
    inspect::index(&scratch, &case.expect.index, &mut differences)?;
    if let Some(staged) = &case.expect.staged {
        inspect::staged(&scratch, staged, &mut differences)?;
    }
    inspect::modes(&scratch.root, &case.expect.modes, &mut differences);
    if output.code != case.expect.exit {
        differences.push(format!(
            "exit code: expected {}, got {}",
            case.expect.exit, output.code
        ));
    }
    for (stream, wanted, text) in [
        ("stdout", &case.expect.stdout, &stdout),
        ("stderr", &case.expect.stderr, &stderr),
    ] {
        for line in wanted {
            let line = matching::expand(line, &mut revisions)?;
            if !text.contains(&line) {
                differences.push(format!("{stream}: does not contain {line:?}"));
            }
        }
    }
    for line in &case.expect.stderr_absent {
        let line = matching::expand(line, &mut revisions)?;
        if stderr.contains(&line) {
            differences.push(format!("stderr: contains {line:?}"));
        }
    }
    if let Some(wanted) = &case.expect.last_stdout_line {
        let wanted = matching::expand(wanted, &mut revisions)?;
        let last = stdout.lines().last().unwrap_or_default();
        if !last.contains(&wanted) {
            differences.push(format!(
                "stdout: the last line {last:?} does not contain {wanted:?}"
            ));
        }
    }
    if let Some(wanted) = &case.expect.stdout_exact {
        let wanted = matching::expand(wanted, &mut revisions)?;
        if stdout != wanted {
            differences.push(format!("stdout: expected exactly {wanted:?}"));
        }
    }
    if let Some(pattern) = &case.expect.json {
        let mut expected: Value = serde_json::from_str(pattern).map_err(|error| {
            format!("case {}: expect.json is not JSON: {error}", path.display())
        })?;
        expand_json(&mut expected, &mut revisions)?;
        envelope(
            &output.stdout,
            output.code,
            &normaliser,
            &expected,
            &mut differences,
        );
    }

    if differences.is_empty() {
        return Ok(Verdict::Meets);
    }
    Ok(Verdict::Misses(format!(
        "{}\n{}\n\nrelkit: {}\nargs: {arguments:?}\n--- stdout (normalised) ---\n{}\n--- stderr (normalised) ---\n{}",
        case.description.trim(),
        differences.join("\n"),
        relkit.display(),
        clip(&stdout),
        clip(&stderr),
    )))
}

/// Check the process boundary `docs/cli-json.md` states, then the case's pattern.
fn envelope(
    stdout: &str,
    code: i32,
    normaliser: &Normaliser,
    expected: &Value,
    differences: &mut Vec<String>,
) {
    // One JSON object and a newline, nothing else.
    let mut actual: Value = match serde_json::from_str(stdout) {
        Ok(value @ Value::Object(_)) if stdout.ends_with('\n') => value,
        _ => {
            differences.push("stdout: not exactly one JSON object and a newline".to_owned());
            return;
        }
    };
    let status = match code {
        0 => "ok",
        1 => "failed",
        2 => "refused",
        3 => "pending",
        _ => "",
    };
    let invariant = serde_json::json!({"schema_version": 1, "exit_code": code, "status": status});
    matching::json(&invariant, &actual, "$", differences);
    normaliser.json(&mut actual);
    matching::json(expected, &actual, "$", differences);
}

fn expand_json(value: &mut Value, resolve: &mut matching::Resolve) -> Result<(), String> {
    match value {
        Value::String(text) => *text = matching::expand(text, resolve)?,
        Value::Array(items) => {
            for item in items {
                expand_json(item, resolve)?;
            }
        }
        Value::Object(fields) => {
            for field in fields.values_mut() {
                expand_json(field, resolve)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn clip(text: &str) -> &str {
    const LIMIT: usize = 6000;
    if text.len() <= LIMIT {
        return text;
    }
    let mut end = LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}
