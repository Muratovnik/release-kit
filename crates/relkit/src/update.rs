//! `relkit update`: move a tree on the pin layout to another release of relkit, or
//! re-pin its guard, as one reviewed plan.
//!
//! The tree's pin `.github/relkit.pin` names the release and, for each target, its
//! archive with size and digest; the wrappers `.github/relkit` and `.github/relkit.ps1`
//! run the build it names. An update reads the release's `sha256.sum` and every
//! `relkit-<target>` archive it lists, from the release's address or from the mirror
//! `RELKIT_DOWNLOAD_URL` names, checks each against `sha256.sum`, and plans the new pin.
//! The plan is JSON with sorted keys and no spaces; `plan_sha256` is its digest, which
//! `--plan-hash` binds. Then, after `--yes` or a confirmation on a terminal, it writes the
//! pin, this relkit's wrappers and the `.gitattributes` lines that keep them LF, stages
//! exactly those paths (the sh wrapper with mode 100755), runs the new build's
//! `--version` and an audit of the tree, and rewrites the guard last with the writer of
//! `relkit protect install`, so both hooks run the new copy. A candidate that fails puts
//! the tree back as `HEAD` has it: the tree was clean, so Git holds every earlier byte.
//! Nothing is committed.
//!
//! The modes (`data.mode`):
//!
//! - `version`: the release differs from the pinned one. Only the files the update
//!   writes are re-pinned in the guard; any other guarded input the guard does not
//!   accept refuses the update, unless `--refresh-guard` is given.
//! - `refresh`: `--refresh-guard` without another release: the guard takes every
//!   guarded input of the live worktrees, each one the plan names.
//! - `current`: nothing to do.
//! - `move`: the tree is on the zipapp layout, `.github/relkit.pyz` and no pin. The update
//!   moves it to the native build once: it writes the pin and the wrappers as a version
//!   update does, removes the zipapp with `git rm`, and replaces the zipapp guard with the
//!   native one, whose hooks start no Python. Before the first change it records what a
//!   manual restore needs ([`moving`]); `docs/updates.md` gives the restore's order.
//! - `init`: `--init` in a tree on neither layout, no pin and no zipapp. The update pins
//!   relkit in it for the first time as a move does, with no zipapp to remove and no
//!   record to keep, since Git holds the tree and no hook of an earlier guard is replaced,
//!   and installs the native guard whether or not one was installed.

use std::io::{BufRead, ErrorKind, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::audit::Console;
use crate::binary_cache::{self, Staging};
use crate::canonical;
use crate::config;
use crate::delegate::{self, DOWNLOAD_URL};
use crate::engines::download::{self, Failure, Network};
use crate::engines::unpack;
use crate::fault::Fault;
use crate::git;
use crate::guard::{self, install, record::Change};
use crate::output::{Report, StageLog, VERSION};
use crate::owner;
use crate::pin::{self, Asset, Layout, Pin};
use crate::process::{self, Cancel, Options, RunError, Sink};
use crate::release::semver::Version;
use crate::storage;
use crate::wrappers::{self, Host};

/// The checksum file a release publishes beside its archives.
pub const SUMS: &str = "sha256.sum";
/// The receipt the Python implementation's `update` kept in the common Git directory.
pub const PYTHON_RECEIPT: &str = "relkit-update.json";
/// The record a move from the zipapp layout keeps in the common Git directory.
pub const MOVE_RECORD: &str = "relkit-pyz-layout/record.json";

/// The repository the release comes from, as this build names it; empty until the
/// package declares one, and then the tree's pin names it.
const BUILD_REPOSITORY: &str = match option_env!("CARGO_PKG_REPOSITORY") {
    Some(repository) => repository,
    None => "",
};
/// How long `--version` of the candidate may take.
const VERSION_TIMEOUT: Duration = Duration::from_secs(60);
/// How long the candidate's audit of the tree may take, engine downloads included.
const AUDIT_TIMEOUT: Duration = Duration::from_secs(1800);

/// What the reference says when `--json` asks for a change without `--yes`.
pub const CONFIRMATION_REQUIRED: &str = "JSON updates never prompt and require explicit --yes; \
     review `relkit update --dry-run --json` and repeat with --yes, adding --plan-hash HASH \
     to bind it to exactly that plan";

/// A flag of the reference's `update` this implementation withdrew.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Withdrawn {
    Rollback,
    PruneBackups,
    Repository,
    Artifact,
    Sha256,
}

impl Withdrawn {
    pub fn flag(self) -> &'static str {
        match self {
            Withdrawn::Rollback => "--rollback",
            Withdrawn::PruneBackups => "--prune-backups",
            Withdrawn::Repository => "--repository",
            Withdrawn::Artifact => "--artifact",
            Withdrawn::Sha256 => "--sha256",
        }
    }

    /// What does its work now.
    pub fn replacement(self) -> &'static str {
        match self {
            Withdrawn::Rollback => {
                "Git holds the previous files: before the update is committed, `git restore \
                 --source=HEAD --staged --worktree -- .github/relkit.pin .github/relkit \
                 .github/relkit.ps1 .gitattributes` puts them back, after it `git revert` \
                 does; a move from the zipapp layout also replaced the hooks, so undo it as \
                 docs/updates.md describes under \"Restoring a tree moved to the native \
                 build\""
            }
            Withdrawn::PruneBackups => {
                "update keeps no backups, since Git holds the previous files; the \
                 relkit-update-* directories an earlier release-kit left in the Git \
                 directory are yours to remove"
            }
            Withdrawn::Repository => {
                "the release comes from the repository this build names, or from a mirror: \
                 set RELKIT_DOWNLOAD_URL to it and pass --release vX.Y.Z"
            }
            Withdrawn::Artifact | Withdrawn::Sha256 => {
                "serve the release's archives and sha256.sum from a mirror, set \
                 RELKIT_DOWNLOAD_URL to it and pass --release vX.Y.Z; every archive is \
                 checked against sha256.sum"
            }
        }
    }
}

/// The refusal of the withdrawn `flags`, each with what replaced it.
pub fn withdrawn_message(flags: &[Withdrawn]) -> String {
    let named: Vec<String> = flags
        .iter()
        .map(|flag| format!("{} is withdrawn: {}", flag.flag(), flag.replacement()))
        .collect();
    named.join("; ")
}

/// One invocation of `relkit update`.
#[derive(Debug)]
pub struct Request<'a> {
    pub root: &'a Path,
    /// `--release`: the tag, with or without its `v`; empty for the latest release.
    pub release: &'a str,
    pub refresh_guard: bool,
    /// `--init`: pin relkit in a tree on neither layout.
    pub init: bool,
    pub dry_run: bool,
    pub yes: bool,
    pub plan_hash: &'a str,
    pub no_download: bool,
    pub json: bool,
    /// The withdrawn flags the invocation gave.
    pub withdrawn: &'a [Withdrawn],
}

/// What the update does to the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Version,
    Refresh,
    Current,
    Move,
    Init,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Version => "version",
            Mode::Refresh => "refresh",
            Mode::Current => "current",
            Mode::Move => "move",
            Mode::Init => "init",
        }
    }

    /// Whether the mode downloads a release and writes a pin.
    fn pins(self) -> bool {
        matches!(self, Mode::Version | Mode::Move | Mode::Init)
    }
}

/// Why the update stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stop {
    /// Exit 2: nothing was changed.
    Refused(String),
    /// Exit 1: the update was tried and undone, or could not finish.
    Failed(String),
    Interrupted,
}

fn refused(message: impl Into<String>) -> Stop {
    Stop::Refused(message.into())
}

impl From<Fault> for Stop {
    fn from(fault: Fault) -> Stop {
        match fault {
            Fault::Interrupted => Stop::Interrupted,
            other => Stop::Refused(other.to_string()),
        }
    }
}

/// Run the request, reporting into `report`, and return the exit code.
pub fn run(request: &Request, report: &mut Report) -> u8 {
    let console = Console { json: request.json };
    if !request.withdrawn.is_empty() {
        let message = withdrawn_message(request.withdrawn);
        report.error("invalid_arguments", message.as_str());
        eprintln!("relkit update: {message}");
        return 2;
    }
    if request.json && !request.dry_run && !request.yes {
        report.error("confirmation_required", CONFIRMATION_REQUIRED);
        eprintln!("relkit update: {CONFIRMATION_REQUIRED}");
        return 2;
    }
    let root = owner::resolve(request.root);
    let log = StageLog::default();
    match update(request, &root, report, console, &log) {
        Ok(code) => code,
        Err(stop) => {
            let (code, exit, message) = match stop {
                Stop::Refused(message) => ("update_error", 2, message),
                Stop::Failed(message) => ("update_error", 1, message),
                Stop::Interrupted => (
                    "interrupted",
                    if request.json { 3 } else { 130 },
                    Fault::Interrupted.to_string(),
                ),
            };
            report.error(code, message.as_str());
            eprintln!("relkit update: {message}");
            exit
        }
    }
}

/// The working tree an update runs in.
struct Tree<'a> {
    root: &'a Path,
    /// The common Git directory, where the repository's hooks and records live.
    common: PathBuf,
    cancel: &'a Cancel,
}

