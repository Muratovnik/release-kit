//! History a remote already holds (`audit.published_history`, `PublishedFindings` and
//! `publication._report_published`): the owner policy's findings in it are listed, not
//! refused.
//!
//! Rewriting what a remote holds cannot take it back, and a remote that keeps immutable
//! releases does not let it be rewritten at all, so refusing it would refuse every audit
//! from then on. Anything else stays a refusal: new content, a ref name, an annotated
//! tag, and every public rule.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use serde_json::{Map, Value, json};

use super::history::blob_inventory;
use super::push::is_remote_name;
use crate::fault::Fault;
use crate::git;
use crate::output::Report;
use crate::owner::Policy;
use crate::process::Cancel;
use crate::rules;
use crate::text::pystr::{repr, splitlines, strip};

/// What one remote already holds, as its remote-tracking refs record it.
///
/// Only objects reachable from `refs/remotes/<remote>/*` count. A tag does not make its
/// commit published: a release creates its tag before it pushes, and nothing in a
/// checkout tells a fetched tag from a local one without asking the remote.
#[derive(Debug)]
pub struct PublishedHistory<'a> {
    pub remote: String,
    pub commits: HashSet<String>,
    /// The blobs and path names of those commits. Listing them walks the whole history
    /// the remote holds, seconds in a large repository, and only a finding of the owner
    /// policy asks for them, so the first one does.
    contents: OnceLock<Result<Contents, Fault>>,
    source: Source<'a>,
}

#[derive(Debug, Clone, Default)]
struct Contents {
    blobs: HashSet<String>,
    paths: HashSet<String>,
}

/// Where a published history's contents are read from.
#[derive(Debug, Clone)]
struct Source<'a> {
    root: &'a Path,
    /// The remote-tracking refs that stand for no commit.
    tips: Vec<String>,
    cancel: &'a Cancel,
}

impl PublishedHistory<'_> {
    /// The contents; without them when they cannot be read, which
    /// [`PublishedFindings::fault`] then tells.
    fn contents(&self) -> Option<&Contents> {
        self.contents
            .get_or_init(|| {
                let Source { root, tips, cancel } = &self.source;
                let selection = [format!("--remotes={}", self.remote)];
                let inventory = blob_inventory(root, &selection, Some(tips), cancel)?;
                Ok(Contents {
                    paths: inventory
                        .path_names()
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                    blobs: inventory.paths.into_keys().collect(),
                })
            })
            .as_ref()
            .ok()
    }
}

/// `audit._local_url`: whether Git reaches `url` on this machine, by Git's own reading
/// of a URL. `C:/x` is a drive on Windows and an ssh host named C everywhere else.
pub fn is_local_url(url: &str) -> bool {
    if let Some((scheme, _)) = url.split_once("://") {
        return scheme.eq_ignore_ascii_case("file");
    }
    let (Some(colon), slash) = (url.find(':'), url.find('/')) else {
        return true;
    };
    if slash.is_some_and(|slash| slash < colon) {
        return true;
    }
    cfg!(windows) && url.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) && colon == 1
}

/// `audit.published_history`: what `remote` already holds, or `None`, with a line saying
/// which and why.
///
/// A remote at a path on this machine publishes nothing: a clone made from the working
/// checkout has every local branch of that checkout under its `origin`, so counting
/// those as published would pass the whole unpublished history.
pub fn published_history<'a>(
    root: &'a Path,
    remote: &str,
    cancel: &'a Cancel,
) -> Result<(Option<PublishedHistory<'a>>, String), Fault> {
    let nothing = |why: String| Ok((None, format!("no history counts as published: {why}")));
    if !is_remote_name(remote) {
        return nothing(format!("{} cannot name a Git remote", repr(remote)));
    }
    let url = git::run(root, &["remote", "get-url", remote], None, cancel)?;
    if !url.success() {
        return nothing(format!("{remote} is not a configured remote"));
    }
    if is_local_url(strip(&String::from_utf8_lossy(&url.stdout))) {
        return nothing(format!(
            "{remote} is a path on this machine, which publishes nothing"
        ));
    }
    let tracking = format!("refs/remotes/{remote}");
    let references = git::run(
        root,
        &[
            "for-each-ref",
            "--format=%(objectname) %(objecttype)",
            &tracking,
        ],
        None,
        cancel,
    )?;
    if !references.success() {
        return Err(Fault::Failed(
            references.message("Git remote-tracking ref lookup failed"),
        ));
    }
    let references = String::from_utf8_lossy(&references.stdout);
    let references = splitlines(&references);
    if references.is_empty() {
        return nothing(format!(
            "{remote} has no remote-tracking refs; `git fetch {remote}` records what it holds"
        ));
    }
    // A commit's contents come with the walk; any other object is read by itself.
    let mut tips: Vec<String> = references
        .into_iter()
        .filter(|record| !record.ends_with(" commit"))
        .filter_map(|record| record.split_whitespace().next())
        .map(str::to_owned)
        .collect();
    tips.sort();
    tips.dedup();
    let selection = format!("--remotes={remote}");
    let commits = git::run(root, &["rev-list", &selection], None, cancel)?;
    if !commits.success() {
        return Err(Fault::Failed(
            commits.message("Git published revision inventory failed"),
        ));
    }
    let commits: HashSet<String> = splitlines(&String::from_utf8_lossy(&commits.stdout))
        .into_iter()
        .flat_map(str::split_whitespace)
        .map(str::to_owned)
        .collect();
    let published = PublishedHistory {
        remote: remote.to_owned(),
        commits,
        contents: OnceLock::new(),
        source: Source { root, tips, cancel },
    };
    let basis = format!(
        "published history: {} commit(s) reachable from refs/remotes/{remote}/",
        published.commits.len()
    );
    Ok((Some(published), basis))
}

