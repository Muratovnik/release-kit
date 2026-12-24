//! The history audit (`audit.history_failures`): every commit, blob, path name, ref name
//! and annotated tag the publishable refs reach, judged by the policy's rules, or only
//! those one push publishes.
//!
//! Reading and judging every historical blob is the longest stage and needs nothing the
//! others produce, while they mostly wait on Git, so it runs on its own thread and is
//! collected last; its blobs are judged on the rayon pool, a bounded piece at a time.
//! The content search over whole trees runs a few Git processes at once, and only for the
//! paths of a blob that holds a line the rules refuse, which that reading tells it.
//!
//! The owner policy's findings in history the remote already holds are taken by
//! [`PublishedFindings`] where they are found, by object, instead of failing.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};

use rayon::prelude::*;
use regex::bytes::{Regex, RegexBuilder};

use super::payload::{self, Checks, Details};
use super::published::{Published, PublishedFindings};
use super::push::{PushScope, is_object_id, object_types};
use super::scan::ExposureScan;
use super::{EXTERNAL_REPOSITORY, OWNER_PRIVACY_KINDS};
use crate::audit::{HistoryOutcome, HistoryScan};
use crate::fault::Fault;
use crate::git;
use crate::owner::Policy;
use crate::process::Cancel;
use crate::rules::{self, TextOptions};
use crate::text::decode::decode_text;
use crate::text::paths::symlink_target_escapes;
use crate::text::pystr::{split_whitespace, splitlines, strip};

/// The publishable history: `HEAD`, branches, remote-tracking refs, tags and the refs
/// hosts keep for pull requests, merge requests, reviews and notes.
pub const HISTORY_REFS: [&str; 8] = [
    "HEAD",
    "--branches",
    "--remotes",
    "--tags",
    "--glob=refs/pull/*",
    "--glob=refs/merge-requests/*",
    "--glob=refs/changes/*",
    "--glob=refs/notes/*",
];

/// The revisions one push publishes, or the whole publishable history.
fn selected(scope: Option<&PushScope>) -> Vec<String> {
    match scope {
        Some(scope) => scope.revisions.clone(),
        None => HISTORY_REFS.map(str::to_owned).into(),
    }
}

/// The refs whose names and objects a public remote can expose.
const PUBLIC_REF_PREFIXES: [&str; 8] = [
    "refs/heads",
    "refs/remotes",
    "refs/tags",
    "refs/pull",
    "refs/merge-requests",
    "refs/changes",
    "refs/notes",
    "refs/replace",
];

/// The kinds a commit message, a commit header and an annotated tag are judged by.
const MESSAGE_KINDS: [&str; 7] = [
    rules::DECLARED_NAME,
    rules::HOME_DIRECTORY,
    rules::OWNER_WORKFLOW,
    rules::PERSONAL_DATA,
    rules::INTERNAL_PLANNING,
    rules::AI_ATTRIBUTION,
    rules::MACHINE_OBSERVATION,
];

/// Commits one content search names, and searches run at once.
const GREP_COMMITS: usize = 24;
const GREP_WORKERS: usize = 4;
/// Larger batches of pathless objects, within the Windows command line limit.
const GREP_BLOBS: usize = 256;
/// Reserve space for the commit IDs, process arguments and path quoting.
const GREP_PATH_BYTES: usize = 24_000;
/// Commit objects read in one `git cat-file --batch`.
const COMMIT_BATCH: usize = 128;

/// What a submodule's finding says.
const SUBMODULE_DETAIL: &str = "Git submodule content is not audited";

/// The scanner's log options for the whole publishable history.
pub fn log_opts() -> String {
    HISTORY_REFS.join(" ")
}

/// Git's text output as the reference reads it: undecodable bytes replaced, and every
/// line ending made a newline.
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}

/// The first twelve characters of an object name.
fn short(object: &str) -> &str {
    object.get(..12).unwrap_or(object)
}

/// `git log` arguments that print the commits `revisions` select by `format`, each ended
/// by a NUL: the one byte no text Git prints can hold, so neither a name nor a message
/// ends its record. Separate the fields with `%n`, which only a message may hold. A
/// configured signature check would print its own lines into the records.
fn log_records<'a>(revisions: &'a [String], format: &'a str) -> Vec<&'a str> {
    let mut arguments = vec!["log", "-z", "--no-show-signature", "--encoding=UTF-8"];
    arguments.extend(revisions.iter().map(String::as_str));
    arguments.push(format);
    arguments
}

/// Run Git with text on standard input.
fn git_with(
    root: &Path,
    arguments: &[&str],
    stdin: &str,
    cancel: &Cancel,
) -> Result<git::Output, Fault> {
    git::run(root, arguments, Some(stdin.as_bytes().to_vec()), cancel)
}

/// Every blob a history exposes, with the paths and the modes it appears under.
#[derive(Debug, Default)]
pub struct BlobInventory {
    /// Each blob with every path it appears under; `""` for a blob a ref names directly.
    pub paths: BTreeMap<String, BTreeSet<String>>,
    pub symlinks: HashSet<(String, String)>,
    pub gitlinks: BTreeSet<(String, String)>,
    /// Commits covered by a complete walk with separate merge diffs.
    covered_commits: Option<HashSet<String>>,
}

impl BlobInventory {
    fn add(&mut self, mode: &[u8], object: String, relative: String) {
        if mode == b"120000" {
            self.symlinks.insert((object.clone(), relative.clone()));
        }
        if mode == b"160000" {
            self.gitlinks.insert((object.clone(), relative.clone()));
        }
        self.paths.entry(object).or_default().insert(relative);
    }

    /// Every path name the history holds.
    pub fn path_names(&self) -> BTreeSet<&str> {
        self.paths
            .values()
            .flatten()
            .map(String::as_str)
            .filter(|path| !path.is_empty())
            .collect()
    }
}