impl Tree<'_> {
    /// The worktree whose Git directory holds the hooks ([`install::project`]).
    fn project(&self) -> PathBuf {
        install::project(self.root, &self.common)
    }

    /// Run Git in the tree and return its standard output, refusing on a failure.
    fn git(&self, arguments: &[&str]) -> Result<Vec<u8>, Stop> {
        let output = git::run(self.root, arguments, None, self.cancel)?;
        if !output.success() {
            return Err(refused(format!(
                "git {} failed in {}: {}",
                arguments.first().copied().unwrap_or_default(),
                self.root.display(),
                output.message("no message")
            )));
        }
        Ok(output.stdout)
    }
}

fn update(
    request: &Request,
    root: &Path,
    report: &mut Report,
    console: Console,
    log: &StageLog,
) -> Result<u8, Stop> {
    let cancel = process::interrupts();
    let say = |line: &str| console.say(&format!("relkit update: {line}"));
    let tree = locate(root, cancel)?;
    let layout = pin::layout(root)?;
    if let Some(refusal) = layout_refusal(root, layout, request.init) {
        return Err(refused(refusal));
    }
    preconditions(&tree)?;
    let before = match layout {
        Layout::Pin => Before::pinned(root)?,
        Layout::Zipapp if request.refresh_guard => return Err(refused(refresh_on_zipapp(root))),
        Layout::Zipapp => {
            moving::refuse_callers(&tree)?;
            Before::zipapp(root)?
        }
        Layout::Neither => {
            init_preconditions(&tree)?;
            Before::unpinned()
        }
    };
    let source = Source::new(
        BUILD_REPOSITORY,
        &before.url,
        std::env::var_os(DOWNLOAD_URL)
            .map(|value| value.to_string_lossy().into_owned())
            .filter(|value| !value.is_empty()),
    );
    let version = selected_version(request, &before.version, &source, cancel)?;
    let mode = match &before.pin {
        None if layout == Layout::Neither => Mode::Init,
        None => Mode::Move,
        Some(pinned) if version != pinned.version => Mode::Version,
        Some(_) if request.refresh_guard => Mode::Refresh,
        Some(_) => Mode::Current,
    };
    report.data.insert("mode".into(), mode.name().into());
    let tag = format!("v{version}");
    let release = Release {
        version: version.clone(),
        url: if mode.pins() {
            source.canonical(&tag)?
        } else {
            before.url.clone()
        },
        source: source.shown(&tag),
    };
    let pinned_assets = before
        .pin
        .as_ref()
        .map(|pin| pin.assets.as_slice())
        .unwrap_or_default();

    if mode == Mode::Current {
        let plan = plan_json(&PlanParts {
            root,
            mode,
            pinned: (&before.version, &before.sha256),
            release: &release,
            assets: pinned_assets,
            files: &[],
            repinned: &[],
            guard: None,
        });
        let sha256 = canonical::fingerprint(&plan);
        report.data.insert("plan".into(), plan);
        report
            .data
            .insert("plan_sha256".into(), sha256.clone().into());
        bound(request, &sha256)?;
        report.data.insert("state".into(), "unchanged".into());
        current(root, &version, report, &say)?;
        return Ok(0);
    }

    // A hook the guard cannot be installed over refuses before anything is downloaded.
    // A first pin installs the guard whether or not one is installed.
    let installed = install::installed(root).map_err(Stop::Refused)?;
    if installed || mode == Mode::Init {
        install::check_hooks(root, &tree.project()).map_err(Stop::Refused)?;
    } else if mode == Mode::Refresh {
        return Err(refused(format!(
            "{} has no guard to refresh; install one with `relkit protect install`",
            root.display()
        )));
    }

    // The release's archives, checked, and the pin they make.
    let cache = binary_cache::root()?;
    let staging = if mode.pins() {
        Some(Staging::create(&cache)?)
    } else {
        None
    };
    let (new_pin, host_archive) = match &staging {
        Some(staging) => {
            let base = source.base(&tag);
            let network = source.network();
            let downloaded = log.stage("fetch", |_| {
                fetch(&network, &base, &source.shown(&tag), staging.path(), cancel)
            })?;
            let assets = log.stage("verify", |_| verify(&downloaded, &version))?;
            let new_pin = Pin {
                version: version.clone(),
                url: release.url.clone(),
                assets,
            };
            let asset = wrappers::select(&new_pin, &Host::current())
                .map_err(|problem| {
                    refused(format!(
                        "relkit {version} cannot be the candidate here: {problem}"
                    ))
                })?
                .clone();
            let archive = staging.path().join(&asset.file);
            (Some(new_pin), Some((asset, archive)))
        }
        None => (None, None),
    };
    let pin_text = new_pin.as_ref().map(Pin::to_text);
    let files = plan_tree(
        &tree,
        pin_text.as_deref().map(str::as_bytes),
        mode == Mode::Move,
    )?;

    let guard_plan = if installed || mode == Mode::Init {
        Some(
            install::plan_with_pin(
                root,
                cancel,
                pin_text.as_deref().map(str::as_bytes),
                &tree.project(),
            )
            .map_err(Stop::Refused)?,
        )
    } else {
        None
    };
    let written_inputs = written_inputs(&files);
    let repinned = guard_plan
        .as_ref()
        .map(|plan| repinned(&plan.changes))
        .unwrap_or_default();
    // A move records the tree and the hooks as they are, and lists what still names the
    // zipapp.
    let planned_move = match mode {
        Mode::Move => {
            let shown = |path: &Path| path.to_string_lossy().into_owned();
            let (writes, copies) = match &guard_plan {
                Some(plan) => (
                    std::iter::once(plan.guard.as_path())
                        .chain(plan.writes())
                        .map(shown)
                        .collect(),
                    plan.left_in_place.iter().map(|path| shown(path)).collect(),
                ),
                None => (Vec::new(), Vec::new()),
            };
            Some(moving::plan(
                &tree,
                tree_paths(&files, false),
                tree_paths(&files, true),
                writes,
                copies,
            )?)
        }
        _ => None,
    };
    let mut plan = plan_json(&PlanParts {
        root,
        mode,
        pinned: (&before.version, &before.sha256),
        release: &release,
        assets: new_pin
            .as_ref()
            .map(|pin| pin.assets.as_slice())
            .unwrap_or(pinned_assets),
        files: &files,
        repinned: &repinned,
        guard: guard_plan.as_ref().map(guard_json),
    });
    if let Some(planned) = &planned_move {
        plan["lists"] = planned.lists.json();
        plan["record"] = planned.record_path().to_string_lossy().into_owned().into();
    }
    let sha256 = canonical::fingerprint(&plan);
    report.data.insert("plan".into(), plan);
    report
        .data
        .insert("plan_sha256".into(), sha256.clone().into());
    report.data.insert("state".into(), "planned".into());
    show_plan(
        root,
        mode,
        &before.shown(),
        &release,
        &files,
        &repinned,
        guard_plan.as_ref(),
        &say,
    );
    // A commit-msg hook of the project's own leaves the commit guard out, as `protect
    // install` warns.
    if let Some(reason) = guard_plan
        .as_ref()
        .and_then(|plan| plan.commit.skipped.as_ref())
    {
        warn(report, "commit_guard", reason);
    }
    if let Some(planned) = &planned_move {
        for line in planned.lists.lines() {
            say(&line);
        }
        say(&format!(
            "  the move is recorded first, in {}",
            planned.record_path().display()
        ));
    }
    match mode {
        // A guard installed for the first time accepted nothing before, and the plan names
        // every input it takes.
        Mode::Version | Mode::Init if !request.refresh_guard && installed => {
            let drifted = drifted(
                guard_plan.as_ref().map_or(&[][..], |plan| &plan.changes),
                &written_inputs,
            );
            if !drifted.is_empty() {
                return Err(refused(drift_refusal(&drifted, &version, mode)));
            }
        }
        Mode::Move => {
            if let Some(plan) = &guard_plan {
                move_drift(root, plan, &written_inputs)?;
            }
        }
        _ => {}
    }
    bound(request, &sha256)?;
    if request.dry_run {
        say(&format!("apply this plan with --plan-hash {sha256}"));
        say("dry run; nothing was written");
        return Ok(0);
    }
    if !request.yes {
        confirm()?;
    }
    if cancel.requested() {
        return Err(Stop::Interrupted);
    }

    // The candidate in the cache: the checked archive of this system's build, or the
    // build the unchanged pin names.
    let entry = match (staging, host_archive) {
        (Some(staging), Some((asset, archive))) => {
            let staged = staging.extract(&archive, &asset)?;
            staging.keep(&archive, &cache, &asset);
            staging
                .publish(&staged, &cache, &asset.sha256)?
                .path()
                .to_owned()
        }
        _ => delegate::provision(root, !request.no_download).map_err(Stop::Refused)?,
    };

    let written = Written::of(&files);
    // The record of a move is written before the first change.
    let mut pending: Option<moving::Pending> = None;
    let wrote = log.stage("write", |_| {
        if let Some(planned) = &planned_move {
            pending = Some(moving::write_pending(planned)?);
        }
        write_tree(&tree, &files)
    });
    if let Some(pending) = &pending {
        report
            .data
            .insert("record".into(), shown_path(pending.path()).into());
    }
    let put_back = |stop: Stop| undo(&tree, &written, pending.as_ref(), stop);
    if let Err(stop) = wrote {
        return Err(put_back(stop));
    }
    report
        .data
        .insert("written".into(), tree_paths(&files, false).into());
    if mode == Mode::Move {
        report
            .data
            .insert("removed".into(), tree_paths(&files, true).into());
    }
    let checked = log.stage("candidate", |_| {
        candidate(&entry, root, &version, request.no_download, cancel)
    });
    if let Err(stop) = checked {
        report.data.insert("state".into(), "restored".into());
        return Err(put_back(stop));
    }

    let mut guard_data = Map::new();
    let mut outside: Option<(Vec<String>, Vec<String>)> = None;
    if let Some(planned) = &guard_plan {
        let written_guard = log.stage("guard", |_| {
            rewrite_guard(root, &tree.project(), planned, cancel)
        });
        let (paths, cache_state) = match written_guard {
            Ok(done) => done,
            Err(stop) => {
                // The plan no longer holds: nothing of the guard was written yet.
                if let Stop::Refused(message) = stop {
                    report.data.insert("state".into(), "restored".into());
                    return Err(put_back(Stop::Failed(message)));
                }
                return Err(match (stop, &pending) {
                    (Stop::Failed(message), Some(pending)) => Stop::Failed(format!(
                        "{message}; the move did not finish, and its record {} stays pending: \
                         restore the tree and the hooks as docs/updates.md describes under \
                         \"Restoring a tree moved to the native build\"",
                        pending.path().display()
                    )),
                    (stop, _) => stop,
                });
            }
        };
        let mut removed = Vec::new();
        // The zipapp guard's copy, which the native hooks no longer run, goes once the
        // record holds it: in the repository's first move.
        if planned_move.as_ref().is_some_and(moving::Planned::first) {
            for copy in &planned.left_in_place {
                match std::fs::remove_file(copy) {
                    Ok(()) => removed.push(shown_path(copy)),
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => say(&format!(
                        "{} could not be removed, and stays: {error}",
                        copy.display()
                    )),
                }
            }
            outside = Some((
                std::iter::once(shown_path(&planned.guard))
                    .chain(paths.iter().map(|path| shown_path(path)))
                    .collect(),
                removed.clone(),
            ));
        }
        guard_data.insert(
            "written".into(),
            paths
                .iter()
                .map(|path| shown_path(path))
                .collect::<Vec<_>>()
                .into(),
        );
        if mode == Mode::Move {
            guard_data.insert("removed".into(), removed.into());
        }
        guard_data.insert("cache".into(), cache_state.into());
        guard_data.insert(
            "commit_guard".into(),
            if planned.commit.skipped.is_some() {
                "skipped"
            } else {
                "installed"
            }
            .into(),
        );
    }
    if let Some(pending) = &pending {
        pending
            .finish(
                outside
                    .as_ref()
                    .map(|(written, removed)| (written.as_slice(), removed.as_slice())),
            )
            .map_err(|problem| {
                Stop::Failed(format!(
                    "the tree is moved and staged and the guard written, and the record {} \
                     could not be marked moved: {problem}",
                    pending.path().display()
                ))
            })?;
    }
    report.data.insert("state".into(), "installed".into());
    report.data.insert(
        "guard".into(),
        if guard_plan.is_some() {
            Value::Object(guard_data)
        } else {
            Value::Null
        },
    );
    match mode {
        Mode::Move => say(&format!(
            "moved {} to the native build: pinned relkit {version} in {}, wrote its wrappers \
             and removed {}; its candidate passed --version and the audit",
            root.display(),
            pin::PIN_PATH,
            pin::ZIPAPP_PATH
        )),
        Mode::Version => say(&format!(
            "pinned relkit {version} in {}; its candidate passed --version and the audit",
            pin::PIN_PATH
        )),
        Mode::Init => say(&format!(
            "pinned relkit {version} in {} of {} and wrote its wrappers; its candidate passed \
             --version and the audit",
            pin::PIN_PATH,
            root.display()
        )),
        _ => say(&format!(
            "relkit {version} stays pinned; its candidate passed --version and the audit"
        )),
    }
    match &guard_plan {
        Some(plan) => {
            say(&format!(
                "{} the guard: {} {} with relkit {}",
                if installed { "rewrote" } else { "installed" },
                hooks_run(plan, "run", "runs"),
                plan.commit.copy.display(),
                plan.pin.version
            ));
            if let Some(reason) = &plan.commit.skipped {
                say(&format!("commit guard not installed: {reason}"));
            }
        }
        None => {
            say("no guard is installed, so none was written; `relkit protect install` installs one")
        }
    }
    if let Some(pending) = &pending {
        say(&format!(
            "recorded the move in {}; docs/updates.md says how to restore the tree and the \
             hooks from it",
            pending.path().display()
        ));
    }
    if files.is_empty() {
        say("no file of the tree changed, so there is nothing to commit");
    } else {
        say("review the staged change with `git diff --cached`, then commit it");
    }
    Ok(0)
}

