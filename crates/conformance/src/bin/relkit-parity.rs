//! Run two relkit executables on real Git repositories in the same audit modes and
//! compare their normalised results.
//!
//! Each repository is audited the ways adopters call relkit: the tree with the owner
//! policy, the history as hosted CI does, the last commits as a commit-msg hook judges
//! them and first-parent ranges of the remote's default branch as a pre-push hook gets
//! them. A run whose owner audit fails is repeated without `--owner`. The two sides of
//! one run go back to back; a run is repeated when the repository's `HEAD`, refs or
//! status moved during it. What is compared is in `conformance::parity`.
//!
//! Repositories are only read. Commits are judged in a scratch clone below `--out`
//! that shares the repository's objects; its index holds the commit's tree on top of
//! the parent. Every Git command of this tool runs with `--no-optional-locks`. The
//! executables run with this process's environment, so `RELKIT_CACHE_DIR` and a shim's
//! `RELKIT_UNDER_TEST_*` variables reach them.
//!
//! Exit 0 when every run agrees, 1 when a run differs, 2 when a run could not be
//! compared (it did not finish, or the repository kept moving) or the usage is wrong.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant, UNIX_EPOCH};

use conformance::matching::Normaliser;
use conformance::parity::{self, Outcome};
use conformance::process;
use serde_json::json;

const USAGE: &str = "\
usage: relkit-parity --left EXE --right EXE --out DIR [options] REPOSITORY...

  --left EXE, --right EXE  the two relkit executables to compare (absolute paths)
  --out DIR                where run records, raw output and scratch clones go
  --modes LIST             comma-separated: tree,history,commit,push (default: all)
  --commits N              recent commits judged as a commit hook would (default 10)
  --pushes N               first-parent ranges pushed (default 3)
  --push-span N            first-parent commits in one range (default 3)
  --no-download            pass --no-download to the modes that run engines
  --deadline SECONDS       stop one run after this long (default 1800)
  --attempts N             tries for a run while the repository moves (default 3)";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Tree,
    History,
    Commit,
    Push,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Tree => "tree",
            Mode::History => "history",
            Mode::Commit => "commit",
            Mode::Push => "push",
        }
    }
}

struct Options {
    left: PathBuf,
    right: PathBuf,
    out: PathBuf,
    modes: Vec<Mode>,
    commits: usize,
    pushes: usize,
    push_span: usize,
    no_download: bool,
    deadline: Duration,
    attempts: usize,
    repositories: Vec<PathBuf>,
}

type Environment = Vec<(OsString, OsString)>;

