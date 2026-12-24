//! `[release]` of relkit.toml: the portable release contract and its delivery
//! adapter. The audit validates it on every run; the release commands use it.

use regex::Regex;
use toml::Value;

use super::{
    ConfigError, Result, compile_expression, has_duplicates, portable_repository_path, string_list,
    unknown_keys, withdrawn_keys,
};
use crate::text::paths::reserved_stem;
use crate::text::pystr;

const RELEASE_KEYS: &[&str] = &[
    "version_file",
    "version_pattern",
    "assets",
    "checks",
    "smoke",
    "smoke_platforms",
    "repository",
    "workflow",
    "required_jobs",
    "publisher",
    "build",
    "directory",
    "remote",
    "branch",
    "check_branch",
    "check_jobs",
    "changelog",
    "checksum_file",
    "require_guard",
    "owner_audit",
    "require_provenance",
    "timeout",
    "command_timeout",
    "candidate_jobs",
    "reuse",
];
const REUSE_KEYS: &[&str] = &["enabled", "tools", "dependencies", "environment"];
/// `dependencies` when the checks install them themselves, from lock files the commit
/// holds, so the commit covers them.
const INSTALLED_BY_CHECKS: &str = "installed-by-checks";
const REQUIRED_RELEASE_KEYS: &[&str] = &[
    "version_file",
    "version_pattern",
    "assets",
    "checks",
    "smoke",
    "smoke_platforms",
];
const WITHDRAWN_RELEASE_KEYS: &[&str] = &["candidate_artifact"];

/// `[release]`: the portable release contract and its delivery adapter.
#[derive(Debug, Clone)]
pub struct Release {
    pub version_file: String,
    /// `version_pattern` as written.
    pub version_pattern: String,
    /// `version_pattern` compiled in multi-line mode, with exactly one capturing
    /// group that holds the version. Match it on text whose CRLF became LF.
    pub version_regex: Regex,
    /// Asset file name templates; `{version}` and `{tag}` are their only fields.
    pub assets: Vec<String>,
    pub checks: Vec<Vec<String>>,
    pub smoke: Vec<Vec<String>>,
    pub smoke_platforms: Vec<String>,
    /// `OWNER/REPO` on the hosting service; empty for directory publication.
    pub repository: String,
    pub workflow: String,
    pub required_jobs: Vec<String>,
    pub publisher: Publisher,
    /// Local build commands. Empty without assets; under `github-actions` the hosted
    /// workflow builds, and a value that is not a list of argv arrays is read as empty.
    pub build: Vec<Vec<String>>,
    pub directory: String,
    pub remote: String,
    pub branch: String,
    /// The branch the release commit is pushed to first, for `check_jobs` to run on it,
    /// when `branch` takes only commits that passed them; empty without this step.
    pub check_branch: String,
    /// The GitHub Actions jobs that must pass there, a matrix leg by its full name.
    pub check_jobs: Vec<String>,
    pub changelog: String,
    pub checksum_file: String,
    pub require_guard: bool,
    pub owner_audit: bool,
    pub require_provenance: bool,
    pub timeout: u32,
    pub command_timeout: u32,
    pub candidate_jobs: Vec<String>,
    pub reuse: Reuse,
}

/// `[release.reuse]`: whether a gate stage an earlier invocation passed on the same
/// inputs counts in a later one, and what `checks` read besides the commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reuse {
    pub enabled: bool,
    /// `None` when the project declares nothing: its checks then run every time.
    pub checks: Option<CheckInputs>,
}

impl Default for Reuse {
    fn default() -> Reuse {
        Reuse {
            enabled: true,
            checks: None,
        }
    }
}

/// What the project's `checks` read besides the commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckInputs {
    /// Commands whose output names the version of each tool the checks run.
    pub tools: Vec<Vec<String>>,
    /// Commands whose output identifies the installed dependencies; empty when the checks
    /// install them from lock files the commit holds.
    pub dependencies: Vec<Vec<String>>,
    /// Names of the environment variables the checks read.
    pub environment: Vec<String>,
}

