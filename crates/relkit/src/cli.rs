//! The command line: the parsed invocation, the commands it runs and the summary line.
//!
//! The arguments are the reference's, spelled out in full: a long flag is never
//! accepted by a prefix of its name. Under `--json` standard output is exactly one
//! envelope, a usage error included; the summary line then goes to standard error.

use std::ffi::OsString;
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use clap::error::ErrorKind;
use clap::{ArgGroup, Args, CommandFactory, Parser, Subcommand, ValueEnum};
use serde_json::{Map, Value, json};

use crate::audit::{Console, Verdict};
use crate::config::{self, Config};
use crate::engines;
use crate::engines::provision::Provisioning;
use crate::exposure::commit::{self, CommitAudit};
use crate::exposure::history::{self, HistoryAudit};
use crate::exposure::push::{self, PushAudit};
use crate::exposure::scan::ExposureScan;
use crate::fault::Fault;
use crate::guard;
use crate::inventory::Scope;
use crate::notes;
use crate::output::{Report, VERSION, dumps};
use crate::owner;
use crate::process;
use crate::protect;
use crate::release;
use crate::storage;
use crate::update;

#[derive(Debug, Parser)]
#[command(
    name = "relkit",
    bin_name = "relkit",
    about = "Publication gate for any repository",
    disable_version_flag = true,
    disable_help_subcommand = true,
    args_override_self = true
)]
struct Invocation {
    /// Emit one versioned JSON result
    #[arg(long, global = true)]
    json: bool,
    /// Show release-kit and engine versions
    #[arg(long = "version")]
    show_version: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the complete publication gate: policy, secrets, links, history.
    Audit(Audit),
    /// Print the changelog entry for a version, for use as release notes.
    Notes(Notes),
    /// Choose the next version, read a saved receipt, remove a stale lock or abandon an attempt.
    Release(Release),
    /// Install or verify the owner-side guards: pre-push publication and per-commit.
    Protect(Protect),
    /// Pin another release of relkit in this tree, or re-pin its guard, after review.
    Update(Update),
}

/// The arguments of `relkit update`, and the reference's options it withdrew, which are
/// refused by name with what replaced them.
#[derive(Debug, Args)]
#[command(args_override_self = true)]
struct Update {
    /// Repository whose pin to update
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// Release tag to pin, vX.Y.Z (default: the latest published release)
    #[arg(long, default_value = "")]
    release: String,
    /// Show the plan and its hash; run no candidate code and write nothing
    #[arg(long)]
    dry_run: bool,
    /// Confirm the reviewed plan without a prompt
    #[arg(long)]
    yes: bool,
    /// Re-pin every guarded input the live worktrees carry, each one the plan names
    #[arg(long)]
    refresh_guard: bool,
    /// Pin relkit in a repository that has neither .github/relkit.pin nor
    /// .github/relkit.pyz, and install the guard
    #[arg(long)]
    init: bool,
    /// Require the exact reviewed plan
    #[arg(long, default_value = "")]
    plan_hash: String,
    /// Forbid engine downloads during the candidate's audit
    #[arg(long)]
    no_download: bool,
    /// Withdrawn: Git holds the previous files
    #[arg(long, hide = true)]
    rollback: bool,
    /// Withdrawn: update keeps no backups
    #[arg(long, hide = true)]
    prune_backups: bool,
    /// Withdrawn: the release comes from this build's repository or a mirror
    #[arg(long, hide = true)]
    repository: Option<String>,
    /// Withdrawn: serve the archives from a mirror named by RELKIT_DOWNLOAD_URL
    #[arg(long, hide = true)]
    artifact: Option<PathBuf>,
    /// Withdrawn: every archive is checked against the release's sha256.sum
    #[arg(long, hide = true)]
    sha256: Option<String>,
}

impl Update {
    /// The withdrawn flags given, in the order of their declaration.
    fn withdrawn(&self) -> Vec<update::Withdrawn> {
        [
            (self.rollback, update::Withdrawn::Rollback),
            (self.prune_backups, update::Withdrawn::PruneBackups),
            (self.repository.is_some(), update::Withdrawn::Repository),
            (self.artifact.is_some(), update::Withdrawn::Artifact),
            (self.sha256.is_some(), update::Withdrawn::Sha256),
        ]
        .into_iter()
        .filter_map(|(given, flag)| given.then_some(flag))
        .collect()
    }
}