/// `audit._changed_blob_paths`: every blob the commits `revisions` select add or change,
/// with its paths, and every entry of the trees and blobs the refs expose directly:
/// the public refs, or `tips` when given. A ref can expose a tree no commit contains.
pub fn blob_inventory(
    root: &Path,
    revisions: &[String],
    tips: Option<&[String]>,
    cancel: &Cancel,
) -> Result<BlobInventory, Fault> {
    let mut arguments: Vec<&str> = vec!["log"];
    arguments.extend(revisions.iter().map(String::as_str));
    arguments.extend([
        "-m",
        "--root",
        "--raw",
        "--no-abbrev",
        "--no-renames",
        "--format=tformat:",
        "-z",
    ]);
    let full_diffs = tips.is_none() && default_history_diffs(root, cancel)?;
    let (output, covered_commits) = if full_diffs {
        let mut complete = arguments.clone();
        complete.extend(["--diff-merges=separate", "--format=tformat:%H"]);
        let output = git::run(root, &complete, None, cancel)?;
        if output.success() && output.stderr.is_empty() {
            (output, Some(HashSet::new()))
        } else {
            // An older Git or a customized log may not support this inventory.
            (git::run(root, &arguments, None, cancel)?, None)
        }
    } else {
        (git::run(root, &arguments, None, cancel)?, None)
    };
    if !output.success() {
        return Err(Fault::Failed(
            output.message("Git history blob/path inventory failed"),
        ));
    }
    let mut inventory = BlobInventory {
        covered_commits,
        ..BlobInventory::default()
    };
    let records: Vec<&[u8]> = output.stdout.split(|byte| *byte == 0).collect();
    let mut index = 0;
    while index + 1 < records.len() {
        let start = records[index]
            .iter()
            .position(|byte| !b"\r\n".contains(byte))
            .unwrap_or(records[index].len());
        let metadata = &records[index][start..];
        let Some(metadata) = metadata.strip_prefix(b":") else {
            if !metadata.is_empty()
                && let Some(commits) = &mut inventory.covered_commits
            {
                if let Ok(commit) = std::str::from_utf8(metadata)
                    && is_object_id(commit)
                {
                    commits.insert(commit.to_owned());
                } else {
                    inventory.covered_commits = None;
                }
            }
            index += 1;
            continue;
        };
        let fields: Vec<&[u8]> = metadata
            .split(u8::is_ascii_whitespace)
            .filter(|field| !field.is_empty())
            .collect();
        if fields.len() != 5 {
            return Err(Fault::failed(
                "Git history blob/path inventory returned malformed metadata",
            ));
        }
        let object = std::str::from_utf8(fields[3])
            .ok()
            .filter(|object| object.is_ascii())
            .ok_or_else(|| {
                Fault::failed("Git history blob/path inventory returned malformed metadata")
            })?
            .to_owned();
        if object.bytes().any(|byte| byte != b'0') {
            let relative = String::from_utf8_lossy(records[index + 1]).into_owned();
            inventory.add(fields[1], object, relative);
        }
        index += 2;
    }
    for (mode, object, relative) in public_tree_entries(root, tips, cancel)? {
        inventory.add(mode.as_bytes(), object, relative);
    }
    if inventory.covered_commits.is_some() && inventory.path_names().contains(".gitmodules") {
        // A .gitmodules file can set an ignore mode outside the main Git config.
        inventory.covered_commits = None;
    }
    Ok(inventory)
}

/// Keep the ordinary inventory and grep when the repository can suppress a diff,
/// choose another merge view or configure grep to recurse into submodules.
fn default_history_diffs(root: &Path, cancel: &Cancel) -> Result<bool, Fault> {
    let keys = r"^(log\.diffmerges|diff\.ignoresubmodules|submodule\.(recurse|.*\.ignore))$";
    match git::run(root, &["config", "--get-regexp", keys], None, cancel) {
        Ok(output) => Ok(output.code == 1 && output.stderr.is_empty()),
        Err(Fault::Failed(_)) => Ok(false),
        Err(fault) => Err(fault),
    }
}

/// `audit._public_tree_entries`: the entries of the trees and the blobs the public refs,
/// or `tips`, point at, peeled through tags.
fn public_tree_entries(
    root: &Path,
    tips: Option<&[String]>,
    cancel: &Cancel,
) -> Result<Vec<(String, String, String)>, Fault> {
    let objects: BTreeSet<String> = match tips {
        Some(tips) => tips.iter().cloned().collect(),
        None => {
            let mut arguments = vec!["for-each-ref", "--format=%(objectname)"];
            arguments.extend(PUBLIC_REF_PREFIXES);
            let output = git::run(root, &arguments, None, cancel)?;
            if !output.success() {
                return Err(Fault::Failed(
                    output.message("Git public object inventory failed"),
                ));
            }
            splitlines(&text(&output.stdout))
                .into_iter()
                .map(str::to_owned)
                .collect()
        }
    };
    if objects.is_empty() {
        return Ok(Vec::new());
    }
    let stdin: String = objects
        .iter()
        .map(|object| format!("{object}^{{}}"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let peeled = git_with(
        root,
        &["cat-file", "--batch-check=%(objectname) %(objecttype)"],
        &stdin,
        cancel,
    )?;
    if !peeled.success() {
        return Err(Fault::Failed(
            peeled.message("Git public ref target inventory failed"),
        ));
    }
    let records: BTreeSet<String> = splitlines(&text(&peeled.stdout))
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut entries = Vec::new();
    for record in records {
        let fields = split_whitespace(&record);
        let [object, kind] = fields[..] else {
            return Err(unexpected_target());
        };
        match kind {
            "blob" => entries.push(("100644".to_owned(), object.to_owned(), String::new())),
            "tree" => {
                let tree = git::run(
                    root,
                    &["ls-tree", "-r", "--full-tree", "-z", object],
                    None,
                    cancel,
                )?;
                if !tree.success() {
                    return Err(Fault::Failed(
                        tree.message("Git public tree inventory failed"),
                    ));
                }
                for entry in tree.stdout.split(|byte| *byte == 0) {
                    if entry.is_empty() {
                        continue;
                    }
                    let malformed =
                        || Fault::failed("Git public tree inventory returned malformed metadata");
                    let tab = entry
                        .iter()
                        .position(|byte| *byte == b'\t')
                        .ok_or_else(malformed)?;
                    let metadata = std::str::from_utf8(&entry[..tab]).map_err(|_| malformed())?;
                    let [mode, _kind, blob] = split_whitespace(metadata)[..] else {
                        return Err(malformed());
                    };
                    let relative = String::from_utf8_lossy(&entry[tab + 1..]).into_owned();
                    entries.push((mode.to_owned(), blob.to_owned(), relative));
                }
            }
            "commit" => {}
            _ => return Err(unexpected_target()),
        }
    }
    Ok(entries)
}

/// The public refs, each as its name, object type and object name between NULs, or what
/// Git said when it could not list them.
fn public_references(root: &Path, cancel: &Cancel) -> Result<Result<Vec<String>, String>, Fault> {
    let mut arguments = vec![
        "for-each-ref",
        "--format=%(refname)%00%(objecttype)%00%(objectname)",
    ];
    arguments.extend(PUBLIC_REF_PREFIXES);
    let output = git::run(root, &arguments, None, cancel)?;
    if !output.success() {
        return Ok(Err(
            output.message("Git reference metadata inventory failed")
        ));
    }
    // A ref name may hold U+2028, which ends a line for Python and not for Git.
    Ok(Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_owned)
        .collect()))
}

fn unexpected_target() -> Fault {
    Fault::failed("Git public ref target inventory returned an unexpected object")
}