impl Reuse {
    /// The table as relkit.toml holds it, or `None` for the default, which a plan leaves
    /// out.
    pub fn to_json(&self) -> Option<serde_json::Value> {
        if *self == Reuse::default() {
            return None;
        }
        let mut fields = serde_json::Map::new();
        fields.insert("enabled".into(), self.enabled.into());
        if let Some(checks) = &self.checks {
            fields.insert("tools".into(), serde_json::json!(checks.tools));
            fields.insert(
                "dependencies".into(),
                if checks.dependencies.is_empty() {
                    INSTALLED_BY_CHECKS.into()
                } else {
                    serde_json::json!(checks.dependencies)
                },
            );
            fields.insert("environment".into(), serde_json::json!(checks.environment));
        }
        Some(fields.into())
    }
}

/// `[release.reuse]`. The three inputs are declared together or not at all: a project
/// that names its tools and forgets its dependencies would count a stale result.
fn reuse(value: Option<&Value>) -> Result<Reuse> {
    let table = match value {
        None => return Ok(Reuse::default()),
        Some(Value::Table(table)) => table,
        Some(_) => return Err(ConfigError::new("[release.reuse] must be a table")),
    };
    unknown_keys(table, REUSE_KEYS, &[], "unknown [release.reuse] keys")?;
    let enabled = match table.get("enabled") {
        None => true,
        Some(Value::Boolean(flag)) => *flag,
        Some(_) => {
            return Err(ConfigError::new(
                "release.reuse.enabled must be true or false",
            ));
        }
    };
    let missing: Vec<&str> = REUSE_KEYS[1..]
        .iter()
        .copied()
        .filter(|key| !table.contains_key(*key))
        .collect();
    if missing.len() == REUSE_KEYS.len() - 1 {
        return Ok(Reuse {
            enabled,
            checks: None,
        });
    }
    if !missing.is_empty() {
        return Err(ConfigError::new(format!(
            "[release.reuse] declares what checks read only as a whole: missing {}",
            missing.join(", ")
        )));
    }
    let dependencies = match table.get("dependencies") {
        Some(Value::String(text)) if text == INSTALLED_BY_CHECKS => Vec::new(),
        Some(Value::String(_)) => {
            return Err(ConfigError::new(format!(
                "release.reuse.dependencies must be \"{INSTALLED_BY_CHECKS}\" or a nonempty list \
                 of argv arrays"
            )));
        }
        probes => command_phase(probes, "reuse.dependencies")?,
    };
    let environment = table
        .get("environment")
        .and_then(string_list)
        .filter(|names| {
            names
                .iter()
                .all(|name| !name.is_empty() && !name.contains(['=', '\0']))
                && !has_duplicates(names.iter())
        })
        .ok_or_else(|| {
            ConfigError::new(
                "release.reuse.environment must be a list of unique environment variable names",
            )
        })?;
    Ok(Reuse {
        enabled,
        checks: Some(CheckInputs {
            tools: command_phase(table.get("tools"), "reuse.tools")?,
            dependencies,
            environment,
        }),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Publisher {
    Directory,
    Github,
    GithubActions,
}

/// Python truthiness of a TOML value: what the reference tests with a bare `if`.
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None => false,
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Integer(number)) => *number != 0,
        Some(Value::Float(number)) => *number != 0.0,
        Some(Value::Boolean(flag)) => *flag,
        Some(Value::Datetime(_)) => true,
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Table(table)) => !table.is_empty(),
    }
}

