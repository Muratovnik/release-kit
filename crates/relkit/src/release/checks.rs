//! The gate a release runs before anything is tagged (`coordinator._local_checks`,
//! `_commands`, `_audit`, `backend.clean`, `release/failure.py`): a clean checkout at
//! the planned commit, the project's own commands, then the publication audit of the
//! worktree and of the history.
//!
//! Project commands run as children of their own process tree, bounded by
//! `release.command_timeout`, with their temporary directory pointed into the release
//! workspace; their output goes to the release log, never to the terminal, and a
//! failure names the command as configured and the lines of its output most likely to
//! say what failed. The audits run as a child `relkit audit … --json`, the same audit a
//! developer runs, with their output in the release log and their envelope read for the
//! verdict.

use std::cell::RefCell;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::Value;

use super::repo::Repo;
use super::{Error, Result, refused, saved};
use crate::config::release::fill_fields;
use crate::config::{self, Release};
use crate::output::{self, StageLog};
use crate::process::{self, Options, RunError};
use crate::storage;
use crate::text::pystr;

/// One release action's context, as the reference's `Runner` carries it: the
/// checkout, where progress lines go, and the logs and temporary directory of the
/// moment, which change as the action moves from one owner of them to the next.
pub struct Runner<'a> {
    pub repo: &'a Repo<'a>,
    /// Progress lines go to standard error, so standard output stays the envelope.
    pub json: bool,
    /// The log command output and stage lines go to.
    log: RefCell<Option<PathBuf>>,
    /// The invocation's own `run.log`, which also takes the stage lines.
    run_log: RefCell<Option<PathBuf>>,
}

impl<'a> Runner<'a> {
    pub fn new(repo: &'a Repo<'a>, json: bool) -> Runner<'a> {
        Runner {
            repo,
            json,
            log: RefCell::new(None),
            run_log: RefCell::new(None),
        }
    }

    /// One progress line: on standard output, or standard error under `--json`.
    pub fn say(&self, line: &str) {
        if self.json {
            eprintln!("{line}");
        } else {
            let mut stdout = std::io::stdout().lock();
            let _ = writeln!(stdout, "{line}");
            let _ = stdout.flush();
        }
    }

    pub fn log(&self) -> Option<PathBuf> {
        self.log.borrow().clone()
    }

    /// Make `log` the log of the moment and return the one it replaces.
    pub fn set_log(&self, log: Option<PathBuf>) -> Option<PathBuf> {
        self.log.replace(log)
    }

    pub fn set_run_log(&self, log: Option<PathBuf>) {
        self.run_log.replace(log);
    }

    /// Append `bytes` to the log of the moment; a log that cannot be written is skipped.
    fn append(&self, bytes: &[u8]) {
        if let Some(log) = self.log() {
            let _ = append_to(&log, bytes, false);
        }
    }

    /// Run `work` as the stage `name` of the logs of the moment, which record its start,
    /// a heartbeat while it runs and its end with its duration.
    pub fn stage<T>(&self, name: &str, work: impl FnOnce() -> Result<T>) -> Result<T> {
        let mut targets: Vec<PathBuf> = Vec::new();
        for log in [self.log(), self.run_log.borrow().clone()]
            .into_iter()
            .flatten()
        {
            if !targets.contains(&log) {
                targets.push(log);
            }
        }
        if targets.is_empty() {
            return work();
        }
        StageLog::new(
            Box::new(Appender(targets)),
            Some(output::HEARTBEAT),
            output::timestamp,
        )
        .stage(name, |_| work())
    }
}

/// Append `bytes` to the log at `path`, after a newline when the log does not end on
/// one and `own_line` asks for it.
fn append_to(path: &Path, bytes: &[u8], own_line: bool) -> std::io::Result<()> {
    let path = storage::checked(path).map_err(|fault| std::io::Error::other(fault.to_string()))?;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(path)?;
    if own_line {
        let end = file.seek(SeekFrom::End(0))?;
        if end > 0 {
            file.seek(SeekFrom::Start(end - 1))?;
            let mut last = [0u8; 1];
            file.read_exact(&mut last)?;
            if last[0] != b'\n' {
                file.write_all(b"\n")?;
            }
        }
    }
    file.write_all(bytes)
}

/// The stage lines' sink: the logs of the moment, each line on a line of its own.
struct Appender(Vec<PathBuf>);

