//! `relkit notes VERSION --draft`: an entry drafted by the pinned git-cliff, for review.
//!
//! A draft is not release notes: publication reads the entry a person reviewed and
//! committed. git-cliff is provisioned and verified like the scanners, or named by
//! `RELKIT_GIT_CLIFF`, and always runs offline with an explicit configuration: the
//! project's `cliff.toml`, found where git-cliff itself looks, or for the
//! `conventional-changelog` profile without one, the built-in template linked to the
//! project's GitHub repository. When the environment names git-cliff's configuration,
//! git-cliff reads it itself. Its output goes to standard output only: template commands
//! are off and `GIT_CLIFF_PREPEND` is not passed on.
//!
//! A draft's unit is a commit by default. With `units = "first-parent"` a merge stands
//! for its branch the way a pull request title does: git-cliff has no such mode, so its
//! own context is filtered to the first-parent line of `HEAD` and rendered again by the
//! same template, and what that unit hides is reported for review instead of being lost
//! silently.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::changelog::normalize;
use crate::config::{Changelog, ChangelogProfile, ChangelogUnits};
use crate::engines::GIT_CLIFF;
use crate::engines::provision::{self, Provisioning};
use crate::fault::Fault;
use crate::git::{self, Unfinished};
use crate::process::{self, Cancel, Options, RunError};
use crate::storage::{self, Workspace};
use crate::text::pystr;

/// How long git-cliff, or one Git command of a draft, may take.
pub const TIMEOUT: Duration = Duration::from_secs(300);

/// Where git-cliff itself looks for a project's configuration, in its own order.
pub const CLIFF_CONFIG_NAMES: [&str; 3] = ["cliff.toml", ".cliff.toml", ".config/cliff.toml"];

/// The variables by which the environment names git-cliff's configuration.
const CLIFF_CONFIG_ENVIRONMENT: [&str; 2] = ["GIT_CLIFF_CONFIG", "GIT_CLIFF_CONFIG_URL"];

/// The template `conventional-changelog` validates, for a project that wrote none. It is
/// the text of `examples/changelog/cliff.toml`; the remote is added per project.
pub const DEFAULT_CLIFF: &str = r##"[changelog]
body = """
{% if version %}## [{{ version | trim_start_matches(pat="v") }}]({{ self::remote_url() }}{% if previous.version %}/compare/{{ previous.version }}...{{ version }}{% else %}/releases/tag/{{ version }}{% endif %}) ({{ timestamp | date(format="%Y-%m-%d") }}){% else %}## [Unreleased]{% endif %}
{% for group, group_commits in commits | group_by(attribute="group") %}
### {{ group | striptags | trim }}

{% for commit in group_commits -%}
- {% if commit.scope %}**{{ commit.scope }}:** {% endif %}{{ commit.message }} ([{{ commit.id | truncate(length=7, end="") }}]({{ self::remote_url() }}/commit/{{ commit.id }}))
{% if commit.breaking_description and commit.breaking_description != commit.message %}
{{ "  " }}{{ commit.breaking_description | replace(from="\n", to="\n  ") }}

{% endif -%}
{% endfor %}
{%- endfor %}
{%- macro remote_url() -%}
  https://github.com/{{ remote.github.owner }}/{{ remote.github.repo }}
{%- endmacro -%}
"""
trim = true

[git]
conventional_commits = true
filter_unconventional = true
filter_commits = true
protect_breaking_commits = true
# Include the chosen public change types and every breaking change. Type names are
# case-insensitive under Conventional Commits; a longer prefix is a different type.
commit_parsers = [
    { field = "breaking", pattern = "^true$", group = "<!-- 0 -->BREAKING CHANGES" },
    { message = '(?i)^feat(\([^()]+\))?!?:', group = "<!-- 1 -->Features" },
    { message = '(?i)^fix(\([^()]+\))?!?:', group = "<!-- 2 -->Bug Fixes" },
    { message = '(?i)^perf(\([^()]+\))?!?:', group = "<!-- 3 -->Performance Improvements" },
    { message = '(?i)^revert(\([^()]+\))?!?:', group = "<!-- 4 -->Reverts" },
    { message = ".*", skip = true },
]
"##;

/// The characters of a generator diagnostic kept in a message, both ends included.
const DIAGNOSTIC_LIMIT: usize = 4096;