/// `audit._history_precondition_failures`: what makes the local history differ from
/// the one a remote receives. A shallow boundary only matters to the whole history: a
/// pushed range ends where Git says the remote has the history, so a shallow commit only
/// looks new, which reads more, never less.
fn precondition_failures(
    root: &Path,
    shallow_matters: bool,
    cancel: &Cancel,
) -> Result<Vec<String>, Fault> {
    let mut failures = Vec::new();
    // Both answers come from one process; one that fails is asked again apart, so that
    // each failure keeps its own words.
    let shallow_query = ["rev-parse", "--is-shallow-repository"];
    let grafts_query = ["rev-parse", "--git-path", "info/grafts"];
    let together = git::run(
        root,
        &[&shallow_query[..], &grafts_query[1..]].concat(),
        None,
        cancel,
    )?;
    let answers = text(&together.stdout);
    let (shallow, grafts) = match splitlines(&answers)[..] {
        [shallow, grafts] if together.success() => {
            let answered = |line: &str| git::Output {
                code: 0,
                stdout: line.into(),
                stderr: Vec::new(),
            };
            (answered(shallow), answered(grafts))
        }
        _ => (
            git::run(root, &shallow_query, None, cancel)?,
            git::run(root, &grafts_query, None, cancel)?,
        ),
    };
    if !shallow.success() {
        failures.push(shallow.message("Git shallow-state lookup failed"));
    } else if strip(&text(&shallow.stdout)) == "true" && shallow_matters {
        failures.push(format!(
            "Git history audit requires a complete non-shallow repository; run `git fetch \
             --unshallow` in {}",
            root.display()
        ));
    }
    let replacements = git::run(
        root,
        &["for-each-ref", "--format=%(refname)", "refs/replace"],
        None,
        cancel,
    )?;
    if !replacements.success() {
        failures.push(replacements.message("Git replace-ref lookup failed"));
    } else {
        for reference in splitlines(&text(&replacements.stdout)) {
            if reference.is_empty() {
                continue;
            }
            let name = reference.rsplit('/').next().unwrap_or(reference);
            failures.push(format!(
                "Git replace ref can alter the local history view: {reference}; delete it with \
                 `git replace -d {name}`"
            ));
        }
    }
    if !grafts.success() {
        failures.push(grafts.message("Git graft lookup failed"));
    } else {
        let given = strip(&text(&grafts.stdout)).to_owned();
        let path = if Path::new(&given).is_absolute() {
            PathBuf::from(given)
        } else {
            given
                .split('/')
                .fold(root.to_path_buf(), |path, part| path.join(part))
        };
        if path.is_file() {
            match std::fs::read(&path) {
                Ok(bytes) if bytes.iter().any(|byte| !byte.is_ascii_whitespace()) => {
                    failures.push(format!(
                        "Git info/grafts can alter the local history view: remove {}",
                        path.display()
                    ));
                }
                Ok(_) => {}
                Err(_) => failures.push("Git info/grafts could not be inspected".into()),
            }
        }
    }
    Ok(failures)
}