/// What the tree runs before the update: the pin, or the zipapp a move replaces.
struct Before {
    /// `None` on the zipapp layout.
    pin: Option<Pin>,
    /// The version it runs; empty for a zipapp that declares none.
    version: String,
    /// The digest of the pin, or of the zipapp.
    sha256: String,
    /// The address the pin names; for a zipapp, its release's address when its build
    /// metadata names the repository, else empty.
    url: String,
}

impl Before {
    fn pinned(root: &Path) -> Result<Before, Stop> {
        let path = path_in(root, pin::PIN_PATH);
        let bytes = std::fs::read(&path)
            .map_err(|error| refused(format!("{}: {error}", path.display())))?;
        let pinned = pin::parse(&bytes).map_err(|error| {
            refused(format!(
                "{} is not a pin relkit reads: {error}",
                pin::PIN_PATH
            ))
        })?;
        Ok(Before {
            version: pinned.version.clone(),
            sha256: hex_digest(&bytes),
            url: pinned.url.clone(),
            pin: Some(pinned),
        })
    }

    fn zipapp(root: &Path) -> Result<Before, Stop> {
        let path = path_in(root, pin::ZIPAPP_PATH);
        let bytes = std::fs::read(&path)
            .map_err(|error| refused(format!("{}: {error}", path.display())))?;
        let version = guard::distribution::version(&bytes).unwrap_or_default();
        // The release the zipapp's own update would download from, which the native build
        // is published beside, when its builder recorded it.
        let url = guard::distribution::repository(&bytes)
            .map(|repository| {
                format!("https://github.com/{repository}/releases/download/v{version}")
            })
            .unwrap_or_default();
        Ok(Before {
            pin: None,
            version,
            sha256: hex_digest(&bytes),
            url,
        })
    }

    /// A tree on neither layout, which runs no relkit of its own.
    fn unpinned() -> Before {
        Before {
            pin: None,
            version: String::new(),
            sha256: String::new(),
            url: String::new(),
        }
    }

    /// What the plan says the tree runs now.
    fn shown(&self) -> String {
        match (&self.pin, self.version.as_str()) {
            (Some(_), version) => version.to_owned(),
            (None, _) if self.sha256.is_empty() => "none".to_owned(),
            (None, "") => format!("of no declared version in {}", pin::ZIPAPP_PATH),
            (None, version) => format!("{version} in {}", pin::ZIPAPP_PATH),
        }
    }
}

/// The refusal of a tree whose layout the request does not fit, naming the mode that
/// does: a tree on neither layout runs no update but `--init`, which pins it, and
/// `--init` refuses a tree that has a pin or a zipapp. It comes before every other
/// refusal: the remedies those name end in running `relkit update` again, which would
/// refuse again for the layout.
fn layout_refusal(root: &Path, layout: Layout, init: bool) -> Option<String> {
    match (layout, init) {
        (Layout::Neither, false) => Some(format!(
            "{}; pin relkit in it with {}",
            guard::native::not_set_up(root),
            guard::native::INIT
        )),
        (Layout::Pin, true) => Some(format!(
            "{} has {} already, so --init does not apply; `relkit update` without --init \
             moves the pin to another release or re-pins the guard",
            root.display(),
            pin::PIN_PATH
        )),
        (Layout::Zipapp, true) => Some(format!(
            "{} is on the zipapp layout ({} and no {}), so --init does not apply; \
             `relkit update` without --init moves it to the native build",
            root.display(),
            pin::ZIPAPP_PATH,
            pin::PIN_PATH
        )),
        _ => None,
    }
}

/// Refuse a first pin, before the release is looked up, where its guard could not be
/// written: a tree without the policy the guard and the candidate's audit read, and a
/// repository whose installed guard is the zipapp guard, which a first pin would replace
/// without the record a move keeps for its restore. A hook of neither guard is left to
/// [`install::check_hooks`], which names it.
fn init_preconditions(tree: &Tree) -> Result<(), Stop> {
    config::load(tree.root).map_err(|error| refused(error.to_string()))?;
    let pre_push = tree.common.join("hooks").join("pre-push");
    let zipapp_guard = std::fs::read(&pre_push).is_ok_and(|bytes| {
        String::from_utf8_lossy(&bytes).contains(guard::MARKER)
            && bytes != guard::native::PRE_PUSH.as_bytes()
    });
    if zipapp_guard && !guard::native_installed(tree.root) {
        return Err(refused(format!(
            "the guard installed at {} is the zipapp guard, which a first pin would replace \
             with the native one without keeping what a restore needs; move a worktree on \
             the zipapp layout to the native build with `relkit update` there first, which \
             records it, then run {init} here again; or, when no worktree is on the zipapp \
             layout any more, move that pre-push hook aside, which leaves the repository \
             unguarded until {init} installs the native guard",
            pre_push.display(),
            init = guard::native::INIT
        )));
    }
    Ok(())
}

