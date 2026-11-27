//! The publication audit of the worktree: one inventory, the policy scan on its own
//! thread beside the engines, every stage timed, and the verdict as the reference
//! reports it.
//!
//! The engines run on the calling thread, one after the other, over one snapshot, which
//! is removed as soon as they are done. The policy scan is a seam: [`PolicyScan`] is
//! what the exposure scan implements, and [`NoRules`] runs nothing.

use std::io::Write;
use std::path::Path;
use std::time::Instant;

use serde_json::{Map, Value, json};

use crate::engines::provision::{self, Overrides};
use crate::engines::run::{self, BETTERLEAKS_FINDINGS_EXIT, Context, LYCHEE_FINDINGS_EXIT};
use crate::engines::snapshot;
use crate::fault::Fault;
use crate::inventory::Inventory;
use crate::output::{Report, StageLog, timing_data, timing_line};
use crate::process::{Cancel, Sink};
use crate::storage::Workspace;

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

/// The scan of an implementation that carries no rules yet: it finds nothing.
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
    fn engine_output(&self) -> Sink {
        if self.json {
            Sink::Stderr
        } else {
            Sink::Stdout
        }
    }
}

/// A worktree audit to run.
pub struct Worktree<'a> {
    /// The repository, resolved.
    pub root: &'a Path,
    /// The project's Betterleaks policy, relative to the root.
    pub betterleaks_config: &'a str,
    /// Whether Betterleaks scans for secrets.
    pub check_secrets: bool,
    /// Whether Lychee checks the Markdown files' local links.
    pub check_links: bool,
    /// Whether an owner policy applies, which the passing line names.
    pub owner_policy: bool,
    pub engines: &'a Overrides,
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

