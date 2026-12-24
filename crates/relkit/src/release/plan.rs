//! A release plan (`coordinator.plan`, `show_plan`): everything a release of one
//! version will do, decided from the committed tree before anything runs, and the
//! notes a saved plan is checked against (`coordinator.notes_for`).
//!
//! A plan is read-only: it writes no service file and changes nothing on the
//! destination. Its JSON is the reference's key for key, so its fingerprint, the
//! `plan_sha256` a reviewer passes back as `--plan-hash`, is the same in both
//! implementations for the same inputs.

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::checks::{Runner, clean, require_guard, require_python};
use super::repo::Repo;
use super::saved::{Changelog, saved_settings};
use super::state::{described_plan, version_tag};
use super::{Publisher as Destination, Result, local, refused, versions};
use crate::canonical;
use crate::changelog::{self, commit_links, is_editorial, split_url, unquote, visible_lines};
use crate::config::release::{filename, fill_template, tree_path};
use crate::config::{self, CONFIG_NAME, Publisher, Release};
use crate::output::VERSION;
use crate::text::classes::is_space;
use crate::text::pystr;
use crate::text::unicode::casefold;

/// This host as Python's `sys.platform` names it, the name `smoke_platforms` lists.
pub fn platform() -> &'static str {
    if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}

/// The versions `regex`, a `version_pattern`, finds in a version file, as Python's
/// `re.findall` lists them: the group of each match, left to right, the text read with
/// CRLF line endings as LF. A group that takes no part in a match counts as empty.
pub fn found_versions(regex: &Regex, text: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n");
    regex
        .captures_iter(&text)
        .map(|found| found.get(1).map_or("", |group| group.as_str()).to_owned())
        .collect()
}

/// Every file of the tree at `sha` with its mode and blob, refused unless each is an
/// ordinary file whose name is a portable release path and no two names fold alike.
pub fn source_tree(repo: &Repo, sha: &str) -> Result<Vec<(String, String, String)>> {
    let listed = repo.call("git", &["ls-tree", "-r", "-z", "--full-tree", sha])?;
    let mut files = Vec::new();
    for record in listed.split('\0').filter(|record| !record.is_empty()) {
        let (metadata, name) = record
            .split_once('\t')
            .ok_or_else(|| refused("unexpected git ls-tree output"))?;
        let fields: Vec<&str> = metadata.split(' ').collect();
        let [mode, kind, oid] = fields[..] else {
            return Err(refused("unexpected git ls-tree output"));
        };
        if !matches!(mode, "100644" | "100755") || kind != "blob" {
            return Err(refused(
                "release source snapshot requires regular files; links and submodules need \
                 owner handling",
            ));
        }
        tree_path(name)?;
        files.push((mode.to_owned(), oid.to_owned(), name.to_owned()));
    }
    let folded: HashSet<String> = files
        .iter()
        .map(|(_, _, name)| casefold(name).into_owned())
        .collect();
    if folded.len() != files.len() {
        return Err(refused(
            "source filenames collide on case-insensitive hosts",
        ));
    }
    Ok(files)
}

