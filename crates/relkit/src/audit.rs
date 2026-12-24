//! The publication audit of the worktree or the index, and with `--history` of every
//! publishable commit too: one inventory, the policy scan and the history scan each on
//! its own thread beside the engines, every stage timed, and the verdict as the
//! reference reports it.
//!
//! The engines run on the calling thread, one after the other, over one snapshot, which
//! is removed as soon as they are done. The policy scan is a seam: [`PolicyScan`] is
//! what the exposure scan (`exposure::scan::ExposureScan`) implements, and [`NoRules`]
//! runs nothing.
//!
//! An engine that could not finish leaves the audit without a verdict whatever the
//! history holds, so the history scan is then stopped rather than read to its end.

use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Map, Value, json};

use crate::engines::provision::{self, Provisioning};
use crate::engines::run::{self, BETTERLEAKS_FINDINGS_EXIT, Context, LYCHEE_FINDINGS_EXIT};
use crate::engines::snapshot;
use crate::exposure::history;
use crate::fault::Fault;
use crate::inventory::{Inventory, Scope};
use crate::output::{Report, StageLog, timing_data, timing_line};
use crate::process::{Cancel, Sink};
use crate::storage::{self, Leftovers, Workspace};

/// What the policy scan found, as the audit reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct PolicyOutcome {
    /// `data.exposure`.
    pub exposure: Value,
    /// One line for each problem that fails the audit, in the scan's order.
    pub failures: Vec<String>,
    /// One line for each finding the baseline records.
    pub baselined: Vec<String>,
}

impl PolicyOutcome {
    /// The report of a scan that found nothing.
    pub fn nothing_found() -> PolicyOutcome {
        PolicyOutcome {
            exposure: json!({
                "new": [],
                "baselined": [],
                "stale": [],
                "unreadable": [],
                "excluded": []
            }),
            failures: Vec::new(),
            baselined: Vec::new(),
        }
    }
}

/// The policy's rules over the worktree. It runs on its own thread beside the engines;
/// an error ends the audit before any engine outcome is reported.
pub trait PolicyScan: Sync {
    fn scan(
        &self,
        root: &Path,
        inventory: &Inventory,
        cancel: &Cancel,
    ) -> Result<PolicyOutcome, Fault>;
}

/// What the history scan found: its failures, and what counted as published.
#[derive(Debug)]
pub struct HistoryOutcome<'a> {
    pub failures: Vec<String>,
    pub published: crate::exposure::published::Published<'a>,
}

/// The policy's rules over every publishable commit, beside the worktree's. It runs on
/// its own thread beside the engines; an error ends the audit after the policy scan's.
pub trait HistoryScan: Sync {
    fn scan<'a>(&self, root: &'a Path, cancel: &'a Cancel) -> Result<HistoryOutcome<'a>, Fault>;
}

/// A scan that applies no rule and finds nothing, for an audit of the engines alone.
pub struct NoRules;

impl PolicyScan for NoRules {
    fn scan(&self, _: &Path, _: &Inventory, _: &Cancel) -> Result<PolicyOutcome, Fault> {
        Ok(PolicyOutcome::nothing_found())
    }
}

/// Where the audit's own report lines go: standard output, or standard error when
/// standard output carries the JSON result.
#[derive(Debug, Clone, Copy)]
pub struct Console {
    pub json: bool,
}

impl Console {
    /// A report line.
    pub fn say(&self, line: &str) {
        if self.json {
            eprintln!("{line}");
        } else {
            let mut stdout = std::io::stdout().lock();
            let _ = writeln!(stdout, "{line}").and_then(|()| stdout.flush());
        }
    }

    /// Where an engine's standard output goes.
    pub fn engine_output(&self) -> Sink {
        if self.json {
            Sink::Stderr
        } else {
            Sink::Stdout
        }
    }
}

