//! `relkit protect`: install or check the owner's guards.
//!
//! `protect check` judges the installed hooks with [`guard::verify`], the check `audit
//! --owner` makes, and reports it as the reference does: exit 1 when the pre-push guard
//! does not protect publication, a `commit_guard` warning when commits are not checked.
//! `protect install` writes the native guard in a tree on the pin layout
//! ([`guard::install`]); `--dry-run` prints the plan and writes nothing, `--plan-hash`
//! refuses any plan but the one reviewed. A refusal is exit 2 with `protection_error`.

use std::path::Path;

use serde_json::{Map, Value};

use crate::audit::Console;
use crate::config;
use crate::guard::{self, install, record::Change};
use crate::output::Report;
use crate::owner;
use crate::process;

/// What `protect` was asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Install,
    Check,
}

impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Action::Install => "install",
            Action::Check => "check",
        }
    }
}

/// One invocation of `relkit protect`.
#[derive(Debug)]
pub struct Request<'a> {
    pub root: &'a Path,
    pub action: Action,
    pub dry_run: bool,
    pub plan_hash: &'a str,
    pub json: bool,
}

/// Run the request, reporting into `report`, and return the exit code.
pub fn run(request: &Request, report: &mut Report) -> u8 {
    let console = Console { json: request.json };
    let root = owner::resolve(request.root);
    match request.action {
        Action::Check => check(request, &root, report, console),
        Action::Install => match install_guard(request, &root, report, console) {
            Ok(code) => code,
            Err(message) => {
                report.error("protection_error", message.as_str());
                eprintln!("relkit protect: {message}");
                2
            }
        },
    }
}

fn check(request: &Request, root: &Path, report: &mut Report, console: Console) -> u8 {
    if request.dry_run || !request.plan_hash.is_empty() {
        // Refused before the tree is read, so the text holds in every layout: the
        // installation previews a hook change only in a tree on the pin layout.
        let message = "protect check does not accept --dry-run or --plan-hash; preview a hook \
                       change with `relkit protect install --dry-run` in a worktree on the pin \
                       layout";
        report.error("invalid_arguments", message);
        eprintln!("relkit protect: {message}");
        return 2;
    }
    let loaded = config::load(root);
    let failure = loaded.as_ref().err().map(ToString::to_string);
    let config = match (&loaded, &failure) {
        (Ok(config), _) => Ok(config),
        (Err(_), Some(failure)) => Err(failure.as_str()),
        (Err(_), None) => unreachable!("a failed load has its message"),
    };
    let verdict = guard::verify(root, config);
    if let Some(problem) = verdict.pre_push {
        report.error("check_failed", problem.as_str());
        report.data.insert("guard".into(), "invalid".into());
        eprintln!("relkit protect: {problem}");
        return 1;
    }
    report.data.insert("guard".into(), "valid".into());
    console.say("relkit protect: owner pre-push guard is installed");
    match verdict.commit {
        Some(problem) => {
            report.data.insert("commit_guard".into(), "invalid".into());
            warn(report, "commit_guard", &problem);
            console.say(&format!("relkit protect: {problem}"));
        }
        None => {
            report.data.insert("commit_guard".into(), "valid".into());
            console.say("relkit protect: owner commit guard is installed");
        }
    }
    0
}