impl Write for Appender {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        for path in &self.0 {
            let _ = append_to(path, bytes, true);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The status code and exact path of every change Git reports, untracked files and
/// submodules included; a rename or copy counts once, by its new path.
fn changes(repo: &Repo) -> Result<Vec<(String, String)>> {
    let listed = repo.call(
        "git",
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
    )?;
    let mut changes = Vec::new();
    let mut records = listed.split('\0');
    while let Some(record) = records.next() {
        if record.is_empty() {
            continue;
        }
        let code = record.get(..2).unwrap_or(record).to_owned();
        let path = record.get(3..).unwrap_or_default().to_owned();
        if code.contains(['R', 'C']) {
            // A rename or copy carries its source as the next record.
            records.next();
        }
        changes.push((code, path));
    }
    Ok(changes)
}

/// Refuse a checkout with any change, one whose HEAD is not `sha` when a plan pinned
/// it, or one with files Git status hides by sparse, skip-worktree or assume-unchanged
/// flags. Nothing is committed, stashed or reset.
pub fn clean(repo: &Repo, sha: Option<&str>) -> Result<()> {
    let dirty = changes(repo)?;
    if !dirty.is_empty() {
        let mut shown: Vec<String> = dirty
            .iter()
            .take(5)
            .map(|(code, path)| format!("  {code} {path}"))
            .collect();
        if dirty.len() > 5 {
            shown.push(format!("  ... and {} more", dirty.len() - 5));
        }
        let untracked: Vec<&str> = dirty
            .iter()
            .filter(|(code, _)| code == "??")
            .map(|(_, path)| path.as_str())
            .collect();
        let mut fix = String::new();
        if !untracked.is_empty() {
            let mut listed = untracked[..untracked.len().min(5)].join(", ");
            if untracked.len() > 5 {
                listed.push_str(&format!(" and {} more", untracked.len() - 5));
            }
            fix = format!(
                "\nuntracked: {listed}; if it is runtime output, add it to .gitignore (one line \
                 per path) and commit .gitignore, otherwise delete it"
            );
        }
        return Err(refused(format!(
            "release preparation requires a clean repository ({} change(s) in {}); commit them \
             or remove what is not needed. Nothing was committed or stashed:\n{}{fix}",
            dirty.len(),
            repo.root.display(),
            shown.join("\n")
        )));
    }
    if let Some(sha) = sha {
        let head = repo.git(&["rev-parse", "HEAD"])?;
        if head != sha {
            let short = |text: &str| text.chars().take(12).collect::<String>();
            return Err(refused(format!(
                "HEAD is {} but the release plan pinned {}; check out {} or plan again for the \
                 new HEAD",
                short(&head),
                short(sha),
                short(sha)
            )));
        }
    }
    let flags = repo.git(&["ls-files", "-v"])?;
    let hidden: Vec<&str> = pystr::splitlines(&flags)
        .into_iter()
        .filter(|line| {
            line.chars()
                .next()
                .is_some_and(|flag| flag == 'S' || flag.is_lowercase())
        })
        .map(|line| line.get(2..).unwrap_or_default())
        .collect();
    if !hidden.is_empty() {
        let mut listed = hidden[..hidden.len().min(5)].join(", ");
        if hidden.len() > 5 {
            listed.push_str(", ...");
        }
        return Err(refused(format!(
            "{} file(s) carry sparse/skip-worktree/assume-unchanged flags ({listed}); clear them \
             with `git update-index --no-skip-worktree --no-assume-unchanged -- PATH` before \
             preparing a release",
            hidden.len()
        )));
    }
    Ok(())
}

/// Refuse when `release` requires the managed guard and it does not hold.
pub fn require_guard(repo: &Repo, release: &Release) -> Result<()> {
    if !release.require_guard {
        return Ok(());
    }
    let loaded = config::load(&repo.root);
    let unreadable;
    let policy = match &loaded {
        Ok(policy) => Ok(policy),
        Err(error) => {
            unreadable = error.to_string();
            Err(unreadable.as_str())
        }
    };
    match crate::guard::problem(&repo.root, policy) {
        Some(problem) => Err(refused(format!("protect check failed: {problem}"))),
        None => Ok(()),
    }
}

/// Python's `subprocess.list2cmdline`: arguments joined as the Windows C runtime
/// splits them, which is how the reference shows a command in a message.
pub fn list2cmdline(arguments: &[String]) -> String {
    let mut line = String::new();
    for argument in arguments {
        if !line.is_empty() {
            line.push(' ');
        }
        let quoted = argument.is_empty() || argument.contains([' ', '\t']);
        if quoted {
            line.push('"');
        }
        let mut backslashes = 0;
        for character in argument.chars() {
            match character {
                '\\' => backslashes += 1,
                '"' => {
                    line.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                    line.push('"');
                    backslashes = 0;
                }
                _ => {
                    line.extend(std::iter::repeat_n('\\', backslashes));
                    backslashes = 0;
                    line.push(character);
                }
            }
        }
        line.extend(std::iter::repeat_n('\\', backslashes));
        if quoted {
            line.extend(std::iter::repeat_n('\\', backslashes));
            line.push('"');
        }
    }
    line
}

/// How many lines of a failed command's output a refusal quotes, and how wide.
const FAILURE_LINES: usize = 10;
const LINE_WIDTH: usize = 200;
const COMMAND_WIDTH: usize = 300;

/// Words a failing command commonly prints, whatever the language.
static MARKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(?:FAIL|FAILED|FAILURE|ERROR|FATAL|Traceback|panic|Exception)\b|\b\w*Error\b|\berror:|\bfailed\b|\bfailures?\b",
    )
    .expect("the failure marker")
});
/// A line that begins with one of these names the failed test or step itself.
static NAMED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\W*(?:FAIL|FAILED|ERROR)\b").expect("the named failure"));
/// A summary that reports nothing wrong is not a failure.
static NOTHING_WRONG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b0 (?:failed|failures?|errors?)\b").expect("the empty summary"));
static ANSI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]").expect("the escape sequence"));