/// The jobs of a workflow's block-style top-level `jobs:` mapping, by id, in order,
/// each with its literal display name: its id without `name:`, `None` for a name only
/// an expression gives. `None` when the mapping cannot be read without a YAML engine,
/// so the plan says so instead of guessing.
pub fn workflow_jobs(text: &str) -> Option<Vec<(String, Option<String>)>> {
    static HEADER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^jobs:[ \t]*(?:#.*)?$").expect("the jobs header"));
    static KEY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^( *)([A-Za-z_][A-Za-z0-9_-]*):[ \t]*(?:#.*)?$").expect("a job key")
    });
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^( *)name:[ \t]*(.*)$").expect("a name key"));
    let text = text.replace("\r\n", "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    let start = lines.iter().position(|line| HEADER.is_match(line))?;
    let mut jobs: Vec<(String, Option<String>)> = Vec::new();
    let mut indent = None;
    let mut child_indent = None;
    for line in &lines[start + 1..] {
        let stripped = pystr::strip(line);
        if stripped.is_empty() || stripped.starts_with('#') {
            continue;
        }
        if !line.starts_with(' ') {
            break;
        }
        let width = line.len() - line.trim_start_matches(' ').len();
        if line[width..].starts_with('\t') {
            return None;
        }
        let level = *indent.get_or_insert(width);
        if width < level {
            return None;
        }
        if width == level {
            let key = KEY.captures(line)?;
            let id = key[2].to_owned();
            if jobs.iter().any(|(known, _)| *known == id) {
                return None;
            }
            jobs.push((id.clone(), Some(id)));
            child_indent = None;
            continue;
        }
        let current = jobs.last_mut()?;
        if width == *child_indent.get_or_insert(width)
            && let Some(name) = NAME.captures(line)
        {
            current.1 = literal_scalar(&name[2]);
        }
    }
    (!jobs.is_empty()).then_some(jobs)
}

/// A plain or quoted YAML scalar; `None` for an expression, a block, an anchor or a
/// flow collection.
fn literal_scalar(raw: &str) -> Option<String> {
    let value = pystr::strip(raw);
    let value = match value.chars().next() {
        Some(quote @ ('\'' | '"')) => {
            let body = &value[1..];
            let mut end = body.find(quote);
            while quote == '\''
                && let Some(at) = end
                && body[at + 1..].starts_with('\'')
            {
                end = body[at + 2..].find(quote).map(|next| at + 2 + next);
            }
            let inner = &body[..end?];
            if quote == '\'' {
                inner.replace("''", "'")
            } else {
                inner.to_owned()
            }
        }
        _ => pystr::rstrip(value.split(" #").next().unwrap_or_default()).to_owned(),
    };
    let refused = value.is_empty()
        || value.contains("${{")
        || value.starts_with(['|', '>', '&', '*', '!', '{', '[']);
    (!refused).then_some(value)
}

/// What a plan can say about the required jobs before a tag exists: those the
/// workflow does not declare, those only an expression name could match, and the jobs
/// that gate nothing. A matrix job shows as `name (values)`; its prefix is the job.
pub struct Coverage {
    pub declared: Option<Vec<(String, Option<String>)>>,
    pub missing: Vec<String>,
    pub unverified: Vec<String>,
    pub optional: Vec<String>,
}

pub fn job_coverage(required: &[String], jobs: Option<Vec<(String, Option<String>)>>) -> Coverage {
    let Some(jobs) = jobs else {
        return Coverage {
            declared: None,
            missing: Vec::new(),
            unverified: required.to_vec(),
            optional: Vec::new(),
        };
    };
    let known: HashSet<&str> = jobs
        .iter()
        .filter_map(|(_, name)| name.as_deref())
        .collect();
    let base = |name: &str| name.split(" (").next().unwrap_or(name).to_owned();
    let unmatched: Vec<String> = required
        .iter()
        .filter(|name| !known.contains(name.as_str()) && !known.contains(base(name).as_str()))
        .cloned()
        .collect();
    let dynamic = jobs.iter().any(|(_, name)| name.is_none());
    let covered: HashSet<String> = required
        .iter()
        .cloned()
        .chain(required.iter().map(|name| base(name)))
        .collect();
    let optional = jobs
        .iter()
        .filter(|(job, name)| {
            name.as_ref()
                .is_some_and(|name| !covered.contains(job) && !covered.contains(name))
        })
        .map(|(job, _)| job.clone())
        .collect();
    let (missing, unverified) = if dynamic {
        (Vec::new(), unmatched)
    } else {
        (unmatched, Vec::new())
    };
    Coverage {
        declared: Some(jobs),
        missing,
        unverified,
        optional,
    }
}

impl Coverage {
    /// `workflow_jobs` of a plan.
    fn to_json(&self) -> Value {
        let declared = self.declared.as_ref().map(|jobs| {
            Value::Object(
                jobs.iter()
                    .map(|(job, name)| (job.clone(), json!(name)))
                    .collect::<Map<String, Value>>(),
            )
        });
        json!({
            "declared": declared,
            "unverified": self.unverified,
            "optional": self.optional,
        })
    }
}

/// The SHA-256 of `text`'s UTF-8 bytes in lowercase hexadecimal.
pub fn text_sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn require_platform(release: &Release) -> Result<()> {
    if !release
        .smoke_platforms
        .iter()
        .any(|name| name == platform())
    {
        return Err(refused(format!(
            "no declared downloaded-application smoke for this host ({})",
            platform()
        )));
    }
    Ok(())
}

fn validate_source(
    repo: &Repo,
    sha: &str,
    release: &Release,
    version: &str,
    tag: &str,
) -> Result<()> {
    source_tree(repo, sha)?;
    let found = found_versions(
        &release.version_regex,
        &repo.source(sha, &release.version_file)?,
    );
    if found != [version] && found != [tag] {
        return Err(refused(
            "version_file must contain exactly one matching requested version",
        ));
    }
    Ok(())
}

fn asset_set(release: &Release, version: &str, tag: &str) -> Result<(Vec<String>, String)> {
    let mut assets = Vec::new();
    for template in &release.assets {
        let name = fill_template(template, version, tag)?;
        filename(&name)?;
        assets.push(name);
    }
    let folded: HashSet<String> = assets
        .iter()
        .map(|name| casefold(name).into_owned())
        .collect();
    if folded.len() != assets.len() {
        return Err(refused(
            "release assets collide after template expansion or case folding",
        ));
    }
    let checksum_file = fill_template(&release.checksum_file, version, tag)?;
    if !checksum_file.is_empty() && !assets.contains(&checksum_file) {
        return Err(refused(
            "checksum_file must be included in the exact asset set",
        ));
    }
    Ok((assets, checksum_file))
}

pub fn rehearsal(repo: &Repo, version: &str, revision: &str) -> Result<Value> {
    let (version, tag) = version_tag(version)?;
    let resolved = repo.run(
        "git",
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{revision}^{{commit}}"),
        ],
        super::repo::TIMEOUT,
    )?;
    if resolved.code != 0 {
        return Err(refused(format!(
            "cannot resolve rehearsal revision {revision:?} to a local commit"
        )));
    }
    let sha = String::from_utf8_lossy(&resolved.stdout).trim().to_owned();
    let policy = config::parse(&repo.root, &repo.source(&sha, CONFIG_NAME)?)?;
    let Some(release) = &policy.release else {
        return Err(refused(
            "configure the opt-in [release] contract before rehearsing",
        ));
    };
    if release.publisher == Publisher::GithubActions {
        return Err(refused(
            "with publisher = \"github-actions\" the release workflow builds and smokes the \
             candidate; dispatch it without a tag to rehearse them",
        ));
    }
    require_platform(release)?;
    validate_source(repo, &sha, release, &version, &tag)?;
    let (assets, checksum_file) = asset_set(release, &version, &tag)?;
    Ok(json!({
        "settings": saved_settings(release),
        "sha": sha,
        "version": version,
        "tag": tag,
        "assets": assets,
        "checksum_file": checksum_file,
    }))
}