/// What a draft asks for.
pub struct Request<'a> {
    pub root: &'a Path,
    pub version: &'a str,
    /// The exact previous tag the range starts at; empty for git-cliff's unreleased range.
    pub from_tag: &'a str,
    pub changelog: &'a Changelog,
    /// `[release] repository`, the GitHub OWNER/REPO the built-in template links to.
    pub repository: &'a str,
    pub cancel: &'a Cancel,
}

/// A drafted entry, and with first-parent units what that unit does not show.
#[derive(Debug)]
pub struct Draft {
    pub text: String,
    /// `Some` with first-parent units, empty when nothing is hidden.
    pub hidden: Option<Vec<HiddenChange>>,
}

/// Releasable commits a first-parent entry does not show, grouped by their merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenChange {
    /// `merge_skipped`: the parsers skipped the merge's own subject, so nothing in the
    /// entry stands for these commits. `breaking_not_marked`: the entry lists the merge
    /// without the break these commits declare.
    pub reason: &'static str,
    pub merge_id: String,
    pub merge_subject: String,
    pub commits: Vec<HiddenCommit>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenCommit {
    pub id: String,
    pub subject: String,
    pub breaking: bool,
}

impl HiddenChange {
    pub fn to_json(&self) -> Value {
        json!({
            "reason": self.reason,
            "merge": {"id": self.merge_id, "subject": self.merge_subject},
            "commits": self.commits.iter().map(|commit| json!({
                "id": commit.id,
                "subject": commit.subject,
                "breaking": commit.breaking,
            })).collect::<Vec<_>>(),
        })
    }
}

const MERGE_SKIPPED: &str = "merge_skipped";
const BREAKING_NOT_MARKED: &str = "breaking_not_marked";

/// Draft the entry for `request.version`.
pub fn draft(request: &Request) -> Result<Draft, Fault> {
    let root = storage::checked(request.root)?;
    if request.changelog.generator.is_none() {
        return Err(Fault::failed(
            "no [changelog.generator] is configured; declare its engine, git-cliff",
        ));
    }
    let environment = |name: &str| std::env::var_os(name);
    let project = project_config(&root, environment);
    let built_in = uses_built_in_template(request.changelog, &root, environment);
    let first_parent = request.changelog.units == ChangelogUnits::FirstParent;
    let configuration = if built_in {
        let repository = github_repository(&root, request.repository, request.cancel)?;
        Some(built_in_config(&repository))
    } else {
        None
    };
    if !request.from_tag.is_empty() {
        check_from_tag(&root, request.from_tag, request.cancel)?;
    }
    let provisioning = Provisioning::from_env(true, "notes");
    let executable = provision::resolve(&GIT_CLIFF, &root, &provisioning, request.cancel)?;
    let mut cliff = Cliff {
        root: &root,
        executable: &executable,
        version: request.version,
        from_tag: request.from_tag,
        config: project,
        cancel: request.cancel,
    };
    if configuration.is_none() && !first_parent {
        return Ok(Draft {
            text: cliff.draft()?,
            hidden: None,
        });
    }
    let mut workspace = Workspace::create(&root, "cliff-", request.cancel)?;
    let drafted = (|| {
        if let Some(configuration) = &configuration {
            let path = workspace.child("cliff.toml")?;
            write(&path, configuration)?;
            workspace.remember_written(&path)?;
            cliff.config = Some(path);
        }
        if first_parent {
            cliff.first_parent(&mut workspace)
        } else {
            Ok(Draft {
                text: cliff.draft()?,
                hidden: None,
            })
        }
    })();
    workspace.finish(drafted.as_ref().err());
    drafted
}

fn write(path: &Path, text: &str) -> Result<(), Fault> {
    std::fs::write(path, text)
        .map_err(|error| Fault::Failed(format!("{}: {error}", path.display())))
}

/// Whether `lookup` names git-cliff's configuration, which git-cliff then reads itself.
fn environment_names_config(lookup: impl Fn(&str) -> Option<OsString>) -> bool {
    CLIFF_CONFIG_ENVIRONMENT
        .iter()
        .any(|name| lookup(name).is_some_and(|value| !value.is_empty()))
}

/// The configuration a draft names to git-cliff when it is not the built-in one: the
/// first of [`CLIFF_CONFIG_NAMES`] the project has, even as a broken link, as git-cliff
/// looks. `None` when the environment names the configuration or the project has none.
pub fn project_config(root: &Path, lookup: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    if environment_names_config(lookup) {
        return None;
    }
    CLIFF_CONFIG_NAMES
        .iter()
        .map(|name| root.join(name))
        .find(|path| std::fs::symlink_metadata(path).is_ok())
}

