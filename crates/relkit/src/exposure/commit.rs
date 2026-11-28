//! The commit audit (`exposure/commit.py` and `publication.run_commit`): what one commit
//! adds, judged by the owner's private policy alone.
//!
//! A commit hook runs on every commit, so this reads only what the commit brings in: the
//! lines its staged diff adds, the names of the paths it creates, the whole of each
//! changed file Git cannot show as lines, and its message. What the repository already
//! holds was judged when it arrived, and the push audit judges what leaves the machine.
//! Reading the staged diff instead of the whole index keeps the cost proportional to the
//! change, not to the repository. No engine runs, and `relkit.toml` is read only under
//! `--owner`, to name the inputs the native pre-push guard pins: a commit that changes
//! one is warned that its push will need the guard refreshed.
//!
//! Only the owner's kinds are judged. A public rule a repository already fails is the
//! full audit's verdict; refusing every commit over it would teach the owner to bypass
//! the hook, and the private policy with it.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::audit::{Console, Verdict as Ended};
use crate::exposure::payload;
use crate::exposure::scan::Finding;
use crate::fault::Fault;
use crate::git;
use crate::guard::native;
use crate::output::Report;
use crate::owner::{self, OwnerRules};
use crate::process::Cancel;
use crate::rules::{self, PathOptions, PrivatePattern, TextOptions};

/// The path a finding in the message is reported under.
pub const MESSAGE: &str = "commit message";

/// What the commit audit reports: the owner's privacy kinds, and a private path, which
/// is how an owner policy file entering the index shows.
const KINDS: [&str; 5] = [
    rules::DECLARED_NAME,
    rules::OWNER_WORKFLOW,
    rules::PERSONAL_DATA,
    rules::MACHINE_OBSERVATION,
    rules::PRIVATE_PATH,
];

/// The mode of a submodule entry, whose object is a commit of another repository.
const GITLINK: &str = "160000";

/// The statuses that give a path a name it did not have: added, copied, renamed.
const NEW_NAME: &[u8] = b"ACR";

/// Every option that a user's configuration could otherwise change in the diff output.
const DIFF_OPTIONS: [&str; 5] = [
    "--cached",
    "--no-ext-diff",
    "--no-textconv",
    "--no-relative",
    "--find-renames",
];

/// The changes the listing names: what the commit adds, changes, renames or retypes,
/// and what it deletes, which adds nothing but may be a guarded input.
const LISTED: &str = "--diff-filter=ACDMRT";
/// The changes whose added lines are judged; a deletion adds none.
const SHOWN: &str = "--diff-filter=ACMRT";

/// `git commit --verbose` appends the diff below this line; Git drops it, and so must a
/// check of the message, or the removed lines of the diff would be judged as prose.
static SCISSORS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\S+ -{24} >8 -{24}\s*$").expect("the scissors expression compiles")
});

/// One path the commit adds or changes, as `git diff --raw` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The path as findings name it, each byte that does not decode replaced.
    pub path: String,
    /// The path's bytes, which tell apart two paths of the same replaced name.
    pub bytes: Vec<u8>,
    /// The first letter of the status: `A`, `C`, `D`, `M`, `R` or `T`.
    pub status: u8,
    /// The path a rename takes the file from, which the commit removes.
    pub renamed_from: Option<String>,
    pub old_object: String,
    pub new_object: String,
    pub new_mode: String,
}

/// What the commit audit found, how many staged paths it judged, and which paths the
/// commit touches.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verdict {
    /// Sorted by path, then kind; one finding of each kind per path.
    pub findings: Vec<Finding>,
    pub changed_paths: usize,
    /// Every path the commit adds, changes, deletes or renames, a rename by both its
    /// names: what the guarded inputs are compared against ([`touched`]).
    pub touched: Vec<String>,
}

/// The owner's rules in the form the text and path rules take them.
pub struct OwnerChecks<'a> {
    pub names: &'a [String],
    pub owner_workflows: &'a [String],
    pub private_patterns: Vec<PrivatePattern>,
}