/// The release of `version` from the committed HEAD, refused before any effect when
/// a precondition fails. With `candidate_receipt`, the proof of a candidate prepared for
/// exactly this plan is bound to it.
pub fn plan(runner: &Runner, version: &str, candidate_receipt: bool) -> Result<Value> {
    let repo = runner.repo;
    repo.check()?;
    clean(repo, None)?;
    let (version, tag) = version_tag(version)?;
    let policy = config::load(&repo.root)?;
    let Some(release) = &policy.release else {
        return Err(refused(
            "configure the opt-in [release] contract before planning",
        ));
    };
    require_guard(repo, release)?;
    require_platform(release)?;
    // Refused here, before any effect, rather than when the first command runs.
    require_python(release)?;
    let directory = release.publisher == Publisher::Directory;
    if !directory {
        repo.remote_identity(&release.remote, &release.repository)?;
    }
    let sha = repo.git(&["rev-parse", "HEAD"])?;
    let committed = repo.git(&["ls-tree", "--name-only", &sha, "--", CONFIG_NAME])?;
    if !pystr::splitlines(&committed).contains(&CONFIG_NAME) {
        return Err(refused("relkit.toml must be committed"));
    }
    validate_source(repo, &sha, release, &version, &tag)?;
    let mut required: Vec<String> = Vec::new();
    for job in release.required_jobs.iter().chain(&release.candidate_jobs) {
        if !required.contains(job) {
            required.push(job.clone());
        }
    }
    let jobs = if release.workflow.is_empty() {
        Some(Vec::new())
    } else {
        workflow_jobs(&repo.source(&sha, &release.workflow)?)
    };
    let coverage = job_coverage(&required, jobs);
    if !coverage.missing.is_empty() {
        return Err(refused(format!(
            "required_jobs are not declared by {}: {}; fix the name or the workflow before a \
             tag exists",
            release.workflow,
            coverage.missing.join(", ")
        )));
    }
    let refs: BTreeMap<String, String> = if directory {
        repo.local_tags()?
    } else {
        repo.remote_refs(&release.remote)?
    };
    let branch_ref = format!("refs/heads/{tag}");
    if refs.contains_key(&branch_ref)
        || !repo
            .git(&["for-each-ref", "--format=%(refname)", &branch_ref])?
            .is_empty()
    {
        return Err(refused(
            "a branch shares the release tag name; CI ref identity would be ambiguous",
        ));
    }
    let tag_ref = format!("refs/tags/{tag}");
    if refs.contains_key(&tag_ref) || repo.local_tags()?.contains_key(&tag_ref) {
        return Err(refused(
            "target tag already exists; use the recorded release resume, never rewrite it",
        ));
    }
    let destination = Destination::new(repo, release)?;
    let first_version = policy.changelog.first_version.as_deref();
    let previous = versions::predecessor(repo, &destination, &refs, &version, &sha, first_version)?;
    let changelog = Changelog {
        profile: policy
            .changelog
            .profile
            .unwrap_or(crate::config::ChangelogProfile::Strict),
        first_version: policy.changelog.first_version.clone(),
    };
    let notes = notes_for(
        repo,
        &changelog,
        release,
        &version,
        &tag,
        &sha,
        previous.as_ref(),
    )?;
    versions::check_carried_changes(
        repo,
        &repo.source(&sha, &release.changelog)?,
        &notes,
        &version,
        previous.as_ref(),
    )?;
    let mut pushes = Vec::new();
    if !release.branch.is_empty() {
        let branch = format!("refs/heads/{}", release.branch);
        repo.git(&["check-ref-format", &branch])?;
        if repo.git(&["rev-parse", &branch])? != sha {
            return Err(refused(
                "the configured publication branch must point to the release commit",
            ));
        }
        if let Some(old) = refs.get(&branch)
            && !old.is_empty()
            && !repo.ancestor(old, &sha)?
        {
            return Err(refused(
                "publication branch is not a proven fast-forward; fetch/reconcile explicitly",
            ));
        }
        pushes.push(format!("{sha}:{branch}"));
    }
    if !release.check_branch.is_empty() {
        let branch = format!("refs/heads/{}", release.check_branch);
        repo.git(&["check-ref-format", &branch])?;
    }
    if !directory {
        pushes.push(format!("{tag_ref}:{tag_ref}"));
    }
    let (repository_id, full_name) = destination.described()?;
    if casefold(&full_name) != casefold(&release.repository) {
        return Err(refused(
            "GitHub redirected the repository; review its current identity",
        ));
    }
    if destination.release(&tag)?.is_some() {
        return Err(refused(
            "target release/draft already exists without an owned run",
        ));
    }
    let hosted = release.publisher == Publisher::GithubActions;
    let workflow_id = match &destination {
        Destination::GitHub(github) if hosted => {
            let name = release.workflow.rsplit('/').next().unwrap_or_default();
            let workflow = github.workflow(name)?;
            if workflow["path"] != release.workflow.as_str() || workflow["state"] != "active" {
                return Err(refused(
                    "configured release workflow is not active at the expected path",
                ));
            }
            workflow["id"].clone()
        }
        _ => Value::Null,
    };
    if !hosted {
        destination.preflight(repo)?;
    }
    if !directory {
        gh_version(repo)?;
    }
    let (assets, checksum_file) = asset_set(release, &version, &tag)?;
    let mut value = json!({
        "schema": 1,
        "tool_version": VERSION,
        "root": repo.root.to_string_lossy(),
        "repository_id": repository_id,
        "settings": saved_settings(release),
        "sha": sha,
        "version": version,
        "tag": tag,
        "previous": previous,
        "previous_source": "published-release",
        "workflow_id": workflow_id,
        "notes": notes,
        "assets": assets,
        "checksum_file": checksum_file,
        "workflow_jobs": coverage.to_json(),
        "host": platform(),
        "pushes": pushes,
        "source_config_sha256": text_sha256(&repo.source(&sha, CONFIG_NAME)?),
    });
    let proof = if !candidate_receipt {
        None
    } else if !release.candidate_jobs.is_empty() {
        super::candidate::ready(repo, &value)?
    } else if !hosted {
        local::ready(repo, &value)?
    } else {
        None
    };
    if let Some(proof) = proof.filter(versions::truthy) {
        value["candidate"] = proof;
    }
    Ok(value)
}