/// Whether the draft is rendered by the built-in template: the `conventional-changelog`
/// profile names the layout, and neither the project nor the environment names a
/// configuration of its own.
pub fn uses_built_in_template(
    changelog: &Changelog,
    root: &Path,
    lookup: impl Fn(&str) -> Option<OsString>,
) -> bool {
    changelog.generator.is_some()
        && changelog.profile == Some(ChangelogProfile::ConventionalChangelog)
        && !environment_names_config(&lookup)
        && project_config(root, &lookup).is_none()
}

/// The built-in template, linking entries to the GitHub `repository`, OWNER/REPO.
pub fn built_in_config(repository: &str) -> String {
    let (owner, name) = repository.split_once('/').unwrap_or((repository, ""));
    format!(
        "# release-kit's built-in template for the conventional-changelog profile.\n\
         # Copy examples/changelog/cliff.toml to the project root to own and edit it.\n\n\
         {DEFAULT_CLIFF}\n[remote.github]\nowner = \"{owner}\"\nrepo = \"{name}\"\n"
    )
}

/// The GitHub OWNER/REPO the built-in template links to: `declared`, else the one the
/// `origin` remote names.
fn github_repository(root: &Path, declared: &str, cancel: &Cancel) -> Result<String, Fault> {
    if !declared.is_empty() {
        return Ok(declared.to_owned());
    }
    let mut command = Command::new("git");
    command
        .args(["remote", "get-url", "origin"])
        .current_dir(root);
    git::apart_from_the_machine(&mut command);
    let remote = match git::run_bounded(command, None, TIMEOUT, cancel, |_| String::new()) {
        Ok(output) if output.success() => Some(output.stdout),
        Err(fault @ (Fault::Interrupted | Fault::CleanupUnconfirmed(_))) => return Err(fault),
        _ => None,
    };
    if let Some(remote) = remote
        && let Some(repository) = github_remote(pystr::strip(&String::from_utf8_lossy(&remote)))
    {
        return Ok(repository);
    }
    Err(Fault::failed(
        "the built-in changelog template links entries to GitHub and could not tell which \
         repository: add a GitHub `origin` remote, set `repository` in [release], or write \
         your own cliff.toml (examples/changelog/cliff.toml is a starting point)",
    ))
}

/// The OWNER/REPO of a GitHub remote URL, HTTPS or SSH.
pub fn github_remote(remote: &str) -> Option<String> {
    let pattern = Regex::new(
        r"^(?:https?://(?:[^@/]+@)?github\.com/|ssh://git@github\.com/|git@github\.com:)(?P<repository>[A-Za-z0-9][A-Za-z0-9_.-]*/[A-Za-z0-9][A-Za-z0-9_.-]*?)(?:\.git)?/?$",
    )
    .expect("the GitHub remote pattern compiles");
    pattern
        .captures(remote)
        .map(|captures| captures["repository"].to_owned())
}

/// A Git command of a draft, with the reference's view of the repository.
fn git_command(root: &Path, arguments: &[&str]) -> Command {
    let mut command = Command::new("git");
    command.args(arguments).current_dir(root);
    git::apart_from_the_machine(&mut command);
    command
}

/// Refuse a `--from-tag` that is not an existing local tag `HEAD` descends from, or whose
/// short name also names another reference: git-cliff resolves short names too.
fn check_from_tag(root: &Path, tag: &str, cancel: &Cancel) -> Result<(), Fault> {
    let reference = format!("refs/tags/{tag}");
    let run = |arguments: &[&str]| {
        git::run_bounded(
            git_command(root, arguments),
            None,
            TIMEOUT,
            cancel,
            |unfinished| match unfinished {
                Unfinished::TimedOut => format!(
                    "could not validate --from-tag: git timed out after {} seconds",
                    TIMEOUT.as_secs()
                ),
                Unfinished::CouldNotRun(error) => format!("could not validate --from-tag: {error}"),
            },
        )
    };
    let commit = format!("{reference}^{{commit}}");
    for arguments in [
        &["check-ref-format", reference.as_str()][..],
        &["rev-parse", "--verify", "--end-of-options", commit.as_str()],
        &["merge-base", "--is-ancestor", reference.as_str(), "HEAD"],
    ] {
        if !run(arguments)?.success() {
            return Err(Fault::failed(
                "--from-tag must name an existing local tag reachable from HEAD",
            ));
        }
    }
    let named = run(&[
        "rev-parse",
        "--symbolic-full-name",
        "--verify",
        "--end-of-options",
        tag,
    ])?;
    let end = named
        .stdout
        .iter()
        .rposition(|byte| !matches!(byte, b'\r' | b'\n'))
        .map_or(0, |last| last + 1);
    if !named.success() || named.stdout[..end] != *reference.as_bytes() {
        return Err(Fault::failed(
            "--from-tag must name an unambiguous local tag",
        ));
    }
    Ok(())
}