impl<'a> OwnerChecks<'a> {
    pub fn new(rules: &'a OwnerRules) -> OwnerChecks<'a> {
        OwnerChecks {
            names: &rules.private_values,
            owner_workflows: &rules.owner_workflows,
            private_patterns: rules.private_patterns(),
        }
    }

    fn text<'t>(&'t self, relative_path: &'t str) -> TextOptions<'t> {
        TextOptions {
            relative_path,
            names: self.names,
            owner_workflows: self.owner_workflows,
            private_patterns: &self.private_patterns,
            ..TextOptions::default()
        }
    }

    fn path(&self) -> PathOptions<'_> {
        PathOptions {
            names: self.names,
            owner_workflows: self.owner_workflows,
            ..PathOptions::default()
        }
    }
}

/// A commit audit to run.
pub struct CommitAudit<'a> {
    /// The repository, as given.
    pub root: &'a Path,
    /// The message file Git passes a commit-msg hook, when one is given.
    pub message: Option<&'a Path>,
    /// Whether `--owner` requires the owner policy.
    pub owner_required: bool,
    pub console: Console,
    pub cancel: &'a Cancel,
}

/// Run the commit audit, record its outcome in `report` and say it.
pub fn run(audit: &CommitAudit, report: &mut Report) -> Ended {
    for (field, value) in [
        ("scope", Value::from("commit")),
        ("changed_paths", Value::from(0)),
        ("message_checked", Value::from(false)),
        ("owner_policy", Value::from(false)),
    ] {
        report.data.insert(field.into(), value);
    }
    let refuse = |report: &mut Report, code: &str, message: String| {
        eprintln!("relkit audit: {message}");
        report.error(code, message);
        Ended::Exit(2)
    };
    let root = owner::resolve(audit.root);
    let rules = match owner::select(&root, audit.owner_required) {
        Ok(None) => {
            audit.console.say(
                "relkit audit: this checkout configures no owner policy; the commit check \
                 has nothing to judge",
            );
            return Ended::Exit(0);
        }
        Ok(Some(policy)) => policy.load(),
        Err(error) => Err(error),
    };
    let rules = match rules {
        Ok(rules) => rules,
        Err(error) => return refuse(report, "configuration_error", error.to_string()),
    };
    report.data.insert("owner_policy".into(), true.into());
    let verdict = match judge(
        &root,
        &OwnerChecks::new(&rules),
        audit.message,
        audit.cancel,
    ) {
        Ok(verdict) => verdict,
        Err(Fault::Interrupted) => return Ended::Interrupted,
        Err(fault) => return refuse(report, "check_error", fault.to_string()),
    };
    if audit.owner_required {
        // The verdict and the exit stay as they are: the pre-push guard refuses the push.
        for (path, message) in native::commit_warnings(&root, &verdict.touched) {
            eprintln!("relkit audit: {message}");
            report.warnings.push(json!({
                "code": native::GUARDED_INPUT_CHANGED,
                "message": message,
                "path": path,
            }));
        }
    }
    report
        .data
        .insert("changed_paths".into(), verdict.changed_paths.into());
    report
        .data
        .insert("message_checked".into(), audit.message.is_some().into());
    if !verdict.findings.is_empty() {
        eprintln!("relkit audit: failed");
        for finding in &verdict.findings {
            report.error("check_failed", finding.to_string());
            eprintln!("  {finding}");
        }
        eprintln!(
            "relkit audit: only what this commit adds was checked; remove the finding from \
             the staged change or the message, then commit again"
        );
        return Ended::Exit(1);
    }
    let message = if audit.message.is_some() {
        " and the message"
    } else {
        ""
    };
    audit.console.say(&format!(
        "relkit audit: passed ({} staged path(s){message} checked) (owner policy enforced)",
        verdict.changed_paths
    ));
    Ended::Exit(0)
}