/// The refusal of `--refresh-guard` in a tree on the zipapp layout, which names both
/// commands that do apply there. Under the native guard, a branch from before the move,
/// the zipapp's own refresh would write the zipapp guard over the native one of every
/// worktree, so the refresh from a tree on the pin layout takes its place, and for a
/// missing or damaged piece of that guard the installation from such a tree.
fn refresh_on_zipapp(root: &Path) -> String {
    let tree = format!(
        "{} is on the zipapp layout ({} and no {})",
        root.display(),
        pin::ZIPAPP_PATH,
        pin::PIN_PATH
    );
    if let Some(damage) = guard::native_damage(root, Layout::Zipapp) {
        return format!(
            "{tree}, and the installed guard is the native one; the native guard {damage}"
        );
    }
    if guard::native_installed(root) {
        return format!(
            "{tree}, and the installed guard is the native one; re-pin it with {}, which \
             re-pins this tree too, or move this tree to the native build with `relkit update` \
             without --refresh-guard",
            guard::native::REFRESH_ON_PIN
        );
    }
    format!(
        "{tree}, and --refresh-guard re-pins the native guard of a tree on the pin layout; \
         re-pin the zipapp guard with `python {} update --refresh-guard`, or move the tree to \
         the native build with `relkit update` without --refresh-guard",
        pin::ZIPAPP_PATH
    )
}

/// Refuse a move over a guard that does not accept the tree as it is. Under the native
/// guard, as an update of the version, only the files the move writes may be new to it;
/// under the zipapp guard, which the move replaces, that guard must accept the tree.
fn move_drift(root: &Path, plan: &install::Plan, written: &[(String, String)]) -> Result<(), Stop> {
    if plan.guard.join(guard::native::RECORD).is_file() {
        let drifted = drifted(&plan.changes, written);
        if drifted.is_empty() {
            return Ok(());
        }
        let named: Vec<String> = drifted
            .iter()
            .map(|(input, digest, worktrees)| {
                let carriers: Vec<String> = worktrees
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect();
                format!("{input} {} in {}", short(digest), carriers.join(", "))
            })
            .collect();
        return Err(refused(format!(
            "the guard does not accept {}; a move re-pins only the files it writes, so review \
             these, then run {}, which re-pins them too, and move this tree again",
            named.join("; "),
            guard::native::REFRESH_ON_PIN
        )));
    }
    match guard_problem(root) {
        None => Ok(()),
        // Without its record the native guard accepts nothing, and the zipapp's refresh
        // would write the zipapp guard over the native one of every worktree: the guard
        // check names the command that rewrites it from a tree on the pin layout.
        Some(problem) if guard::native_installed(root) => Err(refused(format!(
            "the native guard does not accept this tree, so the move would re-pin what it has \
             not reviewed: {problem}; then move this tree"
        ))),
        Some(problem) => Err(refused(format!(
            "the zipapp guard does not accept this tree, so the move would re-pin what it has \
             not reviewed: {problem}; review it and re-pin it with `python {} update \
             --refresh-guard`, then move the tree",
            pin::ZIPAPP_PATH
        ))),
    }
}

/// Why the installed guard does not accept the tree at `root`, as `protect check` says.
fn guard_problem(root: &Path) -> Option<String> {
    let loaded = config::load(root);
    let failure = loaded.as_ref().err().map(ToString::to_string);
    let config = match (&loaded, &failure) {
        (Ok(config), _) => Ok(config),
        (Err(_), Some(failure)) => Err(failure.as_str()),
        (Err(_), None) => unreachable!("a failed load has its message"),
    };
    guard::verify(root, config).pre_push
}

/// The paths of `files` an update writes, or with `removed` the ones it removes.
fn tree_paths(files: &[TreeFile], removed: bool) -> Vec<String> {
    files
        .iter()
        .filter(|file| (file.action == REMOVE) == removed)
        .map(|file| file.path.to_owned())
        .collect()
}

fn shown_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The tree at `root`, which must be the top of its working tree.
fn locate<'a>(root: &'a Path, cancel: &'a Cancel) -> Result<Tree<'a>, Stop> {
    let tree = Tree {
        root,
        common: PathBuf::new(),
        cancel,
    };
    let printed = tree.git(&["rev-parse", "--show-toplevel", "--git-common-dir"])?;
    let printed = String::from_utf8_lossy(&printed);
    let lines: Vec<&str> = printed.lines().collect();
    let [top, common] = lines[..] else {
        return Err(refused(format!(
            "{} is not in a Git working tree",
            root.display()
        )));
    };
    let top = owner::resolve(Path::new(top));
    if !guard::same_path(&top, root) {
        return Err(refused(format!(
            "--root {} is not the top of its working tree; pass --root {}",
            root.display(),
            top.display()
        )));
    }
    Ok(Tree {
        common: owner::resolve(&root.join(common)),
        ..tree
    })
}

/// Refuse what an update must not run over: an interrupted update of the Python
/// implementation, a move that has not finished, a tracked tree with changes.
fn preconditions(tree: &Tree) -> Result<(), Stop> {
    let receipt = tree.common.join(PYTHON_RECEIPT);
    if let Some(pending) = recorded(&receipt)?.filter(|receipt| state(receipt) == "pending") {
        // The rollback refuses a receipt of another checkout, and only a tree on the
        // zipapp layout has the zipapp that runs it: the receipt names its tree.
        let started = match pending.get("root").and_then(Value::as_str) {
            Some(root) => root.to_owned(),
            None => "the tree it was started in".to_owned(),
        };
        return Err(refused(format!(
            "an update by the Python implementation did not finish: {} is pending; recover \
             it with the release-kit that started it (`python {} update --rollback`) in \
             {started}, with that tree on the zipapp layout, before updating",
            receipt.display(),
            pin::ZIPAPP_PATH
        )));
    }
    let record = path_in(&tree.common, MOVE_RECORD);
    let moved = recorded(&record)?;
    if moved
        .as_ref()
        .is_some_and(|moved| state(moved) == "pending")
    {
        return Err(refused(format!(
            "a move to the native build did not finish: {} is pending; restore the tree and \
             the hooks it records as docs/updates.md describes under \"Restoring a tree moved \
             to the native build\", then run `relkit update` again",
            record.display()
        )));
    }
    // A moved record whose pre-push hook, which the move wrote, is not the native guard's
    // is what a restore leaves before its last step: the record no longer describes the
    // repository. A move in a repository without a guard wrote no hook.
    if let Some(moved) = moved.as_ref().filter(|moved| state(moved) == "moved") {
        let pre_push = tree.common.join("hooks").join("pre-push");
        let native = guard::native::is_pre_push(&pre_push);
        let wrote = moved["written"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|written| guard::same_path(Path::new(written), &pre_push));
        if !native && wrote {
            // A restore removes the native guard with its record once the earlier hooks are
            // back. A record that is still there beside a pre-push hook that is missing, or
            // is neither guard's, is a hook deleted or replaced in the native guard, which
            // its installation writes again.
            if let Some(damage) = guard::native_damage(tree.root, pin::layout(tree.root)?) {
                return Err(refused(format!(
                    "{} says a tree was moved to the native build, and the native guard is \
                     still installed, but the native guard {damage}, then run `relkit update` \
                     again",
                    record.display()
                )));
            }
            let directory = record.parent().unwrap_or(&tree.common);
            return Err(refused(format!(
                "{} says a tree was moved to the native build, but {} is not the native \
                 guard's hook, as a restore of the move leaves it; once the restore is \
                 checked, rename {} to {}.restored-<UTC time> as docs/updates.md describes \
                 under \"Restoring a tree moved to the native build\", then run \
                 `relkit update` again",
                record.display(),
                pre_push.display(),
                directory.display(),
                directory.file_name().unwrap_or_default().to_string_lossy()
            )));
        }
    }
    let status = tree.git(&["status", "--porcelain=v1", "-z", "--untracked-files=no"])?;
    let changed = changed_paths(&status);
    if !changed.is_empty() {
        let mut listed = changed
            .iter()
            .take(5)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        if changed.len() > 5 {
            listed.push_str(", ...");
        }
        return Err(refused(format!(
            "update requires a clean tracked tree ({} change(s) in {}: {listed}); commit or \
             restore them, nothing is stashed",
            changed.len(),
            tree.root.display()
        )));
    }
    Ok(())
}

/// The JSON record at `path`, `None` when there is none.
fn recorded(path: &Path) -> Result<Option<Value>, Stop> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(refused(format!("{}: {error}", path.display()))),
    };
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| {
        refused(format!(
            "{} is not a JSON record, so whether an update is unfinished cannot be told; \
             inspect it before updating",
            path.display()
        ))
    })?;
    Ok(Some(value))
}

