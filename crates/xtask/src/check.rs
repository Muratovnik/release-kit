//! `cargo xtask check`: the Rust gates, in order, stopping at the first that fails.
//!
//! 1. `cargo fmt --check`;
//! 2. the license notices: THIRD-PARTY-LICENSES.md regenerated with cargo-about and
//!    compared with the committed file (see [`crate::notices`]). Before any gate runs,
//!    cargo-about is provisioned into the engine cache when it is missing; a machine
//!    where that fails fails the check, naming the cause, never skipping the gate. The
//!    engine archives the conformance suite copies are looked for then too, so a missing
//!    one is named at once;
//! 3. `cargo clippy --all-targets -- -D warnings`;
//! 4. the build of the Rust `relkit` (`cargo build -p relkit --bin relkit`);
//! 5. `cargo test --workspace --no-fail-fast`, whose conformance suite runs that build
//!    (`RELKIT_UNDER_TEST`), every case of it required to pass.
//!
//! Every gate runs in the repository root with a temporary directory of its own as
//! `TMPDIR`, `TEMP` and `TMP`, made below the system's canonical one, one with no link in
//! its path, and removed after the check. A system directory the tests cannot use is
//! refused before the first gate, as is a place where Git cannot start its shell (see
//! [`crate::shell`]), and a test that depends on what lies above its
//! temporary directory fails (see [`crate::temporary`]). A gate runs without the variables
//! Cargo sets for this program, so it sees the environment of an ordinary shell. A
//! machine without `cargo` fails the check. Each gate reports how long it took. The
//! check exits with the first failing gate's exit code, else 0.
//!
//! Where a machine-wide heavy-process gate is installed, the cargo gates that build go
//! through it. The gate's `heavy-gate.json` on PATH names how to start it; clippy, the
//! build and the tests then run under the gate's `run` with the kind `.heavy-gate.toml`
//! declares for their subcommand ([`CARGO_KINDS`]), and the worker count K the gate
//! grants reaches cargo as `--jobs`. A run that finds no room exits 75 with the gate's
//! reason, at once in an agent's session, where `HEAVY_GATE_WAIT=1` waits instead. A
//! `heavy-gate.json` whose command this system cannot start, such as the Windows gate
//! WSL puts on PATH, is passed over. Without the gate the gates run directly.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use relkit::process::{self, Options, RunError, Sink};
use relkit::storage::CacheSettings;

use crate::temporary::Temporary;
use crate::{engines, notices, search, shell};

/// A hosted Windows runner has taken about 30 minutes for `cargo test` alone, so one gate
/// may take an hour.
const GATE_TIMEOUT: Duration = Duration::from_secs(7200);
const CARGO: &str = "cargo";
/// Where the gate puts the K it grants; a cargo gate without the gate drops the word.
pub const JOBS: &str = "--jobs={k}";
/// The K a cargo gate asks the heavy-process gate for.
const CARGO_WANT: u32 = 8;
/// The kind `.heavy-gate.toml` declares for each cargo subcommand a gate runs with
/// [`JOBS`]: one kind per subcommand, since a build or a lint of seconds and a whole test
/// run of minutes would otherwise share one profile.
pub const CARGO_KINDS: [(&str, &str); 3] = [
    ("build", "cargo-build"),
    ("clippy", "cargo-clippy"),
    ("test", "cargo"),
];
/// The file beside the gate's entry points that names how to start it without a shell.
const HEAVY_GATE_ENTRY: &str = "heavy-gate.json";
const HEAVY_GATE_PROTOCOL: u64 = 1;
/// The gate's exit code for a run it found no room for; the check never exits with it
/// otherwise.
pub const NO_ROOM: i32 = 75;
/// The conformance suite's executable under test.
const UNDER_TEST: &str = "RELKIT_UNDER_TEST";
/// Where the conformance suite copies the official engine archives from.
const ENGINE_ARCHIVES: &str = "RELKIT_CONFORMANCE_ENGINES";