/// One draft's git-cliff runs.
struct Cliff<'a> {
    root: &'a Path,
    executable: &'a Path,
    version: &'a str,
    from_tag: &'a str,
    /// The configuration named by `--config`; `None` leaves it to git-cliff.
    config: Option<PathBuf>,
    cancel: &'a Cancel,
}

impl Cliff<'_> {
    /// The executable's file name, as messages name it.
    fn name(&self) -> String {
        self.executable
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.executable.display().to_string())
    }

    /// `--config` when one is named, then `--offline`: a template with a
    /// `[remote.github]` section would otherwise query the GitHub API, and a draft is
    /// built from the local history.
    fn config_arguments(&self) -> Vec<OsString> {
        let mut arguments = Vec::new();
        if let Some(config) = &self.config {
            arguments.push("--config".into());
            arguments.push(config.as_os_str().to_owned());
        }
        arguments.push("--offline".into());
        arguments
    }

    /// The arguments asking for the entry, or with `context` for git-cliff's context of
    /// it.
    fn arguments(&self, context: bool) -> Vec<OsString> {
        let mut arguments: Vec<OsString> = vec![
            "--tag".into(),
            format!("v{}", normalize(self.version)).into(),
            "--output".into(),
            "-".into(),
            "--no-exec".into(),
        ];
        arguments.extend(self.config_arguments());
        if context {
            arguments.push("--context".into());
        }
        if self.from_tag.is_empty() {
            arguments.push("--unreleased".into());
        } else {
            // Only this boundary remains a tag in git-cliff's view. Otherwise an
            // intermediate release candidate splits the range and its changes are lost
            // when notes selects the final entry.
            let pattern = format!("^{}$", regex::escape(self.from_tag));
            let range = format!("refs/tags/{}..HEAD", self.from_tag);
            for argument in [
                "--tag-pattern",
                pattern.as_str(),
                "--skip-tags",
                "$^",
                "--ignore-tags",
                "$^",
                "--",
                range.as_str(),
            ] {
                arguments.push(argument.into());
            }
        }
        arguments
    }

    /// The arguments rendering a context file with the same template.
    fn render_arguments(&self, context: &Path) -> Vec<OsString> {
        let mut arguments: Vec<OsString> = vec![
            "--from-context".into(),
            context.as_os_str().to_owned(),
            "--output".into(),
            "-".into(),
            "--no-exec".into(),
        ];
        arguments.extend(self.config_arguments());
        arguments
    }

    fn draft(&self) -> Result<String, Fault> {
        let stdout = self.run(&self.arguments(false))?;
        self.text(stdout)
    }

    /// Run git-cliff with `arguments` and return its standard output.
    fn run(&self, arguments: &[OsString]) -> Result<Vec<u8>, Fault> {
        let mut command = Command::new(self.executable);
        command
            .args(arguments)
            .current_dir(self.root)
            // --output overrides the configured output file; --prepend is a separate
            // write the environment controls, with no place in a draft.
            .env_remove("GIT_CLIFF_PREPEND");
        let could_not_run = |detail: String| {
            Fault::Failed(format!(
                "could not run {}: {detail}",
                self.executable.display()
            ))
        };
        let finished = match process::run(command, Options::capture(TIMEOUT, self.cancel)) {
            Ok(finished) => finished,
            Err(RunError::Spawn(error) | RunError::Io(error)) => {
                return Err(could_not_run(error.to_string()));
            }
            Err(RunError::TimedOut) => {
                return Err(could_not_run(format!(
                    "timed out after {} seconds",
                    TIMEOUT.as_secs()
                )));
            }
            Err(RunError::Interrupted) => return Err(Fault::Interrupted),
            Err(RunError::CleanupUnconfirmed(message)) => {
                return Err(Fault::CleanupUnconfirmed(message));
            }
        };
        if !finished.success() {
            let detail = failure_detail(&finished.stderr, &finished.stdout);
            let mut message = format!("{} exited {}", self.name(), finished.returncode());
            if !detail.is_empty() {
                message.push_str(": ");
                message.push_str(&detail);
            }
            return Err(Fault::Failed(message));
        }
        Ok(finished.stdout)
    }

    /// The draft git-cliff wrote: UTF-8 and not blank.
    fn text(&self, stdout: Vec<u8>) -> Result<String, Fault> {
        let text = String::from_utf8(stdout)
            .map_err(|_| Fault::Failed(format!("{} did not produce UTF-8 output", self.name())))?;
        if pystr::strip(&text).is_empty() {
            return Err(Fault::Failed(self.no_entry()));
        }
        Ok(text)
    }

    fn no_entry(&self) -> String {
        format!(
            "{} produced no entry for {}; there may be no releasable commits since the last tag",
            self.name(),
            self.version
        )
    }

    /// The entry with first-parent units. The context is git-cliff's own reading of the
    /// range after the project's parsers, filters and grouping, so a commit in it is one
    /// the template would list; keeping only the first-parent commits and rendering
    /// that context with the same template changes the unit and nothing else.
    fn first_parent(&self, workspace: &mut Workspace) -> Result<Draft, Fault> {
        let stdout = self.run(&self.arguments(true))?;
        let mut releases = self.context(&stdout)?;
        let mut listed = Map::new();
        for release in &releases {
            for commit in commits(release) {
                listed.insert(commit_id(commit).to_owned(), commit.clone());
            }
        }
        if listed.is_empty() {
            return Err(Fault::Failed(self.no_entry()));
        }
        let history = History::read(self.root, self.from_tag, self.cancel)?;
        for release in &mut releases {
            if let Some(Value::Array(commits)) = release.get_mut("commits") {
                commits.retain(|commit| history.line.contains(commit_id(commit)));
            }
        }
        let hidden = history.hidden(&listed);
        if releases.iter().all(|release| commits(release).is_empty()) {
            let merges = hidden
                .iter()
                .filter(|change| change.reason == MERGE_SKIPPED)
                .count();
            let mut message = format!(
                "no releasable commit for {} is on the first-parent line of HEAD: {} \
                 releasable commit(s) reached it only through {merges} merge(s) whose \
                 subjects the changelog parsers skip. Give such a merge a releasable \
                 subject (for example `feat: ...`) or draft with units = \"commits\"\n",
                self.version,
                listed.len()
            );
            message.push_str(&review_lines(&hidden).join("\n"));
            return Err(Fault::Failed(message));
        }
        let path = workspace.child("context.json")?;
        write(&path, &crate::output::dumps(&Value::Array(releases)))?;
        workspace.remember_written(&path)?;
        let stdout = self.run(&self.render_arguments(&path))?;
        Ok(Draft {
            text: self.text(stdout)?,
            hidden: Some(hidden),
        })
    }

    /// git-cliff's `--context`: its releases, each with its commits and their ids.
    fn context(&self, stdout: &[u8]) -> Result<Vec<Value>, Fault> {
        let name = self.name();
        let text = std::str::from_utf8(stdout).map_err(|error| {
            Fault::Failed(format!(
                "{name} did not produce a readable --context: {error}"
            ))
        })?;
        let releases: Value = serde_json::from_str(text).map_err(|error| {
            Fault::Failed(format!(
                "{name} did not produce a readable --context: {error}"
            ))
        })?;
        let shaped = |release: &Value| {
            release
                .get("commits")
                .and_then(Value::as_array)
                .is_some_and(|commits| {
                    commits
                        .iter()
                        .all(|commit| commit.get("id").is_some_and(Value::is_string))
                })
        };
        match releases {
            Value::Array(releases) if releases.iter().all(shaped) => Ok(releases),
            _ => Err(Fault::Failed(format!(
                "{name} produced a --context without releases and commit ids"
            ))),
        }
    }
}