pub(crate) fn release(raw: &Value) -> Result<Release> {
    let Value::Table(table) = raw else {
        return Err(ConfigError::new("[release] must be a table"));
    };
    unknown_keys(
        table,
        RELEASE_KEYS,
        WITHDRAWN_RELEASE_KEYS,
        "unknown [release] keys",
    )?;
    withdrawn_keys(table, WITHDRAWN_RELEASE_KEYS, "[release]")?;
    // A configuration that names a workflow selected hosted publication before the
    // publisher key existed; its build provenance followed the publisher.
    let publisher_value = table.get("publisher").cloned().unwrap_or_else(|| {
        if truthy(table.get("workflow")) {
            "github-actions"
        } else {
            "directory"
        }
        .into()
    });
    let require_provenance_value =
        table
            .get("require_provenance")
            .cloned()
            .unwrap_or(Value::Boolean(
                publisher_value.as_str() == Some("github-actions"),
            ));
    let missing: Vec<&str> = REQUIRED_RELEASE_KEYS
        .iter()
        .copied()
        .filter(|key| !table.contains_key(*key))
        .collect();
    if !missing.is_empty() {
        return Err(ConfigError::new(format!(
            "incomplete [release] settings: missing required key(s): {}",
            missing.join(", ")
        )));
    }
    let text = |key: &str, default: &str| -> Result<String> {
        let value = if key == "publisher" {
            Some(&publisher_value)
        } else {
            table.get(key)
        };
        match value {
            None => Ok(default.to_owned()),
            Some(Value::String(text)) => Ok(text.clone()),
            Some(_) => Err(ConfigError::new(format!("release.{key} must be a string"))),
        }
    };
    let repository = text("repository", "")?;
    let workflow = text("workflow", "")?;
    let version_file = text("version_file", "")?;
    let version_pattern = text("version_pattern", "")?;
    let remote = text("remote", "origin")?;
    let branch = text("branch", "")?;
    let check_branch = text("check_branch", "")?;
    let changelog = text("changelog", "CHANGELOG.md")?;
    let checksum_file = text("checksum_file", "")?;
    // Every string key is checked for its type before any value is judged.
    let publisher = text("publisher", "")?;
    let directory = text("directory", ".cache/releases")?;
    let publisher = match publisher.as_str() {
        "directory" => Publisher::Directory,
        "github" => Publisher::Github,
        "github-actions" => Publisher::GithubActions,
        _ => {
            return Err(ConfigError::new(
                "release.publisher must be directory, github or github-actions",
            ));
        }
    };
    let hosted = publisher == Publisher::GithubActions;
    if publisher != Publisher::Directory
        && !fullmatch(
            r"[A-Za-z0-9][A-Za-z0-9_.-]*/[A-Za-z0-9][A-Za-z0-9_.-]*",
            &repository,
        )
    {
        return Err(ConfigError::new(
            "release.repository must be a GitHub OWNER/REPO",
        ));
    }
    if hosted && !fullmatch(r"\.github/workflows/[A-Za-z0-9_.-]+\.ya?ml", &workflow) {
        return Err(ConfigError::new(
            "release.workflow must name an exact .github/workflows YAML file",
        ));
    }
    if !hosted
        && (!workflow.is_empty()
            || truthy(table.get("required_jobs"))
            || truthy(table.get("candidate_jobs"))
            || truthy(Some(&require_provenance_value)))
    {
        return Err(ConfigError::new(
            "local preparation requires no workflow, CI jobs or hosted build provenance; use \
             publisher=github-actions explicitly for those capabilities",
        ));
    }
    if publisher == Publisher::Directory && (!repository.is_empty() || !branch.is_empty()) {
        return Err(ConfigError::new(
            "directory publication has no hosting repository or branch push",
        ));
    }
    release_path(&directory)?;
    if !fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]*", &remote) {
        return Err(ConfigError::new(
            "release.remote must name a configured Git remote",
        ));
    }
    release_path(&version_file)?;
    release_path(&changelog)?;
    let candidate_jobs = job_names(table.get("candidate_jobs"), "candidate_jobs")?;
    let check_jobs = job_names(table.get("check_jobs"), "check_jobs")?;
    if check_branch.is_empty() != check_jobs.is_empty() {
        return Err(ConfigError::new(
            "release.check_branch and release.check_jobs are set together: the branch the \
             release commit is checked on and the jobs that must pass there",
        ));
    }
    if !check_branch.is_empty() {
        if branch.is_empty() || check_branch == branch {
            return Err(ConfigError::new(
                "release.check_branch must differ from release.branch, which it checks the \
                 release commit for",
            ));
        }
        if !fullmatch(r"[A-Za-z0-9][A-Za-z0-9._/-]*", &check_branch) {
            return Err(ConfigError::new(
                "release.check_branch must be a branch name of ASCII letters, digits, '.', '_', \
                 '/' and '-'",
            ));
        }
    }
    let version_regex = compile_expression(&version_pattern, true)
        .map_err(|error| ConfigError::new(format!("invalid release.version_pattern: {error}")))?;
    if version_regex.captures_len() != 2 {
        return Err(ConfigError::new(
            "release.version_pattern needs exactly one capturing group",
        ));
    }
    let mut lists = Vec::new();
    for key in ["required_jobs", "assets", "smoke_platforms"] {
        if key == "required_jobs" && !hosted {
            continue;
        }
        let items = table
            .get(key)
            .map_or(Some(Vec::new()), string_list)
            .filter(|items| {
                (key == "assets" || !items.is_empty())
                    && items
                        .iter()
                        .all(|item| !item.is_empty() && pystr::strip(item) == item)
                    && !has_duplicates(items.iter())
            })
            .ok_or_else(|| {
                ConfigError::new(if key == "assets" {
                    "release.assets must be a list of unique strings; empty publishes no files"
                        .to_owned()
                } else {
                    format!("release.{key} must be a nonempty list of unique strings")
                })
            })?;
        lists.push(items);
    }
    let smoke_platforms = lists.pop().unwrap_or_default();
    let assets = lists.pop().unwrap_or_default();
    let required_jobs = lists.pop().unwrap_or_default();
    // A release without files publishes the annotated tag, the committed notes and the
    // source tree at that tag: there is nothing to build and nothing to checksum.
    if assets.is_empty() && truthy(table.get("build")) {
        return Err(ConfigError::new(
            "release.build must be empty when release.assets is empty",
        ));
    }
    if assets.is_empty() && !checksum_file.is_empty() {
        return Err(ConfigError::new(
            "release.checksum_file needs a nonempty release.assets",
        ));
    }
    if smoke_platforms
        .iter()
        .any(|platform| !matches!(platform.as_str(), "linux" | "darwin" | "win32"))
    {
        return Err(ConfigError::new(
            "release.smoke_platforms supports linux, darwin, win32",
        ));
    }
    let checksum = (!checksum_file.is_empty()).then_some(&checksum_file);
    for template in assets.iter().chain(checksum) {
        asset_template(template)?;
    }
    let mut commands = Vec::new();
    for key in ["checks", "smoke", "build"] {
        if key == "build" && (hosted || assets.is_empty()) {
            continue;
        }
        commands.push(command_phase(table.get(key), key)?);
    }
    let build = if assets.is_empty() {
        Vec::new()
    } else if hosted {
        table.get("build").and_then(argv_list).unwrap_or_default()
    } else {
        commands.pop().unwrap_or_default()
    };
    let smoke = commands.pop().unwrap_or_default();
    let checks = commands.pop().unwrap_or_default();
    let flag = |key: &str, value: Option<&Value>| match value {
        None => Ok(false),
        Some(Value::Boolean(flag)) => Ok(*flag),
        Some(_) => Err(ConfigError::new(format!(
            "release.{key} must be true or false"
        ))),
    };
    let require_guard = flag("require_guard", table.get("require_guard"))?;
    let owner_audit = flag("owner_audit", table.get("owner_audit"))?;
    let require_provenance = flag("require_provenance", Some(&require_provenance_value))?;
    if owner_audit && !require_guard {
        return Err(ConfigError::new(
            "release.owner_audit requires require_guard = true",
        ));
    }
    let seconds = |key: &str, default: u32| match table.get(key) {
        None => Ok(default),
        Some(Value::Integer(number)) if (1..=86400).contains(number) => {
            Ok(u32::try_from(*number).unwrap_or(default))
        }
        Some(_) => Err(ConfigError::new(format!(
            "release.{key} must be 1..86400 seconds"
        ))),
    };
    Ok(Release {
        timeout: seconds("timeout", 1800)?,
        command_timeout: seconds("command_timeout", 600)?,
        version_file,
        version_pattern,
        version_regex,
        assets,
        checks,
        smoke,
        smoke_platforms,
        repository,
        workflow,
        required_jobs,
        publisher,
        build,
        directory,
        remote,
        branch,
        check_branch,
        check_jobs,
        changelog,
        checksum_file,
        require_guard,
        owner_audit,
        require_provenance,
        candidate_jobs,
        reuse: reuse(table.get("reuse"))?,
    })
}