/// The `state` of a record [`recorded`] read, empty when it has none.
fn state(record: &Value) -> &str {
    record
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// The paths `git status --porcelain=v1 -z` lists.
pub fn changed_paths(status: &[u8]) -> Vec<String> {
    let mut paths = Vec::new();
    let mut entries = status.split(|byte| *byte == 0);
    while let Some(entry) = entries.next() {
        if entry.len() < 4 {
            continue;
        }
        paths.push(String::from_utf8_lossy(&entry[3..]).into_owned());
        // A rename or copy is followed by the path it came from.
        if matches!(entry[0], b'R' | b'C') {
            entries.next();
        }
    }
    paths
}

/// Where the release comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// The release's repository address, `https://github.com/<owner>/<repo>`: from this
    /// build, else from the tree's pin.
    pub prefix: Option<String>,
    /// The mirror `RELKIT_DOWNLOAD_URL` names, which replaces the release's address.
    pub mirror: Option<String>,
}

impl Source {
    pub fn new(build: &str, pinned_url: &str, mirror: Option<String>) -> Source {
        let build = build.trim().trim_end_matches('/');
        let build = build.strip_suffix(".git").unwrap_or(build);
        let prefix = if build.is_empty() {
            pinned_url
                .find("/releases/download/")
                .map(|at| pinned_url[..at].to_owned())
        } else {
            Some(build.to_owned())
        };
        Source {
            prefix,
            mirror: mirror.map(|mirror| mirror.trim_end_matches('/').to_owned()),
        }
    }

    /// The address the release's files are downloaded from.
    fn base(&self, tag: &str) -> String {
        match (&self.mirror, &self.prefix) {
            (Some(mirror), _) => mirror.clone(),
            (None, Some(prefix)) => format!("{prefix}/releases/download/{tag}"),
            (None, None) => String::new(),
        }
    }

    /// The address the pin names for the release, whatever mirror served it.
    fn canonical(&self, tag: &str) -> Result<String, Stop> {
        match &self.prefix {
            Some(prefix) => Ok(format!("{prefix}/releases/download/{tag}")),
            None => Err(refused(format!(
                "the release's address cannot be told: this build names no repository and \
                 the tree has no {} whose url is a release's download address",
                pin::PIN_PATH
            ))),
        }
    }

    /// Where the files come from, as the plan and the messages name it: the mirror by
    /// its variable, never by its value, which may carry a user name and password.
    fn shown(&self, tag: &str) -> String {
        match &self.mirror {
            Some(_) => DOWNLOAD_URL.to_owned(),
            None => install::without_credentials(&self.base(tag)),
        }
    }

    /// The network the files come over: a mirror may be plain HTTP, since every archive
    /// is checked against `sha256.sum`.
    fn network(&self) -> Network {
        match self.mirror {
            Some(_) => Network::from_env().allowing_http(),
            None => Network::from_env(),
        }
    }
}

/// The release the update pins, without its `v`.
fn selected_version(
    request: &Request,
    pinned: &str,
    source: &Source,
    cancel: &Cancel,
) -> Result<String, Stop> {
    if !request.release.is_empty() {
        return parse_release(request.release);
    }
    // A first pin has no pinned release to refresh at.
    if request.refresh_guard && !request.init {
        return Ok(pinned.to_owned());
    }
    if source.mirror.is_some() {
        return Err(refused(format!(
            "{DOWNLOAD_URL} names a mirror, which has no latest release; pass --release vX.Y.Z"
        )));
    }
    let Some(prefix) = &source.prefix else {
        return Err(refused(format!(
            "the latest release cannot be found: this build names no repository and the tree \
             has no {} whose url is a release's download address; pass --release vX.Y.Z with \
             {DOWNLOAD_URL}",
            pin::PIN_PATH
        )));
    };
    if cancel.requested() {
        return Err(Stop::Interrupted);
    }
    let latest = format!("{prefix}/releases/latest");
    let shown = install::without_credentials(&latest);
    let location = Network::from_env()
        .location(&latest)
        .map_err(|failure| match failure {
            Failure::Network(error) => refused(format!(
                "could not ask {shown} for the latest release: {}",
                download::reason(&error)
            )),
            Failure::Store(error) => refused(error.to_string()),
            Failure::Interrupted => Stop::Interrupted,
        })?;
    let tag = location
        .as_deref()
        .and_then(latest_tag)
        .ok_or_else(|| refused(format!("{shown} does not redirect to a release's tag")))?;
    parse_release(&tag)
}

/// The tag a `…/releases/latest` redirect names: the last part of
/// `…/releases/tag/<tag>`.
pub fn latest_tag(location: &str) -> Option<String> {
    let (_, tag) = location.rsplit_once("/releases/tag/")?;
    let tag = tag.split(['?', '#']).next().unwrap_or_default();
    (!tag.is_empty() && !tag.contains('/')).then(|| tag.to_owned())
}

/// The version `--release` names, with or without its `v`.
fn parse_release(release: &str) -> Result<String, Stop> {
    let version = release.strip_prefix('v').unwrap_or(release);
    Version::parse(version)
        .map(|_| version.to_owned())
        .map_err(|_| refused(format!("--release {release} is not a release tag vX.Y.Z")))
}

/// What a mode `current` update says about the guard.
fn current(
    root: &Path,
    version: &str,
    report: &mut Report,
    say: &impl Fn(&str),
) -> Result<(), Stop> {
    if !install::installed(root).map_err(Stop::Refused)? {
        say(&format!(
            "relkit {version} is already pinned; no guard is installed (`relkit protect \
             install` installs one)"
        ));
        return Ok(());
    }
    match guard_problem(root) {
        None => say(&format!(
            "relkit {version} is already pinned; the guard is current"
        )),
        Some(problem) => {
            let message = format!(
                "relkit {version} is already pinned, and the guard does not accept this tree: \
                 {problem}; review it, then run `relkit update --refresh-guard`"
            );
            warn(report, "guard_not_current", &message);
            say(&message);
        }
    }
    Ok(())
}

fn warn(report: &mut Report, code: &str, message: &str) {
    let mut warning = Map::new();
    warning.insert("code".into(), code.into());
    warning.insert("message".into(), message.into());
    report.warnings.push(Value::Object(warning));
}

/// Refuse a run whose `--plan-hash` is not the plan's.
fn bound(request: &Request, sha256: &str) -> Result<(), Stop> {
    if request.plan_hash.is_empty() || request.plan_hash == sha256 {
        return Ok(());
    }
    let reviewed: String = request.plan_hash.chars().take(12).collect();
    Err(refused(format!(
        "reviewed update plan {reviewed} no longer matches the current plan {}; repeat the \
         same `relkit update --dry-run` and pass its plan_sha256 as --plan-hash",
        &sha256[..12]
    )))
}

/// Ask on the terminal; without one, refuse and name both ways on.
fn confirm() -> Result<(), Stop> {
    let no_terminal = || {
        refused(
            "nothing was changed: there is no terminal to confirm on. Run `relkit update` in a \
             terminal to review the plan and confirm it, or pass --yes after reviewing the \
             plan above (`--dry-run` previews it; add --json and --plan-hash HASH to bind \
             --yes to exactly the reviewed plan)",
        )
    };
    if !std::io::stdin().is_terminal() {
        return Err(no_terminal());
    }
    let mut stdout = std::io::stdout().lock();
    let _ = write!(stdout, "Apply these changes? [y/N] ").and_then(|()| stdout.flush());
    drop(stdout);
    let mut answer = String::new();
    match std::io::stdin().lock().read_line(&mut answer) {
        // Windows reports the NUL device as a terminal; its input ends at once.
        Ok(0) | Err(_) => Err(no_terminal()),
        Ok(_) if matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") => Ok(()),
        Ok(_) => Err(refused("cancelled; nothing was changed")),
    }
}

/// Each file `sha256.sum` lists that is a relkit archive, downloaded into `directory`.
struct Downloaded {
    /// The listed digest and the downloaded file, by archive name.
    archives: Vec<(String, String, PathBuf)>,
}

/// Download the release's `sha256.sum` from `base` and every relkit archive it lists.
fn fetch(
    network: &Network,
    base: &str,
    shown: &str,
    directory: &Path,
    cancel: &Cancel,
) -> Result<Downloaded, Stop> {
    let get = |file: &str| -> Result<PathBuf, Stop> {
        let destination = directory.join(file);
        let address = format!("{base}/{file}");
        delegate::attempts(network, &address, &destination, |_| Ok(()), cancel).map_err(
            |problem| match problem {
                None => Stop::Interrupted,
                Some(problem) => refused(format!(
                    "could not download {file} from {shown} after {} attempts: {problem}",
                    delegate::ATTEMPTS
                )),
            },
        )?;
        Ok(destination)
    };
    let sums = get(SUMS)?;
    let text = std::fs::read(&sums).map_err(|error| refused(format!("{SUMS}: {error}")))?;
    let listed = archives(&String::from_utf8_lossy(&text))
        .map_err(|problem| refused(format!("{SUMS} from {shown}: {problem}")))?;
    let mut archives = Vec::new();
    for (sha256, file) in listed {
        let path = get(&file)?;
        archives.push((file, sha256, path));
    }
    Ok(Downloaded { archives })
}