/// Judge what the next commit adds in `root`, and its message when one is given.
pub fn judge(
    root: &Path,
    checks: &OwnerChecks<'_>,
    message: Option<&Path>,
    cancel: &Cancel,
) -> Result<Verdict, Fault> {
    let listed = staged_changes(root, cancel)?;
    let touched = touched(&listed);
    let changes: Vec<Change> = listed
        .into_iter()
        .filter(|change| change.status != b'D')
        .collect();
    let hunks = if changes.is_empty() {
        HashMap::new()
    } else {
        added_hunks(root, cancel)?
    };
    let mut found: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut record = |path: &str, kind: &str, detail: &str| {
        if KINDS.contains(&kind) {
            found
                .entry((path.to_owned(), kind.to_owned()))
                .or_insert_with(|| detail.to_owned());
        }
    };
    // Objects judged whole, each once, in the order they were first met, with the
    // changes that hold them.
    let mut whole: Vec<(&str, Vec<&Change>)> = Vec::new();
    for change in &changes {
        if NEW_NAME.contains(&change.status) {
            for kind in rules::kinds_in_path(&change.path, &checks.path()) {
                record(&change.path, kind, "");
            }
        }
        if change.new_mode == GITLINK || change.old_object == change.new_object {
            continue;
        }
        match hunks.get(&change.bytes) {
            Some(texts) => {
                for text in texts {
                    let findings = rules::text_findings(text, &checks.text(&change.path));
                    for (kind, detail) in findings.iter() {
                        record(&change.path, kind, detail);
                    }
                }
            }
            None => match whole
                .iter_mut()
                .find(|(object, _)| *object == change.new_object)
            {
                Some((_, held)) => held.push(change),
                None => whole.push((&change.new_object, vec![change])),
            },
        }
    }
    let objects: Vec<String> = whole
        .iter()
        .map(|(object, _)| (*object).to_owned())
        .collect();
    for ((_, held), (_, payload)) in whole
        .iter()
        .zip(git::batch_objects(root, &objects, "blob", cancel)?)
    {
        for change in held {
            // A commit's findings have no baseline, so an owner-policy member changes
            // nothing here.
            let content = payload::owner_details(&payload, checks.text(&change.path));
            for (kind, detail) in &content.details {
                record(&change.path, kind, detail);
            }
        }
    }
    if let Some(path) = message {
        let text = message_text(root, path, cancel)?;
        // The message is reported by kind alone.
        for (kind, _) in rules::text_findings(&text, &checks.text("")).iter() {
            record(MESSAGE, kind, "");
        }
    }
    Ok(Verdict {
        findings: found
            .into_iter()
            .map(|((path, kind), detail)| Finding { path, kind, detail })
            .collect(),
        changed_paths: changes.len(),
        touched,
    })
}

/// Every path `changes` adds, changes, deletes or renames, each once, in the order of
/// the listing: a rename by its old name and its new one, since the commit removes the
/// one and creates the other.
pub fn touched(changes: &[Change]) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for change in changes {
        for path in change.renamed_from.iter().chain([&change.path]) {
            if !paths.contains(path) {
                paths.push(path.clone());
            }
        }
    }
    paths
}

/// The paths the next commit adds, changes, renames, retypes or deletes.
pub fn staged_changes(root: &Path, cancel: &Cancel) -> Result<Vec<Change>, Fault> {
    let mut arguments = vec!["diff"];
    arguments.extend(DIFF_OPTIONS);
    arguments.extend([LISTED, "--raw", "-z", "--no-abbrev"]);
    let output = git::run(root, &arguments, None, cancel)?;
    if !output.success() {
        return Err(Fault::Failed(
            output.message("git diff could not list the staged changes"),
        ));
    }
    parse_raw(&output.stdout)
}

/// The records of `git diff --raw -z`: metadata, then the path, or for a rename or copy
/// its source and then its destination, each ended by a NUL.
fn parse_raw(stdout: &[u8]) -> Result<Vec<Change>, Fault> {
    let fields: Vec<&[u8]> = stdout.split(|byte| *byte == 0).collect();
    let mut changes = Vec::new();
    let mut index = 0;
    while let Some(record) = fields.get(index).filter(|record| !record.is_empty()) {
        let unexpected = || {
            Fault::Failed(format!(
                "git diff --raw returned an unexpected record: {:?}",
                String::from_utf8_lossy(record)
            ))
        };
        let metadata = String::from_utf8_lossy(record);
        let metadata: Vec<&str> = metadata
            .trim_start_matches(':')
            .split_whitespace()
            .collect();
        let [_old_mode, new_mode, old_object, new_object, status] = metadata[..] else {
            return Err(unexpected());
        };
        let status = status.as_bytes()[0];
        // A rename or copy names its source before its destination; only the
        // destination is in the commit.
        index += if b"RC".contains(&status) { 3 } else { 2 };
        let path = fields.get(index - 1).ok_or_else(unexpected)?;
        let renamed_from =
            (status == b'R').then(|| String::from_utf8_lossy(fields[index - 2]).into_owned());
        changes.push(Change {
            path: String::from_utf8_lossy(path).into_owned(),
            bytes: path.to_vec(),
            status,
            renamed_from,
            old_object: old_object.to_owned(),
            new_object: new_object.to_owned(),
            new_mode: new_mode.to_owned(),
        });
    }
    Ok(changes)
}