/// The owner policy's findings in history a remote already holds: each is taken where it
/// is found, by the object it is found in, and counted instead of failing.
///
/// `machine-observation` is listed only while the public rule that also reports it is
/// off, since a finding cannot tell which of the two made it.
#[derive(Debug)]
pub struct PublishedFindings<'a> {
    pub published: PublishedHistory<'a>,
    kinds: Vec<&'static str>,
    /// Each subject and kind with how often it was taken. The blob scan runs on its own
    /// thread beside the other history stages.
    counts: Mutex<BTreeMap<(String, String), u64>>,
}

impl<'a> PublishedFindings<'a> {
    pub fn new(published: PublishedHistory<'a>, forbid_machine_observations: bool) -> Self {
        let mut kinds = vec![
            rules::DECLARED_NAME,
            rules::OWNER_WORKFLOW,
            rules::PERSONAL_DATA,
        ];
        if !forbid_machine_observations {
            kinds.push(rules::MACHINE_OBSERVATION);
        }
        PublishedFindings {
            published,
            kinds,
            counts: Mutex::new(BTreeMap::new()),
        }
    }

    /// Whether a finding of `kind` can be listed at all.
    pub fn lists(&self, kind: &str) -> bool {
        self.kinds.contains(&kind)
    }

    /// Why what the remote holds could not be read, once a finding asked for it: the
    /// findings it left refused are then no verdict.
    pub fn fault(&self) -> Option<Fault> {
        self.published.contents.get()?.as_ref().err().cloned()
    }

    fn take(&self, kind: &str, subject: &str, held: impl FnOnce() -> bool) -> bool {
        if !self.lists(kind) || !held() {
            return false;
        }
        let mut counts = self.counts.lock().expect("the published counts");
        *counts
            .entry((subject.to_owned(), kind.to_owned()))
            .or_default() += 1;
        true
    }

    /// Whether a finding in this blob's content is listed instead of refused.
    pub fn blob(&self, kind: &str, object: &str, relative: &str) -> bool {
        self.take(kind, relative, || {
            let contents = self.published.contents();
            contents.is_some_and(|contents| contents.blobs.contains(object))
        })
    }

    /// Whether a finding in this path's name is listed instead of refused.
    pub fn path(&self, kind: &str, relative: &str) -> bool {
        self.take(kind, relative, || {
            let contents = self.published.contents();
            contents.is_some_and(|contents| contents.paths.contains(relative))
        })
    }

    /// Whether a finding this commit carries is listed instead of refused.
    pub fn commit(&self, kind: &str, commit: &str, subject: &str) -> bool {
        self.take(kind, subject, || self.published.commits.contains(commit))
    }

    /// Each subject and kind listed, with its count, sorted.
    pub fn entries(&self) -> Vec<(String, String, u64)> {
        self.counts
            .lock()
            .expect("the published counts")
            .iter()
            .map(|((subject, kind), count)| (subject.clone(), kind.clone(), *count))
            .collect()
    }
}

/// What counted as published for one audit, and why.
#[derive(Debug)]
pub struct Published<'a> {
    /// `None` when nothing counts as published.
    pub listed: Option<PublishedFindings<'a>>,
    /// The line that says what counted and why; empty when nothing was looked up.
    pub basis: String,
}