/// The relkit archives `sha256.sum` lists, as `(sha256, file)`: each `relkit-<target>`
/// `.tar.gz` or `.zip`, in the file's order. Other files it lists are not relkit's.
pub fn archives(sums: &str) -> Result<Vec<(String, String)>, String> {
    let mut archives = Vec::new();
    for (index, line) in sums.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let Some((sha256, file)) = line.split_once(' ') else {
            return Err(format!("line {} is not `<sha256> *<file>`", index + 1));
        };
        let file = file.trim_start_matches(' ').trim_start_matches('*');
        if !guard::record::is_digest(sha256) || file.is_empty() {
            return Err(format!("line {} is not `<sha256> *<file>`", index + 1));
        }
        if target_of(file).is_some() {
            archives.push((sha256.to_owned(), file.to_owned()));
        }
    }
    if archives.is_empty() {
        return Err("it lists no relkit-<target> archive".to_owned());
    }
    Ok(archives)
}

/// The target of a release archive named `relkit-<target>.tar.gz` or `.zip`, when it is
/// one of the targets the wrappers choose between: any other `relkit-*` file a release
/// lists, such as a package for another registry, is not a build to pin.
pub fn target_of(file: &str) -> Option<&str> {
    let stem = file
        .strip_suffix(".tar.gz")
        .or_else(|| file.strip_suffix(".zip"))?;
    let target = stem.strip_prefix("relkit-")?;
    wrappers::TARGETS.contains(&target).then_some(target)
}

/// Check each downloaded archive against its digest in `sha256.sum`, and make the pin's
/// assets of them, with their sizes.
fn verify(downloaded: &Downloaded, version: &str) -> Result<Vec<Asset>, Stop> {
    let mut assets = Vec::new();
    for (file, sha256, path) in &downloaded.archives {
        let observed = unpack::file_sha256(path)?;
        if observed != *sha256 {
            return Err(refused(format!(
                "{file} of relkit {version} does not match {SUMS}: it lists {sha256}, the \
                 archive has {observed}; no pin was written"
            )));
        }
        let size = std::fs::metadata(path)
            .map_err(|error| refused(format!("{}: {error}", path.display())))?
            .len();
        assets.push(Asset {
            target: target_of(file).unwrap_or_default().to_owned(),
            file: file.clone(),
            size,
            sha256: sha256.clone(),
        });
    }
    // The pin the wrappers will read must read back as these assets.
    let probe = Pin {
        version: version.to_owned(),
        url: "https://example.invalid/releases/download/v0".to_owned(),
        assets: assets.clone(),
    };
    pin::parse(probe.to_text().as_bytes())
        .map_err(|error| refused(format!("the archives {SUMS} lists make no pin: {error}")))?;
    Ok(assets)
}

/// The release a plan pins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// The address the pin names.
    pub url: String,
    /// Where the files came from: the release's address, or the mirror's variable.
    pub source: String,
}

/// One file of the tree an update writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeFile {
    /// Relative to the tree's root, with `/`.
    pub path: &'static str,
    pub bytes: Vec<u8>,
    /// Indexed with mode 100755.
    pub executable: bool,
    /// The digest in the tree now, `None` when it is not there.
    pub before: Option<String>,
    pub after: String,
    /// What the update does: `create`, `write`, `mode` when only the index mode
    /// changes, or [`REMOVE`], which a move does to the zipapp: then `after` is empty.
    pub action: &'static str,
}

/// The action of a file the update removes from the tree and the index.
pub const REMOVE: &str = "remove";

impl TreeFile {
    pub fn mode(&self) -> &'static str {
        if self.executable { "100755" } else { "100644" }
    }

    fn json(&self) -> Value {
        let removed = self.action == REMOVE;
        let mut object = Map::new();
        object.insert("path".into(), self.path.into());
        object.insert("action".into(), self.action.into());
        object.insert("before_sha256".into(), self.before.clone().into());
        object.insert(
            "after_sha256".into(),
            if removed {
                Value::Null
            } else {
                self.after.clone().into()
            },
        );
        object.insert(
            "mode".into(),
            if removed {
                Value::Null
            } else {
                self.mode().into()
            },
        );
        Value::Object(object)
    }
}

/// The files of the tree the update changes: the pin `pin`, when it writes one, this
/// relkit's wrappers and `.gitattributes` ending with the lines that keep them LF, and,
/// for a move (`zipapp`), the zipapp it removes.
fn plan_tree(tree: &Tree, pin: Option<&[u8]>, zipapp: bool) -> Result<Vec<TreeFile>, Stop> {
    let mut wanted: Vec<(&'static str, Vec<u8>, bool)> = Vec::new();
    if let Some(pin) = pin {
        wanted.push((pin::PIN_PATH, pin.to_vec(), false));
    }
    for wrapper in wrappers::ALL {
        wanted.push((
            wrapper.path,
            wrapper.text.as_bytes().to_vec(),
            wrapper.executable,
        ));
    }
    let attributes = path_in(tree.root, wrappers::GITATTRIBUTES);
    let existing = match read_optional(&attributes)? {
        Some(bytes) => String::from_utf8(bytes)
            .map_err(|_| refused(format!("{} is not UTF-8 text", wrappers::GITATTRIBUTES)))?,
        None => String::new(),
    };
    let attributes_text = wrappers::with_attributes(&existing).unwrap_or(existing);
    wanted.push((wrappers::GITATTRIBUTES, attributes_text.into_bytes(), false));

    let mut arguments = vec!["ls-files", "-s", "-z", "--"];
    arguments.extend(wanted.iter().map(|(path, _, _)| *path));
    let listed = tree.git(&arguments)?;
    let modes = index_modes(&listed);
    let mut files = Vec::new();
    for (path, bytes, executable) in wanted {
        let before = read_optional(&path_in(tree.root, path))?.map(|bytes| hex_digest(&bytes));
        let indexed = modes
            .iter()
            .find(|(known, _)| known == path)
            .map(|(_, mode)| mode.as_str());
        let after = hex_digest(&bytes);
        let wanted_mode = if executable { "100755" } else { "100644" };
        let action = match (&before, indexed) {
            (None, _) => "create",
            (Some(_), None) => {
                return Err(refused(format!(
                    "{path} is in the tree but not tracked; commit it or move it aside, then \
                     retry"
                )));
            }
            (Some(before), _) if *before != after => "write",
            (Some(_), Some(mode)) if mode != wanted_mode => "mode",
            _ => continue,
        };
        files.push(TreeFile {
            path,
            bytes,
            executable,
            before,
            after,
            action,
        });
    }
    if zipapp {
        let before =
            read_optional(&path_in(tree.root, pin::ZIPAPP_PATH))?.map(|bytes| hex_digest(&bytes));
        files.push(TreeFile {
            path: pin::ZIPAPP_PATH,
            bytes: Vec::new(),
            executable: false,
            before,
            after: String::new(),
            action: REMOVE,
        });
    }
    Ok(files)
}

/// The mode of each entry `git ls-files -s -z` lists, by path.
pub fn index_modes(listed: &[u8]) -> Vec<(String, String)> {
    listed
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let entry = String::from_utf8_lossy(entry);
            let (head, path) = entry.split_once('\t')?;
            let mode = head.split(' ').next()?;
            Some((path.to_owned(), mode.to_owned()))
        })
        .collect()
}

/// The guarded inputs among the files an update writes, with the digest it writes.
fn written_inputs(files: &[TreeFile]) -> Vec<(String, String)> {
    files
        .iter()
        .filter(|file| file.path != wrappers::GITATTRIBUTES && file.action != REMOVE)
        .map(|file| (file.path.to_owned(), file.after.clone()))
        .collect()
}

/// One guarded input whose set of accepted digests changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repinned {
    pub input: String,
    /// The digests it gains, each with the worktrees that carry it.
    pub added: Vec<(String, Vec<PathBuf>)>,
    /// The digests it loses: no live worktree carries them any more.
    pub dropped: Vec<String>,
}

/// The inputs whose set gains a digest, from what a new record changes. An input that
/// only loses digests is not re-pinned: the guard accepts nothing new for it.
pub fn repinned(changes: &[Change]) -> Vec<Repinned> {
    let mut repinned: Vec<Repinned> = Vec::new();
    for change in changes {
        let (input, added) = match change {
            Change::Added {
                input,
                digest,
                worktrees,
                ..
            } => (input, Some((digest.clone(), worktrees.clone()))),
            Change::Dropped { input, .. } => (input, None),
        };
        let entry = match repinned.iter_mut().position(|known| known.input == *input) {
            Some(index) => &mut repinned[index],
            None => {
                repinned.push(Repinned {
                    input: input.clone(),
                    added: Vec::new(),
                    dropped: Vec::new(),
                });
                repinned.last_mut().expect("just pushed")
            }
        };
        match (added, change) {
            (Some(added), _) => entry.added.push(added),
            (None, Change::Dropped { digest, .. }) => entry.dropped.push(digest.clone()),
            (None, Change::Added { .. }) => {}
        }
    }
    repinned.retain(|entry| !entry.added.is_empty());
    repinned
}

/// The digests a new record would accept that the update does not write itself: each
/// `(input, digest, worktrees)` whose input and digest are not among `written`.
pub fn drifted(
    changes: &[Change],
    written: &[(String, String)],
) -> Vec<(String, String, Vec<PathBuf>)> {
    changes
        .iter()
        .filter_map(|change| match change {
            Change::Added {
                input,
                digest,
                worktrees,
                ..
            } if !written
                .iter()
                .any(|(path, after)| path == input && after == digest) =>
            {
                Some((input.clone(), digest.clone(), worktrees.clone()))
            }
            _ => None,
        })
        .collect()
}