/// Refuse a GitHub CLI older than 2.98.0, the first that publishes what GitHub
/// delivery verifies.
fn gh_version(repo: &Repo) -> Result<()> {
    static VERSION_LINE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"gh version (\d+)\.(\d+)\.(\d+)").expect("the gh version"));
    let said = repo.call("gh", &["--version"])?;
    let version = VERSION_LINE.captures(&said).and_then(|found| {
        let part = |index: usize| found[index].parse::<u64>().ok();
        Some([part(1)?, part(2)?, part(3)?])
    });
    if version.is_none_or(|version| version < [2, 98, 0]) {
        return Err(refused(
            "GitHub delivery requires GitHub CLI >= 2.98.0; directory delivery needs no hosting \
             CLI",
        ));
    }
    Ok(())
}

/// Show `plan` and what it means: to a reader, or as JSON under `--json`; then, on
/// standard error, the exact files it publishes and its caveats.
pub fn show_plan(runner: &Runner, plan: &Value) {
    let described = described_plan(plan);
    let settings = &plan["settings"];
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let tag = text(&plan["tag"]);
    let hash = text(&described["plan_sha256"]);
    if runner.json {
        runner.say(canonical::pretty(&described).trim_end_matches('\n'));
    } else {
        let local = !super::saved::hosted(settings);
        let prepared = plan.get("candidate").is_some_and(versions::truthy);
        let mut lines = vec![
            format!("relkit release: plan {tag} @ {}", text(&plan["sha"])),
            format!(
                "  Publisher: {}",
                settings["publisher"].as_str().unwrap_or("github-actions")
            ),
            format!(
                "  Destination: {}",
                Some(text(&settings["repository"]))
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| text(&settings["directory"]))
            ),
            format!(
                "  Previous tag: {}",
                plan["previous"]["tag"].as_str().unwrap_or("first release")
            ),
            format!("  Plan SHA-256: {hash}"),
        ];
        for (number, action) in described["actions"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            lines.push(format!("  {}. {}", number + 1, text(action)));
        }
        lines.push(format!(
            "  Candidate: {}",
            if prepared {
                "prepared and bound to this plan"
            } else {
                "not prepared"
            }
        ));
        lines.push(
            "relkit release: plan only; no commands executed or publication performed by this \
             command"
                .into(),
        );
        let candidates = settings["candidate_jobs"]
            .as_array()
            .is_some_and(|jobs| !jobs.is_empty());
        let root = text(&plan["root"]);
        if (candidates || local) && !prepared {
            let ci_run = if local { "" } else { " --ci-run ID" };
            lines.push(format!(
                "relkit release: first: relkit release prepare {tag}{ci_run}, then plan again"
            ));
            lines.push(format!(
                "relkit release: or in one invocation: relkit release run {tag} --publish \
                 --prepare{ci_run} --plan-hash {hash} --root \"{root}\""
            ));
        } else {
            lines.push(format!(
                "relkit release: next: relkit release run {tag} --publish --plan-hash {hash} \
                 --root \"{root}\""
            ));
        }
        for line in lines {
            runner.say(&line);
        }
    }
    let assets: Vec<String> = plan["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .map(text)
        .collect();
    if assets.is_empty() {
        eprintln!(
            "relkit release: {tag} publishes no files; the annotated tag, the committed notes \
             and the source tree at that tag are the release"
        );
    } else {
        eprintln!(
            "relkit release: exact asset set for {tag} ({} file(s)):",
            assets.len()
        );
        for name in &assets {
            eprintln!("  {name}");
        }
    }
    for line in described["caveats"].as_array().into_iter().flatten() {
        eprintln!("relkit release: note: {}", text(line));
    }
}