/// The lines of a failed command's output most likely to say what failed: lines that
/// begin with FAIL, FAILED or ERROR first, then other matching lines, in the output's
/// own order; without a match, its last lines, since a failing tool usually reports
/// last.
pub fn failure_lines(output: &str) -> Vec<String> {
    let lines: Vec<String> = pystr::splitlines(output)
        .into_iter()
        .filter(|line| !pystr::strip(line).is_empty())
        .map(|line| {
            let plain = ANSI.replace_all(line, "");
            pystr::rstrip(&plain).chars().take(LINE_WIDTH).collect()
        })
        .collect();
    let matching: Vec<usize> = (0..lines.len())
        .filter(|&index| MARKER.is_match(&lines[index]) && !NOTHING_WRONG.is_match(&lines[index]))
        .collect();
    if matching.is_empty() {
        return lines[lines.len().saturating_sub(FAILURE_LINES)..].to_vec();
    }
    let named: Vec<usize> = matching
        .iter()
        .copied()
        .filter(|&index| NAMED.is_match(&lines[index]))
        .take(FAILURE_LINES)
        .collect();
    let others: Vec<usize> = matching
        .iter()
        .copied()
        .filter(|index| !named.contains(index))
        .take(FAILURE_LINES - named.len())
        .collect();
    let mut chosen: Vec<usize> = named.into_iter().chain(others).collect();
    chosen.sort_unstable();
    chosen
        .into_iter()
        .map(|index| lines[index].clone())
        .collect()
}

/// The interpreter `{python}` names: the first `python3`, then `python`, on `PATH`;
/// on Windows `python`, where `python3` is usually only the store's installer stub.
pub fn python_on_path() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["python.exe"]
    } else {
        &["python3", "python"]
    };
    let path = std::env::var_os("PATH")?;
    names.iter().find_map(|name| {
        std::env::split_paths(&path)
            .map(|directory| directory.join(name))
            .find(|candidate| candidate.is_file())
    })
}

/// Why a release command cannot name the interpreter `{python}` stands for.
fn no_python() -> Error {
    refused(
        "a release command uses {python}, and no Python interpreter is on PATH (python3 or \
         python); install one or name the interpreter in relkit.toml",
    )
}

/// One project command with its placeholders filled: `{python}` from `python`, asked
/// only when the command names it, and the others from `values`.
pub fn fill_command(
    command: &[String],
    values: &[(&str, String)],
    python: &mut dyn FnMut() -> Option<PathBuf>,
) -> Result<(Vec<String>, Option<PathBuf>)> {
    let mut used = None;
    let mut missing = false;
    let mut filled = Vec::new();
    for argument in command {
        filled.push(fill_fields(
            argument,
            |name| {
                if name == "python" {
                    if used.is_none() {
                        used = python();
                    }
                    missing |= used.is_none();
                    return Some(
                        used.as_ref()
                            .map(|path| path.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                    );
                }
                values
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| value.clone())
            },
            "unknown release command placeholder; escape literal braces as {{ }}",
        )?);
    }
    if missing {
        return Err(no_python());
    }
    Ok((filled, used))
}