fn commits(release: &Value) -> &[Value] {
    release
        .get("commits")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn commit_id(commit: &Value) -> &str {
    commit.get("id").and_then(Value::as_str).unwrap_or_default()
}

/// Whether a context value counts as set, as Python's `bool` reads JSON.
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(number)) => number.as_f64().is_some_and(|number| number != 0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(fields)) => !fields.is_empty(),
    }
}

/// A generator's diagnostic for a message: standard error, or standard output when that
/// holds no text, without terminal colours and trimmed, bounded to
/// [`DIAGNOSTIC_LIMIT`] characters keeping the cause at its start and the hint at its end.
pub fn failure_detail(stderr: &[u8], stdout: &[u8]) -> String {
    let mut detail = String::new();
    for payload in [stderr, stdout] {
        detail = pystr::strip(&without_colours(&String::from_utf8_lossy(payload))).to_owned();
        if !detail.is_empty() {
            break;
        }
    }
    let characters: Vec<char> = detail.chars().collect();
    if characters.len() <= DIAGNOSTIC_LIMIT {
        return detail;
    }
    let marker = "\n[... generator output truncated ...]\n";
    let available = DIAGNOSTIC_LIMIT - marker.chars().count();
    let head = available.div_ceil(2);
    let tail = available - head;
    let mut bounded: String = characters[..head].iter().collect();
    bounded.push_str(marker);
    bounded.extend(&characters[characters.len() - tail..]);
    bounded
}