fn main() -> ExitCode {
    let options = match parse(std::env::args().skip(1).collect()) {
        Ok(options) => options,
        Err(problem) => {
            eprintln!("relkit-parity: {problem}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&options) {
        Ok(code) => ExitCode::from(code),
        Err(problem) => {
            eprintln!("relkit-parity: {problem}");
            ExitCode::from(2)
        }
    }
}

fn parse(arguments: Vec<String>) -> Result<Options, String> {
    let mut options = Options {
        left: PathBuf::new(),
        right: PathBuf::new(),
        out: PathBuf::new(),
        modes: vec![Mode::Tree, Mode::History, Mode::Commit, Mode::Push],
        commits: 10,
        pushes: 3,
        push_span: 3,
        no_download: false,
        deadline: Duration::from_secs(1800),
        attempts: 3,
        repositories: Vec::new(),
    };
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        let mut value = || {
            arguments
                .next()
                .ok_or_else(|| format!("{argument} needs a value"))
        };
        let number = |text: String| {
            text.parse::<usize>()
                .map_err(|_| format!("not a number: {text}"))
        };
        match argument.as_str() {
            "--left" => options.left = executable(value()?)?,
            "--right" => options.right = executable(value()?)?,
            "--out" => options.out = PathBuf::from(value()?),
            "--modes" => {
                options.modes = value()?
                    .split(',')
                    .map(|name| match name {
                        "tree" => Ok(Mode::Tree),
                        "history" => Ok(Mode::History),
                        "commit" => Ok(Mode::Commit),
                        "push" => Ok(Mode::Push),
                        other => Err(format!("unknown mode {other}")),
                    })
                    .collect::<Result<_, _>>()?
            }
            "--commits" => options.commits = number(value()?)?,
            "--pushes" => options.pushes = number(value()?)?,
            "--push-span" => options.push_span = number(value()?)?.max(1),
            "--no-download" => options.no_download = true,
            "--deadline" => options.deadline = Duration::from_secs(number(value()?)? as u64),
            "--attempts" => options.attempts = number(value()?)?.max(1),
            "--help" | "-h" => return Err("help".to_owned()),
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            _ => options.repositories.push(PathBuf::from(argument)),
        }
    }
    if options.left.as_os_str().is_empty() || options.right.as_os_str().is_empty() {
        return Err("--left and --right are required".to_owned());
    }
    if options.out.as_os_str().is_empty() {
        return Err("--out is required".to_owned());
    }
    if options.repositories.is_empty() {
        return Err("name at least one repository".to_owned());
    }
    Ok(options)
}

fn executable(value: String) -> Result<PathBuf, String> {
    let path = PathBuf::from(value);
    if !path.is_absolute() || !path.is_file() {
        return Err(format!(
            "not an absolute path to a file: {}",
            path.display()
        ));
    }
    Ok(path)
}

/// One compared run: the same command for both sides.
struct Pair {
    mode: String,
    subject: String,
    arguments: Vec<String>,
    directory: PathBuf,
    stdin: Option<String>,
    /// The repository whose state must not move while the pair runs.
    watched: Option<PathBuf>,
}

struct Side {
    outcome: Option<Outcome>,
    problem: Option<String>,
    seconds: f64,
}

struct Record {
    mode: String,
    left: Side,
    right: Side,
    differences: Vec<String>,
    problems: Vec<String>,
}

struct Repository<'a> {
    options: &'a Options,
    environment: &'a Environment,
    root: PathBuf,
    label: String,
    directory: PathBuf,
    records: Vec<Record>,
    log: Vec<serde_json::Value>,
    notes: Vec<String>,
    sequence: usize,
}

