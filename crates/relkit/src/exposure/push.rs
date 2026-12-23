//! The push audit (`publication.run_push`): what one push publishes, judged by the
//! history rules over the pushed range alone, as the pre-push hook runs it.
//!
//! Nothing else is read. Not the worktree, so a dirty checkout cannot block a clean
//! push, and not the refs this push does not publish, so another branch's finding
//! cannot either. The whole history is judged by `audit --history`, which is how a
//! release is checked.

use std::path::Path;

use serde_json::{Value, json};

use super::history::History;
use super::published::Published;
use crate::audit::{Console, Verdict};
use crate::engines::provision::{self, Provisioning};
use crate::engines::run::{self, BETTERLEAKS_FINDINGS_EXIT, Context};
use crate::fault::Fault;
use crate::git;
use crate::guard;
use crate::output::Report;
use crate::owner;
use crate::process::Cancel;
use crate::storage::Workspace;
use crate::text::pystr::{splitlines, strip};

/// Revisions that select no commit, for a push that carries none.
const NO_COMMITS: [&str; 3] = ["--all", "--not", "--all"];

/// Whether `text` is a full object name, SHA-1 or SHA-256.
pub fn is_object_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64)
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether `remote` is a plain remote name, which may become a ref glob. A bare URL is
/// what Git passes when the destination has no name, and it has no remote-tracking refs.
pub fn is_remote_name(remote: &str) -> bool {
    remote.split('/').all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._+@-".contains(&byte))
    })
}

/// One line Git writes to a pre-push hook: what the push would do to one ref.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushedRef {
    pub local_ref: String,
    pub local_sha: String,
    pub remote_ref: String,
    pub remote_sha: String,
}

impl PushedRef {
    pub fn deletes(&self) -> bool {
        self.local_sha.bytes().all(|byte| byte == b'0')
    }

    pub fn creates(&self) -> bool {
        self.remote_sha.bytes().all(|byte| byte == b'0')
    }
}

/// `audit.parse_push_updates`: the lines of a pre-push hook's standard input, or why
/// one of them is not an update.
pub fn parse_updates(text: &str) -> Result<Vec<PushedRef>, String> {
    let mut updates = Vec::new();
    for (index, line) in splitlines(text).into_iter().enumerate() {
        if strip(line).is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split(' ').collect();
        match fields[..] {
            [local_ref, local_sha, remote_ref, remote_sha]
                if is_object_id(local_sha) && is_object_id(remote_sha) =>
            {
                updates.push(PushedRef {
                    local_ref: local_ref.to_owned(),
                    local_sha: local_sha.to_owned(),
                    remote_ref: remote_ref.to_owned(),
                    remote_sha: remote_sha.to_owned(),
                });
            }
            _ => {
                return Err(format!(
                    "pre-push input line {} is not '<local ref> <local sha> <remote ref> \
                     <remote sha>'",
                    index + 1
                ));
            }
        }
    }
    Ok(updates)
}

/// The part of history one push publishes, and nothing else.
///
/// `revisions` selects exactly the commits the remote does not have, as arguments for
/// `git log` and `git rev-list`; it selects nothing when only a non-commit object is
/// pushed. `references` are the remote ref names with their objects' types and names,
/// and `tips` every pushed object that stands for no commit, so a ref aimed at a tree or
/// blob is still read. `commits` are the selected commits, in Git's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushScope {
    pub revisions: Vec<String>,
    pub references: Vec<(String, String, String)>,
    pub tips: Vec<String>,
    pub commits: Vec<String>,
}

impl PushScope {
    /// The scanner's log options for the pushed range.
    pub fn log_opts(&self) -> String {
        self.revisions.join(" ")
    }
}

/// Why the pushed objects could not be typed.
const INVENTORY: &str = "Git pushed object inventory failed";

/// The type Git reports for each name, or `missing`, in order; `failure` says what
/// failed when Git cannot answer at all.
pub(super) fn object_types(
    root: &Path,
    names: &[String],
    failure: &str,
    cancel: &Cancel,
) -> Result<Vec<String>, Fault> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let stdin: String = names.iter().map(|name| format!("{name}\n")).collect();
    let output = git::run(
        root,
        &["cat-file", "--batch-check=%(objecttype)"],
        Some(stdin.into_bytes()),
        cancel,
    )?;
    if !output.success() {
        return Err(Fault::Failed(output.message(failure)));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let kinds: Vec<String> = splitlines(&stdout)
        .into_iter()
        .map(|line| {
            if line.ends_with(" missing") {
                "missing".to_owned()
            } else {
                strip(line).to_owned()
            }
        })
        .collect();
    if kinds.len() != names.len() {
        return Err(Fault::failed(
            "Git pushed object inventory returned an unexpected record count",
        ));
    }
    Ok(kinds)
}

