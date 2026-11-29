//! Black-box conformance suite for any executable `relkit`.
//!
//! Each case in `cases/` is a TOML file: the fixture repository, the command, its input
//! and environment, and the expected exit code, JSON, output text and files. The
//! runner builds the fixture in a scratch directory, runs the executable named by
//! `RELKIT_UNDER_TEST` (an absolute path) in an environment isolated from the machine,
//! and compares. Without that variable every case fails; nothing is skipped. A case of
//! several commands lists them as `[[steps]]`, run in order on the one fixture, each
//! with its own expectations; a step's `capture` names values of its JSON envelope for
//! the steps after it.
//!
//! For the Python reference, `relkit-reference` (a binary of this crate) runs
//! `python -B -m releasekit.cli` from this source tree, or a built zipapp named by
//! `RELKIT_UNDER_TEST_PYZ`; `RELKIT_UNDER_TEST_PYTHON` names the interpreter. Variables
//! starting with `RELKIT_UNDER_TEST_` are the only ones passed through to the command
//! besides those a process needs to start.
//!
//! Every case has the stand-ins of [`stand_in`] first on `PATH`: `gh` serves GitHub as
//! `[fixture.github]` seeds it ([`github`]), `ssh` carries an SSH `origin` to the bare
//! `${remote}`, and `relkit-case-command` is a project command a fixture's
//! `relkit.toml` can name. A stand-in reached without its configuration, or asked for a
//! call it does not model, fails the case as a harness error.
//!
//! Placeholders in a case: `${scratch}`, `${root}` (the repository and working
//! directory), `${private}` (the owner-policy directory), `${remote}` (the bare
//! `origin`), `${engine_cache}`, `${home}`, `${stand_in_betterleaks}` and
//! `${stand_in_lychee}` (the engine stand-ins, for `RELKIT_BETTERLEAKS` and
//! `RELKIT_LYCHEE`), `${stand_in_git_cliff}` (for `RELKIT_GIT_CLIFF` and
//! `RELKIT_GIT-CLIFF`), `${bin_cache}` (the case's cache of pinned relkit builds), with
//! `fixture.mirror` `${mirror}`, `${archive}`, `${archive_size}` and `${archive_sha256}`
//! (the release mirror serving the relkit under test; see [`mirror::Served`]), with
//! `fixture.next_release` `${next_mirror}`, `${next_archive}`, `${next_archive_size}`
//! and `${next_archive_sha256}` (a second release of it on a mirror of its own),
//! `${relkit_version}` (the version the relkit under test reports), `${zero}`
//! (the null object name), `${today}` (the date in UTC, `YYYY-MM-DD`), `${rev:SPEC}`
//! and `${short:SPEC}` (a full and a 12-character object name in the repository),
//! `${captured:NAME}` (a value an earlier step captured), `${dead_pid}` (a process that
//! has ended), `${live_pid}` (the suite's own process, running while the command does)
//! and `${hostname}` (this machine's name, as `hostname` prints it). Paths are expanded
//! in the run section and written back as placeholders in the output; revisions are
//! expanded on both sides. In the input, `${root_lower_drive}` and `${root_backslashes}`
//! spell the root as a caller may on Windows (see [`fixture::root_spellings`]); in a
//! fixture's Git directory files `${root_json}` spells it as it reads inside a JSON
//! string. Fixture values that say so expand both as the fixture is built. A fixture's
//! Git directory files
//! (`fixture.git_dir`) and receipts also expand `${sha256:PATH}`, the digest of a
//! repository file, which an installed guard pins; `guards/` holds the hooks they copy,
//! as the Python reference writes them. A step's expectations expand it too, from the
//! file as the step left it.
//!
//! The release mirror (`fixture.mirror`) and the Python-free `PATH`
//! (`fixture.without_python`) belong to the case: the mirror serves every step, and
//! every step runs with that `PATH`, the stand-ins still first on it. What runs
//! (`program`) and what it must leave (`index`, `staged`, `modes`) belong to each step.
//! Besides relkit and `git`, a step may run the case's `gh` or `relkit-case-command`
//! stand-in, as someone else changing GitHub or a file between two commands, or the
//! Python on its `PATH`, for a zipapp the tree carries (`fixture.zipapp`).
//!
//! What an implementation is known not to meet is listed in a ledger; see [`ledger`].