/// The job names `release.KEY` lists; none when it is absent.
fn job_names(value: Option<&Value>, key: &str) -> Result<Vec<String>> {
    match value {
        None => Some(Vec::new()),
        Some(value) => string_list(value),
    }
    .filter(|jobs| {
        jobs.iter()
            .all(|job| !pystr::strip(job).is_empty() && pystr::strip(job) == job)
            && !has_duplicates(jobs.iter())
    })
    .ok_or_else(|| ConfigError::new(format!("release.{key} must be a list of unique job names")))
}

/// Whether the whole of `text` matches `pattern`, an ASCII expression of this file.
fn fullmatch(pattern: &str, text: &str) -> bool {
    Regex::new(&format!("^(?:{pattern})$")).is_ok_and(|regex| regex.is_match(text))
}

/// A path the release reads or writes: portable, exact, used verbatim, so without an
/// empty segment, a `.` segment or Git's own directory.
fn release_path(value: &str) -> Result<()> {
    checked_release_path(value, false)
}

/// A file name `git ls-tree` gives for the release commit, held to the rule of a
/// release path; brackets and other glob characters are ordinary there.
pub(crate) fn tree_path(value: &str) -> Result<()> {
    checked_release_path(value, true)
}

fn checked_release_path(value: &str, from_tree: bool) -> Result<()> {
    portable_repository_path(value, "release path", from_tree)?;
    if value.contains(['*', '?'])
        || value
            .split('/')
            .any(|part| matches!(part.to_ascii_lowercase().as_str(), "" | "." | ".." | ".git"))
    {
        return Err(ConfigError::new(format!(
            "release path must be portable and repository-relative: {}",
            pystr::repr(value)
        )));
    }
    Ok(())
}