/// The lines each staged text file gains, one string per contiguous hunk.
///
/// Every file Git shows as text has an entry, an empty one when the change only removes
/// lines. Files Git shows as binary have none; the caller judges their object whole.
/// Each entry is keyed by the path's bytes, as [`Change::bytes`] holds them.
pub fn added_hunks(root: &Path, cancel: &Cancel) -> Result<HashMap<Vec<u8>, Vec<String>>, Fault> {
    let mut arguments = vec!["-c", "core.quotePath=false", "diff"];
    arguments.extend(DIFF_OPTIONS);
    arguments.extend([
        SHOWN,
        "--no-color",
        "--unified=0",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ]);
    let output = git::run(root, &arguments, None, cancel)?;
    if !output.success() {
        return Err(Fault::Failed(
            output.message("git diff could not show the staged changes"),
        ));
    }
    Ok(parse_hunks(&output.stdout))
}

fn parse_hunks(stdout: &[u8]) -> HashMap<Vec<u8>, Vec<String>> {
    let mut hunks: HashMap<Vec<u8>, Vec<String>> = HashMap::new();
    let mut target: Option<Vec<u8>> = None;
    let mut in_header = false;
    let mut current: Option<Vec<&[u8]>> = None;
    let close = |hunks: &mut HashMap<Vec<u8>, Vec<String>>,
                 target: &Option<Vec<u8>>,
                 current: &Option<Vec<&[u8]>>| {
        if let (Some(target), Some(lines)) = (target, current)
            && !lines.is_empty()
        {
            let text = String::from_utf8_lossy(&lines.join(&b'\n')).into_owned();
            hunks.entry(target.clone()).or_default().push(text);
        }
    };
    for line in stdout.split(|byte| *byte == b'\n') {
        if line.starts_with(b"diff --git ") {
            close(&mut hunks, &target, &current);
            (target, in_header, current) = (None, true, None);
        } else if in_header && line.starts_with(b"+++ ") {
            let name = unquote(trim_end(&line[4..], b'\t'));
            // A type change is shown as a deletion and a creation; the deletion's side
            // adds nothing.
            target = name.strip_prefix(b"b/").map(<[u8]>::to_vec);
            if let Some(target) = &target {
                hunks.entry(target.clone()).or_default();
            }
        } else if line.starts_with(b"@@") {
            close(&mut hunks, &target, &current);
            (in_header, current) = (false, Some(Vec::new()));
        } else if let Some(lines) = &mut current
            && let Some(added) = line.strip_prefix(b"+")
        {
            lines.push(trim_end(added, b'\r'));
        }
    }
    close(&mut hunks, &target, &current);
    hunks
}

/// `bytes` without every trailing `byte`.
fn trim_end(bytes: &[u8], byte: u8) -> &[u8] {
    let end = bytes
        .iter()
        .rposition(|last| *last != byte)
        .map_or(0, |at| at + 1);
    &bytes[..end]
}

/// A path Git wrote in C-style quotes, as its bytes; an unquoted path as it is.
fn unquote(raw: &[u8]) -> Vec<u8> {
    let Some(body) = raw
        .strip_prefix(b"\"")
        .and_then(|rest| rest.strip_suffix(b"\""))
    else {
        return raw.to_vec();
    };
    let mut answer = Vec::with_capacity(body.len());
    let mut index = 0;
    while index < body.len() {
        let byte = body[index];
        if byte != b'\\' || index + 1 == body.len() {
            answer.push(byte);
            index += 1;
            continue;
        }
        let escaped = body[index + 1];
        let octal = body
            .get(index + 1..index + 4)
            .filter(|digits| digits.iter().all(|digit| (b'0'..=b'7').contains(digit)));
        if let Some(value) = c_escape(escaped) {
            answer.push(value);
            index += 2;
        } else if let Some(digits) = octal {
            let value = digits
                .iter()
                .fold(0u32, |value, digit| value * 8 + u32::from(digit - b'0'));
            answer.push((value & 0xFF) as u8);
            index += 4;
        } else {
            answer.push(escaped);
            index += 2;
        }
    }
    answer
}