/// The arguments of `relkit protect`, every one the reference accepts.
#[derive(Debug, Args)]
#[command(args_override_self = true)]
struct Protect {
    action: ProtectAction,
    /// Repository to protect
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// Preview the exact owned hook change
    #[arg(long)]
    dry_run: bool,
    /// Require a reviewed installation plan
    #[arg(long, default_value = "")]
    plan_hash: String,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ProtectAction {
    Install,
    Check,
}

/// The arguments of `relkit audit`, every one the reference accepts.
#[derive(Debug, Args)]
#[command(
    args_override_self = true,
    group = ArgGroup::new("scope").multiple(false)
)]
struct Audit {
    /// Repository to audit
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// Inspect publishable branches and tags; requires a clean worktree
    #[arg(long, group = "scope")]
    history: bool,
    /// Read tracked content from the Git index
    #[arg(long, group = "scope")]
    staged: bool,
    /// Inspect only the commits a push publishes, from pre-push hook input on standard
    /// input; needs --remote, not a clean worktree
    #[arg(long, group = "scope")]
    push: bool,
    /// Judge only what the next commit adds (staged diff, new paths, message) against
    /// the owner policy; fast enough for a commit hook
    #[arg(long, group = "scope")]
    commit: bool,
    /// With --push: the destination remote Git passes the hook
    #[arg(long, default_value = "")]
    remote: String,
    /// With --commit: the commit message file Git passes a commit-msg hook
    #[arg(long, default_value = "")]
    message: String,
    /// Fail on every baselined policy finding
    #[arg(long)]
    strict: bool,
    /// Require the private owner policy and the managed guards; without it the policy
    /// still applies when this checkout configures releasekit.privateRoot
    #[arg(long)]
    owner: bool,
    /// Withdrawn: this implementation has no overlay check
    #[arg(long)]
    require_overlay: bool,
    /// This checkout is a disposable clone: do not require the owner's pre-push and
    /// commit guards; every verdict on content stays
    #[arg(long)]
    sandbox: bool,
    /// Require the pinned engines to be present in the release-kit cache
    #[arg(long)]
    no_download: bool,
}

/// The arguments of `relkit notes`: the reference's.
#[derive(Debug, Args)]
#[command(args_override_self = true)]
struct Notes {
    /// Version or tag, with or without a leading v
    version: String,
    /// Repository policy and base for relative paths
    #[arg(long, default_value = ".")]
    root: PathBuf,
    #[arg(long, default_value = "CHANGELOG.md")]
    changelog: PathBuf,
    /// Write to this file instead of standard output
    #[arg(long)]
    output: Option<PathBuf>,
    /// Accepted for compatibility: an entry is always held to at least the strict
    /// profile's rules
    #[arg(long)]
    strict: bool,
    /// Produce an entry with the configured generator instead of reading the changelog;
    /// review and commit it yourself
    #[arg(long)]
    draft: bool,
    /// Draft only: insert the validated entry into the changelog before its newest
    /// version entry, for you to review and commit; refused when that version has an entry
    #[arg(long)]
    write: bool,
    /// Draft only: exact previous tag for the complete notes range
    #[arg(long, default_value = "")]
    from_tag: String,
}

impl Notes {
    /// The file to write the entry to; an empty name names none, as in the reference.
    fn output(&self) -> Option<&Path> {
        self.output
            .as_deref()
            .filter(|output| !output.as_os_str().is_empty())
    }
}