/// Python's `re.escape`: a literal for an extended regular expression.
fn escape(literal: &str) -> String {
    let mut escaped = String::with_capacity(literal.len());
    for character in literal.chars() {
        if "()[]{}?*+-|^$\\.&~# \t\n\r\u{b}\u{c}".contains(character) {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

/// The policy's rules over history.
pub struct History<'p> {
    scan: ExposureScan<'p>,
    policy: &'p Policy,
}

impl<'p> History<'p> {
    pub fn new(policy: &'p Policy) -> History<'p> {
        History {
            scan: ExposureScan::new(policy),
            policy,
        }
    }

    /// The text rules a commit message, a commit header and a tag meet.
    fn message_options(&self, forbid_ai_attribution: bool) -> TextOptions<'_> {
        TextOptions {
            providers: &[],
            forbid_ai_attribution,
            ..self.scan.text_options("")
        }
    }

    /// `history_failures`: every rule that must hold for the commits `scope` selects, or
    /// for every reachable commit, before publication. `listed` takes the owner policy's
    /// findings in history the remote already holds.
    pub fn failures(
        &self,
        root: &Path,
        scope: Option<&PushScope>,
        listed: Option<&PublishedFindings>,
        cancel: &Cancel,
    ) -> Result<Vec<String>, Fault> {
        let revisions = selected(scope);
        let mut failures = precondition_failures(root, scope.is_none(), cancel)?;
        let mut inventory = match blob_inventory(
            root,
            &revisions,
            scope.map(|scope| scope.tips.as_slice()),
            cancel,
        ) {
            Ok(inventory) => inventory,
            Err(Fault::Failed(message)) => return Ok(vec![message]),
            Err(fault) => return Err(fault),
        };
        if !failures.is_empty() {
            inventory.covered_commits = None;
        }
        let stop = AtomicBool::new(false);
        let probe = line_probe(&self.line_literals());
        let (rest, blobs) = std::thread::scope(|threads| {
            let (found, matching) = mpsc::channel();
            let blobs = threads.spawn({
                let (inventory, probe, stop) = (&inventory, probe.as_ref(), &stop);
                move || {
                    self.blob_failures(root, inventory, probe, stop, listed, cancel)
                        .map(|(failures, matching)| {
                            if let Some(matching) = matching {
                                let _ = found.send(matching);
                            }
                            failures
                        })
                }
            });
            let rest = self.metadata_failures(root, scope, &inventory, &matching, listed, cancel);
            if !matches!(rest, Ok((_, true))) {
                stop.store(true, Ordering::SeqCst);
            }
            let blobs = blobs
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            (rest, blobs)
        });
        let (found, complete) = rest?;
        failures.extend(found);
        // Without the list of revisions, what the blob scan found is no verdict.
        if complete {
            failures.extend(blobs?);
        }
        if let Some(fault) = listed.and_then(PublishedFindings::fault) {
            return Err(fault);
        }
        Ok(failures)
    }

    /// The names of the public refs and every annotated tag object they reach, by the
    /// rules a history audit holds them to: what a new annotated tag adds to what is
    /// published, judged without scanning the history again.
    pub fn tag_metadata_failures(
        &self,
        root: &Path,
        cancel: &Cancel,
    ) -> Result<Vec<String>, Fault> {
        self.reference_failures(root, None, cancel)
    }

    /// Everything but the blobs' content: path names, refs and tags, identities,
    /// messages, commit headers and the lines the content search finds. `false` when the
    /// revisions could not be listed, which ends the audit's reading of history.
    fn metadata_failures(
        &self,
        root: &Path,
        scope: Option<&PushScope>,
        inventory: &BlobInventory,
        matching: &mpsc::Receiver<BTreeSet<String>>,
        listed: Option<&PublishedFindings>,
        cancel: &Cancel,
    ) -> Result<(Vec<String>, bool), Fault> {
        let revisions = &selected(scope);
        let history_paths = inventory.path_names();
        let mut failures = self.path_failures(&history_paths, listed);
        failures.extend(self.reference_failures(root, scope, cancel)?);
        let exempt = self.attribution_exempt(root, revisions, scope, &mut failures, cancel)?;
        failures.extend(self.message_failures(root, revisions, &exempt, listed, cancel)?);
        // The commits a push publishes are listed when its range is.
        let reachable = match scope {
            Some(scope) => scope.commits.clone(),
            None => {
                let mut arguments = vec!["rev-list"];
                arguments.extend(revisions.iter().map(String::as_str));
                let reachable = git::run(root, &arguments, None, cancel)?;
                if !reachable.success() {
                    failures.push(reachable.message("Git revision inventory failed"));
                    return Ok((failures, false));
                }
                splitlines(&text(&reachable.stdout))
                    .into_iter()
                    .filter(|commit| !commit.is_empty())
                    .map(str::to_owned)
                    .collect()
            }
        };
        let commits: Vec<&str> = reachable.iter().map(String::as_str).collect();
        failures.extend(self.header_failures(root, &commits, &exempt, listed, cancel)?);
        let files = match scope {
            Some(_) => Files::Pushed(&history_paths),
            None => Files::Holding(inventory, matching),
        };
        failures.extend(self.line_failures(root, &commits, files, listed, cancel)?);
        Ok((failures, true))
    }

    /// Each path name in history, by the path rules; an excluded path by the owner's.
    fn path_failures(
        &self,
        paths: &BTreeSet<&str>,
        listed: Option<&PublishedFindings>,
    ) -> Vec<String> {
        let refused =
            |kind: &str, relative: &str| listed.is_none_or(|listed| !listed.path(kind, relative));
        let mut failures = Vec::new();
        for &relative in paths {
            if self.scan.declarations.excluded(relative) {
                if rules::is_owner_policy_path(relative) {
                    failures.push(format!("history {relative}: {}", rules::PRIVATE_PATH));
                }
                for kind in rules::kinds_in_path(relative, &self.scan.owner_path_options()) {
                    if OWNER_PRIVACY_KINDS.contains(&kind) && refused(kind, relative) {
                        failures.push(format!("history {relative}: {kind}"));
                    }
                }
                continue;
            }
            for kind in rules::kinds_in_path(relative, &self.scan.path_options()) {
                if refused(kind, relative) {
                    failures.push(format!("history {relative}: {kind}"));
                }
            }
            for (kind, detail) in self.scan.declarations.provenance(relative) {
                failures.push(format!("history {relative}: {kind} ({detail})"));
            }
        }
        failures
    }

    /// The owner rules one ref's name breaks.
    fn reference_name_failures(&self, reference: &str) -> Vec<String> {
        rules::kinds_in_text(reference, &self.scan.owner_text_options(""))
            .into_iter()
            .filter(|kind| OWNER_PRIVACY_KINDS.contains(&kind.as_str()))
            .map(|kind| format!("history ref {reference}: {kind}"))
            .collect()
    }

    /// What the names of the public refs already fail the history audit with. It takes
    /// one listing, so the audit reports it before it reads any history; its verdict
    /// judges the refs again, with the history.
    fn early_reference_failures(&self, root: &Path, cancel: &Cancel) -> Result<Vec<String>, Fault> {
        // A listing that fails now fails the verdict's own.
        let records = public_references(root, cancel)?.unwrap_or_default();
        Ok(records
            .iter()
            .filter_map(|record| record.split('\0').next())
            .flat_map(|reference| self.reference_name_failures(reference))
            .collect())
    }

    /// `audit._reference_metadata_failures`: the names of the public refs, or of the refs
    /// a push updates, and every annotated tag object they reach.
    fn reference_failures(
        &self,
        root: &Path,
        scope: Option<&PushScope>,
        cancel: &Cancel,
    ) -> Result<Vec<String>, Fault> {
        let records: Vec<String> = match scope {
            Some(scope) => scope
                .references
                .iter()
                .map(|(reference, kind, object)| format!("{reference}\0{kind}\0{object}"))
                .collect(),
            None => match public_references(root, cancel)? {
                Ok(records) => records,
                Err(message) => return Ok(vec![message]),
            },
        };
        let mut failures = Vec::new();
        let mut tags: Vec<String> = Vec::new();
        for record in &records {
            let fields: Vec<&str> = record.split('\0').collect();
            let [reference, kind, object] = fields[..] else {
                failures.push("Git reference metadata inventory returned malformed output".into());
                continue;
            };
            failures.extend(self.reference_name_failures(reference));
            if kind == "tag" {
                tags.push(object.to_owned());
            }
        }
        let options = self.message_options(self.policy.config.exposure.forbid_ai_attribution);
        let mut seen: HashSet<String> = HashSet::new();
        // A tag may name another tag: each round reads the tags found so far with one Git
        // process, and types their targets with one more.
        while !tags.is_empty() {
            let round: Vec<String> = std::mem::take(&mut tags)
                .into_iter()
                .filter(|object| seen.insert(object.clone()))
                .collect();
            let mut targets: Vec<String> = Vec::new();
            for (object, read) in round.iter().zip(read_tags(root, &round, cancel)?) {
                let tag = match read {
                    Ok(content) => decode_text(&content),
                    Err(message) => {
                        failures.push(message);
                        continue;
                    }
                };
                for kind in rules::kinds_in_text(&tag, &options) {
                    if MESSAGE_KINDS.contains(&kind.as_str()) {
                        failures.push(format!("history tag {}: {kind}", short(object)));
                    }
                }
                let target = tag.split('\n').find_map(|line| {
                    line.strip_prefix("object ").filter(|target| {
                        !target.is_empty()
                            && target
                                .bytes()
                                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
                    })
                });
                targets.extend(target.map(str::to_owned));
            }
            let kinds = object_types(root, &targets, "Git annotated tag inventory failed", cancel)?;
            for (target, kind) in targets.into_iter().zip(kinds) {
                match kind.as_str() {
                    "tag" => tags.push(target),
                    // Git's own words for a target it cannot read, as `cat-file -t` gives them.
                    "missing" => {
                        let kind = git::run(root, &["cat-file", "-t", &target], None, cancel)?;
                        if !kind.success() {
                            failures.push(kind.message(&format!(
                                "Git annotated tag target {} could not be read",
                                short(&target)
                            )));
                        } else if strip(&text(&kind.stdout)) == "tag" {
                            tags.push(target);
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(failures)
    }

    /// The commits whose attribution is their contributor's own statement: with
    /// `owner_identities`, every commit an owner did not author. An agent in the author
    /// or committer field of an owner's commit fails it; an identity list matching no
    /// commit author fails, since it would exempt every commit.
    fn attribution_exempt(
        &self,
        root: &Path,
        revisions: &[String],
        scope: Option<&PushScope>,
        failures: &mut Vec<String>,
        cancel: &Cancel,
    ) -> Result<HashSet<String>, Fault> {
        let exposure = &self.policy.config.exposure;
        let owners: HashSet<&str> = exposure
            .owner_identities
            .iter()
            .map(String::as_str)
            .collect();
        if owners.is_empty() {
            return Ok(HashSet::new());
        }
        let arguments = log_records(revisions, "--format=%H%n%an <%ae>%n%cn <%ce>");
        let identities = git::run(root, &arguments, None, cancel)?;
        if !identities.success() {
            failures.push(identities.message("Git history identity inventory failed"));
            return Ok(HashSet::new());
        }
        let mut exempt = HashSet::new();
        let mut owner_authored = false;
        for record in String::from_utf8_lossy(&identities.stdout).split('\0') {
            let Some((commit, people)) = record.split_once('\n') else {
                continue;
            };
            // A record that does not parse stays judged: exempting it would fail open.
            let Some((author, committer)) = people.split_once('\n') else {
                continue;
            };
            if owners.contains(author) {
                owner_authored = true;
            } else {
                exempt.insert(commit.to_owned());
            }
            // An agent can take the author or committer field instead of a trailer.
            // When an owner holds the other field, the commit is still the owner's.
            if exposure.forbid_ai_attribution
                && (owners.contains(author) || owners.contains(committer))
                && (rules::is_ai_identity(author) || rules::is_ai_identity(committer))
            {
                failures.push(format!(
                    "history {}: commit-identity: {}",
                    short(commit),
                    rules::AI_ATTRIBUTION
                ));
            }
        }
        if scope.is_some() && !owner_authored {
            // A push of other people's commits holds no owner commit by design; the
            // misspelling this guards against shows in the history the owner is on.
            let head = ["HEAD".to_owned()];
            let people = git::run(
                root,
                &log_records(&head, "--format=%an <%ae>"),
                None,
                cancel,
            )?;
            owner_authored = people.success()
                && String::from_utf8_lossy(&people.stdout)
                    .split('\0')
                    .any(|person| owners.contains(person));
        }
        if !owner_authored {
            failures.push(
                "history owner_identities match no commit author, so the attribution rule \
                 would judge no commit"
                    .into(),
            );
            return Ok(HashSet::new());
        }
        Ok(exempt)
    }

    /// Each commit message, by the text rules.
    fn message_failures(
        &self,
        root: &Path,
        revisions: &[String],
        exempt: &HashSet<String>,
        listed: Option<&PublishedFindings>,
        cancel: &Cancel,
    ) -> Result<Vec<String>, Fault> {
        let messages = git::run(
            root,
            &log_records(revisions, "--format=%H%n%B"),
            None,
            cancel,
        )?;
        if std::str::from_utf8(&messages.stdout).is_err()
            || std::str::from_utf8(&messages.stderr).is_err()
        {
            return Ok(vec![
                "Git history message inventory was not valid UTF-8".into(),
            ]);
        }
        if !messages.success() {
            return Ok(vec![
                messages.message("Git history message inventory failed"),
            ]);
        }
        let stdout = text(&messages.stdout);
        let forbid_ai = self.policy.config.exposure.forbid_ai_attribution;
        let mut failures = Vec::new();
        for record in stdout.split('\0') {
            let Some((commit, message)) = record.split_once('\n') else {
                continue;
            };
            let options = self.message_options(forbid_ai && !exempt.contains(commit));
            for kind in rules::kinds_in_text(message, &options) {
                if MESSAGE_KINDS.contains(&kind.as_str())
                    && listed.is_none_or(|listed| !listed.commit(&kind, commit, "commit message"))
                {
                    failures.push(format!("history {}: commit-message: {kind}", short(commit)));
                }
            }
        }
        Ok(failures)
    }

    /// `audit._commit_metadata_failures`: each raw commit header, merge-tag metadata
    /// included, and what a message holds after a NUL, where Git stops printing it.
    fn header_failures(
        &self,
        root: &Path,
        commits: &[&str],
        exempt: &HashSet<String>,
        listed: Option<&PublishedFindings>,
        cancel: &Cancel,
    ) -> Result<Vec<String>, Fault> {
        let forbid_ai = self.policy.config.exposure.forbid_ai_attribution;
        let mut failures = Vec::new();
        for batch in commits.chunks(COMMIT_BATCH) {
            let batch: Vec<String> = batch.iter().map(|commit| (*commit).to_owned()).collect();
            let objects = match git::batch_objects(root, &batch, "commit", cancel) {
                Ok(objects) => objects,
                Err(Fault::Failed(message)) => return Ok(vec![message]),
                Err(fault) => return Err(fault),
            };
            for (object, payload) in objects {
                let end = payload
                    .windows(2)
                    .position(|pair| pair == b"\n\n")
                    .unwrap_or(payload.len());
                let (headers, message) = payload.split_at(end);
                let unprinted = message
                    .iter()
                    .position(|byte| *byte == 0)
                    .map_or(&[][..], |nul| &message[nul..]);
                let options = self.message_options(forbid_ai && !exempt.contains(&object));
                for (part, finding, place) in [
                    (headers, "commit-metadata", "commit header"),
                    (unprinted, "commit-message", "commit message"),
                ] {
                    for kind in rules::kinds_in_text(&String::from_utf8_lossy(part), &options) {
                        if MESSAGE_KINDS.contains(&kind.as_str())
                            && listed.is_none_or(|listed| !listed.commit(&kind, &object, place))
                        {
                            failures.push(format!("history {}: {finding}: {kind}", short(&object)));
                        }
                    }
                }
            }
        }
        Ok(failures)
    }

    /// The names the content search looks for beside [`LINE_PATTERNS`].
    fn line_literals(&self) -> Vec<&str> {
        let owner = &self.policy.rules;
        let providers = &self.policy.config.exposure.providers;
        owner
            .private_values
            .iter()
            .chain(&owner.owner_workflows)
            .chain(providers.iter().map(|provider| &provider.name))
            .map(String::as_str)
            .collect()
    }

    /// The rules of the file `relative` one line of it breaks.
    fn line_kinds(&self, relative: &str, content: &str) -> BTreeSet<String> {
        if self.scan.declarations.excluded(relative) {
            return rules::kinds_in_text(content, &self.scan.owner_text_options(relative))
                .into_iter()
                .filter(|kind| OWNER_PRIVACY_KINDS.contains(&kind.as_str()))
                .collect();
        }
        let options = TextOptions {
            private_patterns: &[],
            forbid_ai_attribution: false,
            forbid_internal_planning: false,
            forbid_machine_observations: false,
            ..self.scan.text_options(relative)
        };
        rules::kinds_in_text(content, &options)
    }

    /// The lines of every commit's tree a content search finds, judged by the rules of
    /// their file. A line the owner policy flags in a commit the remote does not hold
    /// still comes from content it holds when that commit inherits the file's blob
    /// unchanged; which blob that is takes one lookup, made once for all such lines.
    fn line_failures(
        &self,
        root: &Path,
        commits: &[&str],
        files: Files,
        listed: Option<&PublishedFindings>,
        cancel: &Cancel,
    ) -> Result<Vec<String>, Fault> {
        let mut patterns: Vec<String> = LINE_PATTERNS.map(str::to_owned).into();
        patterns.extend(self.line_literals().into_iter().map(escape));
        // One line of standard input, never an argument: the expression carries the
        // owner's private values, and a command line shows in process lists and Git
        // trace logs. No value holds a line break (every source refuses one), so it
        // stays one pattern.
        let expression = format!("({})\n", patterns.join("|"));
        let searches = search_lines(
            root,
            commits,
            files,
            &expression,
            |relative, content| !self.line_kinds(relative, content).is_empty(),
            |relative| {
                rules::kinds_in_path(relative, &self.scan.path_options()).is_empty()
                    && rules::kinds_in_text(relative, &self.scan.text_options(relative)).is_empty()
            },
            cancel,
        )?;
        let mut failures = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut refuse = |failures: &mut Vec<String>, line: (&str, &str, &str), kind: &str| {
            let (commit, relative, number) = line;
            let finding = format!("history {}:{relative}:{number}: {kind}", short(commit));
            if seen.insert(finding.clone()) {
                failures.push(finding);
            }
        };
        let mut unresolved: Vec<(String, String, String, String)> = Vec::new();
        for result in &searches {
            if !matches!(result.code, 0 | 1) {
                failures.push(result.message("Git history content scan failed"));
                break;
            }
            let stdout = text(&result.stdout);
            for line in splitlines(&stdout) {
                let fields: Vec<&str> = line.splitn(4, ':').collect();
                let [commit, relative, number, content] = fields[..] else {
                    continue;
                };
                if matches!(files, Files::Pushed(paths) if !paths.contains(relative)) {
                    // The tree of a pushed commit also holds files the remote already
                    // has, which this push neither adds nor changes.
                    continue;
                }
                let kinds = self.line_kinds(relative, content);
                for kind in kinds {
                    if let Some(listed) = listed
                        && listed.lists(&kind)
                    {
                        if !listed.commit(&kind, commit, relative) {
                            unresolved.push((commit.into(), relative.into(), number.into(), kind));
                        }
                        continue;
                    }
                    refuse(&mut failures, (commit, relative, number), &kind);
                }
            }
        }
        let Some(listed) = listed.filter(|_| !unresolved.is_empty()) else {
            return Ok(failures);
        };
        let names: Vec<String> = unresolved
            .iter()
            .map(|(commit, relative, _, _)| format!("{commit}:{relative}"))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let blobs: BTreeMap<String, Option<String>> = match object_ids(root, &names, cancel) {
            Ok(objects) => names.into_iter().zip(objects).collect(),
            Err(Fault::Failed(message)) => {
                failures.push(message);
                BTreeMap::new()
            }
            Err(fault) => return Err(fault),
        };
        for (commit, relative, number, kind) in &unresolved {
            let blob = blobs
                .get(&format!("{commit}:{relative}"))
                .cloned()
                .flatten();
            if blob.is_some_and(|blob| listed.blob(kind, &blob, relative)) {
                continue;
            }
            refuse(&mut failures, (commit, relative, number), kind);
        }
        Ok(failures)
    }

    /// `audit._blob_history_failures`: the content of every blob in history, each read
    /// once and judged under every path it appears under, and once all are read, those
    /// `probe` matches. `stop` ends the scan between pieces, when its answer is no longer
    /// wanted.
    fn blob_failures(
        &self,
        root: &Path,
        inventory: &BlobInventory,
        probe: Option<&Regex>,
        stop: &AtomicBool,
        listed: Option<&PublishedFindings>,
        cancel: &Cancel,
    ) -> Result<(Vec<String>, Option<BTreeSet<String>>), Fault> {
        if inventory.paths.is_empty() {
            return Ok((Vec::new(), None));
        }
        let normal: Vec<&String> = inventory
            .paths
            .iter()
            .filter(|(object, relatives)| {
                relatives.iter().any(|relative| {
                    !inventory
                        .gitlinks
                        .contains(&((*object).clone(), relative.clone()))
                })
            })
            .map(|(object, _)| object)
            .collect();
        let sized = match sizes(root, &normal, cancel) {
            Ok(sized) => sized,
            Err(Fault::Failed(message)) => return Ok((vec![message], None)),
            Err(fault) => return Err(fault),
        };
        let mut failures: Vec<String> = inventory
            .gitlinks
            .iter()
            .map(|(_, relative)| {
                format!("history {relative}: {EXTERNAL_REPOSITORY} ({SUBMODULE_DETAIL})")
            })
            .collect();
        let expected: BTreeMap<&str, u64> = sized
            .iter()
            .map(|(object, size)| (object.as_str(), *size))
            .collect();
        let mut matching = BTreeSet::new();
        for batch in git::batches(&sized) {
            if stop.load(Ordering::SeqCst) {
                return Ok((failures, None));
            }
            if cancel.requested() {
                return Err(Fault::Interrupted);
            }
            let blobs = match git::batch_objects(root, &batch, "blob", cancel) {
                Ok(blobs) => blobs,
                Err(Fault::Failed(message)) => return Ok((vec![message], None)),
                Err(fault) => return Err(fault),
            };
            if blobs.iter().any(|(object, payload)| {
                expected.get(object.as_str()) != Some(&(payload.len() as u64))
            }) {
                let message = "Git history object size inventory disagrees with blob data";
                return Ok((vec![message.into()], None));
            }
            let judged: Vec<(Vec<String>, bool)> = blobs
                .par_iter()
                .map(|(object, payload)| {
                    (
                        self.judge_blob(object, payload, inventory, listed),
                        probe.is_some_and(|probe| probe.is_match(payload)),
                    )
                })
                .collect();
            for ((object, _), (found, matches)) in blobs.into_iter().zip(judged) {
                failures.extend(found);
                if matches {
                    matching.insert(object);
                }
            }
        }
        Ok((failures, probe.map(|_| matching)))
    }

    /// One blob's findings under each of its paths: an excluded path by the owner's
    /// checks alone, any other by the checks the worktree's files meet.
    fn judge_blob(
        &self,
        object: &str,
        payload: &[u8],
        inventory: &BlobInventory,
        listed: Option<&PublishedFindings>,
    ) -> Vec<String> {
        let mut failures = Vec::new();
        let Some(relatives) = inventory.paths.get(object) else {
            return failures;
        };
        for relative in relatives {
            let mut details = Details::new();
            if self.scan.declarations.excluded(relative) {
                let owner = payload::owner_details(payload, self.scan.owner_text_options(relative));
                details.extend(owner.details);
            } else {
                if inventory
                    .symlinks
                    .contains(&(object.to_owned(), relative.clone()))
                    && symlink_target_escapes(relative, payload)
                {
                    details.insert(
                        rules::ESCAPES_REPOSITORY.into(),
                        "Git symlink target leaves the repository".into(),
                    );
                }
                let checks = Checks {
                    text: self.scan.text_options(relative),
                    path: self.scan.path_options(),
                    forbid_png_metadata: self.policy.config.exposure.forbid_png_metadata,
                };
                details.extend(payload::details(payload, &checks).details);
            }
            for (kind, detail) in details {
                if listed.is_some_and(|listed| listed.blob(&kind, object, relative)) {
                    continue;
                }
                let suffix = if detail.is_empty() {
                    String::new()
                } else {
                    format!(" ({detail})")
                };
                failures.push(format!(
                    "history blob {}:{relative}: {kind}{suffix}",
                    short(object)
                ));
            }
        }
        failures
    }
}

/// The content of each annotated tag in `objects`, in order, read with one Git process
/// for each batch of them; a tag Git cannot read as one gets Git's own words for it, as
/// `cat-file tag` gives them.
fn read_tags(
    root: &Path,
    objects: &[String],
    cancel: &Cancel,
) -> Result<Vec<Result<Vec<u8>, String>>, Fault> {
    let mut answer = Vec::with_capacity(objects.len());
    for batch in objects.chunks(git::BATCH_OBJECTS) {
        let mut input = batch.join("\n").into_bytes();
        input.push(b'\n');
        let output = git::run(root, &["cat-file", "--batch"], Some(input), cancel)?;
        if !output.success() {
            return Err(Fault::Failed(
                output.message("Git annotated tag reader failed"),
            ));
        }
        let stdout = &output.stdout;
        let mut offset = 0;
        for object in batch {
            let line_end = stdout[offset..]
                .iter()
                .position(|byte| *byte == b'\n')
                .map(|position| offset + position)
                .ok_or_else(|| {
                    Fault::failed("Git annotated tag reader returned a truncated header")
                })?;
            let header = String::from_utf8_lossy(&stdout[offset..line_end]).into_owned();
            offset = line_end + 1;
            let fields: Vec<&str> = header.split(' ').collect();
            let size = match fields.as_slice() {
                [_, "tag", size] => size.parse::<usize>().ok(),
                _ => None,
            };
            match size {
                Some(size) if offset + size < stdout.len() => {
                    answer.push(Ok(stdout[offset..offset + size].to_vec()));
                    offset += size + 1;
                }
                Some(_) => {
                    return Err(Fault::failed(
                        "Git annotated tag reader returned a truncated tag",
                    ));
                }
                None => {
                    // A missing object answers with its header alone; any other object
                    // also comes with its content, which is skipped.
                    if let [_, _, size] = fields.as_slice()
                        && let Ok(size) = size.parse::<usize>()
                    {
                        offset += size + 1;
                    }
                    let read = git::run(root, &["cat-file", "tag", object], None, cancel)?;
                    answer.push(if read.success() {
                        Ok(read.stdout)
                    } else {
                        Err(read.message(&format!(
                            "Git annotated tag {} could not be read",
                            short(object)
                        )))
                    });
                }
            }
        }
    }
    Ok(answer)
}

/// The size of each requested blob, in Git's order, checked to describe each requested
/// object once and as a blob.
fn sizes(root: &Path, objects: &[&String], cancel: &Cancel) -> Result<Vec<(String, u64)>, Fault> {
    if objects.is_empty() {
        return Ok(Vec::new());
    }
    let stdin: String = objects.iter().map(|object| format!("{object}\n")).collect();
    let checks = git_with(
        root,
        &[
            "cat-file",
            "--batch-check=%(objectname) %(objecttype) %(objectsize)",
        ],
        &stdin,
        cancel,
    )?;
    if !checks.success() {
        return Err(Fault::Failed(
            checks.message("Git history object type inventory failed"),
        ));
    }
    let output = text(&checks.stdout);
    let records = splitlines(&output);
    if records.len() != objects.len() {
        return Err(Fault::Failed(format!(
            "Git history object type inventory returned {} records for {} requested objects",
            records.len(),
            objects.len()
        )));
    }
    let requested: HashSet<&str> = objects.iter().map(|object| object.as_str()).collect();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut sized = Vec::with_capacity(records.len());
    for record in records {
        let unexpected = || {
            Fault::Failed(format!(
                "Git history object type inventory returned an unexpected record: {record}"
            ))
        };
        let [object, kind, size] = split_whitespace(record)[..] else {
            return Err(unexpected());
        };
        if size.is_empty() || !size.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(unexpected());
        }
        if !requested.contains(object) {
            return Err(Fault::Failed(format!(
                "Git history object type inventory returned an unrequested object: {object}"
            )));
        }
        if !seen.insert(object) {
            return Err(Fault::Failed(format!(
                "Git history object type inventory returned a duplicate object: {object}"
            )));
        }
        if kind != "blob" {
            return Err(unexpected());
        }
        sized.push((object.to_owned(), size.parse().map_err(|_| unexpected())?));
    }
    if seen.len() != requested.len() {
        return Err(Fault::failed(
            "Git history object type inventory omitted a requested object",
        ));
    }
    Ok(sized)
}

/// What the content search looks for beside the names a policy declares, as an extended
/// regular expression and as the `regex` crate reads it alike.
const LINE_PATTERNS: [&str; 2] = [
    r"[A-Za-z]:[\\/]+(Users|Documents and Settings)[\\/]+",
    "/(Users|home)/",
];

/// Matches every blob that holds a line the content search for `literals` reports, and
/// perhaps more: it folds the case of every letter, and Git may fold only ASCII ones.
fn line_probe(literals: &[&str]) -> Option<Regex> {
    let patterns: Vec<String> = LINE_PATTERNS
        .map(str::to_owned)
        .into_iter()
        .chain(literals.iter().map(|literal| regex::escape(literal)))
        .collect();
    // An expression too large to build leaves the search as it is without a probe.
    RegexBuilder::new(&patterns.join("|"))
        .case_insensitive(true)
        .build()
        .ok()
}

/// The files the content search of the commits' trees is about.
#[derive(Clone, Copy)]
enum Files<'a> {
    /// Those a push adds or changes; the lines of any other are not its own.
    Pushed(&'a BTreeSet<&'a str>),
    /// Every file. Of those in the inventory only the paths of the blobs that the reading
    /// of history reports here, when it could read them all, can hold a matching line.
    Holding(&'a BlobInventory, &'a mpsc::Receiver<BTreeSet<String>>),
}

/// A full diff walk records every blob/path pair when it first appears. With the
/// same commits and no gitlinks, no other file can match the tree grep than those of
/// the `matching` blobs. The bytes of each were probed, so even a binary classification
/// or one overridden by path attributes cannot conceal a candidate. An object whose every
/// matching line breaks no rule, as `breaks` tells for each of its paths, is no
/// candidate either: its line would be judged alike in each of the trees that hold it.
/// The original tree grep still supplies the locations, applies attributes and decides
/// the verdict.
fn search_paths<'a>(
    root: &Path,
    commits: &[&str],
    inventory: &'a BlobInventory,
    matching: &mpsc::Receiver<BTreeSet<String>>,
    expression: &str,
    breaks: impl Fn(&str, &str) -> bool,
    cancel: &Cancel,
) -> Result<Option<Vec<&'a str>>, Fault> {
    let Some(covered) = &inventory.covered_commits else {
        return Ok(None);
    };
    if commits.len() <= GREP_COMMITS
        || !inventory.gitlinks.is_empty()
        || covered.len() != commits.len()
        || !commits.iter().all(|commit| covered.contains(*commit))
    {
        return Ok(None);
    }
    let Ok(matching) = matching.recv() else {
        return Ok(None);
    };
    let Some(hits) = matching
        .iter()
        .map(|object| inventory.paths.get_key_value(object))
        .map(|known| known.map(|(object, _)| object.as_str()))
        .collect::<Option<Vec<&str>>>()
    else {
        return Ok(None);
    };
    let candidates = match unsettled(root, &hits, inventory, expression, breaks, cancel) {
        Ok(candidates) => candidates,
        Err(Fault::Failed(_)) => hits,
        Err(fault) => return Err(fault),
    };
    Ok(path_arguments(
        candidates
            .into_iter()
            .flat_map(|object| &inventory.paths[object])
            .map(String::as_str),
    ))
}

/// The `objects` a search of the trees may still report: all but those whose matching
/// lines, read here once for each object, break no rule under any of its paths. What
/// this reading cannot settle as the tree search would read it stays: an object Git takes
/// for binary, a line that holds a line break of its own, and a path Git quotes or whose
/// colon hides where the line starts.
fn unsettled<'a>(
    root: &Path,
    objects: &[&'a str],
    inventory: &BlobInventory,
    expression: &str,
    breaks: impl Fn(&str, &str) -> bool,
    cancel: &Cancel,
) -> Result<Vec<&'a str>, Fault> {
    let plain = |path: &String| {
        path.bytes()
            .all(|byte| matches!(byte, b' '..=b'~') && !b":\"\\".contains(&byte))
    };
    let readable: Vec<&str> = objects
        .iter()
        .copied()
        .filter(|object| inventory.paths[*object].iter().all(plain))
        .collect();
    let results = search(
        root,
        &readable,
        &["grep", "-I", "-i", "-n", "-E", "-f", "-"],
        &[],
        GREP_BLOBS,
        expression,
        cancel,
    )?;
    let readable: HashSet<&str> = readable.into_iter().collect();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut kept: HashSet<&str> = HashSet::new();
    // Versions of one file share most of their lines.
    let mut judged: HashMap<(&str, String), bool> = HashMap::new();
    for result in &results {
        if !grep_succeeded(result) {
            return Ok(objects.to_vec());
        }
        let stdout = text(&result.stdout);
        let mut current = None;
        for line in splitlines(&stdout) {
            let fields: Vec<&str> = line.splitn(3, ':').collect();
            let named = match fields[..] {
                [object, number, content] if number.bytes().all(|byte| byte.is_ascii_digit()) => {
                    readable.get(object).map(|object| (*object, content))
                }
                _ => None,
            };
            let Some((object, content)) = named else {
                let Some(object) = current else {
                    return Ok(objects.to_vec());
                };
                kept.insert(object);
                continue;
            };
            current = Some(object);
            seen.insert(object);
            for relative in &inventory.paths[object] {
                let broken = *judged
                    .entry((relative.as_str(), content.to_owned()))
                    .or_insert_with(|| breaks(relative, content));
                if broken {
                    kept.insert(object);
                }
            }
        }
    }
    Ok(objects
        .iter()
        .copied()
        .filter(|object| !seen.contains(object) || kept.contains(object))
        .collect())
}

/// `paths`, each once and sorted, as literal arguments of a Git search, or `None` when
/// they do not fit one command line or Git may not read one back as the name in a tree.
fn path_arguments<'a>(paths: impl IntoIterator<Item = &'a str>) -> Option<Vec<&'a str>> {
    let paths: BTreeSet<&str> = paths.into_iter().filter(|path| !path.is_empty()).collect();
    let mut bytes = 0;
    for path in &paths {
        // On macOS, Git may precompose a decomposed name from a tree.
        if path.contains('\u{fffd}') || cfg!(target_os = "macos") && !path.is_ascii() {
            return None;
        }
        // Each quote/backslash may need an extra character, plus surrounding quotes and
        // one separator. UTF-8 bytes bound UTF-16 code units.
        bytes += path.len()
            + path
                .bytes()
                .filter(|byte| matches!(byte, b'\\' | b'"'))
                .count()
            + 3;
        if bytes > GREP_PATH_BYTES {
            return None;
        }
    }
    Some(paths.into_iter().collect())
}