fn run(options: &Options) -> Result<u8, String> {
    std::fs::create_dir_all(&options.out)
        .map_err(|error| format!("cannot create {}: {error}", options.out.display()))?;
    let out = dunce::canonicalize(&options.out).map_err(|error| error.to_string())?;
    let environment: Environment = std::env::vars_os().collect();
    let mut summary = Vec::new();
    let mut rows = Vec::new();
    let (mut differing, mut problems) = (0, 0);
    for (index, path) in options.repositories.iter().enumerate() {
        let root = dunce::canonicalize(path)
            .map_err(|error| format!("cannot resolve {}: {error}", path.display()))?;
        let name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let label = format!("{}-{}", index + 1, sanitise(&name));
        let directory = out.join(&label);
        std::fs::create_dir_all(directory.join("raw")).map_err(|error| error.to_string())?;
        let mut repository = Repository {
            options,
            environment: &environment,
            root,
            label,
            directory,
            records: Vec::new(),
            log: Vec::new(),
            notes: Vec::new(),
            sequence: 0,
        };
        let changes = repository.audit()?;
        for record in &repository.records {
            differing += usize::from(!record.differences.is_empty());
            problems += usize::from(!record.problems.is_empty());
        }
        rows.extend(repository.rows());
        summary.push(json!({
            "repository": repository.label,
            "state_changes": changes,
            "notes": repository.notes,
        }));
    }
    let table = render(&rows);
    println!("{table}");
    for entry in &summary {
        let changes = entry["state_changes"].as_array().map_or(0, Vec::len);
        println!(
            "{}: repository state {}",
            entry["repository"].as_str().unwrap_or(""),
            if changes == 0 {
                "unchanged (HEAD, status, .git/relkit listing)".to_owned()
            } else {
                format!("changed in {changes} line(s); see state-before.txt and state-after.txt")
            }
        );
    }
    let verdict = if problems > 0 {
        2
    } else {
        u8::from(differing > 0)
    };
    println!("pairs that differ: {differing}; pairs not compared: {problems}; exit {verdict}");
    let document = json!({"rows": rows, "repositories": summary, "exit": verdict});
    std::fs::write(
        out.join("summary.json"),
        serde_json::to_string_pretty(&document).map_err(|error| error.to_string())? + "\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(out.join("summary.md"), table + "\n").map_err(|error| error.to_string())?;
    Ok(verdict)
}

impl Repository<'_> {
    fn audit(&mut self) -> Result<Vec<String>, String> {
        let before = self.state_report()?;
        std::fs::write(self.directory.join("state-before.txt"), before.join("\n"))
            .map_err(|error| error.to_string())?;
        for mode in self.options.modes.clone() {
            match mode {
                Mode::Tree | Mode::History => self.audit_tree(mode),
                Mode::Commit => self.audit_commits()?,
                Mode::Push => self.audit_pushes()?,
            }
        }
        let after = self.state_report()?;
        std::fs::write(self.directory.join("state-after.txt"), after.join("\n"))
            .map_err(|error| error.to_string())?;
        let mut log = String::new();
        for entry in &self.log {
            log.push_str(&entry.to_string());
            log.push('\n');
        }
        std::fs::write(self.directory.join("runs.jsonl"), log)
            .map_err(|error| error.to_string())?;
        let mut changes: Vec<String> = before
            .iter()
            .filter(|line| !after.contains(line))
            .map(|line| format!("before: {line}"))
            .collect();
        changes.extend(
            after
                .iter()
                .filter(|line| !before.contains(line))
                .map(|line| format!("after: {line}")),
        );
        Ok(changes)
    }

    fn engine_arguments(&self, scope: &[&str]) -> Vec<String> {
        let mut arguments: Vec<String> = ["audit"]
            .iter()
            .chain(scope)
            .map(|a| a.to_string())
            .collect();
        arguments.push("--json".to_owned());
        if self.options.no_download {
            arguments.push("--no-download".to_owned());
        }
        arguments
    }

    fn audit_tree(&mut self, mode: Mode) {
        let scope: &[&str] = if mode == Mode::Tree {
            &["--owner"]
        } else {
            &["--history"]
        };
        let pair = Pair {
            mode: mode.name().to_owned(),
            subject: "HEAD".to_owned(),
            arguments: self.engine_arguments(scope),
            directory: self.root.clone(),
            stdin: None,
            watched: Some(self.root.clone()),
        };
        self.compare_with_fallback(pair);
    }

    /// Compare a pair; when it audits as the owner and the left side fails, compare
    /// the same command without `--owner` too.
    fn compare_with_fallback(&mut self, pair: Pair) {
        let owner = pair.arguments.iter().any(|argument| argument == "--owner");
        let failed = self.compare(&pair).is_some_and(|exit| exit != 0);
        if owner && failed {
            let fallback = Pair {
                mode: format!("{}-no-owner", pair.mode),
                arguments: pair
                    .arguments
                    .iter()
                    .filter(|argument| *argument != "--owner")
                    .cloned()
                    .collect(),
                ..pair
            };
            self.compare(&fallback);
        }
    }

    fn audit_commits(&mut self) -> Result<(), String> {
        let count = self.options.commits.to_string();
        let listed = self.git(&self.root, &["rev-list", "-n", &count, "HEAD"])?;
        let commits: Vec<String> = listed.lines().map(str::to_owned).collect();
        if commits.is_empty() {
            self.notes
                .push("commit: the branch has no commits".to_owned());
            return Ok(());
        }
        let scratch = tempfile::Builder::new()
            .prefix("clone-")
            .tempdir_in(&self.directory)
            .map_err(|error| format!("cannot create a scratch clone directory: {error}"))?;
        let clone = dunce::canonicalize(scratch.path()).map_err(|error| error.to_string())?;
        let source = self.root.to_string_lossy().into_owned();
        let target = clone.to_string_lossy().into_owned();
        self.git(
            &self.directory,
            &["clone", "-q", "--shared", "--no-checkout", &source, &target],
        )?;
        // The clone judges with the policy the repository names; a relative setting is
        // relative to the repository it is set in.
        if let Ok(configured) = self.git(
            &self.root,
            &["config", "--local", "--get", "releasekit.privateRoot"],
        ) {
            let configured = PathBuf::from(configured);
            let absolute = if configured.is_absolute() {
                configured
            } else {
                self.root.join(configured)
            };
            let absolute = absolute.to_string_lossy().into_owned();
            self.git(&clone, &["config", "releasekit.privateRoot", &absolute])?;
        } else {
            self.notes
                .push("commit: the repository configures no releasekit.privateRoot".to_owned());
        }
        let messages = self.directory.join("messages");
        std::fs::create_dir_all(&messages).map_err(|error| error.to_string())?;
        for commit in commits {
            let parents = self.git(&clone, &["rev-list", "--parents", "-n", "1", &commit])?;
            let Some(parent) = parents.split_whitespace().nth(1).map(str::to_owned) else {
                self.notes.push(format!(
                    "commit: {} is a root commit, skipped",
                    &commit[..12]
                ));
                continue;
            };
            self.git(&clone, &["update-ref", "--no-deref", "HEAD", &parent])?;
            self.git(&clone, &["read-tree", &commit])?;
            let message = self.git_raw(&clone, &["log", "-1", "--format=%B", &commit])?;
            let file = messages.join(format!("{}.txt", &commit[..12]));
            std::fs::write(&file, message).map_err(|error| error.to_string())?;
            let pair = Pair {
                mode: "commit".to_owned(),
                subject: commit[..12].to_owned(),
                arguments: vec![
                    "audit".to_owned(),
                    "--commit".to_owned(),
                    "--owner".to_owned(),
                    "--message".to_owned(),
                    file.to_string_lossy().into_owned(),
                    "--json".to_owned(),
                ],
                directory: clone.clone(),
                stdin: None,
                watched: None,
            };
            self.compare_with_fallback(pair);
        }
        drop(scratch);
        Ok(())
    }

    fn audit_pushes(&mut self) -> Result<(), String> {
        let branch = match self.git(
            &self.root,
            &["symbolic-ref", "-q", "refs/remotes/origin/HEAD"],
        ) {
            Ok(reference) => reference
                .strip_prefix("refs/remotes/origin/")
                .unwrap_or(&reference)
                .to_owned(),
            Err(_) => "main".to_owned(),
        };
        let base = format!("refs/remotes/origin/{branch}");
        let Ok(tip) = self.git(&self.root, &["rev-parse", "--verify", "-q", &base]) else {
            self.notes
                .push("push: no remote-tracking default branch of origin; skipped".to_owned());
            return Ok(());
        };
        let mut ranges = Vec::new();
        let head = self.git(&self.root, &["rev-parse", "HEAD"])?;
        let ahead = head != tip
            && self
                .git(&self.root, &["merge-base", "--is-ancestor", &tip, "HEAD"])
                .is_ok();
        if ahead {
            let local = self
                .git(&self.root, &["symbolic-ref", "-q", "--short", "HEAD"])
                .unwrap_or_else(|_| branch.clone());
            ranges.push(("ahead".to_owned(), local, head, tip.clone()));
        }
        let span = self.options.push_span;
        for index in 0..self.options.pushes {
            let newer = format!("{base}~{}", index * span);
            let older = format!("{base}~{}", (index + 1) * span);
            let (Ok(local), Ok(remote)) = (
                self.git(&self.root, &["rev-parse", "--verify", "-q", &newer]),
                self.git(&self.root, &["rev-parse", "--verify", "-q", &older]),
            ) else {
                self.notes.push(format!(
                    "push: the default branch has fewer than {} first-parent commits; {index} range(s)",
                    (index + 1) * span
                ));
                break;
            };
            ranges.push((
                format!("~{}..~{}", (index + 1) * span, index * span),
                branch.clone(),
                local,
                remote,
            ));
        }
        for (subject, local_branch, local, remote) in ranges {
            let stdin = format!("refs/heads/{local_branch} {local} refs/heads/{branch} {remote}\n");
            let pair = Pair {
                mode: "push".to_owned(),
                subject: format!("{subject} {}..{}", &remote[..12], &local[..12]),
                arguments: self.engine_arguments(&["--push", "--owner", "--remote", "origin"]),
                directory: self.root.clone(),
                stdin: Some(stdin),
                watched: Some(self.root.clone()),
            };
            self.compare_with_fallback(pair);
        }
        Ok(())
    }

    /// Run both sides of a pair, again while the watched repository moves under it.
    /// Returns the left side's exit code when it finished.
    fn compare(&mut self, pair: &Pair) -> Option<i32> {
        let options = self.options;
        let normaliser = Normaliser::new(&[("root", &pair.directory)]);
        let mut attempt = 0;
        let (left, right, moved) = loop {
            attempt += 1;
            let before = pair.watched.as_deref().map(|root| self.state_token(root));
            let left = self.side(pair, &options.left, "left", &normaliser);
            let right = self.side(pair, &options.right, "right", &normaliser);
            let after = pair.watched.as_deref().map(|root| self.state_token(root));
            let moved = before != after;
            if !moved || attempt >= options.attempts {
                break (left, right, moved);
            }
            eprintln!(
                "[{}] {} {}: the repository moved during the run; again",
                self.label, pair.mode, pair.subject
            );
        };
        let mut problems: Vec<String> = [&left, &right]
            .iter()
            .filter_map(|side| side.problem.clone())
            .collect();
        if moved {
            problems.push(format!(
                "the repository moved during each of {attempt} attempt(s)"
            ));
        }
        let differences = match (&left.outcome, &right.outcome) {
            (Some(left), Some(right)) => parity::differences(left, right),
            _ => Vec::new(),
        };
        for outcome in [&left.outcome, &right.outcome].into_iter().flatten() {
            if !outcome.envelope {
                problems.push(format!("exit {} without a JSON envelope", outcome.exit));
            }
        }
        let exit = left.outcome.as_ref().map(|outcome| outcome.exit);
        eprintln!(
            "[{}] {} {}: left {} ({:.1}s), right {} ({:.1}s), {} difference(s){}",
            self.label,
            pair.mode,
            pair.subject,
            describe(&left),
            left.seconds,
            describe(&right),
            right.seconds,
            differences.len(),
            if problems.is_empty() {
                String::new()
            } else {
                format!("; not compared: {}", problems.join("; "))
            }
        );
        let side = |side: &Side| json!({"seconds": side.seconds, "outcome": side.outcome, "problem": side.problem});
        self.log.push(json!({
            "mode": pair.mode,
            "subject": pair.subject,
            "arguments": pair.arguments,
            "attempts": attempt,
            "left": side(&left),
            "right": side(&right),
            "differences": differences,
            "problems": problems,
        }));
        self.records.push(Record {
            mode: pair.mode.clone(),
            left,
            right,
            differences,
            problems,
        });
        exit
    }

    fn side(&mut self, pair: &Pair, relkit: &Path, name: &str, normaliser: &Normaliser) -> Side {
        self.sequence += 1;
        let started = Instant::now();
        let output = process::run_until(
            relkit,
            &pair.arguments,
            &pair.directory,
            self.environment,
            pair.stdin.as_deref(),
            self.options.deadline,
        );
        let seconds = started.elapsed().as_secs_f64();
        match output {
            Ok(output) => {
                let stem = self
                    .directory
                    .join("raw")
                    .join(format!("{:03}-{}-{name}", self.sequence, pair.mode));
                let _ = std::fs::write(stem.with_extension("stdout.json"), &output.stdout);
                let _ = std::fs::write(stem.with_extension("stderr.txt"), &output.stderr);
                Side {
                    outcome: Some(parity::normalise(output.code, &output.stdout, normaliser)),
                    problem: None,
                    seconds,
                }
            }
            Err(problem) => Side {
                outcome: None,
                problem: Some(format!("{name}: {problem}")),
                seconds,
            },
        }
    }

    /// What a concurrent writer would change: `HEAD`, every ref and the status.
    fn state_token(&self, root: &Path) -> String {
        [
            vec!["rev-parse", "HEAD"],
            vec!["for-each-ref", "--format=%(objectname) %(refname)"],
            vec!["status", "--porcelain=v1"],
        ]
        .iter()
        .map(|arguments| {
            self.git(root, arguments)
                .unwrap_or_else(|problem| format!("unreadable: {problem}"))
        })
        .collect::<Vec<_>>()
        .join("\n")
    }

    /// `HEAD`, the status and relkit's service directory, for the before/after record.
    fn state_report(&self) -> Result<Vec<String>, String> {
        let mut lines = vec![format!(
            "HEAD {}",
            self.git(&self.root, &["rev-parse", "HEAD"])?
        )];
        let status = self.git(&self.root, &["status", "--porcelain=v1"])?;
        lines.extend(status.lines().map(|line| format!("status {line}")));
        let common = self.git(&self.root, &["rev-parse", "--git-common-dir"])?;
        let service = self.root.join(common).join("relkit");
        list(&service, "", 2, &mut lines);
        Ok(lines)
    }

    fn git(&self, directory: &Path, arguments: &[&str]) -> Result<String, String> {
        self.git_raw(directory, arguments)
            .map(|text| text.trim().to_owned())
    }

    fn git_raw(&self, directory: &Path, arguments: &[&str]) -> Result<String, String> {
        let arguments: Vec<&str> = ["--no-optional-locks"]
            .iter()
            .chain(arguments)
            .copied()
            .collect();
        let output = process::run(
            Path::new("git"),
            &arguments,
            directory,
            self.environment,
            None,
        )?;
        if output.code != 0 {
            return Err(format!(
                "git {} failed with exit {}: {}",
                arguments.join(" "),
                output.code,
                output.stderr.trim()
            ));
        }
        Ok(output.stdout)
    }

    fn rows(&self) -> Vec<serde_json::Value> {
        let mut modes: Vec<&str> = Vec::new();
        for record in &self.records {
            if !modes.contains(&record.mode.as_str()) {
                modes.push(&record.mode);
            }
        }
        modes
            .into_iter()
            .map(|mode| {
                let records: Vec<&Record> = self
                    .records
                    .iter()
                    .filter(|record| record.mode == mode)
                    .collect();
                let findings = |sides: Vec<&Side>| -> usize {
                    sides
                        .iter()
                        .filter_map(|side| side.outcome.as_ref())
                        .map(|outcome| outcome.findings.len())
                        .sum()
                };
                json!({
                    "repository": self.label,
                    "mode": mode,
                    "pairs": records.len(),
                    "left_exits": records.iter().map(|record| record.left.outcome.as_ref().map(|outcome| outcome.exit)).collect::<Vec<_>>(),
                    "findings_left": findings(records.iter().map(|record| &record.left).collect()),
                    "findings_right": findings(records.iter().map(|record| &record.right).collect()),
                    "differences": records.iter().map(|record| record.differences.len()).sum::<usize>(),
                    "not_compared": records.iter().filter(|record| !record.problems.is_empty()).count(),
                    "seconds": records.iter().map(|record| record.left.seconds + record.right.seconds).sum::<f64>(),
                })
            })
            .collect()
    }
}