/// Refuse settings whose commands name `{python}` when no interpreter is on `PATH`,
/// before anything is recorded.
pub fn require_python(release: &Release) -> Result<()> {
    let mut found = None;
    let mut lookup = || {
        if found.is_none() {
            found = Some(python_on_path());
        }
        found.clone().flatten()
    };
    let values =
        ["source", "assets", "temp", "version", "tag", "commit"].map(|name| (name, String::new()));
    for command in release
        .checks
        .iter()
        .chain(&release.build)
        .chain(&release.smoke)
    {
        fill_command(command, &values, &mut lookup)
            .map(drop)
            .or_else(|error| {
                if error == no_python() {
                    Err(error)
                } else {
                    Ok(())
                }
            })?;
    }
    Ok(())
}

/// The environment of every child a release runs, and a project command's temporary
/// directory when it has one.
fn child_environment(command: &mut Command, temporary: Option<&Path>) {
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GH_HOST", "github.com")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1");
    if let Some(temporary) = temporary {
        for key in [
            "TMP",
            "TEMP",
            "TMPDIR",
            "XDG_CACHE_HOME",
            "XDG_STATE_HOME",
            "XDG_DATA_HOME",
        ] {
            command.env(key, temporary);
        }
        command.env("PYTHONDONTWRITEBYTECODE", "1");
    }
}

/// How a child ended, with its output.
struct Ended {
    code: i64,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Run `command` to its end within `timeout`, its output recorded in the log of the
/// moment under the program's name and never its arguments, which may carry a secret.
fn run_child(runner: &Runner, command: Command, program: &str, timeout: Duration) -> Result<Ended> {
    let finished = match process::run(command, Options::capture(timeout, runner.repo.cancel)) {
        Ok(finished) => finished,
        Err(RunError::TimedOut) => {
            return Err(Error::Pending(format!(
                "{program} timed out after {}s; if it changed remote state, reconcile with \
                 `relkit release resume VERSION --publish`",
                timeout.as_secs()
            )));
        }
        Err(RunError::Spawn(error) | RunError::Io(error)) => {
            return Err(refused(format!("cannot execute {program}: {error}")));
        }
        Err(RunError::Interrupted) => return Err(Error::interrupted()),
        Err(RunError::CleanupUnconfirmed(message)) => {
            return Err(Error::CleanupUnconfirmed(message));
        }
    };
    let code = finished.returncode();
    let mut record = format!("\n[{program} exit={code}]\n").into_bytes();
    record.extend_from_slice(&finished.stdout);
    record.extend_from_slice(&finished.stderr);
    runner.append(&record);
    Ok(Ended {
        code,
        stdout: finished.stdout,
        stderr: finished.stderr,
    })
}

/// Where a phase of project commands runs and what its placeholders name.
pub struct Phase<'p> {
    pub commands: &'p [Vec<String>],
    /// The working directory and `{source}`.
    pub source: &'p Path,
    pub assets: &'p Path,
    /// `{temp}`, and the commands' temporary directory.
    pub temporary: &'p Path,
    /// The stage the release logs record the phase as.
    pub stage: &'p str,
}

/// Run each project command of `phase` in turn for the release `plan`; the first that
/// fails ends the phase with what it printed.
pub fn commands(runner: &Runner, plan: &Value, phase: &Phase) -> Result<()> {
    let text = |key: &str| plan[key].as_str().unwrap_or_default().to_owned();
    let path = |path: &Path| path.to_string_lossy().into_owned();
    let values = [
        ("source", path(phase.source)),
        ("assets", path(phase.assets)),
        ("temp", path(phase.temporary)),
        ("version", text("version")),
        ("tag", text("tag")),
        ("commit", text("sha")),
    ];
    let timeout = Duration::from_secs(plan["settings"]["command_timeout"].as_u64().unwrap_or(600));
    let total = phase.commands.len();
    let mut python = None;
    let mut lookup = || {
        if python.is_none() {
            python = Some(python_on_path());
        }
        python.clone().flatten()
    };
    runner.stage(phase.stage, || {
        for (index, configured) in phase.commands.iter().enumerate() {
            let label = format!("project command {}/{total}", index + 1);
            runner.say(&format!("relkit release: {label}"));
            let (argv, interpreter) = fill_command(configured, &values, &mut lookup)?;
            let mut command = Command::new(&argv[0]);
            command.args(&argv[1..]).current_dir(phase.source);
            child_environment(&mut command, Some(phase.temporary));
            let ended = run_child(runner, command, &argv[0], timeout)?;
            if ended.code != 0 {
                return Err(refused(project_failure(
                    &label,
                    configured,
                    &ended,
                    interpreter.as_deref(),
                    runner.log().as_deref(),
                )));
            }
        }
        Ok(())
    })
}