/// Run the audit, record its outcome in `report` and report its timing.
pub fn run(audit: &Worktree, scan: &dyn PolicyScan, report: &mut Report) -> Verdict {
    let log = StageLog::default();
    let started = Instant::now();
    let verdict = run_logged(audit, scan, report, &log);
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

fn run_logged(
    audit: &Worktree,
    scan: &dyn PolicyScan,
    report: &mut Report,
    log: &StageLog,
) -> Verdict {
    report.data.insert("scope".into(), "worktree".into());
    report.data.insert(
        "engines".into(),
        Value::Object(Map::from_iter([
            ("betterleaks".to_owned(), Value::Null),
            ("lychee".to_owned(), Value::Null),
        ])),
    );
    let refuse = |report: &mut Report, code: &str, fault: &Fault| {
        report.error(code, fault.to_string());
        eprintln!("relkit audit: {fault}");
        Verdict::Exit(2)
    };
    let inventory = match Inventory::take(audit.root, audit.cancel) {
        Ok(inventory) => inventory,
        Err(Fault::Interrupted) => return Verdict::Interrupted,
        Err(fault) => return refuse(report, "check_error", &fault),
    };
    let mut engines = EngineOutcomes::default();
    let (raised, policy) = std::thread::scope(|scope| {
        let rules = scope.spawn(|| {
            log.stage("policy-rules", |_| {
                scan.scan(audit.root, &inventory, audit.cancel)
            })
        });
        let mut workspace = None;
        let raised = run_engines(audit, &inventory, log, &mut engines, &mut workspace).err();
        // The snapshot goes as soon as the engines are done, not after the scan.
        if let Some(workspace) = workspace {
            workspace.finish(raised.as_ref());
        }
        let policy = rules
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        (raised, policy)
    });
    if raised == Some(Fault::Interrupted) || policy == Err(Fault::Interrupted) {
        return Verdict::Interrupted;
    }
    let policy = match policy {
        Ok(policy) => policy,
        Err(fault) => return refuse(report, "check_error", &fault),
    };
    report.data.insert("exposure".into(), policy.exposure);
    let mut failures = policy.failures;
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
    let suffix = if audit.owner_policy {
        " (owner policy enforced)"
    } else {
        ""
    };
    audit.console.say(&format!("relkit audit: passed{suffix}"));
    Verdict::Exit(0)
}

fn sorted_unique(mut lines: Vec<String>) -> Vec<String> {
    lines.sort();
    lines.dedup();
    lines
}

/// Provision the engines that are on, build the snapshot when one of them reads it, and
/// run Betterleaks, then Lychee, over it. The workspace the snapshot lives in is made
/// only then, so an audit whose engines read no file needs no service storage; it is
/// left in `workspace` for the caller to end.
fn run_engines(
    audit: &Worktree,
    inventory: &Inventory,
    log: &StageLog,
    outcomes: &mut EngineOutcomes,
    workspace: &mut Option<Workspace>,
) -> Result<(), Fault> {
    let (root, cancel) = (audit.root, audit.cancel);
    if !audit.check_secrets && !audit.check_links {
        return Ok(());
    }
    let executables = log.stage("provision", |_| {
        provision::prepare(
            audit.check_secrets,
            audit.check_links,
            audit.engines,
            cancel,
        )
    })?;
    let markdown = if audit.check_links {
        snapshot::markdown_paths(inventory)
    } else {
        Vec::new()
    };
    let snapshot = log.stage("snapshot", |_| {
        if !audit.check_secrets && markdown.is_empty() {
            return Ok(None);
        }
        let workspace = workspace.insert(Workspace::create(root, "worktree-", cancel)?);
        let snapshot = workspace.child("source")?;
        std::fs::create_dir(&snapshot)
            .map_err(|error| Fault::Failed(format!("{}: {error}", snapshot.display())))?;
        snapshot::materialize_worktree(root, &snapshot, inventory, cancel)?;
        workspace.remember_written(&snapshot)?;
        Ok::<_, Fault>(Some(snapshot))
    })?;
    let mut context = match (snapshot.as_deref(), workspace.as_mut()) {
        (Some(snapshot), Some(workspace)) => Some(Context {
            root,
            workspace,
            snapshot,
            stdout: audit.console.engine_output(),
            cancel,
        }),
        _ => None,
    };
    if let Some(executable) = &executables.betterleaks {
        let code = log.stage("betterleaks", |stage| {
            let context = context
                .as_mut()
                .expect("a secrets scan builds the snapshot");
            let code = run::betterleaks(executable, audit.betterleaks_config, context)?;
            if code != 0 && code != BETTERLEAKS_FINDINGS_EXIT {
                stage.fail();
            }
            Ok::<_, Fault>(code)
        })?;
        outcomes.betterleaks = Some(code);
        outcomes.record("Betterleaks", code, BETTERLEAKS_FINDINGS_EXIT);
    }
    if let Some(executable) = &executables.lychee {
        let code = log.stage("lychee", |stage| {
            let Some(context) = context.as_mut() else {
                // No Markdown file: nothing for Lychee to check.
                return Ok(0);
            };
            let code = run::lychee(executable, &markdown, context)?;
            if code != 0 && code != LYCHEE_FINDINGS_EXIT {
                stage.fail();
            }
            Ok::<_, Fault>(code)
        })?;
        outcomes.lychee = Some(code);
        outcomes.record("Lychee", code, LYCHEE_FINDINGS_EXIT);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git;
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
        engines: Overrides,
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
        let engines = Overrides {
            betterleaks: Some(engine(&tools, "betterleaks", "1.8.1", betterleaks_exit).into()),
            lychee: Some(engine(&tools, "lychee", "0.24.2", lychee_exit).into()),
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
        audit_with(fixture, scan, true, true)
    }

    fn audit_with(
        fixture: &Fixture,
        scan: &dyn PolicyScan,
        check_secrets: bool,
        check_links: bool,
    ) -> (Verdict, Report) {
        let cancel = Cancel::new();
        let worktree = Worktree {
            root: &fixture.root,
            betterleaks_config: ".betterleaks.toml",
            check_secrets,
            check_links,
            owner_policy: false,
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
    fn an_engine_that_cannot_be_provisioned_refuses_as_not_carried_yet() {
        let mut fixture = fixture(0, 0);
        fixture.engines.lychee = None;
        let (verdict, report) = audit(&fixture, &NoRules);
        assert_eq!(verdict, Verdict::Exit(2));
        let found = errors(&report);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].starts_with("not_implemented: lychee 0.24.2: "),
            "{found:?}"
        );
    }

    #[test]
    fn engines_that_read_no_file_need_no_service_storage() {
        let fixture = fixture(0, 0);
        std::fs::remove_file(fixture.root.join("README.md")).expect("remove");
        let (verdict, report) = audit_with(&fixture, &NoRules, false, true);
        assert_eq!(verdict, Verdict::Exit(0), "{:?}", errors(&report));
        assert_eq!(
            report.data["engines"],
            json!({"betterleaks": null, "lychee": 0})
        );
        assert!(!fixture.root.join(".git").join("relkit").exists());
        let stages: Vec<&str> = report.data["timing"]["stages"]
            .as_array()
            .expect("stages")
            .iter()
            .filter_map(|stage| stage["name"].as_str())
            .filter(|name| *name != "policy-rules")
            .collect();
        assert_eq!(stages, ["provision", "snapshot", "lychee"]);
    }

    #[test]
    fn with_both_engines_off_nothing_is_provisioned() {
        let mut fixture = fixture(0, 0);
        fixture.engines = Overrides::default();
        let (verdict, report) = audit_with(&fixture, &NoRules, false, false);
        assert_eq!(verdict, Verdict::Exit(0), "{:?}", errors(&report));
        assert_eq!(
            report.data["engines"],
            json!({"betterleaks": null, "lychee": null})
        );
        let stages: Vec<&str> = report.data["timing"]["stages"]
            .as_array()
            .expect("stages")
            .iter()
            .filter_map(|stage| stage["name"].as_str())
            .collect();
        assert_eq!(stages, ["policy-rules"]);
    }
}