fn asset_template(template: &str) -> Result<()> {
    filename(&fill_template(template, "1.2.3", "v1.2.3")?)
}

/// An asset name template with `{version}` and `{tag}` filled in, as Python's
/// `str.format` fills it; any other field is refused.
pub(crate) fn fill_template(template: &str, version: &str, tag: &str) -> Result<String> {
    fill_fields(
        template,
        |name| match name {
            "version" => Some(version.to_owned()),
            "tag" => Some(tag.to_owned()),
            _ => None,
        },
        "asset templates only support {version} and {tag}",
    )
}

/// `text` with each replacement field filled by `value` of its name, as Python's
/// `str.format` fills it; a field `value` does not know, or one with a format spec or a
/// conversion, is refused with `refusal`.
pub(crate) fn fill_fields(
    text: &str,
    mut value: impl FnMut(&str) -> Option<String>,
    refusal: &str,
) -> Result<String> {
    let mut filled = String::new();
    format_markup(text, |literal, field| {
        filled.push_str(literal);
        let value = match field {
            None => Some(String::new()),
            Some(field) if field.spec.is_empty() && field.conversion.is_none() => value(field.name),
            Some(_) => None,
        };
        filled.push_str(&value.ok_or_else(|| refusal.to_owned())?);
        Ok(())
    })
    .map_err(ConfigError::new)?;
    Ok(filled)
}

/// An exact release asset file name.
pub(crate) fn filename(value: &str) -> Result<()> {
    let mut characters = value.chars();
    let valid = characters
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && value.chars().count() <= 200
        && characters.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '+' | '-')
        })
        && !value.ends_with('.');
    if !valid {
        return Err(ConfigError::new(format!(
            "invalid exact release asset filename: {}",
            pystr::repr(value)
        )));
    }
    if reserved_stem(value) {
        return Err(ConfigError::new(
            "release asset filename is reserved on Windows",
        ));
    }
    Ok(())
}

/// The argv arrays of one phase: a nonempty list of distinct nonempty commands whose
/// placeholders are the ones a release fills.
fn command_phase(value: Option<&Value>, key: &str) -> Result<Vec<Vec<String>>> {
    let commands = value
        .and_then(argv_list)
        .filter(|commands| !commands.is_empty())
        .ok_or_else(|| {
            ConfigError::new(format!(
                "release.{key} must be a nonempty list of argv arrays"
            ))
        })?;
    let mut seen = std::collections::HashSet::new();
    if commands.iter().any(|command| !seen.insert(command)) {
        return Err(ConfigError::new(format!(
            "release.{key} contains a duplicate command in the same phase"
        )));
    }
    for argument in commands.iter().flatten() {
        format_markup(argument, |_, field| match field {
            Some(field)
                if !matches!(
                    field.name,
                    "python" | "source" | "assets" | "temp" | "version" | "tag" | "commit"
                ) || !field.spec.is_empty()
                    || field.conversion.is_some() =>
            {
                Err("unknown release command placeholder; escape literal braces as {{ }}".into())
            }
            _ => Ok(()),
        })
        .map_err(ConfigError::new)?;
    }
    Ok(commands)
}