/// A failed project command, named as configured, with the lines of its output most
/// likely to say what failed, the interpreter `{python}` named, and the log.
fn project_failure(
    label: &str,
    configured: &[String],
    ended: &Ended,
    python: Option<&Path>,
    log: Option<&Path>,
) -> String {
    let mut shown = list2cmdline(configured);
    if shown.chars().count() > COMMAND_WIDTH {
        shown = shown.chars().take(COMMAND_WIDTH - 3).collect::<String>() + "...";
    }
    let output = format!(
        "{}\n{}",
        String::from_utf8_lossy(&ended.stderr),
        String::from_utf8_lossy(&ended.stdout)
    );
    let mut message = format!("{label} `{shown}` exited {}", ended.code);
    let lines = failure_lines(&output);
    if !lines.is_empty() {
        message.push_str(":\n");
        message.push_str(
            &lines
                .iter()
                .map(|line| format!("  {line}"))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    if let Some(python) = python {
        message.push_str(&format!("\n{{python}} was {}", python.display()));
    }
    if let Some(log) = log {
        message.push_str(&format!("\nfull output: {}", log.display()));
    }
    message
}

/// How long an audit may take; its engines bound their own steps.
const AUDIT_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);

/// The publication audit of the worktree, or of the history, as a child `relkit audit`
/// with the release's owner policy: its output goes to the log, its verdict is its
/// envelope's, and a refusal names its first findings.
pub fn audit(runner: &Runner, release: &Release, history: bool, no_download: bool) -> Result<()> {
    let program = std::env::current_exe().map_err(|error| {
        refused(format!(
            "cannot locate this relkit to run its audit: {error}"
        ))
    })?;
    let mut command = Command::new(&program);
    command
        .arg("audit")
        .arg("--root")
        .arg(&runner.repo.root)
        .arg("--json");
    if history {
        command.arg("--history");
    }
    if release.owner_audit {
        command.arg("--owner");
    }
    if no_download {
        command.arg("--no-download");
    }
    child_environment(&mut command, None);
    let ended = run_child(runner, command, "relkit audit", AUDIT_TIMEOUT)?;
    let scope = if history { "history" } else { "worktree" };
    let log = runner
        .log()
        .map(|log| log.display().to_string())
        .unwrap_or_default();
    let envelope: Option<Value> = serde_json::from_slice(&ended.stdout).ok();
    let listed = |key: &str| -> Vec<Value> {
        envelope
            .as_ref()
            .and_then(|envelope| envelope.get(key))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let errors = listed("errors");
    let message = |item: &Value| item["message"].as_str().unwrap_or_default().to_owned();
    if let Some(unconfirmed) = errors
        .iter()
        .find(|error| error["code"] == "engine_cleanup_unconfirmed")
    {
        return Err(Error::CleanupUnconfirmed(message(unconfirmed)));
    }
    if ended.code != 0 {
        let found: Vec<String> = errors
            .iter()
            .take(5)
            .map(|error| {
                pystr::splitlines(&message(error))
                    .first()
                    .copied()
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect();
        let mut text = format!("{scope} publication audit failed (exit {})", ended.code);
        for line in &found {
            text.push_str(&format!("\n  {line}"));
        }
        if errors.len() > found.len() {
            text.push_str(&format!("\n  ... and {} more", errors.len() - found.len()));
        }
        text.push_str(&format!("\nfull output: {log}"));
        return Err(refused(text));
    }
    if envelope.is_none() {
        return Err(refused(format!(
            "{scope} publication audit wrote no result; full output: {log}"
        )));
    }
    for warning in listed("warnings") {
        if warning["code"] == "already_published" {
            runner.say(&format!(
                "relkit release: {}; listed in {log}",
                message(&warning)
            ));
        }
    }
    Ok(())
}

/// The gate before a tag: a clean checkout at the planned commit and the guard, the
/// project's checks, then the worktree and history audits, the checkout checked again
/// after each. `stage` records each stage's start and end; no reuse of an earlier
/// success, since dependencies, tools and hooks may have changed even if HEAD did not.
pub fn local_checks(
    runner: &Runner,
    plan: &Value,
    workspace: &Path,
    no_download: bool,
    stage: &mut dyn FnMut(&str, &str) -> Result<()>,
) -> Result<()> {
    let settings = saved::from_plan(&plan["settings"])?;
    let release = &settings.release;
    let sha = plan["sha"].as_str();
    let repo = runner.repo;
    clean(repo, sha)?;
    require_guard(repo, release)?;
    runner.say("relkit release: local checks");
    stage("local-checks", "running")?;
    commands(
        runner,
        plan,
        &Phase {
            commands: &release.checks,
            source: &repo.root,
            assets: &workspace.join("assets"),
            temporary: &workspace.join("project-temp"),
            stage: "local-checks",
        },
    )?;
    clean(repo, sha)?;
    require_guard(repo, release)?;
    stage("local-checks", "passed")?;
    for (name, history) in [("worktree-audit", false), ("history-audit", true)] {
        stage(name, "running")?;
        runner.stage(name, || audit(runner, release, history, no_download))?;
        clean(repo, sha)?;
        stage(name, "passed")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn a_command_is_shown_as_the_windows_runtime_splits_it() {
        assert_eq!(
            list2cmdline(&words(&["tool", "fail", "1", "FAIL: a b", "say \"x\"", ""])),
            r#"tool fail 1 "FAIL: a b" "say \"x\"" """#
        );
        assert_eq!(
            list2cmdline(&words(&[r"a\b", r"c d\", r#"e\"f"#])),
            r#"a\b "c d\\" e\\\"f"#
        );
    }

    #[test]
    fn a_failure_is_named_by_the_lines_that_say_what_failed() {
        let output = "collecting\nFAIL: test_total (suite.Tests)\nAssertionError: 3 != 4\nran 2 tests, 0 failed\n";
        assert_eq!(
            failure_lines(output),
            ["FAIL: test_total (suite.Tests)", "AssertionError: 3 != 4"]
        );
        let quiet: String = (1..=12).map(|index| format!("line {index}\n")).collect();
        let last = failure_lines(&quiet);
        assert_eq!(last.len(), FAILURE_LINES);
        assert_eq!(last[0], "line 3");
        assert_eq!(
            failure_lines("\u{1b}[31merror: red\u{1b}[0m   \n"),
            ["error: red"]
        );
    }

    #[test]
    fn python_names_the_interpreter_found_and_only_when_a_command_uses_it() {
        let values = [("version", "1.0.0".to_owned())];
        let mut asked = 0;
        let mut found = || {
            asked += 1;
            Some(PathBuf::from("/usr/bin/python3"))
        };
        let (argv, used) = fill_command(
            &words(&["make", "{version}", "{{python}}"]),
            &values,
            &mut found,
        )
        .expect("filled");
        assert_eq!(argv, ["make", "1.0.0", "{python}"]);
        assert_eq!(used, None);
        let (argv, used) = fill_command(
            &words(&["{python}", "-m", "x{python}"]),
            &values,
            &mut found,
        )
        .expect("filled");
        assert_eq!(argv, ["/usr/bin/python3", "-m", "x/usr/bin/python3"]);
        assert_eq!(used, Some(PathBuf::from("/usr/bin/python3")));
        assert_eq!(asked, 1, "the interpreter is looked up once per command");
        let refusal = fill_command(&words(&["{python}", "-V"]), &values, &mut || None)
            .expect_err("no interpreter");
        assert!(
            refusal
                .to_string()
                .contains("uses {python}, and no Python interpreter is on PATH")
        );
    }

    #[test]
    fn a_failed_command_names_the_interpreter_python_stood_for() {
        let ended = Ended {
            code: 1,
            stdout: b"Traceback: boom\n".to_vec(),
            stderr: Vec::new(),
        };
        let message = project_failure(
            "project command 1/1",
            &words(&["{python}", "-m", "check"]),
            &ended,
            Some(Path::new("/opt/python3")),
            Some(Path::new("/r/run.log")),
        );
        assert_eq!(
            message,
            "project command 1/1 `{python} -m check` exited 1:\n  Traceback: boom\n{python} was \
             /opt/python3\nfull output: /r/run.log"
        );
    }
}