impl<'a> Published<'a> {
    /// `publication._published_findings`: what `remote` already holds, to set the owner
    /// policy's findings in it apart. Without owner rules there is nothing to set apart,
    /// so nothing is looked up.
    pub fn look_up(
        root: &'a Path,
        policy: &Policy,
        remote: &str,
        cancel: &'a Cancel,
    ) -> Result<Published<'a>, Fault> {
        if policy.owner.is_none() {
            return Ok(Published {
                listed: None,
                basis: String::new(),
            });
        }
        let (published, basis) = published_history(root, remote, cancel)?;
        let forbid = policy.config.exposure.forbid_machine_observations;
        Ok(Published {
            listed: published.map(|published| PublishedFindings::new(published, forbid)),
            basis,
        })
    }

    /// Say what counted as published and list the owner policy's findings in it:
    /// `data.already_published`, the `already_published` warning and report lines.
    pub fn report(&self, report: &mut Report, say: impl Fn(&str)) {
        report.data.insert("already_published".into(), Value::Null);
        if !self.basis.is_empty() {
            say(&format!("relkit audit: {}", self.basis));
        }
        let Some(listed) = &self.listed else {
            return;
        };
        let entries = listed.entries();
        let remote = &listed.published.remote;
        let findings: Vec<Value> = entries
            .iter()
            .map(|(subject, kind, count)| json!({"subject": subject, "kind": kind, "count": count}))
            .collect();
        report.data.insert(
            "already_published".into(),
            json!({
                "remote": remote,
                "commits": listed.published.commits.len(),
                "findings": findings,
            }),
        );
        if entries.is_empty() {
            return;
        }
        let total: u64 = entries.iter().map(|(_, _, count)| count).sum();
        let message = format!(
            "{total} owner-policy finding(s) in history {remote} already holds are listed, not \
             refused"
        );
        let mut warning = Map::new();
        warning.insert("code".into(), "already_published".into());
        warning.insert("message".into(), message.clone().into());
        report.warnings.push(Value::Object(warning));
        say(&format!("relkit audit: {message}:"));
        for (subject, kind, count) in &entries {
            say(&format!("  {subject}: {kind} ({count})"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_read_as_git_reads_them() {
        // As the reference's table: a scheme decides, then a colon before any slash names
        // a host, except a drive letter on Windows.
        for (url, local) in [
            ("file:///srv/project.git", true),
            ("FILE:///srv/project.git", true),
            ("https://example.invalid/project.git", false),
            ("ssh://example.invalid/project.git", false),
            ("git@example.invalid:project.git", false),
            ("../project.git", true),
            ("/srv/project.git", true),
            ("project.git", true),
            ("./a:b", true),
        ] {
            assert_eq!(is_local_url(url), local, "{url}");
        }
        assert_eq!(is_local_url("C:/x"), cfg!(windows));
        assert_eq!(is_local_url("C:\\x"), cfg!(windows));
        assert!(!is_local_url("CC:/x"));
    }

    #[test]
    fn a_finding_is_listed_only_for_an_owner_kind_the_remote_holds() {
        let cancel = Cancel::new();
        let published = || PublishedHistory {
            remote: "origin".into(),
            commits: HashSet::from(["c1".to_owned()]),
            contents: OnceLock::from(Ok(Contents {
                blobs: HashSet::from(["b1".to_owned()]),
                paths: HashSet::from(["docs/a.md".to_owned()]),
            })),
            source: Source {
                root: Path::new("unread"),
                tips: Vec::new(),
                cancel: &cancel,
            },
        };
        let listed = PublishedFindings::new(published(), false);
        assert!(listed.blob(rules::DECLARED_NAME, "b1", "a.md"));
        assert!(listed.blob(rules::DECLARED_NAME, "b1", "a.md"));
        assert!(!listed.blob(rules::DECLARED_NAME, "b2", "a.md"));
        assert!(!listed.blob(rules::HOME_DIRECTORY, "b1", "a.md"));
        assert!(listed.path(rules::OWNER_WORKFLOW, "docs/a.md"));
        assert!(listed.commit(rules::MACHINE_OBSERVATION, "c1", "commit message"));
        assert!(!listed.commit(rules::PERSONAL_DATA, "c2", "commit message"));
        assert_eq!(
            listed.entries(),
            [
                ("a.md".into(), rules::DECLARED_NAME.into(), 2),
                (
                    "commit message".into(),
                    rules::MACHINE_OBSERVATION.into(),
                    1
                ),
                ("docs/a.md".into(), rules::OWNER_WORKFLOW.into(), 1),
            ]
        );
        // The public rule that also reports a machine observation keeps it refused.
        let forbidden = PublishedFindings::new(published(), true);
        assert!(!forbidden.commit(rules::MACHINE_OBSERVATION, "c1", "commit message"));
        assert!(forbidden.entries().is_empty());
    }
}