fn grep_succeeded(result: &git::Output) -> bool {
    matches!(result.code, 0 | 1) && result.stderr.is_empty()
}

fn search_lines(
    root: &Path,
    commits: &[&str],
    files: Files,
    expression: &str,
    breaks: impl Fn(&str, &str) -> bool,
    can_name_path: impl Fn(&str) -> bool,
    cancel: &Cancel,
) -> Result<Vec<git::Output>, Fault> {
    let arguments = ["grep", "-I", "-i", "-n", "-E", "-f", "-"];
    // A push is judged by the lines of the files it adds or changes, so only those are
    // searched in its commits' trees.
    let paths = match files {
        Files::Pushed(paths) => path_arguments(paths.iter().copied()),
        Files::Holding(inventory, matching) => search_paths(
            root, commits, inventory, matching, expression, breaks, cancel,
        )?,
    };
    // A name flagged by the publication rules can itself carry a private value.
    if let Some(paths) = paths
        && paths.iter().all(|path| can_name_path(path))
    {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let mut literal = vec!["--literal-pathspecs"];
        literal.extend(arguments);
        match search(
            root,
            commits,
            &literal,
            &paths,
            GREP_COMMITS,
            expression,
            cancel,
        ) {
            Ok(results) if results.iter().all(grep_succeeded) => return Ok(results),
            Ok(_) | Err(Fault::Failed(_)) => {}
            Err(fault) => return Err(fault),
        }
    }
    search(
        root,
        commits,
        &arguments,
        &[],
        GREP_COMMITS,
        expression,
        cancel,
    )
}