/// One gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// `cargo` with these arguments.
    Cargo(&'static [&'static str]),
    /// The license notices check.
    Notices,
}

pub const GATES: [Gate; 5] = [
    Gate::Cargo(&["fmt", "--check"]),
    Gate::Notices,
    Gate::Cargo(&["clippy", "--all-targets", JOBS, "--", "-D", "warnings"]),
    Gate::Cargo(&["build", "-p", "relkit", "--bin", "relkit", JOBS]),
    // The whole workspace, so Cargo resolves the same dependency features as the build
    // above and reuses it, and every test target, so one failing target does not hide
    // the results of the targets after it.
    Gate::Cargo(&["test", "--workspace", "--no-fail-fast", JOBS]),
];

/// The heavy-process gate kind of a cargo gate, or None for one that runs directly.
pub fn kind(arguments: &[&str]) -> Option<&'static str> {
    if !arguments.contains(&JOBS) {
        return None;
    }
    CARGO_KINDS
        .iter()
        .find(|(subcommand, _)| arguments.first() == Some(subcommand))
        .map(|(_, kind)| *kind)
}

/// The command that starts the installed heavy-process gate, or None.
///
/// The first usable `heavy-gate.json` on `path` decides. One naming a command this
/// system cannot start is passed over; one that cannot be read or names no protocol 1
/// command is reported and the gates run without the gate, as the gate itself does when
/// it fails: it decides when heavy work runs, never whether it can.
pub fn heavy_gate(path: Option<&OsStr>, say: &mut dyn FnMut(String)) -> Option<Vec<String>> {
    let path = path?;
    for directory in std::env::split_paths(path) {
        if directory.as_os_str().to_string_lossy().trim().is_empty() {
            continue;
        }
        let entry = directory.join(HEAVY_GATE_ENTRY);
        if !entry.is_file() {
            continue;
        }
        let document = std::fs::read_to_string(&entry)
            .map_err(|error| error.to_string())
            .and_then(|text| {
                serde_json::from_str::<serde_json::Value>(&text).map_err(|error| error.to_string())
            });
        let document = match document {
            Ok(document) => document,
            Err(error) => {
                say(format!(
                    "{} cannot be read ({error}); the gates run without the gate",
                    entry.display()
                ));
                return None;
            }
        };
        let argv: Option<Vec<String>> = document
            .get("argv")
            .and_then(|argv| argv.as_array())
            .and_then(|words| {
                words
                    .iter()
                    .map(|word| {
                        word.as_str()
                            .filter(|word| !word.is_empty())
                            .map(String::from)
                    })
                    .collect()
            });
        let argv = match argv {
            Some(argv)
                if !argv.is_empty()
                    && document.get("protocol").and_then(|value| value.as_u64())
                        == Some(HEAVY_GATE_PROTOCOL) =>
            {
                argv
            }
            _ => {
                say(format!(
                    "{} names no protocol {HEAVY_GATE_PROTOCOL} gate command; the gates run \
                     without the gate",
                    entry.display()
                ));
                return None;
            }
        };
        if !search::runnable(&argv[0], Some(path)) {
            say(format!(
                "{} names {}, which this system cannot start; it is passed over",
                entry.display(),
                argv[0]
            ));
            continue;
        }
        return Some(argv);
    }
    None
}

/// The command line of a cargo gate: through the heavy-process gate when it is a heavy
/// one and a gate is installed, else cargo directly without [`JOBS`].
pub fn command_line(arguments: &[&str], cargo: &Path, gate: Option<&[String]>) -> Vec<OsString> {
    match (kind(arguments), gate) {
        (Some(kind), Some(gate)) => gate
            .iter()
            .map(OsString::from)
            .chain(
                [
                    "run",
                    "--kind",
                    kind,
                    "--want",
                    &CARGO_WANT.to_string(),
                    "--",
                ]
                .map(OsString::from),
            )
            .chain(std::iter::once(cargo.as_os_str().to_owned()))
            .chain(arguments.iter().map(OsString::from))
            .collect(),
        _ => std::iter::once(cargo.as_os_str().to_owned())
            .chain(
                arguments
                    .iter()
                    .filter(|word| **word != JOBS)
                    .map(OsString::from),
            )
            .collect(),
    }
}