/// The validated entry for `version`, released at `sha` after `previous`: the entry the
/// changelog committed at `sha` carries, held to `profile`, its compare link naming the
/// release boundary and each change's commit link a commit this release adds. Line
/// endings become LF and the entry ends without one.
pub fn notes_for(
    repo: &Repo,
    policy: &Changelog,
    release: &Release,
    version: &str,
    tag: &str,
    sha: &str,
    previous: Option<&Value>,
) -> Result<String> {
    notes_at(repo, policy, release, version, tag, sha, previous, sha)
}

/// [`notes_for`], the entry read from the changelog committed at `changelog_at`, a
/// later commit for notes republished after the release; every link is still checked
/// against the release boundary `sha`.
#[allow(clippy::too_many_arguments)]
pub fn notes_at(
    repo: &Repo,
    policy: &Changelog,
    release: &Release,
    version: &str,
    tag: &str,
    sha: &str,
    previous: Option<&Value>,
    changelog_at: &str,
) -> Result<String> {
    let text = repo.source(changelog_at, &release.changelog)?;
    let entry = changelog::entry_for(
        &text,
        version,
        policy.profile,
        policy.first_version.as_deref(),
    )
    .map_err(|error| refused(error.message))?
    .ok_or_else(|| refused(format!("no changelog entry for {version}")))?;
    let lines = visible_lines(entry);
    let previous_tag = previous
        .and_then(|value| value.get("tag"))
        .and_then(Value::as_str);
    let previous_sha = previous
        .and_then(|value| value.get("sha"))
        .and_then(Value::as_str);
    let base = format!("https://github.com/{}", release.repository);
    let expected = match previous_tag {
        Some(previous) => format!("{base}/compare/{previous}...{tag}"),
        None => format!("{base}/releases/tag/{tag}"),
    };
    let urls = heading_urls(lines.first().map(String::as_str).unwrap_or_default());
    let portable = release.publisher == Publisher::Directory;
    if portable
        && let Some(previous) = previous_tag
        && !urls.is_empty()
        && !urls
            .iter()
            .all(|url| url.ends_with(&format!("/{previous}...{tag}")))
    {
        return Err(refused(
            "changelog comparison must use the published version boundary",
        ));
    }
    if !portable && previous_tag.is_some() && urls != [expected.as_str()] {
        return Err(refused(format!(
            "changelog heading must compare the actual Git boundary: {expected}"
        )));
    }
    if !portable && previous_tag.is_none() && !urls.is_empty() && urls != [expected.as_str()] {
        return Err(refused(
            "first release heading points to the wrong tag/repository",
        ));
    }
    let mut section = String::new();
    // Each change's link: its label and the commit name its URL carries, if it is one of
    // the repository's.
    let mut links = Vec::new();
    for line in lines.iter().skip(1) {
        if let Some(title) = line.strip_prefix("### ") {
            section = pystr::strip(title).to_owned();
        }
        if is_editorial(&section) {
            continue;
        }
        for (label, url) in commit_links(line) {
            let target = linked_commit(url, release, portable);
            links.push((label.to_ascii_lowercase(), target));
        }
    }
    let commits = repo.commits(links.iter().filter_map(|(_, target)| target.as_deref()))?;
    let mut included: Option<HashSet<String>> = None;
    for (label, target) in &links {
        let target = target.as_deref().ok_or_else(|| {
            refused("changelog commit link must belong to the configured repository")
        })?;
        let commit = commits.get(target)?;
        if !commit.starts_with(label) {
            return Err(refused("changelog references a commit outside the release"));
        }
        if included.is_none() {
            // One walk decides every link in the entry.
            let mut walk = vec!["rev-list", sha];
            if let Some(previous) = previous_sha {
                walk.extend(["--not", previous]);
            }
            let listed = repo.git(&walk)?;
            included = Some(
                pystr::split_whitespace(&listed)
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            );
        }
        if !included
            .as_ref()
            .is_some_and(|included| included.contains(&commit))
        {
            if !repo.ancestor(&commit, sha)? {
                return Err(refused("changelog references a commit outside the release"));
            }
            if let Some(previous) = previous_sha
                && repo.ancestor(&commit, previous)?
            {
                return Err(refused(
                    "changelog change was already included in the previous release",
                ));
            }
        }
    }
    Ok(entry
        .replace("\r\n", "\n")
        .trim_end_matches('\n')
        .to_owned())
}