/// A worktree or index audit to run.
pub struct Worktree<'a> {
    /// The repository, resolved.
    pub root: &'a Path,
    /// What is audited: the worktree, or the index the next commit publishes.
    pub scope: Scope,
    /// The project's Betterleaks policy, relative to the root.
    pub betterleaks_config: &'a str,
    /// Whether an owner policy applies, which the passing line names.
    pub owner_policy: bool,
    /// Whether the findings the baseline accepts fail too (`--strict`).
    pub strict: bool,
    /// What the owner's guard checks found, joined after the scan.
    pub guards: crate::guard::Checked,
    /// The history scan, when `--history` asks for the publishable commits too; the
    /// secret scanner then reads them instead of the snapshot.
    pub history: Option<&'a dyn HistoryScan>,
    /// Where the engines come from.
    pub engines: &'a Provisioning,
    pub console: Console,
    pub cancel: &'a Cancel,
}

/// How an audit ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Exit(u8),
    /// A stop was requested; the caller reports it.
    Interrupted,
}

/// What the audit reports before its policy loads (`publication._run`): its scope,
/// `history` when the history is judged too, and engines that have not run, which a
/// refusal of the policy carries too.
pub fn begin(report: &mut Report, scope: Scope, history: bool) {
    let name = if history { "history" } else { scope.name() };
    report.data.insert("scope".into(), name.into());
    report.data.insert(
        "engines".into(),
        Value::Object(Map::from_iter([
            ("betterleaks".to_owned(), Value::Null),
            ("lychee".to_owned(), Value::Null),
        ])),
    );
}

/// Run the audit, record its outcome in `report` and report its timing.
pub fn run(audit: &Worktree, scan: &dyn PolicyScan, report: &mut Report) -> Verdict {
    let log = StageLog::default();
    let started = Instant::now();
    let verdict = run_logged(audit, scan, report, &log);
    // A hook audits the index on every commit; the audits a person or a release asks for
    // name what earlier runs left.
    if audit.scope == Scope::Worktree
        && let Some(leftovers) = storage::leftovers(audit.root, SystemTime::now())
    {
        report_leftovers(&leftovers, report, audit.console);
    }
    let timings = log.timings();
    if !timings.is_empty() {
        let elapsed = started.elapsed().as_secs_f64();
        report
            .data
            .insert("timing".into(), timing_data(elapsed, &timings));
        audit.console.say(&timing_line(elapsed, &timings));
    }
    verdict
}

/// Name the workspaces earlier runs left, as a warning that changes no verdict. relkit
/// does not remove them: age alone does not say whether recovery still needs one.
fn report_leftovers(leftovers: &Leftovers, report: &mut Report, console: Console) {
    let oldest = jiff::Timestamp::try_from(leftovers.oldest)
        .map(|oldest| oldest.strftime("%Y-%m-%d").to_string())
        .unwrap_or_else(|_| "an unknown date".to_owned());
    let message = format!(
        "earlier runs left {} temporary directories in {}, the oldest from {oldest}; relkit \
         never removes them: review what they hold, then delete them",
        leftovers.count,
        leftovers.directory.display()
    );
    report.warnings.push(json!({
        "code": "leftover_workspaces",
        "message": message,
        "path": leftovers.directory.to_string_lossy(),
    }));
    console.say(&format!("relkit audit: {message}"));
}

/// The engines' exit codes, and what they mean for the verdict.
#[derive(Default)]
struct EngineOutcomes {
    betterleaks: Option<i64>,
    lychee: Option<i64>,
    /// Engines that reported findings.
    failures: Vec<String>,
    /// Engines that exited with neither success nor their findings code.
    errors: Vec<String>,
}

impl EngineOutcomes {
    fn record(&mut self, name: &str, code: i64, findings_exit: i64) {
        if code == findings_exit {
            self.failures.push(format!("{name} failed"));
        } else if code != 0 {
            self.errors
                .push(format!("{name} could not complete (exit {code})"));
        }
    }

    fn data(&self) -> Value {
        json!({"betterleaks": self.betterleaks, "lychee": self.lychee})
    }
}

/// Said when the history scan is stopped because an engine could not finish.
const HISTORY_STOPPED: &str = "the history stage was stopped: an engine could not finish, so \
                               this run gives no verdict on the history; run the audit again";