/// `audit.push_scope`: the commits new to `remote`, from the pushed objects.
///
/// An update names the remote's current tip, so the new commits are those it does not
/// contain. A new ref, or a tip this checkout never fetched, falls back to everything
/// the remote-tracking refs of that remote already hold; a destination with none (an
/// empty remote, or a bare URL) is entirely new. Other remotes and local-only branches
/// are not part of what is published, so they are not part of the verdict.
pub fn push_scope(
    root: &Path,
    remote: &str,
    updates: &[PushedRef],
    cancel: &Cancel,
) -> Result<PushScope, Fault> {
    let live: Vec<&PushedRef> = updates.iter().filter(|update| !update.deletes()).collect();
    let words = |items: &[&str]| items.iter().map(|item| (*item).to_owned()).collect();
    if live.is_empty() {
        return Ok(PushScope {
            revisions: words(&NO_COMMITS),
            references: Vec::new(),
            tips: Vec::new(),
            commits: Vec::new(),
        });
    }
    let mut local: Vec<String> = live.iter().map(|update| update.local_sha.clone()).collect();
    local.sort();
    local.dedup();
    let mut remote_ids: Vec<String> = live
        .iter()
        .filter(|update| !update.creates())
        .map(|update| update.remote_sha.clone())
        .collect();
    remote_ids.sort();
    remote_ids.dedup();
    // One Git process types each pushed object, what it peels to and the remote's tips.
    let names: Vec<String> = local
        .iter()
        .cloned()
        .chain(local.iter().map(|name| format!("{name}^{{}}")))
        .chain(remote_ids.iter().map(|name| format!("{name}^{{commit}}")))
        .collect();
    let kinds = object_types(root, &names, INVENTORY, cancel)?;
    let (direct, rest) = kinds.split_at(local.len());
    let (peeled, remote_kinds) = rest.split_at(local.len());
    if direct.iter().chain(peeled).any(|kind| kind == "missing") {
        return Err(Fault::failed(
            "a pushed object is not available in this repository",
        ));
    }
    let commits: Vec<&str> = local
        .iter()
        .zip(peeled)
        .filter(|(_, kind)| *kind == "commit")
        .map(|(name, _)| name.as_str())
        .collect();
    let tips = local
        .iter()
        .zip(peeled)
        .filter(|(_, kind)| *kind != "commit")
        .map(|(name, _)| name.clone())
        .collect();
    let mut negatives: Vec<String> = remote_ids
        .iter()
        .zip(remote_kinds)
        .filter(|(_, kind)| *kind == "commit")
        .map(|(name, _)| name.clone())
        .collect();
    let unknown = live.iter().any(|update| update.creates()) || negatives.len() != remote_ids.len();
    if unknown && is_remote_name(remote) {
        negatives.push(format!("--remotes={remote}"));
    }
    let mut revisions: Vec<String> = words(&NO_COMMITS);
    let mut selected = Vec::new();
    if !commits.is_empty() {
        revisions = commits.iter().map(|commit| (*commit).to_owned()).collect();
        if !negatives.is_empty() {
            revisions.push("--not".into());
            revisions.extend(negatives);
        }
        let mut arguments = vec!["rev-list"];
        arguments.extend(revisions.iter().map(String::as_str));
        let listed = git::run(root, &arguments, None, cancel)?;
        if !listed.success() {
            return Err(Fault::Failed(
                listed.message("Git pushed revision inventory failed"),
            ));
        }
        selected = splitlines(&String::from_utf8_lossy(&listed.stdout))
            .into_iter()
            .filter(|commit| !commit.is_empty())
            .map(str::to_owned)
            .collect();
    }
    let kind_of = |sha: &str| {
        let index = local.binary_search_by(|name| name.as_str().cmp(sha));
        direct[index.expect("every pushed object was typed")].clone()
    };
    Ok(PushScope {
        revisions,
        references: live
            .iter()
            .map(|update| {
                (
                    update.remote_ref.clone(),
                    kind_of(&update.local_sha),
                    update.local_sha.clone(),
                )
            })
            .collect(),
        tips,
        commits: selected,
    })
}

/// A push audit to run.
pub struct PushAudit<'a> {
    /// The repository, as given.
    pub root: &'a Path,
    /// The destination remote Git passes the hook: a name or a URL.
    pub remote: &'a str,
    pub updates: Vec<PushedRef>,
    /// Whether `--owner` requires the owner policy and the pre-push guard.
    pub owner_required: bool,
    /// Where the secret scanner comes from.
    pub engines: &'a Provisioning,
    pub console: Console,
    pub cancel: &'a Cancel,
}