/// The refusal of an update of the version, or of a first pin (`mode`), over guarded
/// inputs the guard does not accept.
fn drift_refusal(drifted: &[(String, String, Vec<PathBuf>)], version: &str, mode: Mode) -> String {
    let named: Vec<String> = drifted
        .iter()
        .map(|(input, digest, worktrees)| {
            let carriers: Vec<String> = worktrees
                .iter()
                .map(|path| path.display().to_string())
                .collect();
            format!("{input} {} in {}", short(digest), carriers.join(", "))
        })
        .collect();
    let (update, flag) = match mode {
        Mode::Init => ("a first pin", " --init"),
        _ => ("an update of the version", ""),
    };
    format!(
        "the guard does not accept {}; {update} re-pins only the files it writes, so review \
         these, then run `relkit update --release v{version}{flag} --refresh-guard`, which \
         re-pins them too",
        named.join("; ")
    )
}

/// The parts of a plan.
pub struct PlanParts<'a> {
    pub root: &'a Path,
    pub mode: Mode,
    /// The version the tree pins now and the digest of its pin.
    pub pinned: (&'a str, &'a str),
    pub release: &'a Release,
    pub assets: &'a [Asset],
    pub files: &'a [TreeFile],
    pub repinned: &'a [Repinned],
    /// What the guard's rewrite writes, `None` when no guard is installed.
    pub guard: Option<Value>,
}

/// The plan as `--json` reports it and `plan_sha256` is taken over.
pub fn plan_json(parts: &PlanParts) -> Value {
    let mut plan = Map::new();
    plan.insert("schema".into(), 1.into());
    plan.insert("tool_version".into(), VERSION.into());
    plan.insert(
        "root".into(),
        parts.root.to_string_lossy().into_owned().into(),
    );
    plan.insert("mode".into(), parts.mode.name().into());
    let mut pinned = Map::new();
    // A zipapp that declares no version has none to name.
    pinned.insert(
        "version".into(),
        Some(parts.pinned.0)
            .filter(|version| !version.is_empty())
            .into(),
    );
    // A tree pinned for the first time has neither a pin nor a zipapp to digest.
    pinned.insert(
        "sha256".into(),
        Some(parts.pinned.1)
            .filter(|digest| !digest.is_empty())
            .into(),
    );
    plan.insert("pinned".into(), Value::Object(pinned));
    let mut release = Map::new();
    release.insert("version".into(), parts.release.version.clone().into());
    release.insert("url".into(), parts.release.url.clone().into());
    release.insert("source".into(), parts.release.source.clone().into());
    release.insert(
        "assets".into(),
        parts
            .assets
            .iter()
            .map(|asset| {
                let mut object = Map::new();
                object.insert("target".into(), asset.target.clone().into());
                object.insert("file".into(), asset.file.clone().into());
                object.insert("size".into(), asset.size.into());
                object.insert("sha256".into(), asset.sha256.clone().into());
                Value::Object(object)
            })
            .collect::<Vec<_>>()
            .into(),
    );
    plan.insert("release".into(), Value::Object(release));
    plan.insert(
        "files".into(),
        parts
            .files
            .iter()
            .map(TreeFile::json)
            .collect::<Vec<_>>()
            .into(),
    );
    plan.insert(
        "repinned".into(),
        parts
            .repinned
            .iter()
            .map(|entry| {
                let mut object = Map::new();
                object.insert("input".into(), entry.input.clone().into());
                object.insert(
                    "added".into(),
                    entry
                        .added
                        .iter()
                        .map(|(digest, worktrees)| {
                            let mut added = Map::new();
                            added.insert("digest".into(), digest.clone().into());
                            added.insert(
                                "worktrees".into(),
                                worktrees
                                    .iter()
                                    .map(|path| path.to_string_lossy().into_owned())
                                    .collect::<Vec<_>>()
                                    .into(),
                            );
                            Value::Object(added)
                        })
                        .collect::<Vec<_>>()
                        .into(),
                );
                object.insert("dropped".into(), entry.dropped.clone().into());
                Value::Object(object)
            })
            .collect::<Vec<_>>()
            .into(),
    );
    plan.insert("guard".into(), parts.guard.clone().unwrap_or(Value::Null));
    Value::Object(plan)
}

/// What the guard's rewrite plans, as the plan of `protect install` reports it, without
/// the tree's files, which the update's own plan lists.
fn guard_json(plan: &install::Plan) -> Value {
    let mut json = plan.json.clone();
    if let Value::Object(object) = &mut json {
        object.remove("tree");
        object.remove("plan_sha256");
        object.remove("root");
    }
    json
}

/// The hooks that run the guard's copy once `plan` is written, followed by `plural` or
/// `singular`: both, or the pre-push hook alone when the commit guard is left out.
fn hooks_run(plan: &install::Plan, plural: &str, singular: &str) -> String {
    match plan.commit.skipped {
        None => format!("both hooks {plural}"),
        Some(_) => format!("the pre-push hook {singular}"),
    }
}

#[allow(clippy::too_many_arguments)]
fn show_plan(
    root: &Path,
    mode: Mode,
    pinned: &str,
    release: &Release,
    files: &[TreeFile],
    repinned: &[Repinned],
    guard_plan: Option<&install::Plan>,
    say: &impl Fn(&str),
) {
    say(&format!("plan for {}: {}", root.display(), mode.name()));
    say(&format!(
        "  relkit {pinned} -> {} (from {})",
        release.version, release.source
    ));
    for file in files {
        let before = file.before.as_deref().map_or("none".to_owned(), |digest| {
            format!("sha256:{}", short(digest))
        });
        if file.action == REMOVE {
            say(&format!(
                "  {} {}: {before} -> none",
                file.action, file.path
            ));
            continue;
        }
        say(&format!(
            "  {} {}: {before} -> sha256:{}, mode {}",
            file.action,
            file.path,
            short(&file.after),
            file.mode()
        ));
    }
    if files.is_empty() {
        say("  no file of the tree changes");
    }
    for entry in repinned {
        let dropped: Vec<String> = entry.dropped.iter().map(|digest| short(digest)).collect();
        let added: Vec<String> = entry
            .added
            .iter()
            .map(|(digest, worktrees)| {
                let carriers: Vec<String> = worktrees
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect();
                format!("{} (in {})", short(digest), carriers.join(", "))
            })
            .collect();
        say(&format!(
            "  re-pinned in the guard: {}: {} -> {}",
            entry.input,
            if dropped.is_empty() {
                "none".to_owned()
            } else {
                dropped.join(", ")
            },
            added.join(", ")
        ));
    }
    match guard_plan {
        Some(plan) => {
            let writes = plan.writes();
            let guard_writes: Vec<String> = writes
                .iter()
                .filter(|path| {
                    path.starts_with(&plan.guard)
                        || **path == plan.hook
                        || **path == plan.commit.path
                })
                .map(|path| path.display().to_string())
                .collect();
            if guard_writes.is_empty() {
                say("  the guard stays as it is");
            } else {
                say(&format!("  the guard: writes {}", guard_writes.join(", ")));
            }
            say(&format!(
                "  {} relkit {} as {} pins it",
                hooks_run(plan, "then run", "then runs"),
                plan.pin.version,
                plan.guard.join(guard::native::PIN).display()
            ));
            if let Some(reason) = &plan.commit.skipped {
                say(&format!("  commit guard not installed: {reason}"));
            }
        }
        None => say("  no guard is installed; none is written"),
    }
}

/// The paths an update wrote, for putting them back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Written {
    /// Paths `HEAD` has, written or given another index mode.
    pub existing: Vec<&'static str>,
    /// Paths the update created.
    pub created: Vec<&'static str>,
}

impl Written {
    pub fn of(files: &[TreeFile]) -> Written {
        let mut written = Written::default();
        for file in files {
            if file.action == "create" {
                written.created.push(file.path);
            } else {
                written.existing.push(file.path);
            }
        }
        written
    }

    fn paths(&self) -> Vec<&'static str> {
        self.existing.iter().chain(&self.created).copied().collect()
    }
}

/// Write the planned files, check that Git keeps the wrappers and the pin LF, and stage
/// exactly those files, the sh wrapper with mode 100755; remove the ones a move removes
/// with `git rm`.
fn write_tree(tree: &Tree, files: &[TreeFile]) -> Result<(), Stop> {
    for file in files
        .iter()
        .filter(|file| file.action != "mode" && file.action != REMOVE)
    {
        let path = path_in(tree.root, file.path);
        match wrappers::ALL
            .iter()
            .find(|wrapper| wrapper.path == file.path)
        {
            Some(wrapper) => wrapper.write(&path)?,
            None => write_file(&path, &file.bytes)?,
        }
    }
    wrappers::check_attributes(tree.root, tree.cancel)?;
    let executable: Vec<&str> = files
        .iter()
        .filter(|file| file.executable)
        .map(|file| file.path)
        .collect();
    let plain: Vec<&str> = files
        .iter()
        .filter(|file| !file.executable && file.action != REMOVE)
        .map(|file| file.path)
        .collect();
    let removed: Vec<&str> = files
        .iter()
        .filter(|file| file.action == REMOVE)
        .map(|file| file.path)
        .collect();
    for (flags, paths) in [
        (&["add", "--chmod=+x", "--"][..], executable),
        (&["add", "--"][..], plain),
        (&["rm", "--quiet", "--"][..], removed),
    ] {
        if paths.is_empty() {
            continue;
        }
        let arguments: Vec<&str> = flags.iter().copied().chain(paths).collect();
        tree.git(&arguments)?;
    }
    Ok(())
}