/// `text` without SGR colour sequences, `ESC [ (digits ; :)* m`.
fn without_colours(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("\x1b[") {
        result.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let parameters = after
            .find(|character: char| {
                !(character.is_ascii_digit() || character == ';' || character == ':')
            })
            .unwrap_or(after.len());
        if after[parameters..].starts_with('m') {
            rest = &after[parameters + 1..];
        } else {
            result.push('\x1b');
            rest = &rest[start + 1..];
        }
    }
    result.push_str(rest);
    result
}

/// The draft's range in Git: its first-parent line, and which merge brought in each
/// commit of a merged branch.
struct History {
    line: HashSet<String>,
    introduced_by: HashMap<String, String>,
    subjects: HashMap<String, String>,
    /// Each commit's place in `git log`'s order.
    position: HashMap<String, usize>,
}

impl History {
    fn read(root: &Path, from_tag: &str, cancel: &Cancel) -> Result<History, Fault> {
        // Without --from-tag git-cliff picks the unreleased range by its own tag rules.
        // The whole first-parent line of HEAD holds that range's main-line commits and no
        // commit of a merged branch, so intersecting with it needs no boundary.
        let revisions = if from_tag.is_empty() {
            "HEAD".to_owned()
        } else {
            format!("refs/tags/{from_tag}..HEAD")
        };
        let line: Vec<String> = pystr::split_whitespace(&history_git(
            root,
            &["rev-list", "--first-parent", &revisions],
            cancel,
        )?)
        .into_iter()
        .map(str::to_owned)
        .collect();
        let log = history_git(
            root,
            &["log", "-z", "--no-color", "--format=%H%n%P%n%s", &revisions],
            cancel,
        )?;
        let mut parents: HashMap<String, Vec<String>> = HashMap::new();
        let mut subjects = HashMap::new();
        let mut position = HashMap::new();
        // No character of a subject ends its record: only a NUL does, or a line break.
        for record in log.split('\0') {
            let fields: Vec<&str> = record.split('\n').collect();
            let &[commit, parent_list, subject] = fields.as_slice() else {
                continue;
            };
            parents.insert(
                commit.to_owned(),
                pystr::split_whitespace(parent_list)
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            );
            if subjects
                .insert(commit.to_owned(), subject.to_owned())
                .is_none()
            {
                position.insert(commit.to_owned(), position.len());
            }
        }
        // Walking the main line oldest first, everything reachable from the previous
        // main-line commit has been seen, so what a commit's other parents reach for the
        // first time is exactly what that merge brought in.
        let mut introduced_by = HashMap::new();
        let mut seen = HashSet::new();
        for merge in line.iter().rev() {
            seen.insert(merge.clone());
            let mut pending: Vec<String> = parents
                .get(merge)
                .map(|list| list.iter().skip(1).cloned().collect())
                .unwrap_or_default();
            while let Some(commit) = pending.pop() {
                if seen.contains(&commit) || !parents.contains_key(&commit) {
                    continue;
                }
                seen.insert(commit.clone());
                pending.extend(parents[&commit].iter().cloned());
                introduced_by.insert(commit, merge.clone());
            }
        }
        Ok(History {
            line: line.into_iter().collect(),
            introduced_by,
            subjects,
            position,
        })
    }