/// `value` as a list of nonempty argv arrays of nonempty arguments without NUL.
fn argv_list(value: &Value) -> Option<Vec<Vec<String>>> {
    value
        .as_array()?
        .iter()
        .map(|command| {
            string_list(command).filter(|arguments| {
                !arguments.is_empty()
                    && arguments
                        .iter()
                        .all(|argument| !argument.is_empty() && !argument.contains('\0'))
            })
        })
        .collect()
}

/// One replacement field of a format string.
pub(super) struct Field<'a> {
    pub(super) name: &'a str,
    pub(super) spec: &'a str,
    pub(super) conversion: Option<char>,
}

/// Walk `text` as Python's `string.Formatter().parse` does, calling `each` with every
/// literal text and the replacement field that follows it, in order, and stopping at
/// the first error: one `each` returns, or the reference's message for malformed
/// markup.
pub(super) fn format_markup<'a>(
    text: &'a str,
    mut each: impl FnMut(&str, Option<Field<'a>>) -> std::result::Result<(), String>,
) -> std::result::Result<(), String> {
    let mut rest = text;
    while !rest.is_empty() {
        let Some(brace) = rest.find(['{', '}']) else {
            return each(rest, None);
        };
        let character = rest.as_bytes()[brace];
        let after = &rest[brace + 1..];
        if after.as_bytes().first() == Some(&character) {
            // An escaped brace ends this literal text; no field follows.
            each(&rest[..=brace], None)?;
            rest = &after[1..];
            continue;
        }
        if character == b'}' {
            return Err("Single '}' encountered in format string".into());
        }
        if after.is_empty() {
            return Err("Single '{' encountered in format string".into());
        }
        let (field, remainder) = parse_field(after)?;
        each(&rest[..brace], Some(field))?;
        rest = remainder;
    }
    Ok(())
}

/// One replacement field after its `{`, and the text after its closing `}`.
fn parse_field(text: &str) -> std::result::Result<(Field<'_>, &str), String> {
    let mut position = 0;
    let bytes = text.as_bytes();
    let mut ended = None;
    while position < bytes.len() {
        let byte = bytes[position];
        position += 1;
        match byte {
            b'{' => return Err("unexpected '{' in field name".into()),
            b'[' => {
                while position < bytes.len() && bytes[position] != b']' {
                    position += 1;
                }
            }
            b'}' | b':' | b'!' => {
                ended = Some(byte);
                break;
            }
            _ => {}
        }
    }
    let Some(terminator) = ended else {
        return Err("expected '}' before end of string".into());
    };
    let name = &text[..position - 1];
    if terminator == b'}' {
        let field = Field {
            name,
            spec: "",
            conversion: None,
        };
        return Ok((field, &text[position..]));
    }
    let mut conversion = None;
    if terminator == b'!' {
        let Some(character) = text[position..].chars().next() else {
            return Err("end of string while looking for conversion specifier".into());
        };
        conversion = Some(character);
        position += character.len_utf8();
        if position < bytes.len() {
            let next = bytes[position];
            position += 1;
            if next == b'}' {
                let field = Field {
                    name,
                    spec: "",
                    conversion,
                };
                return Ok((field, &text[position..]));
            }
            if next != b':' {
                return Err("expected ':' after conversion specifier".into());
            }
        }
    }
    let start = position;
    let mut depth = 1;
    while position < bytes.len() {
        let byte = bytes[position];
        position += 1;
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    let field = Field {
                        name,
                        spec: &text[start..position - 1],
                        conversion,
                    };
                    return Ok((field, &text[position..]));
                }
            }
            _ => {}
        }
    }
    Err("unmatched '{' in format spec".into())
}