/// Search batches in parallel but return the results in batch order. Each reads
/// the expression from standard input so its private values never become arguments.
fn search(
    root: &Path,
    objects: &[&str],
    arguments: &[&str],
    paths: &[&str],
    batch_size: usize,
    expression: &str,
    cancel: &Cancel,
) -> Result<Vec<git::Output>, Fault> {
    let batches: Vec<&[&str]> = objects.chunks(batch_size).collect();
    let slots: Vec<Mutex<Option<Result<git::Output, Fault>>>> =
        batches.iter().map(|_| Mutex::new(None)).collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|threads| {
        for _ in 0..GREP_WORKERS.min(batches.len()) {
            threads.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(batch) = batches.get(index) else {
                        break;
                    };
                    let mut command = arguments.to_vec();
                    command.extend_from_slice(batch);
                    command.push("--");
                    command.extend(paths);
                    let output = git_with(root, &command, expression, cancel);
                    *slots[index].lock().expect("the search slot") = Some(output);
                }
            });
        }
    });
    slots
        .into_iter()
        .map(|slot| {
            slot.into_inner()
                .expect("the search slot")
                .expect("every batch is searched")
        })
        .collect()
}

/// `audit._object_ids`: the object each `<revision>:<path>` name resolves to, or
/// `None`, in order.
fn object_ids(
    root: &Path,
    names: &[String],
    cancel: &Cancel,
) -> Result<Vec<Option<String>>, Fault> {
    let stdin: String = names.iter().map(|name| format!("{name}\n")).collect();
    let output = git_with(
        root,
        &["cat-file", "--batch-check=%(objectname)"],
        &stdin,
        cancel,
    )?;
    if !output.success() {
        return Err(Fault::Failed(
            output.message("Git object name lookup failed"),
        ));
    }
    let stdout = text(&output.stdout);
    let lines = splitlines(&stdout);
    if lines.len() != names.len() {
        return Err(Fault::failed(
            "Git object name lookup returned an unexpected record count",
        ));
    }
    Ok(lines
        .into_iter()
        .map(|line| is_object_id(line).then(|| line.to_owned()))
        .collect())
}