/// Run the push audit, record its outcome in `report` and say it.
pub fn run(audit: &PushAudit, report: &mut Report) -> Verdict {
    report.data.insert("scope".into(), "push".into());
    report.data.insert("remote".into(), audit.remote.into());
    report.data.insert("pushed_commits".into(), 0.into());
    report.data.insert(
        "engines".into(),
        json!({"betterleaks": null, "lychee": null}),
    );
    let refuse = |report: &mut Report, code: &str, message: String| {
        eprintln!("relkit audit: {message}");
        report.error(code, message);
        Verdict::Exit(2)
    };
    // Empty input is a real push, not a broken hook: Git runs pre-push with nothing on
    // standard input when every ref is already up to date. Refusing it would fail each
    // `git push` that has nothing to send.
    if audit.updates.iter().all(PushedRef::deletes) {
        audit
            .console
            .say("relkit audit: nothing is being pushed; passed");
        return Verdict::Exit(0);
    }
    let policy = match owner::load_policy(audit.root, audit.owner_required) {
        Ok(policy) => policy,
        Err(error) => return refuse(report, "configuration_error", error.to_string()),
    };
    let root = policy.config.root.as_path();
    let scope = match push_scope(root, audit.remote, &audit.updates, audit.cancel) {
        Ok(scope) => scope,
        Err(Fault::Interrupted) => return Verdict::Interrupted,
        Err(fault) => return refuse(report, "check_error", fault.to_string()),
    };
    let commits = scope.commits.len();
    // The secret scanner reads the same commits and needs nothing the rules find, so it
    // runs beside them; what the rules found is reported first.
    let (judged, scanned) = std::thread::scope(|threads| {
        let scanned =
            (commits > 0).then(|| threads.spawn(|| secrets(audit, root, &policy, &scope)));
        // A pushed commit can carry a blob the remote already holds, inherited unchanged
        // or brought back by a merge or a revert. The push does not publish it again.
        let judged =
            Published::look_up(root, &policy, audit.remote, audit.cancel).and_then(|published| {
                let failures = History::new(&policy).failures(
                    root,
                    Some(&scope),
                    published.listed.as_ref(),
                    audit.cancel,
                )?;
                let guard_problem = if audit.owner_required {
                    guard::problem(root, Ok(&policy.config))
                } else {
                    None
                };
                Ok((published, failures, guard_problem))
            });
        let scanned = scanned.map(|scanned| {
            scanned
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        });
        (judged, scanned)
    });
    let (published, mut failures, guard_problem) = match judged {
        Ok(judged) => judged,
        Err(Fault::Interrupted) => return Verdict::Interrupted,
        Err(fault) => return refuse(report, "check_error", fault.to_string()),
    };
    report.data.insert("pushed_commits".into(), commits.into());
    published.report(report, |line| audit.console.say(line));
    failures.extend(guard_problem.iter().cloned());
    if let Some(scanned) = scanned {
        let code = match scanned {
            Ok(code) => code,
            Err(Fault::Interrupted) => return Verdict::Interrupted,
            Err(fault) => {
                let code = match fault {
                    Fault::CleanupUnconfirmed(_) => "engine_cleanup_unconfirmed",
                    _ => "engine_error",
                };
                return refuse(report, code, fault.to_string());
            }
        };
        report.data.insert(
            "engines".into(),
            json!({"betterleaks": code, "lychee": Value::Null}),
        );
        if code == BETTERLEAKS_FINDINGS_EXIT {
            failures.push("Betterleaks failed".into());
        } else if code != 0 {
            return refuse(
                report,
                "engine_error",
                format!("Betterleaks could not complete (exit {code})"),
            );
        }
    }
    if !failures.is_empty() {
        eprintln!("relkit audit: failed");
        failures.sort();
        failures.dedup();
        for failure in &failures {
            report.error("check_failed", failure.clone());
            eprintln!("  {failure}");
        }
        // A guard problem names its own fix; rewriting the commits does not cure it.
        if failures
            .iter()
            .any(|failure| Some(failure) != guard_problem.as_ref())
        {
            eprintln!(
                "relkit audit: only the commits being pushed were checked; remove the finding \
                 from them (for example with `git commit --amend` or an interactive rebase), \
                 then push again"
            );
        }
        return Verdict::Exit(1);
    }
    let suffix = if policy.owner.is_some() {
        " (owner policy enforced)"
    } else {
        ""
    };
    audit.console.say(&format!(
        "relkit audit: passed ({commits} pushed commit(s) checked){suffix}"
    ));
    Verdict::Exit(0)
}

/// Run the secret scanner over the pushed commits, in a workspace of its own.
fn secrets(
    audit: &PushAudit,
    root: &Path,
    policy: &owner::Policy,
    scope: &PushScope,
) -> Result<i64, Fault> {
    let executable = provision::resolve(
        &crate::engines::BETTERLEAKS,
        root,
        audit.engines,
        audit.cancel,
    )?;
    let mut workspace = Workspace::create(root, "engine-", audit.cancel)?;
    let mut context = Context {
        root,
        workspace: &mut workspace,
        // A Git scan reads the repository, not a snapshot.
        snapshot: root,
        stdout: audit.console.engine_output(),
        cancel: audit.cancel,
    };
    let code = run::betterleaks_git(
        &executable,
        &policy.config.exposure.betterleaks_config,
        &scope.log_opts(),
        &mut context,
    );
    workspace.finish(code.as_ref().err());
    code
}

#[cfg(test)]
mod tests;