    fn rank(&self, commit: &str) -> usize {
        self.position
            .get(commit)
            .copied()
            .unwrap_or(self.position.len())
    }

    /// The listed commits the first-parent entry does not show, by merge: first those
    /// behind a skipped merge, then the breaks behind an unmarked one, each in `git log`'s
    /// order.
    fn hidden(&self, listed: &Map<String, Value>) -> Vec<HiddenChange> {
        let mut groups: Vec<((&'static str, String), Vec<String>)> = Vec::new();
        for (commit, fields) in listed {
            let Some(merge) = self.introduced_by.get(commit) else {
                continue;
            };
            if self.line.contains(commit) {
                continue;
            }
            let reason = match listed.get(merge) {
                None => MERGE_SKIPPED,
                Some(merged)
                    if truthy(fields.get("breaking")) && !truthy(merged.get("breaking")) =>
                {
                    BREAKING_NOT_MARKED
                }
                Some(_) => continue,
            };
            let key = (reason, merge.clone());
            match groups.iter_mut().find(|(existing, _)| *existing == key) {
                Some((_, commits)) => commits.push(commit.clone()),
                None => groups.push((key, vec![commit.clone()])),
            }
        }
        groups.sort_by_key(|((reason, merge), _)| (*reason != MERGE_SKIPPED, self.rank(merge)));
        groups
            .into_iter()
            .map(|((reason, merge), mut commits)| {
                commits.sort_by_key(|commit| self.rank(commit));
                HiddenChange {
                    reason,
                    merge_subject: self.subjects.get(&merge).cloned().unwrap_or_default(),
                    merge_id: merge,
                    commits: commits
                        .into_iter()
                        .map(|commit| HiddenCommit {
                            subject: self.subjects.get(&commit).cloned().unwrap_or_default(),
                            breaking: truthy(
                                listed
                                    .get(&commit)
                                    .and_then(|fields| fields.get("breaking")),
                            ),
                            id: commit,
                        })
                        .collect(),
                }
            })
            .collect()
    }
}

/// The text a history Git command prints, read leniently.
fn history_git(root: &Path, arguments: &[&str], cancel: &Cancel) -> Result<String, Fault> {
    let mut all = vec!["-c", "log.showSignature=false"];
    all.extend_from_slice(arguments);
    let output = git::run_bounded(
        git_command(root, &all),
        None,
        TIMEOUT,
        cancel,
        |unfinished| match unfinished {
            Unfinished::TimedOut => format!(
                "could not read the first-parent history: git timed out after {} seconds",
                TIMEOUT.as_secs()
            ),
            Unfinished::CouldNotRun(error) => {
                format!("could not read the first-parent history: {error}")
            }
        },
    )?;
    if !output.success() {
        return Err(Fault::Failed(format!(
            "could not read the first-parent history: {}",
            failure_detail(&output.stderr, &output.stdout)
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The review hint for what a first-parent entry does not show, one line each.
pub fn review_lines(hidden: &[HiddenChange]) -> Vec<String> {
    let leads = [
        (
            MERGE_SKIPPED,
            "releasable commit(s) are not in this entry: they reached the main line only \
             through a merge whose subject the changelog parsers skip. Give the merge a \
             releasable subject, or say what readers need in the entry before committing it:",
        ),
        (
            BREAKING_NOT_MARKED,
            "breaking commit(s) are behind a merge the entry lists without marking it \
             breaking. Describe the break in the entry before committing it:",
        ),
    ];
    let mut lines = Vec::new();
    for (reason, lead) in leads {
        let changes: Vec<&HiddenChange> = hidden
            .iter()
            .filter(|change| change.reason == reason)
            .collect();
        if changes.is_empty() {
            continue;
        }
        let count: usize = changes.iter().map(|change| change.commits.len()).sum();
        lines.push(format!("review: {count} {lead}"));
        for change in changes {
            lines.push(format!(
                "  {} {}",
                short(&change.merge_id),
                change.merge_subject
            ));
            for commit in &change.commits {
                lines.push(format!("    {} {}", short(&commit.id), commit.subject));
            }
        }
    }
    lines
}

fn short(id: &str) -> &str {
    id.char_indices().nth(7).map_or(id, |(end, _)| &id[..end])
}

#[cfg(test)]
mod tests;