/// The history audit beside the worktree audit: the remote the project releases to,
/// `[release] remote` or `origin`, decides what is already published.
pub struct HistoryAudit<'p> {
    pub policy: &'p Policy,
}

impl HistoryScan for HistoryAudit<'_> {
    fn scan<'a>(&self, root: &'a Path, cancel: &'a Cancel) -> Result<HistoryOutcome<'a>, Fault> {
        let remote = self
            .policy
            .config
            .release
            .as_ref()
            .map_or("origin", |release| release.remote.as_str());
        let history = History::new(self.policy);
        for failure in history.early_reference_failures(root, cancel)? {
            eprintln!(
                "relkit audit: will fail: {failure}; the name itself breaks the rule, so rename \
                 or delete the ref; the rest of the history is still judged"
            );
        }
        let published = Published::look_up(root, self.policy, remote, cancel)?;
        let failures = history.failures(root, None, published.listed.as_ref(), cancel)?;
        Ok(HistoryOutcome {
            failures,
            published,
        })
    }
}

/// `audit.worktree_changes`, as the history audit reads it: the tracked differences as
/// porcelain entries, and how many untracked entries there are. A tracked difference
/// means a scanned file is not the committed one; an untracked file cannot reach a
/// remote.
pub fn worktree_changes(root: &Path, cancel: &Cancel) -> Result<(Vec<String>, usize), Fault> {
    let output = git::run(
        root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        None,
        cancel,
    )?;
    if !output.success() {
        return Err(Fault::Failed(output.message("git status failed")));
    }
    let entries: Vec<String> = output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| String::from_utf8_lossy(entry).into_owned())
        .collect();
    let untracked = entries
        .iter()
        .filter(|entry| entry.starts_with("??"))
        .count();
    let mut tracked: Vec<String> = entries
        .into_iter()
        .filter(|entry| !entry.starts_with("??"))
        .collect();
    tracked.sort();
    Ok((tracked, untracked))
}

#[cfg(test)]
mod tests;