/// The arguments of `relkit release`: the actions this implementation carries, and the
/// reference's options they refuse.
#[derive(Debug, Args)]
#[command(args_override_self = true)]
struct Release {
    /// Build this revision with its committed configuration (rehearse only, default HEAD)
    #[arg(long, value_name = "REV")]
    commit: Option<String>,
    action: ReleaseAction,
    /// SemVer version or v-prefixed tag; omitted for next, optional for unlock and prune
    #[arg(default_value = "")]
    version: String,
    #[arg(long)]
    bump: Option<BumpArgument>,
    /// Withdrawn: every action refuses it, release next included
    #[arg(long, default_value = "", hide = true)]
    prerelease: String,
    /// Owning repository
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// Authorize the reviewed tag, destination and publication effects
    #[arg(long)]
    publish: bool,
    /// Require the exact reviewed plan fingerprint
    #[arg(long, default_value = "")]
    plan_hash: String,
    /// Forbid audit engine downloads (release assets still download)
    #[arg(long)]
    no_download: bool,
    /// Actions adapter, prepare or run --prepare: exact completed tagless workflow run ID
    #[arg(long, default_value_t = 0)]
    ci_run: u64,
    /// CI bundle/promote/draft: repository-local asset directory
    #[arg(long, default_value = "")]
    assets: String,
    /// Run only: prepare the candidate in this same invocation and publish it
    #[arg(long)]
    prepare: bool,
    /// Abandon only: why this recorded, unpublished attempt will never be published
    #[arg(long, default_value = "")]
    reason: String,
    /// Prune only: remove the prepared files of each version whose publication is found
    /// identical again; without it prune only shows them
    #[arg(long)]
    remove: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ReleaseAction {
    Next,
    Prepare,
    Rehearse,
    Bundle,
    Promote,
    Draft,
    Plan,
    Run,
    Resume,
    Status,
    Verify,
    Notes,
    Unlock,
    Abandon,
    /// Show the prepared files of every version, or remove the published ones
    Prune,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum BumpArgument {
    Patch,
    Minor,
    Major,
}

/// How one invocation ended, for the summary line.
struct Ended {
    /// The subcommand path the line names: `audit`, `version`, `usage`.
    command: String,
    /// The line's word when the exit code alone does not decide it.
    status: Option<&'static str>,
    code: u8,
    /// Standard output carries the command's result itself, so the line goes to
    /// standard error, where it cannot end up in a file the result was redirected to.
    stdout_is_data: bool,
}

/// Run relkit with `arguments`, the program name first, and return its exit code.
pub fn main(arguments: impl IntoIterator<Item = OsString>) -> u8 {
    let started = Instant::now();
    let arguments: Vec<OsString> = arguments.into_iter().collect();
    let options = options(&arguments);
    let json = options.iter().any(|argument| argument == "--json");
    let Some(ended) = execute(&arguments, json) else {
        // Help was asked for: usage, not a result, and no summary line.
        return 0;
    };
    let line = summary_line(
        &ended.command,
        ended.status.unwrap_or_else(|| summary_status(ended.code)),
        ended.code,
        started.elapsed().as_secs_f64(),
    );
    // With --json stdout is exactly the envelope, so the line goes to stderr; otherwise
    // it is the last line of stdout, unless stdout is the result.
    if json || ended.stdout_is_data {
        let _ = writeln!(std::io::stderr(), "{line}");
    } else {
        let mut stdout = std::io::stdout().lock();
        let _ = writeln!(stdout, "{line}");
        let _ = stdout.flush();
    }
    ended.code
}

/// The arguments after the program name and before a `--`.
fn options(arguments: &[OsString]) -> &[OsString] {
    let after = arguments.get(1..).unwrap_or_default();
    match after.iter().position(|argument| argument == "--") {
        Some(end) => &after[..end],
        None => after,
    }
}

fn execute(arguments: &[OsString], json: bool) -> Option<Ended> {
    let invocation = match Invocation::try_parse_from(arguments) {
        Ok(invocation) => invocation,
        Err(error) if matches!(error.kind(), ErrorKind::DisplayHelp) => {
            let _ = error.print();
            return None;
        }
        Err(error) => return Some(usage_error(arguments, &error, json)),
    };
    if invocation.show_version {
        return Some(Ended {
            command: "version".into(),
            status: None,
            code: version(json),
            stdout_is_data: false,
        });
    }
    match invocation.command {
        Some(Command::Audit(audit)) => Some(Ended {
            command: "audit".into(),
            status: None,
            code: run_audit(&audit, json),
            stdout_is_data: false,
        }),
        Some(Command::Notes(arguments)) => Some(Ended {
            command: "notes".into(),
            status: None,
            code: run_notes(&arguments, json),
            stdout_is_data: arguments.output().is_none(),
        }),
        Some(Command::Release(arguments)) => Some(run_release(&arguments, json)),
        Some(Command::Protect(arguments)) => Some(run_protect(&arguments, json)),
        Some(Command::Update(arguments)) => Some(run_update(&arguments, json)),
        None => {
            let error =
                Invocation::command().error(ErrorKind::MissingSubcommand, "a command is required");
            Some(usage_error(arguments, &error, json))
        }
    }
}

/// Exit 2 for arguments relkit does not accept: under `--json` an envelope with no
/// command, a null root and an `invalid_arguments` error, otherwise the usage text.
fn usage_error(arguments: &[OsString], error: &clap::Error, json: bool) -> Ended {
    if json {
        let rendered = error.to_string();
        let first = rendered.lines().next().unwrap_or_default();
        let message = first.strip_prefix("error: ").unwrap_or(first);
        let mut report = Report::default();
        report.error("invalid_arguments", message);
        print_envelope(report.envelope(&[], None, 2));
    } else {
        let _ = error.print();
    }
    Ended {
        command: spelled_command(options(arguments)),
        status: Some("error"),
        code: 2,
        stdout_is_data: false,
    }
}

/// The reference's commands, and the actions a command takes as its first positional
/// argument, so a rejected invocation is still named by the command it spelled.
const COMMANDS: &[(&str, &[&str])] = &[
    (
        "release",
        &[
            "next", "prepare", "rehearse", "bundle", "promote", "draft", "plan", "run", "resume",
            "status", "verify", "notes", "abandon", "unlock",
        ],
    ),
    ("update", &[]),
    ("audit", &[]),
    ("exposure", &[]),
    ("notes", &[]),
    ("overlay", &[]),
    ("protect", &["install", "check"]),
];

/// The subcommand path named in an invocation the parser rejected, or `usage`.
fn spelled_command(options: &[OsString]) -> String {
    for (index, token) in options.iter().enumerate() {
        let Some((name, actions)) = COMMANDS.iter().find(|(name, _)| token == name) else {
            continue;
        };
        let action = options[index + 1..]
            .iter()
            .find_map(|item| actions.iter().find(|action| item == *action));
        return match action {
            Some(action) => format!("{name} {action}"),
            None => (*name).to_owned(),
        };
    }
    "usage".into()
}

fn version(json: bool) -> u8 {
    if json {
        let mut report = Report::default();
        let engines: Map<String, Value> = engines::PINS
            .iter()
            .map(|pin| (pin.name.to_owned(), pin.version.into()))
            .collect();
        report.data.insert("engines".into(), Value::Object(engines));
        print_envelope(report.envelope(&["version"], None, 0));
    } else {
        print_line(&format!(
            "release-kit {VERSION} (Betterleaks {}, Lychee {})",
            engines::BETTERLEAKS.version,
            engines::LYCHEE.version
        ));
    }
    0
}

fn run_audit(audit: &Audit, json: bool) -> u8 {
    let mut report = Report::default();
    let exit_code = match judge(audit, json, &mut report) {
        Ok(code) => code,
        Err((code, message)) => {
            let _ = writeln!(std::io::stderr(), "relkit audit: {message}");
            report.error(code, message);
            2
        }
    };
    if json {
        let root = absolute(&audit.root);
        print_envelope(report.envelope(&["audit"], Some(&root.to_string_lossy()), exit_code));
    }
    exit_code
}

fn run_notes(arguments: &Notes, json: bool) -> u8 {
    let mut report = Report::default();
    let request = notes::Request {
        root: &arguments.root,
        version: &arguments.version,
        changelog: &arguments.changelog,
        output: arguments.output(),
        json,
        draft: arguments.draft,
        write: arguments.write,
        from_tag: &arguments.from_tag,
    };
    let exit_code = notes::run(&request, &mut report);
    if json {
        let root = absolute(&arguments.root);
        print_envelope(report.envelope(&["notes"], Some(&root.to_string_lossy()), exit_code));
    }
    exit_code
}

fn run_release(arguments: &Release, json: bool) -> Ended {
    let action = match arguments.action {
        ReleaseAction::Next => release::Action::Next,
        ReleaseAction::Prepare => release::Action::Prepare,
        ReleaseAction::Rehearse => release::Action::Rehearse,
        ReleaseAction::Bundle => release::Action::Bundle,
        ReleaseAction::Promote => release::Action::Promote,
        ReleaseAction::Draft => release::Action::Draft,
        ReleaseAction::Plan => release::Action::Plan,
        ReleaseAction::Run => release::Action::Run,
        ReleaseAction::Resume => release::Action::Resume,
        ReleaseAction::Verify => release::Action::Verify,
        ReleaseAction::Notes => release::Action::Notes,
        ReleaseAction::Status => release::Action::Status,
        ReleaseAction::Unlock => release::Action::Unlock,
        ReleaseAction::Abandon => release::Action::Abandon,
        ReleaseAction::Prune => release::Action::Prune,
    };
    let name = action.name();
    let request = release::Request {
        root: &arguments.root,
        action,
        commit: arguments.commit.as_deref(),
        version: &arguments.version,
        bump: arguments.bump.map(|bump| match bump {
            BumpArgument::Patch => release::Bump::Patch,
            BumpArgument::Minor => release::Bump::Minor,
            BumpArgument::Major => release::Bump::Major,
        }),
        prerelease: &arguments.prerelease,
        publish: arguments.publish,
        plan_hash: &arguments.plan_hash,
        no_download: arguments.no_download,
        ci_run: arguments.ci_run,
        assets: &arguments.assets,
        prepare: arguments.prepare,
        reason: &arguments.reason,
        remove: arguments.remove,
        json,
    };
    let mut report = Report::default();
    let exit_code = release::run(&request, &mut report);
    if json {
        let root = absolute(&arguments.root);
        print_envelope(report.envelope(
            &["release", name],
            Some(&root.to_string_lossy()),
            exit_code,
        ));
    }
    Ended {
        command: format!("release {name}"),
        status: None,
        code: exit_code,
        stdout_is_data: false,
    }
}

fn run_protect(arguments: &Protect, json: bool) -> Ended {
    let action = match arguments.action {
        ProtectAction::Install => protect::Action::Install,
        ProtectAction::Check => protect::Action::Check,
    };
    let request = protect::Request {
        root: &arguments.root,
        action,
        dry_run: arguments.dry_run,
        plan_hash: &arguments.plan_hash,
        json,
    };
    let mut report = Report::default();
    let exit_code = protect::run(&request, &mut report);
    if json {
        let root = absolute(&arguments.root);
        print_envelope(report.envelope(
            &["protect", action.name()],
            Some(&root.to_string_lossy()),
            exit_code,
        ));
    }
    Ended {
        command: format!("protect {}", action.name()),
        status: None,
        code: exit_code,
        stdout_is_data: false,
    }
}

fn run_update(arguments: &Update, json: bool) -> Ended {
    let withdrawn = arguments.withdrawn();
    let request = update::Request {
        root: &arguments.root,
        release: &arguments.release,
        refresh_guard: arguments.refresh_guard,
        init: arguments.init,
        dry_run: arguments.dry_run,
        yes: arguments.yes,
        plan_hash: &arguments.plan_hash,
        no_download: arguments.no_download,
        json,
        withdrawn: &withdrawn,
    };
    let mut report = Report::default();
    let exit_code = update::run(&request, &mut report);
    if json {
        let root = absolute(&arguments.root);
        print_envelope(report.envelope(&["update"], Some(&root.to_string_lossy()), exit_code));
    }
    Ended {
        command: "update".into(),
        status: None,
        code: exit_code,
        stdout_is_data: false,
    }
}

/// Run the audit these arguments ask for and return its exit code, or the error code
/// and message of a refusal before it runs.
fn judge(audit: &Audit, json: bool, report: &mut Report) -> Result<u8, (&'static str, String)> {
    if audit.sandbox && audit.push {
        // A push publishes, and the guard is what judges it: a switch that skips the
        // guard's own check must never reach that path.
        return Err((
            "invalid_arguments",
            "--sandbox is for a full audit of a disposable clone; --push publishes and keeps \
             its guard check"
                .into(),
        ));
    }
    if let Some(outcome) = commit_scope(audit, json, report) {
        return outcome;
    }
    if let Some(outcome) = push_scope(audit, json, report) {
        return outcome;
    }
    if let Some(refused) = refusal(audit) {
        return Err(refused);
    }
    let scope = if audit.staged {
        Scope::Index
    } else {
        Scope::Worktree
    };
    crate::audit::begin(report, scope, audit.history);
    if audit.history
        && let Some(code) = clean_tree(audit, json, report)
    {
        return Ok(code);
    }
    // Both policies load before anything is judged: an invalid one refuses the audit.
    // The index audit reads relkit.toml from the index.
    let load = match scope {
        Scope::Worktree => owner::load_policy,
        Scope::Index => owner::load_index_policy,
    };
    let policy = load(&audit.root, audit.owner)
        .map_err(|error| ("configuration_error", error.to_string()))?;
    let root = &policy.config.root;
    let history = HistoryAudit { policy: &policy };
    let worktree = crate::audit::Worktree {
        root,
        scope,
        betterleaks_config: &policy.config.exposure.betterleaks_config,
        owner_policy: policy.owner.is_some(),
        strict: audit.strict,
        // The owner's guards are this workstation's set-up, which only --owner asks about.
        guards: guards(root, scope, &policy.config, audit),
        history: audit
            .history
            .then_some(&history as &dyn crate::audit::HistoryScan),
        engines: &Provisioning::from_env(!audit.no_download, "audit"),
        console: Console { json },
        cancel: process::interrupts(),
    };
    let scan = ExposureScan::new(&policy);
    Ok(exit_code(
        crate::audit::run(&worktree, &scan, report),
        json,
        report,
    ))
}

/// The owner's guard checks these arguments ask for. The guards protect what is
/// published from the worktree, so the index audit checks them, as the reference
/// does, against the worktree's relkit.toml: when that copy does not load, the
/// pre-push guard cannot be verified, whatever policy the index holds.
fn guards(root: &Path, scope: Scope, config: &Config, audit: &Audit) -> guard::Checked {
    let worktree = match scope {
        Scope::Index if audit.owner && !audit.sandbox => {
            Some(config::load(root).map_err(|error| error.to_string()))
        }
        _ => None,
    };
    let config = match &worktree {
        Some(Ok(loaded)) => Ok(loaded),
        Some(Err(error)) => Err(error.as_str()),
        None => Ok(config),
    };
    guard::check(root, config, audit.owner, audit.sandbox)
}

/// The exit code of an audit that ran; an interrupted one is reported here.
fn exit_code(verdict: Verdict, json: bool, report: &mut Report) -> u8 {
    match verdict {
        Verdict::Exit(code) => code,
        Verdict::Interrupted => {
            let message = Fault::Interrupted.to_string();
            let _ = writeln!(std::io::stderr(), "relkit audit: {message}");
            report.error("interrupted", message);
            if json { 3 } else { 130 }
        }
    }
}

/// The history audit's first condition (`publication._run`): a tracked tree that is the
/// committed one. An untracked file cannot reach a remote and is only counted. The exit
/// code when the audit ends here.
fn clean_tree(audit: &Audit, json: bool, report: &mut Report) -> Option<u8> {
    let root = owner::resolve(&audit.root);
    let (tracked, untracked) = match history::worktree_changes(&root, process::interrupts()) {
        Ok(changes) => changes,
        Err(Fault::Interrupted) => return Some(exit_code(Verdict::Interrupted, json, report)),
        Err(fault) => {
            let _ = writeln!(std::io::stderr(), "relkit audit: {fault}");
            report.error("check_error", fault.to_string());
            return Some(2);
        }
    };
    report
        .data
        .insert("untracked_present".into(), untracked.into());
    if tracked.is_empty() {
        return None;
    }
    let mut listed = tracked[..tracked.len().min(5)].join(", ");
    if tracked.len() > 5 {
        listed.push_str(", ...");
    }
    let message = format!(
        "history audit requires a clean tracked tree ({} change(s): {listed}); commit or set \
         them aside, or use --staged before committing",
        tracked.len()
    );
    let _ = writeln!(std::io::stderr(), "relkit audit: {message}");
    report.error("check_failed", message);
    Some(1)
}

/// The push audit, when these arguments ask for it (`cli._audit_push`): its exit code, or
/// the refusal of what it does not take. `--remote` without `--push` is refused here.
fn push_scope(
    audit: &Audit,
    json: bool,
    report: &mut Report,
) -> Option<Result<u8, (&'static str, String)>> {
    if !audit.push {
        return (!audit.remote.is_empty()).then(|| {
            Err((
                "invalid_arguments",
                "--remote is only valid with --push".to_owned(),
            ))
        });
    }
    let refused = if audit.remote.is_empty() {
        Some("--push needs --remote, the name Git gives a pre-push hook as its first argument")
    } else if audit.strict || audit.require_overlay {
        Some(
            "--push judges the pushed commits only; it does not take --strict or \
             --require-overlay",
        )
    } else if std::io::stdin().is_terminal() {
        Some("--push reads the lines Git writes to a pre-push hook; pipe them in")
    } else {
        None
    };
    if let Some(message) = refused {
        return Some(Err(("invalid_arguments", message.to_owned())));
    }
    let mut input = Vec::new();
    if let Err(error) = std::io::stdin().lock().read_to_end(&mut input) {
        return Some(Err((
            "invalid_arguments",
            format!("--push could not read standard input: {error}"),
        )));
    }
    let updates = match push::parse_updates(&String::from_utf8_lossy(&input)) {
        Ok(updates) => updates,
        Err(message) => return Some(Err(("invalid_arguments", message))),
    };
    let branches: Vec<String> = updates
        .iter()
        .filter(|update| !update.deletes())
        .filter_map(|update| update.remote_ref.strip_prefix("refs/heads/"))
        .map(str::to_owned)
        .collect();
    let publishes = updates.iter().any(|update| !update.deletes());
    let run = PushAudit {
        root: &audit.root,
        remote: &audit.remote,
        updates,
        owner_required: audit.owner,
        engines: &Provisioning::from_env(!audit.no_download, "audit"),
        console: Console { json },
        cancel: process::interrupts(),
    };
    let mut verdict = push::run(&run, report);
    if publishes && matches!(verdict, Verdict::Exit(0)) {
        verdict = earlier_verdicts(&run, &branches, report);
    }
    Some(Ok(exit_code(verdict, json, report)))
}

/// Say what GitHub Actions left on earlier pushes of `branches`: a push that passes is the
/// moment somebody reads it. It never refuses the push.
fn earlier_verdicts(audit: &PushAudit, branches: &[String], report: &mut Report) -> Verdict {
    let Ok(root) = storage::root_spelling(audit.root) else {
        return Verdict::Exit(0);
    };
    let repo = release::repo::Repo::new(root, audit.cancel);
    let lines = release::ci_verdicts::unread(&repo, audit.remote, branches);
    if audit.cancel.requested() {
        return Verdict::Interrupted;
    }
    for line in lines {
        audit.console.say(&format!("relkit audit: {line}"));
        report
            .warnings
            .push(json!({"code": "ci_verdict", "message": line}));
    }
    Verdict::Exit(0)
}

/// The commit audit, when these arguments ask for it (`cli._audit_commit`): its exit
/// code, or the refusal of what it does not take. `--message` without `--commit` is
/// refused here too.
fn commit_scope(
    audit: &Audit,
    json: bool,
    report: &mut Report,
) -> Option<Result<u8, (&'static str, String)>> {
    if !audit.commit {
        return (!audit.message.is_empty()).then(|| {
            Err((
                "invalid_arguments",
                "--message is only valid with --commit".to_owned(),
            ))
        });
    }
    let refused = if audit.sandbox {
        Some("--sandbox is for a full audit of a disposable clone; --commit checks no guard")
    } else if audit.strict || audit.require_overlay {
        Some(concat!(
            "--commit judges what the commit adds against the owner policy only; ",
            "it does not take --strict or --require-overlay"
        ))
    } else {
        None
    };
    if let Some(message) = refused {
        return Some(Err(("invalid_arguments", message.to_owned())));
    }
    let run = CommitAudit {
        root: &audit.root,
        message: (!audit.message.is_empty()).then(|| Path::new(&audit.message)),
        owner_required: audit.owner,
        console: Console { json },
        cancel: process::interrupts(),
    };
    Some(Ok(exit_code(commit::run(&run, report), json, report)))
}

/// Why this implementation does not run the audit these arguments ask for, if it does
/// not: the error code and a message. A withdrawn flag is refused for good, and never
/// falls through to another mode.
fn refusal(audit: &Audit) -> Option<(&'static str, String)> {
    audit.require_overlay.then(|| {
        (
            "invalid_arguments",
            "--require-overlay is withdrawn: this implementation has no overlay check".into(),
        )
    })
}

/// `root` made absolute against the working directory as Python's `Path.absolute`
/// makes it: `.` components dropped, `..` kept, no link resolved.
fn absolute(root: &Path) -> PathBuf {
    let joined = match std::env::current_dir() {
        Ok(directory) => directory.join(root),
        Err(_) => root.to_path_buf(),
    };
    joined.components().collect()
}

/// The closed set of words the summary line uses for an exit code; `error` is a usage
/// error or a bug, where no command-specific verdict exists.
fn summary_status(code: u8) -> &'static str {
    match code {
        0 => "pass",
        1 => "fail",
        2 => "refused",
        3 => "pending",
        _ => "error",
    }
}

/// `relkit audit: pass (exit 0, 12.3s)`: the same line for every command and outcome.
pub fn summary_line(command: &str, status: &str, code: u8, seconds: f64) -> String {
    format!("relkit {command}: {status} (exit {code}, {seconds:.1}s)")
}

fn print_envelope(envelope: Value) {
    print_line(&dumps(&envelope));
}

/// One line on stdout; a closed stdout is the reader's choice, not an error of ours.
fn print_line(line: &str) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arguments: &[&str]) -> Result<Invocation, clap::Error> {
        Invocation::try_parse_from(std::iter::once("relkit").chain(arguments.iter().copied()))
    }

    fn audit(arguments: &[&str]) -> Audit {
        let invocation = parse(&[&["audit"], arguments].concat()).expect("valid arguments");
        match invocation.command {
            Some(Command::Audit(audit)) => audit,
            _ => panic!("not an audit"),
        }
    }

    #[test]
    fn every_flag_of_the_reference_parses() {
        let parsed = audit(&[
            "--root",
            "repository",
            "--remote",
            "origin",
            "--message",
            "message.txt",
            "--strict",
            "--owner",
            "--require-overlay",
            "--sandbox",
            "--no-download",
            "--json",
        ]);
        assert_eq!(parsed.root, Path::new("repository"));
        assert_eq!(
            (parsed.remote.as_str(), parsed.message.as_str()),
            ("origin", "message.txt")
        );
        assert!(parsed.strict && parsed.owner && parsed.require_overlay);
        assert!(parsed.sandbox && parsed.no_download);
        for scope in ["--history", "--staged", "--push", "--commit"] {
            assert!(parse(&["audit", scope]).is_ok(), "{scope}");
        }
    }

    #[test]
    fn every_protect_flag_of_the_reference_parses() {
        let invocation = parse(&[
            "protect",
            "install",
            "--root",
            "repository",
            "--dry-run",
            "--plan-hash",
            "abc",
            "--json",
        ])
        .expect("valid arguments");
        let Some(Command::Protect(protect)) = invocation.command else {
            panic!("not protect");
        };
        assert!(matches!(protect.action, ProtectAction::Install));
        assert_eq!(protect.root, Path::new("repository"));
        assert!(protect.dry_run && invocation.json);
        assert_eq!(protect.plan_hash, "abc");
        assert!(parse(&["protect", "check"]).is_ok());
        assert!(parse(&["protect", "uninstall"]).is_err());
        assert!(parse(&["protect", "install", "--dry"]).is_err());
    }

    #[test]
    fn update_parses_its_flags_and_keeps_the_withdrawn_ones_for_their_refusal() {
        let invocation = parse(&[
            "update",
            "--root",
            "repository",
            "--release",
            "v1.1.0",
            "--dry-run",
            "--yes",
            "--refresh-guard",
            "--init",
            "--plan-hash",
            "abc",
            "--no-download",
            "--json",
        ])
        .expect("valid arguments");
        let Some(Command::Update(arguments)) = invocation.command else {
            panic!("not update");
        };
        assert_eq!(arguments.root, Path::new("repository"));
        assert_eq!(arguments.release, "v1.1.0");
        assert!(arguments.dry_run && arguments.yes && arguments.refresh_guard && arguments.init);
        assert!(arguments.no_download && invocation.json);
        assert!(arguments.withdrawn().is_empty());
        let invocation = parse(&[
            "update",
            "--sha256",
            "00",
            "--rollback",
            "--artifact",
            "relkit.pyz",
            "--prune-backups",
            "--repository",
            "example/release-kit",
        ])
        .expect("withdrawn flags still parse");
        let Some(Command::Update(arguments)) = invocation.command else {
            panic!("not update");
        };
        assert_eq!(
            arguments.withdrawn(),
            [
                update::Withdrawn::Rollback,
                update::Withdrawn::PruneBackups,
                update::Withdrawn::Repository,
                update::Withdrawn::Artifact,
                update::Withdrawn::Sha256,
            ]
        );
        assert!(parse(&["update", "--rel", "v1"]).is_err());
    }

    #[test]
    fn a_prefix_of_a_flag_is_not_the_flag() {
        for arguments in [
            &["audit", "--stag"][..],
            &["audit", "--no-down"],
            &["audit", "--ro", "."],
            &["--vers"],
            &["--js", "audit"],
            &["aud"],
        ] {
            let error = parse(arguments).expect_err("an abbreviation must be refused");
            assert_ne!(error.kind(), ErrorKind::DisplayHelp, "{arguments:?}");
        }
    }

    #[test]
    fn scopes_exclude_each_other_but_a_repeat_is_the_same_flag() {
        let error = parse(&["audit", "--staged", "--history"]).expect_err("two scopes");
        assert_eq!(error.kind(), ErrorKind::ArgumentConflict);
        assert!(parse(&["audit", "--staged", "--staged", "--json", "--json"]).is_ok());
        assert_eq!(audit(&["--root", "a", "--root", "b"]).root, Path::new("b"));
    }

    #[test]
    fn json_is_accepted_before_and_after_the_command_and_version_only_before() {
        assert!(parse(&["--json", "audit"]).expect("before").json);
        assert!(parse(&["audit", "--json"]).expect("after").json);
        assert!(
            parse(&["--version", "--json"])
                .expect("version")
                .show_version
        );
        assert!(parse(&["audit", "--version"]).is_err());
    }

    #[test]
    fn a_withdrawn_flag_is_refused_and_never_runs_another_mode() {
        let (code, message) = refusal(&audit(&["--require-overlay", "--staged"])).expect("refused");
        assert_eq!(code, "invalid_arguments");
        assert!(message.contains("withdrawn"), "{message}");
        // The worktree audit runs, --no-download only governs provisioning, and the
        // baseline check, the owner audit and its sandbox run in the worktree; the index
        // audit runs, with them too, and so does the history audit.
        for arguments in [
            &[][..],
            &["--no-download"],
            &["--strict"],
            &["--owner", "--sandbox"],
            &["--staged", "--owner", "--strict"],
            &["--history"],
        ] {
            assert_eq!(refusal(&audit(arguments)), None, "{arguments:?}");
        }
    }

    #[test]
    fn a_rejected_invocation_is_named_by_the_command_it_spelled() {
        let spelled = |arguments: &[&str]| {
            let arguments: Vec<OsString> = arguments.iter().map(OsString::from).collect();
            spelled_command(&arguments)
        };
        assert_eq!(spelled(&["audit", "--no-such-option", "--json"]), "audit");
        assert_eq!(
            spelled(&["--json", "protect", "--bad", "check"]),
            "protect check"
        );
        assert_eq!(spelled(&["release", "plan", "v1", "--bad"]), "release plan");
        assert_eq!(spelled(&["--bad"]), "usage");
        assert_eq!(spelled(&[]), "usage");
    }

    #[test]
    fn options_end_at_a_double_dash() {
        let arguments: Vec<OsString> = ["relkit", "audit", "--", "--json"]
            .iter()
            .map(OsString::from)
            .collect();
        assert_eq!(options(&arguments), &arguments[1..2]);
    }

    #[test]
    fn the_root_is_made_absolute_without_resolving_it() {
        let directory = std::env::current_dir().expect("working directory");
        assert_eq!(absolute(Path::new(".")), directory);
        let kept = absolute(Path::new("a/./b/../c"));
        let expected: PathBuf = directory.join("a").join("b").join("..").join("c");
        assert_eq!(kept, expected);
    }

    #[test]
    fn the_summary_line_rounds_seconds_as_python_does() {
        // What CPython 3.15.2 printed for `f"{seconds:.1f}"` of each value.
        let cases = [
            (0.0, "0.0"),
            (0.04, "0.0"),
            (0.05, "0.1"),
            (0.15, "0.1"),
            (0.25, "0.2"),
            (0.35, "0.3"),
            (0.45, "0.5"),
            (1.25, "1.2"),
            (12.34, "12.3"),
            (99.95, "100.0"),
            (2.675, "2.7"),
        ];
        for (seconds, shown) in cases {
            assert_eq!(
                summary_line("audit", "pass", 0, seconds),
                format!("relkit audit: pass (exit 0, {shown}s)")
            );
        }
        assert_eq!(summary_status(2), "refused");
        assert_eq!(summary_status(5), "error");
    }

    #[test]
    fn an_interrupted_audit_exits_3_under_json_and_130_otherwise() {
        for (json, code) in [(true, 3), (false, 130)] {
            let mut report = Report::default();
            assert_eq!(exit_code(Verdict::Interrupted, json, &mut report), code);
            assert_eq!(report.errors.len(), 1, "{json}");
            assert_eq!(report.errors[0]["code"], "interrupted");
            assert_eq!(
                report.errors[0]["message"],
                "Command interrupted; inspect state before retrying"
            );
        }
        let mut report = Report::default();
        assert_eq!(exit_code(Verdict::Exit(1), false, &mut report), 1);
        assert!(report.errors.is_empty());
    }
}