fn run_logged(
    audit: &Worktree,
    scan: &dyn PolicyScan,
    report: &mut Report,
    log: &StageLog,
) -> Verdict {
    begin(report, audit.scope, audit.history.is_some());
    let refuse = |report: &mut Report, code: &str, fault: &Fault| {
        report.error(code, fault.to_string());
        eprintln!("relkit audit: {fault}");
        Verdict::Exit(2)
    };
    let taken = match audit.scope {
        Scope::Worktree => Inventory::take(audit.root, audit.cancel),
        Scope::Index => Inventory::take_index(audit.root, audit.cancel),
    };
    let inventory = match taken {
        Ok(inventory) => inventory,
        Err(Fault::Interrupted) => return Verdict::Interrupted,
        Err(fault) => return refuse(report, "check_error", &fault),
    };
    if inventory.worktree.is_empty() {
        // A pass would say that content nobody read is safe to publish.
        return refuse(
            report,
            "check_error",
            &Fault::Failed(format!(
                "nothing to audit: Git lists no publishable file in {}; an unpacked archive or \
                 an ignored directory inside another repository is not a checkout of its own, \
                 so run the audit in the repository that is published",
                audit.root.display()
            )),
        );
    }
    let mut engines = EngineOutcomes::default();
    let stop = Cancel::new();
    let (raised, policy, history) = std::thread::scope(|scope| {
        let rules = scope.spawn(|| {
            log.stage("policy-rules", |_| {
                scan.scan(audit.root, &inventory, audit.cancel)
            })
        });
        let history = audit.history.map(|history| {
            scope.spawn(|| log.stage("history", |_| history.scan(audit.root, &stop)))
        });
        let mut workspace = None;
        let raised = run_engines(audit, &inventory, log, &mut engines, &mut workspace).err();
        // The snapshot goes as soon as the engines are done, not after the scan.
        if let Some(workspace) = workspace {
            workspace.finish(raised.as_ref());
        }
        if let Some(history) = &history {
            let refused = raised.is_some() || !engines.errors.is_empty();
            if refused && !audit.cancel.requested() && !history.is_finished() {
                eprintln!("relkit audit: {HISTORY_STOPPED}");
                stop.request();
            }
            // The engines ended at once on an interrupt; the history scan is told of it here.
            while !history.is_finished() {
                if audit.cancel.requested() {
                    stop.request();
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let policy = rules
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        let history = history.map(|history| {
            history
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        });
        (raised, policy, history)
    });
    let history_stopped = matches!(history, Some(Err(Fault::Interrupted)));
    if raised == Some(Fault::Interrupted)
        || policy == Err(Fault::Interrupted)
        || history_stopped && audit.cancel.requested()
    {
        return Verdict::Interrupted;
    }
    let policy = match policy {
        Ok(policy) => policy,
        Err(fault) => return refuse(report, "check_error", &fault),
    };
    report.data.insert("exposure".into(), policy.exposure);
    let mut failures = policy.failures;
    audit
        .guards
        .join(&mut failures, report, |line| audit.console.say(line));
    if audit.strict {
        failures.extend(policy.baselined.iter().cloned());
    }
    if history_stopped {
        report
            .warnings
            .push(json!({"code": "history_stopped", "message": HISTORY_STOPPED}));
    } else if let Some(history) = history {
        let history = match history {
            Ok(history) => history,
            Err(fault) => return refuse(report, "check_error", &fault),
        };
        failures.extend(history.failures);
        history
            .published
            .report(report, |line| audit.console.say(line));
    }
    if !policy.baselined.is_empty() {
        audit.console.say(&format!(
            "relkit audit: {} baselined finding(s) remain",
            policy.baselined.len()
        ));
    }
    report.data.insert("engines".into(), engines.data());
    if let Some(fault) = raised {
        for error in &engines.errors {
            report.error("engine_error", error.clone());
        }
        let code = match fault {
            Fault::CleanupUnconfirmed(_) => "engine_cleanup_unconfirmed",
            Fault::NotImplemented(_) => "not_implemented",
            _ => "engine_error",
        };
        report.error(code, fault.to_string());
        failures.extend(engines.failures);
        for failure in sorted_unique(failures) {
            report.error("check_failed", failure);
        }
        eprintln!("relkit audit: {fault}");
        return Verdict::Exit(2);
    }
    failures.extend(engines.failures);
    if !engines.errors.is_empty() {
        for error in &engines.errors {
            report.error("engine_error", error.clone());
            eprintln!("relkit audit: {error}");
        }
        for failure in sorted_unique(failures) {
            eprintln!("  {failure}");
            report.error("check_failed", failure);
        }
        return Verdict::Exit(2);
    }
    if !failures.is_empty() {
        eprintln!("relkit audit: failed");
        for failure in sorted_unique(failures) {
            eprintln!("  {failure}");
            report.error("check_failed", failure);
        }
        return Verdict::Exit(1);
    }
    let history = if audit.history.is_some() {
        " (including history)"
    } else {
        ""
    };
    let owner = if audit.owner_policy {
        " (owner policy enforced)"
    } else {
        ""
    };
    audit
        .console
        .say(&format!("relkit audit: passed{history}{owner}"));
    Verdict::Exit(0)
}

fn sorted_unique(mut lines: Vec<String>) -> Vec<String> {
    lines.sort();
    lines.dedup();
    lines
}

/// Provision both engines, build the snapshot and run Betterleaks, then Lychee, over it.
/// The workspace the snapshot lives in is left in `workspace` for the caller to end.
fn run_engines(
    audit: &Worktree,
    inventory: &Inventory,
    log: &StageLog,
    outcomes: &mut EngineOutcomes,
    workspace: &mut Option<Workspace>,
) -> Result<(), Fault> {
    let (root, cancel) = (audit.root, audit.cancel);
    let executables = log.stage("provision", |_| {
        provision::prepare(root, audit.engines, cancel)
    })?;
    let snapshot = log.stage("snapshot", |_| {
        let prefix = match inventory.scope {
            Scope::Worktree => "worktree-",
            Scope::Index => "index-",
        };
        let workspace = workspace.insert(Workspace::create(root, prefix, cancel)?);
        let snapshot = workspace.child("source")?;
        std::fs::create_dir(&snapshot)
            .map_err(|error| Fault::Failed(format!("{}: {error}", snapshot.display())))?;
        let written = snapshot::materialize(root, &snapshot, inventory, cancel);
        // Nothing else has run in this directory yet, so a snapshot that failed or was
        // interrupted halfway is this run's own as much as a whole one.
        let remembered = workspace.remember_written(&snapshot);
        written.and(remembered)?;
        Ok::<_, Fault>(snapshot)
    })?;
    let mut context = Context {
        root,
        workspace: workspace.as_mut().expect("the snapshot made the workspace"),
        snapshot: &snapshot,
        stdout: audit.console.engine_output(),
        cancel,
    };
    let code = log.stage("betterleaks", |stage| {
        let (executable, config) = (&executables.betterleaks, audit.betterleaks_config);
        // --history and --staged exclude each other: the history audit reads the worktree.
        let code = match audit.history {
            Some(_) => run::betterleaks_git(executable, config, &history::log_opts(), &mut context),
            None => run::betterleaks(executable, config, inventory.scope, &mut context),
        }?;
        if code != 0 && code != BETTERLEAKS_FINDINGS_EXIT {
            stage.fail();
        }
        Ok::<_, Fault>(code)
    })?;
    outcomes.betterleaks = Some(code);
    outcomes.record("Betterleaks", code, BETTERLEAKS_FINDINGS_EXIT);
    let markdown = snapshot::markdown_paths(inventory);
    let code = log.stage("lychee", |stage| {
        let code = run::lychee(&executables.lychee, &markdown, &mut context)?;
        if code != 0 && code != LYCHEE_FINDINGS_EXIT {
            stage.fail();
        }
        Ok::<_, Fault>(code)
    })?;
    outcomes.lychee = Some(code);
    outcomes.record("Lychee", code, LYCHEE_FINDINGS_EXIT);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git;
    use crate::process::{RunError, stand_in};
    use std::path::PathBuf;

    /// An engine stand-in that reports `version`, leaves a file in the temporary directory
    /// relkit gives it, as a real engine leaves its cache, and ends every scan with `exit`.
    fn engine(directory: &Path, name: &str, version: &str, exit: u8) -> PathBuf {
        if cfg!(windows) {
            let path = directory.join(format!("{name}.cmd"));
            let script = format!(
                "@echo off\r\nif \"%~1\"==\"--version\" (\r\n  echo {name} version {version}\r\n  exit /b 0\r\n)\r\necho scan> \"%TMP%\\{name}.log\"\r\nexit /b {exit}\r\n"
            );
            std::fs::write(&path, script).expect("script");
            path
        } else {
            let path = directory.join(name);
            let script = format!(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then echo \"{name} version {version}\"; exit 0; fi\necho scan > \"$TMPDIR/{name}.log\"\nexit {exit}\n"
            );
            std::fs::write(&path, script).expect("script");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                    .expect("executable");
            }
            path
        }
    }

    struct Fixture {
        _directory: tempfile::TempDir,
        root: PathBuf,
        engines: Provisioning,
    }

    fn fixture(betterleaks_exit: u8, lychee_exit: u8) -> Fixture {
        let directory = tempfile::tempdir().expect("directory");
        let base = dunce::canonicalize(directory.path()).expect("canonical");
        let root = base.join("repository");
        std::fs::create_dir(&root).expect("repository");
        let output = git::run(&root, &["init", "-q"], None, &Cancel::new()).expect("git");
        assert!(output.success());
        std::fs::write(root.join("README.md"), "# Example\n").expect("write");
        std::fs::write(root.join("notes.txt"), "text\n").expect("write");
        let tools = base.join("tools");
        std::fs::create_dir(&tools).expect("tools");
        // The engines are stand-ins; nothing is downloaded.
        let mut engines = Provisioning::from_env(false, "audit");
        engines.cache = crate::storage::CacheSettings::default();
        engines.overrides = provision::Overrides {
            betterleaks: Some(engine(&tools, "betterleaks", "1.8.1", betterleaks_exit).into()),
            lychee: Some(engine(&tools, "lychee", "0.24.2", lychee_exit).into()),
            git_cliff: None,
        };
        Fixture {
            _directory: directory,
            root,
            engines,
        }
    }

    struct Found(Result<PolicyOutcome, Fault>);

    impl PolicyScan for Found {
        fn scan(
            &self,
            _: &Path,
            inventory: &Inventory,
            _: &Cancel,
        ) -> Result<PolicyOutcome, Fault> {
            assert!(
                !inventory.worktree.is_empty(),
                "the scan gets the inventory"
            );
            self.0.clone()
        }
    }

    fn audit(fixture: &Fixture, scan: &dyn PolicyScan) -> (Verdict, Report) {
        audit_with(fixture, scan, false)
    }

    fn audit_with(fixture: &Fixture, scan: &dyn PolicyScan, strict: bool) -> (Verdict, Report) {
        audit_scope(fixture, scan, Scope::Worktree, strict)
    }

    fn audit_scope(
        fixture: &Fixture,
        scan: &dyn PolicyScan,
        scope: Scope,
        strict: bool,
    ) -> (Verdict, Report) {
        let cancel = Cancel::new();
        let worktree = Worktree {
            root: &fixture.root,
            scope,
            betterleaks_config: ".betterleaks.toml",
            owner_policy: false,
            strict,
            guards: crate::guard::Checked::default(),
            history: None,
            engines: &fixture.engines,
            console: Console { json: true },
            cancel: &cancel,
        };
        let mut report = Report::default();
        let verdict = run(&worktree, scan, &mut report);
        (verdict, report)
    }

    fn errors(report: &Report) -> Vec<String> {
        report
            .errors
            .iter()
            .map(|error| {
                let text = |key: &str| error[key].as_str().unwrap_or_default().to_owned();
                format!("{}: {}", text("code"), text("message"))
            })
            .collect()
    }

    fn temporary_entries(root: &Path) -> usize {
        std::fs::read_dir(root.join(".git").join("relkit").join("tmp"))
            .map(Iterator::count)
            .unwrap_or(0)
    }

    #[test]
    fn a_clean_worktree_passes_with_every_stage_timed_and_no_snapshot_left() {
        let fixture = fixture(0, 0);
        let (verdict, report) = audit(&fixture, &NoRules);
        assert_eq!(verdict, Verdict::Exit(0), "{:?}", errors(&report));
        assert!(report.errors.is_empty());
        assert_eq!(report.data["scope"], "worktree");
        assert_eq!(
            report.data["engines"],
            json!({"betterleaks": 0, "lychee": 0})
        );
        assert_eq!(
            report.data["exposure"],
            PolicyOutcome::nothing_found().exposure
        );
        let mut stages: Vec<(String, bool)> = report.data["timing"]["stages"]
            .as_array()
            .expect("stages")
            .iter()
            .map(|stage| {
                let name = stage["name"].as_str().expect("name").to_owned();
                (name, stage["concurrent"] == true)
            })
            .collect();
        stages.sort();
        let expected = [
            ("betterleaks", false),
            ("lychee", false),
            ("policy-rules", true),
            ("provision", false),
            ("snapshot", false),
        ]
        .map(|(name, concurrent)| (name.to_owned(), concurrent));
        assert_eq!(stages, expected);
        assert_eq!(temporary_entries(&fixture.root), 0);
    }

    #[test]
    fn a_snapshot_that_fails_halfway_leaves_no_workspace() {
        let fixture = fixture(0, 0);
        let git = |arguments: &[&str]| {
            let output = git::run(&fixture.root, arguments, None, &Cancel::new()).expect("git");
            assert!(output.success(), "{arguments:?}");
            String::from_utf8(output.stdout).expect("text")
        };
        git(&["add", "--", "README.md", "notes.txt"]);
        // README.md is written before Git finds that the object of notes.txt is gone.
        let object = git(&["rev-parse", ":notes.txt"]);
        let (folder, name) = object.trim().split_at(2);
        let object = fixture
            .root
            .join(".git")
            .join("objects")
            .join(folder)
            .join(name);
        let mut permissions = std::fs::metadata(&object).expect("object").permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&object, permissions).expect("writable");
        std::fs::remove_file(&object).expect("remove the object");

        let (verdict, report) = audit_scope(&fixture, &NoRules, Scope::Index, false);

        assert_eq!(verdict, Verdict::Exit(2));
        assert!(
            errors(&report)[0].starts_with("engine_error: "),
            "{:?}",
            errors(&report)
        );
        let tmp = fixture.root.join(".git").join("relkit").join("tmp");
        assert!(tmp.is_dir(), "the audit made its workspace");
        assert_eq!(temporary_entries(&fixture.root), 0);
    }

    /// Date the directory `path` two days back.
    fn backdate(path: &Path) {
        let mut options = std::fs::File::options();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_FLAG_BACKUP_SEMANTICS, without which Windows opens no directory.
            options.write(true).custom_flags(0x0200_0000);
        }
        #[cfg(not(windows))]
        options.read(true);
        let then = SystemTime::now() - std::time::Duration::from_secs(2 * 24 * 60 * 60);
        options
            .open(path)
            .and_then(|directory| directory.set_modified(then))
            .expect("an older directory");
    }

    #[test]
    fn a_worktree_audit_names_old_workspaces_and_keeps_them() {
        let fixture = fixture(0, 0);
        let tmp = fixture.root.join(".git").join("relkit").join("tmp");
        let left = tmp.join("candidate-abandoned");
        std::fs::create_dir_all(&left).expect("a leftover");
        std::fs::write(left.join("evidence.txt"), "why").expect("evidence");
        // One made just now may be another run's.
        let (verdict, report) = audit(&fixture, &NoRules);
        assert_eq!(verdict, Verdict::Exit(0));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);

        backdate(&left);
        let (verdict, report) = audit(&fixture, &NoRules);
        assert_eq!(verdict, Verdict::Exit(0));
        assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
        assert_eq!(report.warnings[0]["code"], "leftover_workspaces");
        assert_eq!(report.warnings[0]["path"], *tmp.to_string_lossy());
        assert!(left.join("evidence.txt").is_file());
        // A commit hook audits the index each time and stays quiet about them.
        let (_, report) = audit_scope(&fixture, &NoRules, Scope::Index, false);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    /// A history scan that would go on for minutes and ends only when it is told to.
    struct EndlessHistory;

    impl HistoryScan for EndlessHistory {
        fn scan<'a>(&self, _: &'a Path, cancel: &'a Cancel) -> Result<HistoryOutcome<'a>, Fault> {
            let until = Instant::now() + Duration::from_secs(60);
            while Instant::now() < until {
                if cancel.requested() {
                    return Err(Fault::Interrupted);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(Fault::failed("nothing stopped the history scan"))
        }
    }

    /// An engine that ran out of time, or could not run, refuses the audit at once: the
    /// history scan is stopped, and what the other stages found is still reported.
    #[test]
    fn an_engine_that_could_not_finish_stops_the_history_scan() {
        let audit_with = |fixture: &Fixture, cancel: &Cancel| {
            let worktree = Worktree {
                root: &fixture.root,
                scope: Scope::Worktree,
                betterleaks_config: ".betterleaks.toml",
                owner_policy: false,
                strict: false,
                guards: crate::guard::Checked::default(),
                history: Some(&EndlessHistory),
                engines: &fixture.engines,
                console: Console { json: true },
                cancel,
            };
            let found = PolicyOutcome {
                failures: vec!["notes.txt: home-directory".into()],
                ..PolicyOutcome::nothing_found()
            };
            let mut report = Report::default();
            let verdict = run(&worktree, &Found(Ok(found)), &mut report);
            (verdict, report)
        };
        let finding = "check_failed: notes.txt: home-directory";
        let timed_out = "engine_error: publication engine timed out: Betterleaks did not finish \
                         within 600s";
        let failed = "engine_error: Betterleaks could not complete (exit 17)";
        for (exit, ends, expected) in [
            (0, Some(Err(RunError::TimedOut)), [timed_out, finding]),
            (17, None, [failed, finding]),
        ] {
            let fixture = fixture(exit, 0);
            let _ends = ends.map(|end| stand_in::ends("betterleaks", "git", [end]));
            let (verdict, report) = audit_with(&fixture, &Cancel::new());
            assert_eq!(verdict, Verdict::Exit(2));
            assert_eq!(errors(&report), expected);
            assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
            assert_eq!(report.warnings[0]["code"], "history_stopped");
        }
        // A stop that was asked for is an interrupt, not an engine's refusal.
        let cancel = Cancel::new();
        cancel.request();
        let (verdict, report) = audit_with(&fixture(0, 0), &cancel);
        assert_eq!(verdict, Verdict::Interrupted);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    struct History(Result<Vec<String>, Fault>);

    impl HistoryScan for History {
        fn scan<'a>(&self, _: &'a Path, _: &'a Cancel) -> Result<HistoryOutcome<'a>, Fault> {
            Ok(HistoryOutcome {
                failures: self.0.clone()?,
                published: crate::exposure::published::Published {
                    listed: None,
                    basis: "no history counts as published: a stand-in".into(),
                },
            })
        }
    }

    #[test]
    fn the_history_scan_runs_beside_the_engines_and_joins_the_verdict() {
        let fixture = fixture(0, 0);
        let cancel = Cancel::new();
        let run_with = |history: &History| {
            let worktree = Worktree {
                root: &fixture.root,
                scope: Scope::Worktree,
                betterleaks_config: ".betterleaks.toml",
                owner_policy: false,
                strict: false,
                guards: crate::guard::Checked::default(),
                history: Some(history),
                engines: &fixture.engines,
                console: Console { json: true },
                cancel: &cancel,
            };
            let mut report = Report::default();
            let verdict = run(&worktree, &NoRules, &mut report);
            (verdict, report)
        };
        let (verdict, report) = run_with(&History(Ok(vec!["history x: private-value".into()])));
        assert_eq!(verdict, Verdict::Exit(1));
        assert_eq!(errors(&report), ["check_failed: history x: private-value"]);
        assert_eq!(report.data["scope"], "history");
        assert_eq!(report.data["already_published"], Value::Null);
        let history: Vec<&Value> = report.data["timing"]["stages"]
            .as_array()
            .expect("stages")
            .iter()
            .filter(|stage| stage["name"] == "history")
            .collect();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0]["concurrent"], true);
        let (verdict, report) = run_with(&History(Ok(Vec::new())));
        assert_eq!(verdict, Verdict::Exit(0), "{:?}", errors(&report));
        assert_eq!(
            report.data["engines"],
            json!({"betterleaks": 0, "lychee": 0})
        );
        // History that could not be read is no verdict on it, whatever the engines say.
        let (verdict, report) = run_with(&History(Err(Fault::failed("git log timed out"))));
        assert_eq!(verdict, Verdict::Exit(2));
        assert_eq!(errors(&report), ["check_error: git log timed out"]);
    }

    #[test]
    fn an_engine_finding_fails_and_keeps_the_native_code() {
        let fixture = fixture(10, 0);
        let (verdict, report) = audit(&fixture, &NoRules);
        assert_eq!(verdict, Verdict::Exit(1));
        assert_eq!(
            report.data["engines"],
            json!({"betterleaks": 10, "lychee": 0})
        );
        assert_eq!(errors(&report), ["check_failed: Betterleaks failed"]);
        assert_eq!(temporary_entries(&fixture.root), 0);
    }

    #[test]
    fn an_operational_exit_refuses_and_keeps_the_engines_scratch() {
        let fixture = fixture(17, 2);
        let found = PolicyOutcome {
            failures: vec!["notes.txt: home-directory".into()],
            ..PolicyOutcome::nothing_found()
        };
        let (verdict, report) = audit(&fixture, &Found(Ok(found)));
        assert_eq!(verdict, Verdict::Exit(2));
        assert_eq!(
            report.data["engines"],
            json!({"betterleaks": 17, "lychee": 2})
        );
        assert_eq!(
            errors(&report),
            [
                "engine_error: Betterleaks could not complete (exit 17)",
                "check_failed: Lychee failed",
                "check_failed: notes.txt: home-directory",
            ]
        );
        // The engine's temporary directory stays as its diagnostic.
        assert_eq!(temporary_entries(&fixture.root), 1);
    }

    #[test]
    fn an_engine_that_may_still_run_refuses_by_its_own_code_and_keeps_its_workspace() {
        let fixture = fixture(0, 0);
        let _ends = stand_in::ends(
            "betterleaks",
            "dir",
            [Err(RunError::CleanupUnconfirmed(
                "a process is left".into(),
            ))],
        );
        let (verdict, report) = audit(&fixture, &NoRules);
        assert_eq!(verdict, Verdict::Exit(2));
        assert_eq!(
            errors(&report),
            ["engine_cleanup_unconfirmed: a process is left"]
        );
        // What the process may still read or write stays, the snapshot included.
        let temporary = fixture.root.join(".git").join("relkit").join("tmp");
        let workspace = std::fs::read_dir(temporary)
            .expect("temporary directory")
            .next()
            .expect("the workspace")
            .expect("entry")
            .path();
        assert!(workspace.join("source").join("notes.txt").is_file());
        assert!(workspace.join("runtime-betterleaks").is_dir());
    }

    #[test]
    fn strict_fails_on_the_findings_the_baseline_accepts() {
        let fixture = fixture(0, 0);
        let found = PolicyOutcome {
            baselined: vec!["config.toml: home-directory".into()],
            ..PolicyOutcome::nothing_found()
        };
        let (verdict, report) = audit(&fixture, &Found(Ok(found.clone())));
        assert_eq!(verdict, Verdict::Exit(0), "{:?}", errors(&report));
        let (verdict, report) = audit_with(&fixture, &Found(Ok(found)), true);
        assert_eq!(verdict, Verdict::Exit(1));
        assert_eq!(
            errors(&report),
            ["check_failed: config.toml: home-directory"]
        );
    }

    #[test]
    fn a_policy_error_ends_the_audit_before_engine_outcomes() {
        let fixture = fixture(10, 0);
        let scan = Found(Err(Fault::failed("unreadable policy")));
        let (verdict, report) = audit(&fixture, &scan);
        assert_eq!(verdict, Verdict::Exit(2));
        assert_eq!(errors(&report), ["check_error: unreadable policy"]);
        assert_eq!(
            report.data["engines"],
            json!({"betterleaks": null, "lychee": null})
        );
    }

    #[test]
    fn an_engine_that_cannot_be_provisioned_is_an_engine_error() {
        let mut fixture = fixture(0, 0);
        fixture.engines.overrides.lychee = None;
        let (verdict, report) = audit(&fixture, &NoRules);
        assert_eq!(verdict, Verdict::Exit(2));
        let found = errors(&report);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0]
                .starts_with("engine_error: verified archive for lychee 0.24.2 is not cached at "),
            "{found:?}"
        );
        assert_eq!(
            report.data["engines"],
            json!({"betterleaks": null, "lychee": null})
        );
    }
}