/// The byte a C escape letter stands for.
fn c_escape(letter: u8) -> Option<u8> {
    Some(match letter {
        b'a' => 7,
        b'b' => 8,
        b't' => 9,
        b'n' => 10,
        b'v' => 11,
        b'f' => 12,
        b'r' => 13,
        b'"' => b'"',
        b'\\' => b'\\',
        _ => return None,
    })
}

/// The message Git will record, cleaned up as Git will clean it up.
pub fn message_text(root: &Path, path: &Path, cancel: &Cancel) -> Result<String, Fault> {
    let bytes = std::fs::read(path).map_err(|error| {
        Fault::Failed(format!(
            "could not read the commit message {}: {error}",
            path.display()
        ))
    })?;
    let editor = std::env::var_os("GIT_EDITOR").is_none_or(|editor| editor != NO_EDITOR);
    let cleanup = Cleanup::chosen(configured_cleanup(root, cancel)?.as_deref(), editor);
    recorded_message(
        root,
        String::from_utf8_lossy(&bytes).into_owned(),
        cleanup,
        cancel,
    )
}

/// What Git runs the commit-msg hook with in `GIT_EDITOR` exactly when it opens no editor.
const NO_EDITOR: &str = ":";

/// The cleanup Git applies to a commit message (`git commit --cleanup`, `commit.cleanup`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cleanup {
    /// Comment lines removed, whitespace tidied.
    Strip,
    /// Whitespace tidied, comment lines kept.
    Whitespace,
    /// The message as it is.
    Verbatim,
    /// As `Whitespace`, and everything from the scissors line on removed.
    Scissors,
}

impl Cleanup {
    /// The cleanup for `commit.cleanup` set to `configured`, after an editor ran or not.
    ///
    /// Unset or `default`, Git strips comments only from a message an editor ran on;
    /// `scissors` cuts only after an editor, otherwise it is `whitespace`. A `--cleanup`
    /// option given to `git commit` is not visible to the hook.
    pub fn chosen(configured: Option<&str>, editor: bool) -> Cleanup {
        match configured {
            Some("strip") => Cleanup::Strip,
            Some("whitespace") => Cleanup::Whitespace,
            Some("verbatim") => Cleanup::Verbatim,
            Some("scissors") if editor => Cleanup::Scissors,
            Some("scissors") => Cleanup::Whitespace,
            _ if editor => Cleanup::Strip,
            _ => Cleanup::Whitespace,
        }
    }
}

/// `commit.cleanup` as Git reads it in `root`, or `None` when it is unset.
fn configured_cleanup(root: &Path, cancel: &Cancel) -> Result<Option<String>, Fault> {
    let output = git::run(root, &["config", "--get", "commit.cleanup"], None, cancel)?;
    match output.code {
        0 => Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        )),
        1 => Ok(None),
        _ => Err(Fault::Failed(
            output.message("git config could not read commit.cleanup"),
        )),
    }
}

/// `text` as Git records it under `cleanup`.
///
/// `Strip` also cuts at the scissors line: below it `git commit --verbose` appends the
/// diff, which Git drops, and the hook cannot see whether `--verbose` was given.
pub fn recorded_message(
    root: &Path,
    mut text: String,
    cleanup: Cleanup,
    cancel: &Cancel,
) -> Result<String, Fault> {
    if cleanup == Cleanup::Verbatim {
        return Ok(text);
    }
    if matches!(cleanup, Cleanup::Strip | Cleanup::Scissors)
        && let Some(cut) = SCISSORS.find(&text)
    {
        text.truncate(cut.start());
    }
    // `git stripspace` reads the comment character Git uses in this repository.
    let arguments: &[&str] = if cleanup == Cleanup::Strip {
        &["stripspace", "--strip-comments"]
    } else {
        &["stripspace"]
    };
    let stripped = git::run(root, arguments, Some(text.into_bytes()), cancel)?;
    if !stripped.success() {
        return Err(Fault::Failed(stripped.message("git stripspace failed")));
    }
    Ok(String::from_utf8_lossy(&stripped.stdout).into_owned())
}

#[cfg(test)]
mod tests;