/// The debug executable `name` in the target directory `target` names (relative to
/// `root`, `target/` when unset).
pub fn built(root: &Path, target: Option<&OsStr>, name: &str) -> PathBuf {
    let target = target
        .filter(|value| !value.is_empty())
        .map_or_else(|| PathBuf::from("target"), PathBuf::from);
    root.join(target)
        .join("debug")
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

/// What a gate's environment changes: the canonical temporary directory, and for the
/// tests the built `relkit` and the engine archives.
pub fn assignments(
    arguments: &[&str],
    scratch: &Path,
    relkit: &Path,
    archives: &Path,
) -> Vec<(&'static str, OsString)> {
    let mut assigned: Vec<(&'static str, OsString)> = ["TMPDIR", "TEMP", "TMP"]
        .map(|name| (name, scratch.as_os_str().to_owned()))
        .into();
    if arguments.first() == Some(&"test") {
        assigned.push((UNDER_TEST, relkit.as_os_str().to_owned()));
        assigned.push((ENGINE_ARCHIVES, archives.as_os_str().to_owned()));
    }
    assigned
}

/// The variables Cargo sets for a program it runs, which a gate started from a shell
/// would not have: `cargo test` and the conformance cases are to see the same
/// environment as under any other entry.
pub fn set_by_cargo_run(names: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    const EXACT: [&str; 5] = [
        "CARGO_MANIFEST_DIR",
        "CARGO_MANIFEST_PATH",
        "CARGO_CRATE_NAME",
        "CARGO_BIN_NAME",
        "CARGO_PRIMARY_PACKAGE",
    ];
    names
        .into_iter()
        .filter(|name| {
            let name = name.to_string_lossy();
            EXACT.contains(&name.as_ref()) || name.starts_with("CARGO_PKG_")
        })
        .collect()
}

/// A run that produced no exit code, in words.
pub fn described(error: &RunError, timeout: Duration) -> String {
    match error {
        RunError::Spawn(error) => format!("cannot be started: {error}"),
        RunError::TimedOut => format!("timed out after {} s", timeout.as_secs()),
        RunError::Interrupted => "was interrupted".to_owned(),
        RunError::Io(error) => format!("failed: {error}"),
        RunError::CleanupUnconfirmed(message) => format!("left processes behind: {message}"),
    }
}

pub fn run(root: &Path) -> i32 {
    let say = |line: String| println!("check: {line}");
    let system = std::env::temp_dir();
    let canonical = dunce::canonicalize(&system).unwrap_or_else(|_| system.clone());
    if canonical != system {
        say(format!(
            "temp directory canonicalized to {}",
            canonical.display()
        ));
    }
    let temporary = match Temporary::create(&canonical) {
        Ok(temporary) => temporary,
        Err(refusal) => {
            say(refusal);
            return 1;
        }
    };
    let code = match shell::starts(temporary.path()) {
        Ok(()) => gates(root, temporary.path()),
        Err(refusal) => {
            say(refusal);
            1
        }
    };
    if let Err(kept) = temporary.remove() {
        say(kept);
    }
    code
}

/// Every gate in order, with the temporary directory `scratch`.
fn gates(root: &Path, scratch: &Path) -> i32 {
    let say = |line: String| println!("check: {line}");
    let path = std::env::var_os("PATH");
    let Some(cargo) = search::on_path(CARGO, path.as_deref())
        .or_else(|| std::env::var_os("CARGO").map(PathBuf::from))
    else {
        say(
            "cargo is not on PATH. The Rust gates are this check: install rustup, which \
             reads the toolchain rust-toolchain.toml pins, and run again"
                .to_owned(),
        );
        return 1;
    };
    let named = std::env::var_os(ENGINE_ARCHIVES)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let archives = match engines::archives(root, named, &CacheSettings::from_env()) {
        Ok(archives) => archives,
        Err(missing) => {
            say(missing);
            return 1;
        }
    };
    let cargo_about = match notices::cargo_about(root, "check") {
        Ok(executable) => executable,
        Err(fault) => {
            say(format!(
                "cargo-about, which the license notices gate runs, cannot be provisioned: \
                 {fault}. `{}` retries the download",
                notices::PROVISION
            ));
            return 1;
        }
    };
    let gate = heavy_gate(path.as_deref(), &mut |line| say(line));
    let relkit = built(
        root,
        std::env::var_os("CARGO_TARGET_DIR").as_deref(),
        "relkit",
    );
    let removed = set_by_cargo_run(std::env::vars_os().map(|(name, _)| name));
    let mut one = |gate_of: Gate| match gate_of {
        Gate::Notices => {
            let label = "xtask notices check".to_owned();
            say(label.clone());
            let code = notices::check(&cargo_about, root, scratch);
            Ran {
                label,
                code,
                gated: None,
            }
        }
        Gate::Cargo(arguments) => {
            let argv = command_line(arguments, &cargo, gate.as_deref());
            let gated = kind(arguments).filter(|_| gate.is_some());
            let label = format!("cargo {}", arguments.join(" "));
            let through = gated.map_or(String::new(), |kind| {
                format!(" through the heavy-process gate, kind {kind}")
            });
            say(format!("{label}{through}"));
            let mut command = Command::new(&argv[0]);
            command.args(&argv[1..]).current_dir(root);
            for name in &removed {
                command.env_remove(name);
            }
            command.envs(assignments(arguments, scratch, &relkit, &archives));
            let code = match process::run(command, passed_on(GATE_TIMEOUT)) {
                Ok(finished) => finished.returncode() as i32,
                Err(error) => {
                    say(format!("{label} {}", described(&error, GATE_TIMEOUT)));
                    failed(&error)
                }
            };
            Ran { label, code, gated }
        }
    };
    sequence(&GATES, &mut one, &mut |line| say(line))
}

/// A run's options: its output passed on as it arrives, Ctrl-C ending it.
pub fn passed_on(timeout: Duration) -> Options<'static> {
    Options {
        stdout: Sink::Stdout,
        stderr: Sink::Stderr,
        ..Options::capture(timeout, process::interrupts())
    }
}

/// The exit code of a run that produced none: 130 for an interruption, as a shell
/// reports Ctrl-C, else 1.
pub fn failed(error: &RunError) -> i32 {
    if matches!(error, RunError::Interrupted) {
        130
    } else {
        1
    }
}

/// What one gate's run came to.
pub struct Ran {
    /// The gate as the check names it.
    pub label: String,
    pub code: i32,
    /// The heavy-process gate kind it ran as, when it went through the gate.
    pub gated: Option<&'static str>,
}

/// Run `gates` in order with `one`, which announces and runs a gate, reporting each
/// one's exit code and time; the first failing gate's exit code, else 0.
pub fn sequence(
    gates: &[Gate],
    one: &mut dyn FnMut(Gate) -> Ran,
    say: &mut dyn FnMut(String),
) -> i32 {
    for gate in gates {
        let started = Instant::now();
        let Ran { label, code, gated } = one(*gate);
        say(format!(
            "{label}: exit {code} after {:.1}s",
            started.elapsed().as_secs_f64()
        ));
        if let Some(kind) = gated.filter(|_| code == NO_ROOM) {
            say(format!(
                "the heavy-process gate found no room for kind {kind} (its reason is above); \
                 run again later, or set HEAVY_GATE_WAIT=1 to wait for room"
            ));
        }
        if code != 0 {
            return code;
        }
    }
    0
}

#[cfg(test)]
mod tests;