pub mod candidate;
pub mod case;
pub mod checks;
pub mod fixture;
pub mod github;
pub mod inspect;
pub mod isolation;
pub mod ledger;
pub mod matching;
pub mod mirror;
pub mod pack;
pub mod parity;
pub mod pin_layout;
pub mod process;
pub mod pyjson;
pub mod receipts;
pub mod sha256;
pub mod stand_in;
pub mod wrapper_suite;
pub mod zipapp;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde_json::Value;

use case::{Case, Fixture, Program, Step};
use fixture::Scratch;
use matching::Normaliser;

/// The variable naming the executable under test.
pub const UNDER_TEST: &str = "RELKIT_UNDER_TEST";

/// Executables of this crate that cases refer to by placeholder or reach by name.
pub struct Tools {
    pub stand_in_betterleaks: PathBuf,
    pub stand_in_lychee: PathBuf,
    /// Installed in every case as `gh`.
    pub stand_in_gh: PathBuf,
    /// Installed in every case as `ssh`.
    pub stand_in_ssh: PathBuf,
    /// Installed in every case under its own name.
    pub case_command: PathBuf,
    /// Installed in every case under its own name, for `${stand_in_git_cliff}`.
    pub stand_in_git_cliff: PathBuf,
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
/// fixture could not be built, the command could not be run to its end, or it reached
/// a stand-in the case does not configure.
pub fn run_case(path: &Path, relkit: &Path, tools: &Tools) -> Result<Verdict, String> {
    let case = Case::read(path)?;
    let scratch = Scratch::new()?;
    let served = if case.fixture.mirror {
        Some(mirror::Served::start(relkit, &scratch.base.join("mirror"))?)
    } else {
        None
    };
    let next = match (&served, case.fixture.next_release) {
        (Some(_), true) => Some(mirror::Served::start_with_readme(
            relkit,
            &scratch.base.join("mirror-next"),
            mirror::NEXT_README,
        )?),
        (None, true) => return Err("fixture.next_release needs fixture.mirror".into()),
        (_, false) => None,
    };
    scratch.build_serving(&case.fixture, served.as_ref())?;
    let python_free = if case.fixture.without_python {
        Some(isolation::python_free_path(&scratch.base)?)
    } else {
        None
    };
    let installed = stand_in::install(
        &scratch.base,
        [
            (&tools.stand_in_gh, "gh"),
            (&tools.stand_in_ssh, "ssh"),
            (&tools.case_command, "relkit-case-command"),
            (&tools.stand_in_git_cliff, "stand-in-git-cliff"),
        ],
    )?;
    surroundings(&scratch, &case.fixture, &installed)?;

    let world = World {
        scratch: &scratch,
        relkit,
        paths: vec![
            ("scratch", scratch.base.clone()),
            ("root", scratch.root.clone()),
            ("private", scratch.private.clone()),
            ("remote", scratch.remote.clone()),
            ("engine_cache", scratch.engine_cache.clone()),
            ("home", scratch.home.clone()),
            ("stand_in_betterleaks", tools.stand_in_betterleaks.clone()),
            ("stand_in_lychee", tools.stand_in_lychee.clone()),
            ("stand_in_git_cliff", installed.git_cliff.clone()),
            ("bin_cache", isolation::binary_cache(&scratch.home)),
        ],
        installed: &installed,
        served: served.as_ref(),
        next: next.as_ref(),
        version: std::cell::OnceCell::new(),
        python_free,
    };
    let mut captured = BTreeMap::new();
    let count = case.steps.len();
    for (index, step) in case.steps.iter().enumerate() {
        let outcome = world.step(step, &captured)?;
        if !outcome.differences.is_empty() {
            let heading = if count > 1 {
                format!("step {} of {count}\n", index + 1)
            } else {
                String::new()
            };
            return Ok(Verdict::Misses(format!(
                "{}\n{heading}{}\n\nrelkit: {}\nargs: {:?}\n--- stdout (normalised) ---\n{}\n--- stderr (normalised) ---\n{}",
                case.description.trim(),
                outcome.differences.join("\n"),
                relkit.display(),
                outcome.arguments,
                clip(&outcome.stdout),
                clip(&outcome.stderr),
            )));
        }
        captured.extend(outcome.captured);
    }
    Ok(Verdict::Meets)
}

/// What surrounds the repository once it is built: the SSH transport for an SSH
/// `origin`, GitHub and the seeded receipts.
fn surroundings(
    scratch: &Scratch,
    fixture: &Fixture,
    installed: &stand_in::Installed,
) -> Result<(), String> {
    if let Some(url) = fixture
        .remote_url
        .as_deref()
        .filter(|url| stand_in::is_ssh_url(url))
    {
        let marker = scratch.base.join(stand_in::SSH_REMOTE);
        if let Some(parent) = marker.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&marker, scratch.remote.to_string_lossy().as_bytes())
            .map_err(|error| format!("cannot write {}: {error}", marker.display()))?;
        scratch.git(
            &scratch.root,
            &[
                "config",
                "--local",
                "core.sshCommand",
                &stand_in::ssh_command(&installed.ssh),
            ],
            None,
        )?;
        // The transport is proven before the command runs: a fixture that cannot reach
        // its remote is a harness error, not the command's result.
        scratch
            .git(&scratch.root, &["ls-remote", "origin"], None)
            .map_err(|problem| format!("the SSH remote {url} is not reachable: {problem}"))?;
    }
    if let Some(seeded) = &fixture.github {
        let paths = github::Paths::new(&scratch.base);
        github::seed(
            seeded,
            &paths,
            &mut |text| scratch.expand_with_digests(text),
            &mut |tag| {
                let commit = format!("refs/tags/{tag}^{{commit}}");
                scratch.git(&scratch.root, &["rev-parse", "--verify", &commit], None)
            },
        )?;
    }
    receipts::seed(scratch, &fixture.receipts)
}