fn describe(side: &Side) -> String {
    match &side.outcome {
        Some(outcome) => format!("exit {}", outcome.exit),
        None => "did not finish".to_owned(),
    }
}

/// Entries below `directory` to `depth` levels, with size and modification time; links
/// are listed, never followed.
fn list(directory: &Path, prefix: &str, depth: usize, lines: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        if prefix.is_empty() {
            lines.push("relkit (absent)".to_owned());
        }
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        let Ok(metadata) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |duration| duration.as_nanos());
        let kind = if metadata.is_symlink() {
            "link"
        } else if metadata.is_dir() {
            "dir"
        } else {
            "file"
        };
        lines.push(format!(
            "relkit/{name} {kind} {} {modified}",
            metadata.len()
        ));
        if metadata.is_dir() && depth > 1 {
            list(&entry.path(), &format!("{name}/"), depth - 1, lines);
        }
    }
}

fn sanitise(name: &str) -> String {
    name.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || "._-".contains(character) {
                character
            } else {
                '-'
            }
        })
        .collect()
}

fn render(rows: &[serde_json::Value]) -> String {
    let mut table = String::from(
        "| Repository | Mode | Pairs | Left exits | Findings (left/right) | Differences | Not compared | Seconds |\n\
         | --- | --- | ---: | --- | ---: | ---: | ---: | ---: |",
    );
    for row in rows {
        let exits: Vec<String> = row["left_exits"]
            .as_array()
            .map(|exits| exits.iter().map(|exit| exit.to_string()).collect())
            .unwrap_or_default();
        let mut exits_counted: Vec<(String, usize)> = Vec::new();
        for exit in exits {
            match exits_counted.iter_mut().find(|(known, _)| *known == exit) {
                Some((_, count)) => *count += 1,
                None => exits_counted.push((exit, 1)),
            }
        }
        let exits = exits_counted
            .iter()
            .map(|(exit, count)| format!("{exit}x{count}"))
            .collect::<Vec<_>>()
            .join(" ");
        table.push_str(&format!(
            "\n| {} | {} | {} | {} | {}/{} | {} | {} | {:.1} |",
            row["repository"].as_str().unwrap_or(""),
            row["mode"].as_str().unwrap_or(""),
            row["pairs"],
            exits,
            row["findings_left"],
            row["findings_right"],
            row["differences"],
            row["not_compared"],
            row["seconds"].as_f64().unwrap_or(0.0),
        ));
    }
    table
}