/// Put back what the update wrote after `stop`, and say whether it could. A move's
/// record, `pending`, is taken back with the tree; it stays when the tree cannot be put
/// back, since then a restore needs it.
fn undo(tree: &Tree, written: &Written, pending: Option<&moving::Pending>, stop: Stop) -> Stop {
    let (message, interrupted) = match stop {
        Stop::Refused(message) | Stop::Failed(message) => (message, false),
        Stop::Interrupted => (Fault::Interrupted.to_string(), true),
    };
    let paths = written.paths().join(" ");
    let restored = restore(tree.root, written, tree.cancel);
    let message = match (&restored, pending) {
        (Ok(()), Some(pending)) => match pending.discard() {
            Ok(()) => message,
            Err(problem) => format!(
                "{message}; the record {} could not be taken back ({problem}): remove it once \
                 the tree is as HEAD has it",
                pending.path().display()
            ),
        },
        (Err(_), Some(pending)) => format!(
            "{message}; the record {} stays pending for the restore",
            pending.path().display()
        ),
        (_, None) => message,
    };
    match restored {
        Ok(()) if interrupted => Stop::Interrupted,
        // A refresh writes no file of the tree, so there is nothing to put back.
        Ok(()) if paths.is_empty() => {
            Stop::Failed(format!("{message}; no file of the tree was written"))
        }
        Ok(()) => Stop::Failed(format!(
            "{message}; the tree is restored as HEAD has it ({paths})"
        )),
        Err(problem) => Stop::Failed(format!(
            "{message}; the tree could not be restored: {problem}; restore it with `git \
             restore --source=HEAD --staged --worktree -- {}` and remove {}",
            written.existing.join(" "),
            if written.created.is_empty() {
                "nothing else".to_owned()
            } else {
                written.created.join(" ")
            }
        )),
    }
}

/// Put the tree at `root` back as `HEAD` has it for every path of `written`: the paths
/// `HEAD` has from `HEAD`, in the index and the worktree, the created ones out of both.
pub fn restore(root: &Path, written: &Written, cancel: &Cancel) -> Result<(), String> {
    // Restoring is what a stop asks for, so it is not itself stopped.
    let _ = cancel;
    let unstoppable = Cancel::new();
    let run = |arguments: Vec<&str>| -> Result<(), String> {
        let output =
            git::run(root, &arguments, None, &unstoppable).map_err(|fault| fault.to_string())?;
        if output.success() {
            Ok(())
        } else {
            Err(format!(
                "git {} failed: {}",
                arguments.first().copied().unwrap_or_default(),
                output.message("no message")
            ))
        }
    };
    if !written.existing.is_empty() {
        let mut arguments = vec!["restore", "--source=HEAD", "--staged", "--worktree", "--"];
        arguments.extend(written.existing.iter().copied());
        run(arguments)?;
    }
    if !written.created.is_empty() {
        let mut arguments = vec!["rm", "--cached", "--quiet", "--ignore-unmatch", "--"];
        arguments.extend(written.created.iter().copied());
        run(arguments)?;
        for path in &written.created {
            match std::fs::remove_file(path_in(root, path)) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(format!("{path}: {error}")),
            }
        }
    }
    Ok(())
}

/// Run the candidate `entry`: its `--version` must name `version`, and its audit of the
/// tree, without the owner policy and as JSON, must pass.
fn candidate(
    entry: &Path,
    root: &Path,
    version: &str,
    no_download: bool,
    cancel: &Cancel,
) -> Result<(), Stop> {
    let mut command = Command::new(entry);
    command.arg("--version").current_dir(root);
    let finished = run_candidate(command, VERSION_TIMEOUT, Sink::Capture, cancel)?;
    let printed = String::from_utf8_lossy(&finished.stdout);
    let first = printed.lines().next().unwrap_or_default().trim();
    let expected = format!("release-kit {version}");
    if !finished.success() || !(first == expected || first.starts_with(&format!("{expected} "))) {
        return Err(Stop::Failed(format!(
            "the candidate reports `{first}`, not {expected}"
        )));
    }
    let mut command = Command::new(entry);
    command.arg("audit").arg("--root").arg(root).arg("--json");
    if no_download {
        command.arg("--no-download");
    }
    command.current_dir(root);
    let finished = run_candidate(command, AUDIT_TIMEOUT, Sink::Stderr, cancel)?;
    let verdict = audit_verdict(&finished.stdout, finished.returncode(), version);
    verdict.map_err(Stop::Failed)
}

/// Whether the candidate's audit envelope says the tree passed, as the reference's
/// candidate check reads it: exit 0, status `ok`, the audit command of `version`.
pub fn audit_verdict(stdout: &[u8], code: i64, version: &str) -> Result<(), String> {
    let value: Value = serde_json::from_slice(stdout)
        .map_err(|_| format!("the candidate's audit exited {code} without a JSON result"))?;
    let reason = || {
        value
            .get("errors")
            .and_then(Value::as_array)
            .and_then(|errors| errors.first())
            .and_then(|error| error.get("message"))
            .and_then(Value::as_str)
            .map(|message| format!(": {message}"))
            .unwrap_or_default()
    };
    if value.get("tool_version").and_then(Value::as_str) != Some(version)
        || value.get("command") != Some(&Value::from(vec!["audit"]))
    {
        return Err(
            "the candidate's audit returned a result of another command or version".to_owned(),
        );
    }
    if code != 0 || value.get("status").and_then(Value::as_str) != Some("ok") {
        let status = value
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("no status");
        return Err(format!(
            "the candidate's audit of the tree exited {code} ({status}){}",
            reason()
        ));
    }
    Ok(())
}

fn run_candidate(
    command: Command,
    timeout: Duration,
    stderr: Sink,
    cancel: &Cancel,
) -> Result<process::Finished, Stop> {
    let mut options = Options::capture(timeout, cancel);
    options.stderr = stderr;
    process::run(command, options).map_err(|error| match error {
        RunError::Interrupted => Stop::Interrupted,
        RunError::TimedOut => Stop::Failed(format!(
            "the candidate did not finish within {}s",
            timeout.as_secs()
        )),
        RunError::Spawn(error) | RunError::Io(error) => {
            Stop::Failed(format!("the candidate could not run: {error}"))
        }
        RunError::CleanupUnconfirmed(message) => Stop::Failed(message),
    })
}

/// Rewrite the guard with the writer of `protect install`, after the plan of the tree as
/// it is now writes the record `planned` reviewed. Returns the files written and the
/// state of the cache entry the copy runs. A plan that no longer holds is a refusal:
/// nothing of the guard was written.
fn rewrite_guard(
    root: &Path,
    project: &Path,
    planned: &install::Plan,
    cancel: &Cancel,
) -> Result<(Vec<PathBuf>, &'static str), Stop> {
    let fresh = install::plan_with_pin(root, cancel, None, project).map_err(Stop::Refused)?;
    let record = |plan: &install::Plan| plan.json["guard"]["record"]["after_sha256"].clone();
    if record(&fresh) != record(planned)
        || fresh.json["commit_guard"]["status"] != planned.json["commit_guard"]["status"]
    {
        return Err(refused(
            "the guard's record would differ from the reviewed plan: a guarded input or a \
             worktree changed during the update; run `relkit update` again",
        ));
    }
    let written = install::apply(&fresh, cancel).map_err(|message| {
        Stop::Failed(format!(
            "the tree is written and staged, and the guard could not be written: {message}; \
             run `relkit protect install` to finish it"
        ))
    })?;
    let state = match install::warm(&fresh, cancel) {
        install::Warmed::Present(_) => "present",
        install::Warmed::Placed(_) => "placed",
        install::Warmed::Failed(_) => "failed",
    };
    Ok((written, state))
}

/// Write `bytes` to `path` whole or not at all: a new file beside it takes the name.
fn write_file(path: &Path, bytes: &[u8]) -> Result<(), Stop> {
    let failed = |error: std::io::Error| refused(format!("{}: {error}", path.display()));
    let directory = path.parent().expect("a tree file has a directory");
    std::fs::create_dir_all(directory).map_err(failed)?;
    let (staged, mut file) =
        storage::make_unique_file(directory, ".relkit-update-", ".tmp").map_err(failed)?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            drop(file);
            std::fs::rename(&staged, path)
        });
    if let Err(error) = written {
        let _ = std::fs::remove_file(&staged);
        return Err(failed(error));
    }
    Ok(())
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, Stop> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(refused(format!("{}: {error}", path.display()))),
    }
}

/// A path below `root` from its repository-relative spelling with `/`.
fn path_in(root: &Path, relative: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in relative.split('/').filter(|part| !part.is_empty()) {
        path.push(part);
    }
    path
}

fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn short(digest: &str) -> String {
    digest.chars().take(12).collect()
}

mod moving;

/// The zipapp each moved tree had, which the guard keeps for the branches from before.
pub(crate) use moving::moved_zipapps;

#[cfg(test)]
mod tests;