/// The URLs of `](http…)` links on a heading line: `\]\((https?://[^\s)]+)\)`, left to
/// right without overlap.
fn heading_urls(line: &str) -> Vec<&str> {
    let mut urls = Vec::new();
    let mut at = 0;
    while let Some(found) = line[at..].find("](") {
        let start = at + found + 2;
        let rest = &line[start..];
        let scheme = ["https://", "http://"]
            .iter()
            .find(|scheme| rest.starts_with(**scheme))
            .map_or(0, |scheme| scheme.len());
        let length = rest[scheme..]
            .find(|character: char| is_space(character) || character == ')')
            .unwrap_or(rest.len() - scheme);
        if scheme > 0 && length > 0 && rest[scheme + length..].starts_with(')') {
            urls.push(&rest[..scheme + length]);
            at = start + scheme + length + 1;
        } else {
            at = at + found + 1;
        }
    }
    urls
}

/// The commit hash a change's link names, when it is an `https` link without query or
/// fragment to a commit of the configured repository on github.com, or to any commit
/// path for a directory release.
fn linked_commit(url: &str, release: &Release, portable: bool) -> Option<String> {
    let parts = split_url(url)?;
    let path = unquote(&parts.path);
    if parts.scheme != "https"
        || (!portable && parts.netloc != "github.com")
        || !parts.query.is_empty()
        || !parts.fragment.is_empty()
    {
        return None;
    }
    let is_hash = |text: &str| {
        (7..=64).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
    };
    let hash = if portable {
        // `/commit/([a-fA-F0-9]{7,64})$`: `$` also matches before a final newline.
        let path = path.strip_suffix('\n').unwrap_or(&path);
        let (before, hash) = path.rsplit_once('/')?;
        before.ends_with("/commit").then_some(hash)?
    } else {
        path.strip_prefix(&format!("/{}/commit/", release.repository))?
    };
    is_hash(hash).then(|| hash.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_urls_are_the_links_of_the_heading() {
        assert_eq!(
            heading_urls("## [1.1.0](https://github.com/o/r/compare/v1.0.0...v1.1.0) (2026-01-01)"),
            ["https://github.com/o/r/compare/v1.0.0...v1.1.0"]
        );
        assert_eq!(
            heading_urls("## [a](http://x) [b](ftp://y) [c](https://z w)"),
            ["http://x"]
        );
        assert!(heading_urls("## [1.0.0] - 2026-01-01").is_empty());
    }

    /// An entry of one release linked 444 commits, each looked up by a process of its own,
    /// and showing its receipt took a minute.
    #[test]
    fn an_entry_costs_as_many_processes_however_many_commits_it_links() {
        let directory = tempfile::tempdir().expect("directory");
        let cancel = crate::process::Cancel::new();
        let repo = Repo::new(
            dunce::canonicalize(directory.path()).expect("canonical"),
            &cancel,
        );
        let commit = |subject: &str| {
            repo.git(&["add", "-A"]).expect("add");
            repo.git(&[
                "-c",
                "user.name=Example",
                "-c",
                "user.email=dev@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                subject,
            ])
            .expect("commit");
            repo.git(&["rev-parse", "HEAD"]).expect("commit")
        };
        repo.git(&["init", "-q"]).expect("init");
        let changes = ["one", "two", "three"].map(commit);
        let release = super::super::saved::from_plan(&json!({
            "publisher": "github",
            "repository": "example/project",
            "version_file": "VERSION",
            "version_pattern": "^([0-9]+[.][0-9]+[.][0-9]+)$",
            "assets": [],
            "checks": [["check"]],
            "smoke": [["smoke"]],
            "smoke_platforms": ["linux"],
        }))
        .expect("settings")
        .release;
        let policy = Changelog {
            profile: crate::config::ChangelogProfile::Strict,
            first_version: None,
        };
        let log = repo.root.join(".git").join("run.log");
        let processes = |linked: &[String]| {
            let entry: String = linked
                .iter()
                .map(|commit| {
                    format!(
                        "- Change ([{}](https://github.com/example/project/commit/{commit})).\n",
                        &commit[..8]
                    )
                })
                .collect();
            let text = format!("## [1.0.0]\n\n### Fixes\n\n{entry}");
            std::fs::write(repo.root.join("CHANGELOG.md"), &text).expect("changelog");
            let sha = commit("docs: describe the release");
            repo.set_log(Some(log.clone()));
            let notes = notes_for(&repo, &policy, &release, "1.0.0", "v1.0.0", &sha, None);
            repo.set_log(None);
            assert_eq!(notes.expect("notes"), text.trim_end());
            let logged = std::fs::read_to_string(&log).expect("log");
            std::fs::remove_file(&log).expect("log");
            logged.matches("[git exit=").count()
        };
        assert_eq!(processes(&changes[..1]), processes(&changes));
    }

    /// `pattern` as relkit.toml's `version_pattern` is compiled: multi-line.
    fn pattern(pattern: &str) -> Regex {
        crate::config::compile_expression(pattern, true).expect("a version pattern")
    }

    #[test]
    fn a_version_pattern_finds_each_match_line_by_line() {
        let version = pattern(r"^([0-9]+\.[0-9]+\.[0-9]+)$");
        // One match, with and without a final newline.
        assert_eq!(found_versions(&version, "1.2.3"), ["1.2.3"]);
        assert_eq!(found_versions(&version, "1.2.3\n"), ["1.2.3"]);
        // None: the anchors hold the whole line.
        assert!(found_versions(&version, "version 1.2.3\n").is_empty());
        assert!(found_versions(&version, "").is_empty());
        // Several, one a line, in order; the plan refuses anything but one.
        assert_eq!(
            found_versions(&version, "1.2.3\n0.9.0\n"),
            ["1.2.3", "0.9.0"]
        );
    }

    #[test]
    fn a_version_pattern_reads_crlf_lines_as_lf_lines() {
        let module = pattern(r#"^__version__ = "([0-9]+\.[0-9]+\.[0-9]+)"$"#);
        let text = "\"\"\"Doc.\"\"\"\r\n\r\n__version__ = \"2.0.1\"\r\n__all__ = []\r\n";
        assert_eq!(found_versions(&module, text), ["2.0.1"]);
        let version = pattern(r"^([0-9]+\.[0-9]+\.[0-9]+)$");
        assert_eq!(found_versions(&version, "1.2.3\r\n"), ["1.2.3"]);
        // A lone carriage return is not a line ending.
        assert!(found_versions(&version, "1.2.3\r").is_empty());
    }

    #[test]
    fn a_version_pattern_anchored_at_the_start_matches_once() {
        let heading = pattern(r"\A[\s\S]*?^## \[([0-9]+\.[0-9]+\.[0-9]+)\]");
        let changelog =
            "# Changelog\r\n\r\n## [1.1.0] (2026-10-02)\r\n\r\n## [1.0.0] (2026-09-02)\r\n";
        assert_eq!(found_versions(&heading, changelog), ["1.1.0"]);
        let element = pattern(r"<Version>([0-9]+\.[0-9]+\.[0-9]+)</Version>");
        let project =
            "<Project>\n  <Version>3.4.5</Version>\n  <Version>3.4.6</Version>\n</Project>";
        assert_eq!(found_versions(&element, project), ["3.4.5", "3.4.6"]);
    }

    #[test]
    fn a_group_that_takes_no_part_in_a_match_counts_as_empty() {
        let optional = pattern(r"^v?(?:([0-9]+\.[0-9]+\.[0-9]+)|unreleased)$");
        assert_eq!(
            found_versions(&optional, "unreleased\n1.0.0\n"),
            ["", "1.0.0"]
        );
    }

    #[test]
    fn workflow_jobs_reads_a_block_mapping_and_refuses_what_it_cannot() {
        let workflow = "on: push\njobs:\n  test:\n    name: Test\n    runs-on: x\n  lint:\n    \
                        runs-on: x\n  dynamic:\n    name: ${{ matrix.os }}\n";
        assert_eq!(
            workflow_jobs(workflow),
            Some(vec![
                ("test".into(), Some("Test".into())),
                ("lint".into(), Some("lint".into())),
                ("dynamic".into(), None),
            ])
        );
        assert_eq!(workflow_jobs("jobs: {test: {}}\n"), None);
        assert_eq!(workflow_jobs("jobs:\n\ttest:\n"), None);
        assert_eq!(workflow_jobs("on: push\n"), None);
        assert_eq!(literal_scalar("'it''s'"), Some("it's".into()));
        assert_eq!(literal_scalar("plain # comment"), Some("plain".into()));
        assert_eq!(literal_scalar("|"), None);
    }

    #[test]
    fn job_coverage_names_missing_unverified_and_optional_jobs() {
        let required = ["Test".to_owned(), "Build (linux)".to_owned()];
        let jobs = vec![
            ("test".into(), Some("Test".into())),
            ("build".into(), Some("Build".into())),
            ("docs".into(), Some("docs".into())),
        ];
        let coverage = job_coverage(&required, Some(jobs));
        assert!(coverage.missing.is_empty() && coverage.unverified.is_empty());
        assert_eq!(coverage.optional, ["docs"]);
        let gone = job_coverage(
            &["Gone".to_owned()],
            Some(vec![("a".into(), Some("a".into()))]),
        );
        assert_eq!(gone.missing, ["Gone"]);
        let dynamic = job_coverage(&["Gone".to_owned()], Some(vec![("a".into(), None)]));
        assert_eq!((dynamic.missing.len(), dynamic.unverified.len()), (0, 1));
        let unread = job_coverage(&["Test".to_owned()], None);
        assert_eq!(unread.unverified, ["Test"]);
        assert_eq!(unread.to_json()["declared"], Value::Null);
    }
}