fn install_guard(
    request: &Request,
    root: &Path,
    report: &mut Report,
    console: Console,
) -> Result<u8, String> {
    let cancel = process::interrupts();
    let plan = install::plan(root, cancel)?;
    report.data.insert("plan".into(), plan.json.clone());
    if !request.plan_hash.is_empty() && request.plan_hash != plan.sha256 {
        let reviewed: String = request.plan_hash.chars().take(12).collect();
        return Err(format!(
            "reviewed hook plan {reviewed} no longer matches the current plan {} for {}; run \
             `relkit protect install --dry-run`, review it, and pass its plan_sha256 as \
             --plan-hash",
            &plan.sha256[..12],
            plan.hook.display()
        ));
    }
    let say = |line: String| console.say(&format!("relkit protect: {line}"));
    if request.dry_run {
        dry_run(&plan, say);
        return Ok(0);
    }
    let written = install::apply(&plan, cancel)?;
    report.data.insert("guard".into(), "installed".into());
    report.data.insert(
        "path".into(),
        plan.hook.to_string_lossy().into_owned().into(),
    );
    let shown: Vec<Value> = written
        .iter()
        .map(|path| path.to_string_lossy().into_owned().into())
        .collect();
    report.data.insert("written".into(), Value::Array(shown));
    for path in written
        .iter()
        .filter(|path| **path != plan.hook && **path != plan.commit.path)
    {
        say(format!("wrote {}", path.display()));
    }
    say(format!(
        "the guard runs relkit {} as {} pins it",
        plan.pin.version,
        plan.pin.source.display()
    ));
    if written.contains(&plan.hook) {
        say(format!("installed {}", plan.hook.display()));
    } else {
        say(format!("{} is installed as planned", plan.hook.display()));
    }
    match &plan.commit.skipped {
        None => {
            report
                .data
                .insert("commit_guard".into(), "installed".into());
            let (path, copy) = (plan.commit.path.display(), plan.commit.copy.display());
            if written.contains(&plan.commit.path) {
                say(format!("installed {path} (runs {copy})"));
            } else {
                say(format!("{path} is installed as planned (runs {copy})"));
            }
        }
        Some(reason) => {
            report.data.insert("commit_guard".into(), "skipped".into());
            warn(report, "commit_guard", reason);
            say(format!("commit guard not installed: {reason}"));
        }
    }
    if written.is_empty() {
        say("nothing changed: the guard was already installed as planned".to_owned());
    }
    for path in &plan.left_in_place {
        say(format!(
            "left {} in place; the native hooks do not run it",
            path.display()
        ));
    }
    let (state, entry) = match install::warm(&plan, cancel) {
        install::Warmed::Present(entry) => {
            say(format!(
                "relkit {} is in the cache: {}",
                plan.pin.version,
                entry.display()
            ));
            ("present", Some(entry))
        }
        install::Warmed::Placed(entry) => {
            say(format!(
                "placed relkit {} in the cache for the first push: {}",
                plan.pin.version,
                entry.display()
            ));
            ("placed", Some(entry))
        }
        install::Warmed::Failed(reason) => {
            let message = format!(
                "relkit {} could not be placed in the cache, so the first push downloads it: \
                 {reason}",
                plan.pin.version
            );
            warn(report, "guard_cache", &message);
            say(message);
            ("failed", None)
        }
    };
    let mut cache = Map::new();
    cache.insert("state".into(), state.into());
    cache.insert(
        "entry".into(),
        entry
            .map(|entry| entry.to_string_lossy().into_owned())
            .into(),
    );
    report.data.insert("cache".into(), Value::Object(cache));
    Ok(0)
}

/// The reviewed plan, as a person reads it before passing its hash.
fn dry_run(plan: &install::Plan, say: impl Fn(String)) {
    let writes = plan.writes();
    if plan.changes(&plan.hook) {
        say(format!("would write {}", plan.hook.display()));
    }
    match &plan.commit.skipped {
        None if plan.changes(&plan.commit.path) => say(format!(
            "would write {} (runs {})",
            plan.commit.path.display(),
            plan.commit.copy.display()
        )),
        None => {}
        Some(reason) => say(format!("commit guard would be skipped: {reason}")),
    }
    for path in writes
        .iter()
        .filter(|path| **path != plan.hook && **path != plan.commit.path)
    {
        say(format!("would write {}", path.display()));
    }
    if writes.is_empty() {
        say("nothing would change: the guard is installed as planned".to_owned());
    }
    say(format!(
        "the guard would run relkit {} as {} pins it",
        plan.pin.version,
        plan.pin.source.display()
    ));
    for change in &plan.changes {
        match change {
            Change::Added {
                section,
                input,
                digest,
                worktrees,
            } => {
                let carriers: Vec<String> = worktrees
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect();
                say(format!(
                    "would accept {input} {digest} in [{}], carried by {}",
                    section.name(),
                    carriers.join(", ")
                ));
            }
            Change::Dropped {
                section,
                input,
                digest,
            } => say(format!(
                "would drop {input} {digest} from [{}]: no live worktree carries it",
                section.name()
            )),
        }
    }
    for (path, reason) in &plan.skipped {
        say(format!(
            "worktree {} is left out of the record: {reason}",
            path.display()
        ));
    }
    for path in &plan.left_in_place {
        say(format!(
            "would leave {} in place; the native hooks do not run it",
            path.display()
        ));
    }
    say(format!("apply this plan with --plan-hash {}", plan.sha256));
    say("dry run; no hook written".to_owned());
}

fn warn(report: &mut Report, code: &str, message: &str) {
    let mut warning = Map::new();
    warning.insert("code".into(), code.into());
    warning.insert("message".into(), message.into());
    report.warnings.push(Value::Object(warning));
}