/// The case's world, shared by its steps.
struct World<'a> {
    scratch: &'a Scratch,
    relkit: &'a Path,
    /// Path placeholders and what they name.
    paths: Vec<(&'static str, PathBuf)>,
    installed: &'a stand_in::Installed,
    /// The release mirror of `fixture.mirror`, serving every step.
    served: Option<&'a mirror::Served>,
    /// The second release of `fixture.next_release`, on a mirror of its own.
    next: Option<&'a mirror::Served>,
    /// `${relkit_version}`, read from the relkit under test the first time a step names
    /// it.
    version: std::cell::OnceCell<Result<String, String>>,
    /// The `PATH` of `fixture.without_python`, made once for every step.
    python_free: Option<OsString>,
}

/// What one step gave.
struct Outcome {
    differences: Vec<String>,
    arguments: Vec<String>,
    stdout: String,
    stderr: String,
    captured: BTreeMap<String, String>,
}

impl World<'_> {
    /// The version the relkit under test reports: `release-kit VERSION (...)` from its
    /// `--version`, run outside any repository so nothing hands it to another build.
    fn version(&self) -> Result<String, String> {
        self.version
            .get_or_init(|| {
                let mut environment = self.scratch.environment().to_vec();
                environment.push(("RELKIT_DELEGATE".into(), "0".into()));
                let output = process::run(
                    self.relkit,
                    &["--version".to_owned()],
                    &self.scratch.base,
                    &environment,
                    None,
                )?;
                output
                    .stdout
                    .strip_prefix("release-kit ")
                    .and_then(|rest| rest.split_whitespace().next())
                    .filter(|_| output.code == 0)
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        format!(
                            "${{relkit_version}}: --version printed {:?} and exited {}",
                            output.stdout, output.code
                        )
                    })
            })
            .clone()
    }

    fn step(&self, step: &Step, captured: &BTreeMap<String, String>) -> Result<Outcome, String> {
        let scratch = self.scratch;
        let paths: Vec<(&str, &Path)> = self
            .paths
            .iter()
            .map(|(name, path)| (*name, path.as_path()))
            .collect();
        let (lower_drive, backslashes) = fixture::root_spellings(&scratch.root);
        let unresolved = std::cell::RefCell::new(std::collections::BTreeSet::new());
        // Revisions, captured values and the like, on both sides; paths are left for the
        // output side, which writes them as placeholders.
        let resolve = |name: &str, argument: Option<&str>| -> Result<Option<String>, String> {
            match (name, argument) {
                ("zero", None) => Ok(Some("0".repeat(40))),
                ("today", None) => Ok(Some(today())),
                ("dead_pid", None) => scratch.dead_pid().map(|pid| Some(pid.to_string())),
                ("live_pid", None) => Ok(Some(std::process::id().to_string())),
                ("hostname", None) => fixture::hostname().map(Some),
                ("captured", Some(key)) => {
                    captured.get(key).cloned().map(Some).ok_or_else(|| {
                        format!("${{captured:{key}}}: no earlier step captured {key}")
                    })
                }
                ("rev" | "short", Some(spec)) => {
                    // A step may name what the command was to create, such as its tag; a
                    // command that did not create it misses the case, which is a result.
                    let Ok(full) =
                        scratch.git(&scratch.root, &["rev-parse", "--verify", spec], None)
                    else {
                        unresolved.borrow_mut().insert(spec.to_owned());
                        return Ok(Some(format!("<no revision {spec}>")));
                    };
                    Ok(Some(if name == "short" {
                        full[..12].to_owned()
                    } else {
                        full
                    }))
                }
                _ if argument.is_none() && paths.iter().any(|(known, _)| *known == name) => {
                    Ok(None)
                }
                _ if argument.is_none() && mirror::PLACEHOLDERS.contains(&name) => self
                    .served
                    .and_then(|served| served.placeholder(name))
                    .map(Some)
                    .ok_or_else(|| format!("${{{name}}} needs fixture.mirror = true")),
                _ if argument.is_none() && mirror::NEXT_PLACEHOLDERS.contains(&name) => self
                    .next
                    .and_then(|next| next.placeholder(name.trim_start_matches("next_")))
                    .map(Some)
                    .ok_or_else(|| format!("${{{name}}} needs fixture.next_release = true")),
                ("relkit_version", None) => self.version().map(Some),
                // The digest of a repository file as the step left it, such as the pin
                // an installed guard must now accept.
                ("sha256", Some(relative)) => std::fs::read(scratch.root.join(relative))
                    .map(|bytes| Some(sha256::hex_digest(&bytes)))
                    .map_err(|error| format!("${{sha256:{relative}}}: {error}")),
                _ if name == "any" => Ok(None),
                _ => Err(format!("unknown placeholder ${{{name}}}")),
            }
        };
        let mut revisions = |name: &str, argument: Option<&str>| resolve(name, argument);
        let mut inputs = |name: &str, argument: Option<&str>| -> Result<Option<String>, String> {
            match (name, argument) {
                ("root_lower_drive", None) => return Ok(Some(lower_drive.clone())),
                ("root_backslashes", None) => return Ok(Some(backslashes.clone())),
                _ => {}
            }
            if argument.is_none()
                && let Some((_, path)) = paths.iter().find(|(known, _)| *known == name)
            {
                return Ok(Some(path.to_string_lossy().into_owned()));
            }
            resolve(name, argument)
        };
        let arguments = step
            .args
            .iter()
            .map(|argument| matching::expand(argument, &mut inputs))
            .collect::<Result<Vec<_>, _>>()?;
        let stdin = step
            .stdin
            .as_deref()
            .map(|text| matching::expand(text, &mut inputs))
            .transpose()?;
        let mut environment = scratch.environment().to_vec();
        if let Some(path) = &self.python_free {
            isolation::with_path(&mut environment, path.clone());
        }
        stand_in::environment(&mut environment, self.installed);
        if self.python_free.is_some() {
            // Asserted with the stand-ins on it, as the command will see it.
            isolation::assert_without_python(&environment)?;
        }
        for (name, value) in &step.env {
            environment.push((name.into(), matching::expand(value, &mut inputs)?.into()));
        }
        let program = match step.program {
            Program::Relkit => self.relkit.to_path_buf(),
            Program::Git => {
                let path = environment
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("PATH"))
                    .map(|(_, value)| value.clone())
                    .unwrap_or_default();
                isolation::find("git", &path).ok_or("no git on the case's PATH")?
            }
            Program::Gh => self
                .installed
                .bin
                .join(format!("gh{}", std::env::consts::EXE_SUFFIX)),
            Program::CaseCommand => self.installed.bin.join(format!(
                "relkit-case-command{}",
                std::env::consts::EXE_SUFFIX
            )),
            Program::Python => isolation::python(&environment)?,
        };
        let journal = github::Paths::new(&scratch.base);
        let before = github::journal(&journal)?.len();

        let output = process::run(
            &program,
            &arguments,
            &scratch.root,
            &environment,
            stdin.as_deref(),
        )?;
        stand_in::refusals(&scratch.base)?;
        let normaliser = Normaliser::new(&paths);
        let stdout = normaliser.text(&output.stdout);
        let stderr = normaliser.text(&output.stderr);

        let expect = &step.expect;
        let mut differences = Vec::new();
        checks::files(
            &scratch.root,
            &expect.files,
            &expect.files_absent,
            &normaliser,
            &mut inputs,
            &mut revisions,
            &mut differences,
        )?;
        checks::files_text_absent(
            &scratch.root,
            &expect.files_text_absent,
            &normaliser,
            &mut inputs,
            &mut revisions,
            &mut differences,
        )?;
        inspect::index(scratch, &expect.index, &mut differences)?;
        if let Some(staged) = &expect.staged {
            inspect::staged(scratch, staged, &mut differences)?;
        }
        inspect::modes(&scratch.root, &expect.modes, &mut differences);
        if let Some(wanted) = &expect.mirror_requests {
            let served = self
                .served
                .ok_or("expect.mirror_requests needs fixture.mirror = true")?;
            let wanted = wanted
                .iter()
                .map(|line| matching::expand(line, &mut revisions))
                .collect::<Result<Vec<_>, _>>()?;
            let answered: Vec<String> = served
                .mirror
                .requests()
                .into_iter()
                .map(|request| format!("{} {} {}", request.method, request.file, request.status))
                .collect();
            if answered != wanted {
                differences.push(format!(
                    "mirror requests: expected {wanted:?}, got {answered:?}"
                ));
            }
        }
        if output.code != expect.exit {
            differences.push(format!(
                "exit code: expected {}, got {}",
                expect.exit, output.code
            ));
        }
        for (stream, wanted, text) in [
            ("stdout", &expect.stdout, &stdout),
            ("stderr", &expect.stderr, &stderr),
        ] {
            for line in wanted {
                let line = matching::expand(line, &mut revisions)?;
                if !text.contains(&line) {
                    differences.push(format!("{stream}: does not contain {line:?}"));
                }
            }
        }
        for (stream, absent, text) in [
            ("stdout", &expect.stdout_absent, &stdout),
            ("stderr", &expect.stderr_absent, &stderr),
        ] {
            for line in absent {
                let line = matching::expand(line, &mut revisions)?;
                if text.contains(&line) {
                    differences.push(format!("{stream}: contains {line:?}"));
                }
            }
        }
        if let Some(wanted) = &expect.last_stdout_line {
            let wanted = matching::expand(wanted, &mut revisions)?;
            let last = stdout.lines().last().unwrap_or_default();
            if !last.contains(&wanted) {
                differences.push(format!(
                    "stdout: the last line {last:?} does not contain {wanted:?}"
                ));
            }
        }
        if let Some(wanted) = &expect.stdout_exact {
            let wanted = matching::expand(wanted, &mut revisions)?;
            if stdout != wanted {
                differences.push(format!("stdout: expected exactly {wanted:?}"));
            }
        }
        if let Some(pattern) = &expect.json {
            let mut expected: Value = serde_json::from_str(pattern)
                .map_err(|error| format!("expect.json is not JSON: {error}"))?;
            checks::expand_json(&mut expected, &mut revisions)?;
            envelope(
                &output.stdout,
                output.code,
                &normaliser,
                &expected,
                &mut differences,
            );
        }
        if let Some(wanted) = &expect.github {
            checks::github(
                &scratch.base,
                wanted,
                before,
                &mut revisions,
                &mut differences,
            )?;
        }
        if let Some(wanted) = &expect.remote {
            checks::remote(scratch, wanted, &mut revisions, &mut differences)?;
        }
        for spec in unresolved.borrow().iter() {
            differences.push(format!(
                "revision {spec}: names nothing in the repository once the step has run"
            ));
        }
        let mut values = BTreeMap::new();
        if !step.capture.is_empty() {
            let envelope: Option<Value> = serde_json::from_str(&output.stdout).ok();
            for (name, pointer) in &step.capture {
                match envelope.as_ref().and_then(|value| value.pointer(pointer)) {
                    Some(Value::String(text)) => {
                        values.insert(name.clone(), text.clone());
                    }
                    Some(value) => {
                        values.insert(name.clone(), value.to_string());
                    }
                    None => differences.push(format!(
                        "capture {name}: the output has no JSON value at {pointer}"
                    )),
                }
            }
        }
        Ok(Outcome {
            differences,
            arguments,
            stdout,
            stderr,
            captured: values,
        })
    }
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

/// `${today}`: the current date in UTC as `YYYY-MM-DD`, the date git-cliff gives the
/// release it is asked to name by `--tag`.
fn today() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    civil_date(seconds / 86_400)
}

/// The proleptic Gregorian date of a day counted from 1970-01-01.
fn civil_date(days: u64) -> String {
    // Days counted from 0000-03-01, so a leap day ends its year; then 400-year eras.
    let days = days + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = era * 400 + year_of_era + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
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

#[cfg(test)]
mod tests {
    #[test]
    fn days_from_the_epoch_name_their_calendar_date() {
        assert_eq!(super::civil_date(0), "1970-01-01");
        assert_eq!(super::civil_date(11_016), "2000-02-29");
        assert_eq!(super::civil_date(20_454), "2026-01-01");
        assert_eq!(super::civil_date(20_818), "2026-12-31");
    }
}
